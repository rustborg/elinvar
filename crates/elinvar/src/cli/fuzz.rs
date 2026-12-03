//! `elinvar fuzz`: run seeded random SQL scripts against both a real database
//! (`--against "sqlite3"`, `psql`, or a custom runner) and Elinvar's imported
//! model, shrinking the first statement they judge differently (N25).
//!
//! Process spawning stays in the command line (AGENTS.md law 23); the
//! random generator is a fixed seeded SplitMix64 (AGENTS.md law 16).

use crate::cli::verbs::{
    CompiledSqlModel, Output, compile_sql_for_fuzz, error_output, eval_sql_script_on_compiled,
};
use elinvar_als::{SqlColInfo, SqlColKind, SqlImport, SqlOnDelete};
use elinvar_engine::logic::Error;
use serde_json::json;
use std::collections::{BTreeMap, BTreeSet};
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// Options for `elinvar fuzz` (N25).
#[derive(Clone, Debug)]
pub struct FuzzOptions {
    /// External database command, e.g. `"sqlite3"` or `"psql mydb"`.
    pub against: String,
    /// Deterministic PRNG seed (default 1).
    pub seed: u64,
    /// Number of random scripts to generate and run (default 100).
    pub scripts: usize,
    /// Statements per script (default 8).
    pub length: usize,
    /// Optional `--tables` slice.
    pub tables: Vec<String>,
    /// With `--tables`, include tables pointing into the slice.
    pub with_referencing: bool,
    /// Optional sidecar `.als` promises.
    pub extra_als: Option<String>,
    /// Optional wall-clock time limit in milliseconds.
    pub timeout_ms: Option<u64>,
    /// Exit with status 2 if any table receives 0 rows or any read rule never fires (B52).
    pub require_coverage: bool,
}

impl Default for FuzzOptions {
    fn default() -> Self {
        Self {
            against: "sqlite3".to_string(),
            seed: 1,
            scripts: 100,
            length: 8,
            tables: Vec::new(),
            with_referencing: false,
            extra_als: None,
            timeout_ms: None,
            require_coverage: false,
        }
    }
}

/// Deterministic 64-bit SplitMix64 PRNG (AGENTS.md law 16).
struct Rng {
    state: u64,
}

impl Rng {
    fn new(seed: u64) -> Self {
        Self {
            state: seed.wrapping_add(0x9e37_79b9_7f4a_7c15),
        }
    }

    fn next_u64(&mut self) -> u64 {
        self.state = self.state.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.state;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    fn range(&mut self, upper: usize) -> usize {
        if upper <= 1 {
            0
        } else {
            (self.next_u64() as usize) % upper
        }
    }

    fn percent(&mut self, p: u64) -> bool {
        (self.next_u64() % 100) < p
    }
}

/// RAII temporary directory removed when dropped.
struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn create(prefix: &str) -> Result<Self, String> {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let path =
            std::env::temp_dir().join(format!("elinvar_{prefix}_{}_{nanos}", std::process::id()));
        std::fs::create_dir_all(&path)
            .map_err(|e| format!("could not create temp directory {}: {e}", path.display()))?;
        Ok(Self { path })
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.path);
    }
}

/// Splits a command string into program and arguments, honoring single and
/// double quotes without invoking a shell.
fn split_command(raw: &str) -> Result<(String, Vec<String>), String> {
    let mut parts = Vec::new();
    let mut cur = String::new();
    let mut quote: Option<char> = None;
    let mut in_token = false;
    for ch in raw.chars() {
        match quote {
            Some(q) if ch == q => {
                quote = None;
            }
            Some(_) => {
                cur.push(ch);
            }
            None if ch == '\'' || ch == '"' => {
                quote = Some(ch);
                in_token = true;
            }
            None if ch.is_whitespace() => {
                if in_token {
                    parts.push(std::mem::take(&mut cur));
                    in_token = false;
                }
            }
            None => {
                cur.push(ch);
                in_token = true;
            }
        }
    }
    if quote.is_some() {
        return Err(format!("unclosed quote in `--against` command `{raw}`"));
    }
    if in_token {
        parts.push(cur);
    }
    if parts.is_empty() {
        return Err("`--against` command cannot be empty".to_string());
    }
    let prog = parts.remove(0);
    Ok((prog, parts))
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum DbKind {
    Sqlite,
    Psql,
    Generic,
}

struct DbRunner {
    prog: String,
    args: Vec<String>,
    kind: DbKind,
    schema_sql: String,
    _tmp: TempDir,
    template_db: PathBuf,
    run_db: PathBuf,
    shrink_db: PathBuf,
}

impl DbRunner {
    fn new(against: &str, schema_sql: &str) -> Result<Self, String> {
        let (prog, args) = split_command(against)?;
        let base = Path::new(&prog)
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or(&prog)
            .to_ascii_lowercase();
        let kind = if base == "sqlite3" || base == "sqlite3.exe" {
            DbKind::Sqlite
        } else if base == "psql" || base == "psql.exe" {
            DbKind::Psql
        } else {
            DbKind::Generic
        };
        let tmp = TempDir::create("fuzz")?;
        let template_db = tmp.path.join("template.db");
        let run_db = tmp.path.join("run.db");
        let shrink_db = tmp.path.join("shrink.db");

        let runner = Self {
            prog,
            args,
            kind,
            schema_sql: schema_sql.to_string(),
            _tmp: tmp,
            template_db,
            run_db,
            shrink_db,
        };
        runner.init_schema()?;
        Ok(runner)
    }

    fn init_schema(&self) -> Result<(), String> {
        match self.kind {
            DbKind::Sqlite => {
                let sql = format!("PRAGMA foreign_keys = ON;\n{}\n", self.schema_sql);
                let (ok, err) = self.exec_sqlite(&self.template_db, &sql)?;
                if !ok {
                    return Err(format!(
                        "`{}` rejected the schema: {}",
                        self.prog,
                        first_line(&err)
                    ));
                }
                Ok(())
            }
            DbKind::Psql | DbKind::Generic => {
                let (ok, err) = self.exec_batch(&[])?;
                if !ok {
                    return Err(format!(
                        "`{}` rejected the schema: {}",
                        self.prog,
                        first_line(&err)
                    ));
                }
                Ok(())
            }
        }
    }

    fn reset_run_db(&self) -> Result<(), String> {
        if self.kind == DbKind::Sqlite {
            std::fs::copy(&self.template_db, &self.run_db)
                .map_err(|e| format!("could not copy template database: {e}"))?;
        }
        Ok(())
    }

    /// Runs `stmt` on top of `accepted_prefix` (for SQLite, `run.db` already
    /// holds the state of `accepted_prefix`).
    fn step(&self, accepted_prefix: &[String], stmt: &str) -> Result<(bool, String), String> {
        match self.kind {
            DbKind::Sqlite => {
                let sql = format!("PRAGMA foreign_keys = ON;\n{stmt}\n");
                self.exec_sqlite(&self.run_db, &sql)
            }
            DbKind::Psql | DbKind::Generic => {
                let mut all = accepted_prefix.to_vec();
                all.push(stmt.to_string());
                self.exec_batch(&all)
            }
        }
    }

    /// Replays `prefix` (requiring every statement to succeed) and returns the
    /// DB verdict on `final_stmt`. Used during shrinking.
    fn replay_prefix_and_last(
        &self,
        prefix: &[String],
        final_stmt: &str,
    ) -> Result<Option<(bool, String)>, String> {
        match self.kind {
            DbKind::Sqlite => {
                std::fs::copy(&self.template_db, &self.shrink_db)
                    .map_err(|e| format!("could not copy template database: {e}"))?;
                for st in prefix {
                    let sql = format!("PRAGMA foreign_keys = ON;\n{st}\n");
                    let (ok, _) = self.exec_sqlite(&self.shrink_db, &sql)?;
                    if !ok {
                        return Ok(None);
                    }
                }
                let sql = format!("PRAGMA foreign_keys = ON;\n{final_stmt}\n");
                Ok(Some(self.exec_sqlite(&self.shrink_db, &sql)?))
            }
            DbKind::Psql | DbKind::Generic => {
                if !prefix.is_empty() {
                    let (ok, _) = self.exec_batch(prefix)?;
                    if !ok {
                        return Ok(None);
                    }
                }
                let mut all = prefix.to_vec();
                all.push(final_stmt.to_string());
                Ok(Some(self.exec_batch(&all)?))
            }
        }
    }

    fn exec_sqlite(&self, db_path: &Path, sql: &str) -> Result<(bool, String), String> {
        let mut cmd = Command::new(&self.prog);
        if !self.args.iter().any(|a| a == "-bail") {
            cmd.arg("-bail");
        }
        cmd.args(&self.args);
        cmd.arg(db_path);
        run_with_stdin(&mut cmd, sql, &self.prog)
    }

    fn exec_batch(&self, stmts: &[String]) -> Result<(bool, String), String> {
        let mut cmd = Command::new(&self.prog);
        if self.kind == DbKind::Psql && !self.args.iter().any(|a| a.contains("ON_ERROR_STOP")) {
            cmd.args(["-v", "ON_ERROR_STOP=1"]);
        }
        cmd.args(&self.args);
        let body = stmts.join("\n");
        let sql = if self.kind == DbKind::Psql {
            format!("BEGIN;\n{}\n{body}\nROLLBACK;\n", self.schema_sql)
        } else {
            format!("{}\n{body}\n", self.schema_sql)
        };
        run_with_stdin(&mut cmd, &sql, &self.prog)
    }
}

fn run_with_stdin(cmd: &mut Command, input: &str, prog: &str) -> Result<(bool, String), String> {
    let mut child = cmd
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("could not run `{prog}`: {e}"))?;
    if let Some(mut stdin) = child.stdin.take() {
        let _ = stdin.write_all(input.as_bytes());
    }
    let output = child
        .wait_with_output()
        .map_err(|e| format!("failed waiting for `{prog}`: {e}"))?;
    let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
    let stdout = String::from_utf8_lossy(&output.stdout).trim().to_string();
    let msg = if !stderr.is_empty() { stderr } else { stdout };
    Ok((output.status.success(), msg))
}

fn first_line(s: &str) -> &str {
    s.lines().next().unwrap_or(s).trim()
}

/// Tracked values inserted into each table during one fuzz script so subsequent
/// FKs, UPDATEs, and DELETEs target live rows as well as missing ones.
#[derive(Default)]
struct ScriptTracker {
    /// Table name -> list of inserted row maps (`col_sql_name -> sql_literal`).
    rows: BTreeMap<String, Vec<BTreeMap<String, String>>>,
    next_id: i64,
}

impl ScriptTracker {
    fn new() -> Self {
        Self {
            rows: BTreeMap::new(),
            next_id: 1,
        }
    }

    fn alloc_id(&mut self) -> i64 {
        let id = self.next_id;
        self.next_id += 1;
        id
    }

    fn row_count(&self, table: &str) -> usize {
        self.rows.get(table).map_or(0, Vec::len)
    }

    fn live_col_values(&self, table_lower: &str, col_lower: &str) -> Vec<String> {
        let mut vals = Vec::new();
        for (t, trows) in &self.rows {
            if t.eq_ignore_ascii_case(table_lower) {
                for row in trows {
                    for (c, v) in row {
                        if c.eq_ignore_ascii_case(col_lower) && v != "NULL" {
                            vals.push(v.clone());
                        }
                    }
                }
            }
        }
        vals
    }
}

fn sql_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "''"))
}

/// Kind of SQL rule tracked by `FuzzPlan` to steer mutations toward unfired rules (B52).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum RuleKind {
    Check,
    Unique,
    InsertTrigger,
    UpdateTrigger,
    DeleteTrigger,
}

/// Precomputed dependency graph and rule-to-table map for FK-ordered,
/// coverage-guided SQL fuzzing (B52).
struct FuzzPlan {
    /// Lowercase table name -> canonical SQL table name in `imp.tables`.
    sql_by_lower: BTreeMap<String, String>,
    /// Table -> list of `(parent_table, min_rows_needed)` from foreign keys.
    fk_parents: BTreeMap<String, Vec<(String, usize)>>,
    /// Table -> non-cyclic sibling tables read by `BEFORE INSERT` triggers.
    soft_prereqs: BTreeMap<String, Vec<String>>,
    /// Table -> FK dependency depth (0 = root table with no FKs).
    fk_depth: BTreeMap<String, usize>,
    /// Canonical names of tables explicitly requested via `--tables`.
    requested_tables: Vec<String>,
    /// Known rule name -> `(canonical SQL table name, RuleKind)`.
    rule_targets: BTreeMap<String, (String, RuleKind)>,
    /// Solver-synthesized CHECK-valid row templates per lowercase table name (B62).
    row_templates: BTreeMap<String, Vec<RowTemplate>>,
}

/// One column's constraint in a solver-synthesized row template (B62).
#[derive(Clone, Debug, PartialEq, Eq)]
enum TemplateCell {
    Null,
    Bool(bool),
    Int(i64),
    Enum(String),
    /// Relative rank in an ordered time/date domain (`0, 1, 2, ...`) so
    /// multi-column ordering `CHECK`s (e.g. `policy_since >= created_at`) stay
    /// satisfied when rendering concrete values (B62).
    OrdRank(usize),
    NonNull,
}

/// One CHECK-valid row pattern for a table synthesized by Elinvar's SAT solver (B62).
#[derive(Clone, Debug, PartialEq, Eq)]
struct RowTemplate {
    /// Lowercased SQL column name -> value template.
    cells: BTreeMap<String, TemplateCell>,
}

fn sanitize_enum_ident(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch);
        } else {
            out.push('_');
        }
    }
    if out.is_empty() || out.chars().next().is_some_and(|c| c.is_ascii_digit()) {
        out.insert(0, 'v');
    }
    out
}

/// Extracts the Alloy enum atom names declared for `col_alloy` on `owner_sig`
/// in a generated SQL Alloy model (B62).
fn enum_atoms_for_col(model: &str, owner_sig: &str, col_alloy: &str) -> Vec<String> {
    let mut in_sig = false;
    let mut enum_sig: Option<String> = None;
    let sig_space = format!("sig {owner_sig} ");
    let sig_brace = format!("sig {owner_sig}{{");
    let var_sig_space = format!("var sig {owner_sig} ");
    let var_sig_brace = format!("var sig {owner_sig}{{");
    let abs_sig_space = format!("abstract sig {owner_sig} ");
    let abs_sig_brace = format!("abstract sig {owner_sig}{{");
    for line in model.lines() {
        let t = line.trim();
        if !in_sig {
            if (t.starts_with(&sig_space)
                || t.starts_with(&sig_brace)
                || t.starts_with(&var_sig_space)
                || t.starts_with(&var_sig_brace)
                || t.starts_with(&abs_sig_space)
                || t.starts_with(&abs_sig_brace))
                && t.contains('{')
            {
                in_sig = true;
            }
            continue;
        }
        if t.starts_with('}') {
            break;
        }
        let body = t.strip_prefix("var ").unwrap_or(t);
        if let Some((lhs, rhs)) = body.split_once(':')
            && lhs.trim() == col_alloy
        {
            let rhs_clean = rhs.trim().trim_end_matches(',');
            if let Some(last) = rhs_clean.split_whitespace().last() {
                enum_sig = Some(last.to_string());
                break;
            }
        }
    }
    let Some(esig) = enum_sig else {
        return Vec::new();
    };
    let enum_prefix = format!("enum {esig} ");
    for line in model.lines() {
        let t = line.trim();
        if let Some(rest) = t.strip_prefix(&enum_prefix)
            && let Some(start) = rest.find('{')
            && let Some(end) = rest.rfind('}')
            && end > start
        {
            return rest[start + 1..end]
                .split(',')
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .collect();
        }
    }
    Vec::new()
}

/// Uses Elinvar's solver on a tiny 1-table slice for each table that has
/// `CHECK` constraints or `BEFORE INSERT` triggers to synthesize diverse valid
/// row templates: one per enum value on the table's primary enum column (e.g.
/// every `accounts.role`, preferring bootstrap rows with NULL self-FKs first),
/// plus up to 4 additional blocking rounds (B62).
///
/// `None` when `deadline` passed first. Law 17: the templates depend on
/// conflict budgets only, so time can stop the work but never shape it.
fn solve_row_templates(
    file: &str,
    sql_text: &str,
    imp: &SqlImport,
    deadline: Option<Instant>,
) -> Option<BTreeMap<String, Vec<RowTemplate>>> {
    let mut out: BTreeMap<String, Vec<RowTemplate>> = BTreeMap::new();
    for table in &imp.tables {
        if deadline.is_some_and(|d| Instant::now() >= d) {
            break;
        }
        let t_low = table.to_ascii_lowercase();
        let t_alloy = imp
            .sql_to_alloy_table
            .get(table)
            .cloned()
            .unwrap_or_else(|| table.clone());
        let has_checks = imp.model.contains(&format!("fact {t_alloy}_checks"));
        let has_insert_triggers =
            imp.trigger_cols.contains_key(&t_low) || imp.trigger_read_tables.contains_key(&t_low);
        if !has_checks && !has_insert_triggers {
            continue;
        }

        let mut found_templates: Vec<RowTemplate> = Vec::new();
        // Track which enum values have already been covered on the primary enum column
        // so temporal + static fallback covers every role without duplicate work.
        let mut covered_enum_vals: BTreeSet<String> = BTreeSet::new();

        // Solve static `CHECK`-valid templates first (fast across every enum role
        // even on 30-table schemas), then also try temporal `insert_T[r]` when
        // the table has `BEFORE INSERT` triggers so insert guards are satisfied too.
        let modes: &[bool] = if has_insert_triggers {
            &[false, true]
        } else {
            &[false]
        };

        for &use_temporal in modes {
            if deadline.is_some_and(|d| Instant::now() >= d) {
                break;
            }
            let Ok(imp_t) = elinvar_als::import_sql_with(
                file,
                sql_text,
                &elinvar_als::SqlImportOptions::new()
                    .temporal(use_temporal)
                    .from_empty(false)
                    .tables(vec![table.clone()]),
            ) else {
                continue;
            };
            let Some(cols) = imp_t.table_columns.get(table) else {
                continue;
            };
            let t_alloy_s = imp_t
                .sql_to_alloy_table
                .get(table)
                .cloned()
                .unwrap_or_else(|| t_alloy.clone());
            let t_alloy_low = t_alloy_s.to_ascii_lowercase();
            let owner_sig = if use_temporal {
                format!("{t_alloy_s}_row")
            } else {
                t_alloy_s.clone()
            };

            // Map lowercased SQL column name -> Alloy field name in `imp_t`.
            let mut sql_to_alloy_col: BTreeMap<String, String> = BTreeMap::new();
            for ((ta, ca), csql) in &imp_t.alloy_to_sql_col {
                if ta == &t_alloy_low {
                    sql_to_alloy_col.insert(csql.clone(), ca.clone());
                }
            }
            for c in cols {
                let cl = c.sql_name.to_ascii_lowercase();
                sql_to_alloy_col
                    .entry(cl)
                    .or_insert_with(|| c.sql_name.clone());
            }

            // Nullable self-FK columns (must be NULL on the first bootstrap row).
            let self_fks: Vec<String> = cols
                .iter()
                .filter(|c| {
                    let cl = c.sql_name.to_ascii_lowercase();
                    !c.not_null
                        && imp_t
                            .fk_targets
                            .get(&(t_low.clone(), cl))
                            .is_some_and(|fk| fk.target_table == t_low)
                })
                .filter_map(|c| {
                    sql_to_alloy_col
                        .get(&c.sql_name.to_ascii_lowercase())
                        .cloned()
                })
                .collect();

            // Strip default `run Show` from import so we can append our `run`.
            let base_model: String = imp_t
                .model
                .lines()
                .filter(|l| !l.trim_start().starts_with("run Show {"))
                .collect::<Vec<_>>()
                .join("\n");

            // Find the primary enum column (most enum values, e.g. `accounts.role`)
            // so we explicitly synthesize a template for every enum value (B62).
            let primary_enum: Option<(String, Vec<String>)> = cols
                .iter()
                .filter_map(|c| {
                    let cl = c.sql_name.to_ascii_lowercase();
                    let ca = sql_to_alloy_col.get(&cl)?;
                    let atoms = enum_atoms_for_col(&base_model, &owner_sig, ca);
                    if atoms.len() >= 2 {
                        Some((ca.clone(), atoms))
                    } else {
                        None
                    }
                })
                .max_by_key(|(_, atoms)| atoms.len());

            let all_enum_covered = primary_enum.as_ref().is_some_and(|(_, atoms)| {
                atoms.iter().take(16).all(|a| covered_enum_vals.contains(a))
            });
            // Skip the temporal pass when the slice uses `SqlDateFn` (expensive
            // 4-ary shift tables, B54) and static solving already covered all
            // primary enum roles (or there is no enum column).
            if use_temporal
                && imp_t.date_format.is_some()
                && (!found_templates.is_empty() && (primary_enum.is_none() || all_enum_covered))
            {
                break;
            }

            let solve_one = |extra_conds: &[String]| -> Option<(RowTemplate, Vec<String>)> {
                let body = if use_temporal {
                    if extra_conds.is_empty() {
                        format!("some r: {owner_sig} | insert_{t_alloy_s}[r]")
                    } else {
                        format!(
                            "some r: {owner_sig} | insert_{t_alloy_s}[r] and {}",
                            extra_conds.join(" and ")
                        )
                    }
                } else if extra_conds.is_empty() {
                    format!("some r: {owner_sig} | some r")
                } else {
                    format!("some r: {owner_sig} | {}", extra_conds.join(" and "))
                };

                let mut solved: Option<(
                    elinvar_als::AlsModel,
                    elinvar_engine::logic::Instance,
                    u64,
                )> = None;
                let scopes: &[usize] = if use_temporal { &[2] } else { &[1, 2] };
                for &scope in scopes {
                    let scope_clause = if use_temporal {
                        format!("for {scope} but 2 steps")
                    } else {
                        format!("for {scope}")
                    };
                    let src = format!("{base_model}\nrun RowTpl {{ {body} }} {scope_clause}\n");
                    let Ok(als) = elinvar_als::read_with(
                        file,
                        &src,
                        elinvar_als::ReadOptions::default().default_bitwidth(imp_t.bitwidth),
                    ) else {
                        break;
                    };
                    let Some(spec) = als.commands.iter().find(|c| c.name == "RowTpl") else {
                        break;
                    };
                    let mut cmd = als.command(spec);
                    let mut budget = elinvar_engine::sat::Budget::conflicts(if use_temporal {
                        20_000
                    } else {
                        40_000
                    });
                    // A solve stopped on time has run to the deadline, and
                    // the templates are then thrown away whole.
                    if let Some(d) = deadline {
                        budget.time = Some(d.saturating_duration_since(Instant::now()));
                    }
                    cmd = cmd.options(elinvar_engine::Options::default().budget(budget));
                    let Ok(outcome) = cmd.solve() else {
                        break;
                    };
                    if outcome.verdict == elinvar_engine::Verdict::Found {
                        if use_temporal
                            && let Some(tr) = outcome.trace
                            && tr.states().len() >= 2
                        {
                            let rels = als.model.relations();
                            if let Some(t_rel) = rels
                                .iter()
                                .find(|r| r.arity() == 1 && r.name() == t_alloy_s)
                            {
                                let s0_atoms: BTreeSet<u64> = tr.states()[0]
                                    .get(t_rel)
                                    .map(|ts| ts.indices().collect())
                                    .unwrap_or_default();
                                let new_atom = tr.states()[1].get(t_rel).and_then(|ts| {
                                    ts.indices().find(|idx| !s0_atoms.contains(idx))
                                });
                                if let Some(row_idx) = new_atom {
                                    let mut inst = tr.fixed().clone();
                                    for r in &rels {
                                        if r.is_changing()
                                            && let Some(ts) = tr.states()[1].get(r)
                                        {
                                            let _ = inst.set(r, ts.clone());
                                        }
                                    }
                                    solved = Some((als, inst, row_idx));
                                    break;
                                }
                            }
                        } else if let Some(inst) = outcome.instance {
                            let rels = als.model.relations();
                            if let Some(t_rel) = rels
                                .iter()
                                .find(|r| r.arity() == 1 && r.name() == t_alloy_s)
                                && let Some(row_idx) =
                                    inst.get(t_rel).and_then(|ts| ts.indices().next())
                            {
                                solved = Some((als, inst, row_idx));
                                break;
                            }
                        }
                    }
                    if outcome.verdict == elinvar_engine::Verdict::Unknown {
                        break;
                    }
                }
                let (als, inst, row_idx) = solved?;
                let u = inst.universe();
                let n = u.size() as u64;
                let rels = als.model.relations();
                let qualified_prefix = format!("{owner_sig}.");

                let mut cells = BTreeMap::new();
                let mut block_parts = Vec::new();
                for c in cols {
                    let cl = c.sql_name.to_ascii_lowercase();
                    let ca = sql_to_alloy_col
                        .get(&cl)
                        .map(String::as_str)
                        .unwrap_or(c.sql_name.as_str());
                    // B62: match ONLY this table's own field relation (`owner_sig.ca`
                    // or unqualified `ca`); never match another table's overloaded column!
                    let qual_name = format!("{qualified_prefix}{ca}");
                    let field_rel = rels
                        .iter()
                        .find(|r| r.arity() == 2 && r.name() == qual_name)
                        .or_else(|| rels.iter().find(|r| r.arity() == 2 && r.name() == ca));
                    let mut val_atom_idx: Option<u64> = None;
                    if let Some(frel) = field_rel
                        && let Some(fts) = inst.get(frel)
                    {
                        for flat in fts.indices() {
                            if flat / n == row_idx {
                                val_atom_idx = Some(flat % n);
                                break;
                            }
                        }
                    }
                    let acc = if use_temporal {
                        format!("(r.{ca})'")
                    } else {
                        format!("r.{ca}")
                    };
                    let cell = match val_atom_idx {
                        None => {
                            if c.not_null {
                                TemplateCell::NonNull
                            } else {
                                block_parts.push(format!("no {acc}"));
                                TemplateCell::Null
                            }
                        }
                        Some(vidx) => {
                            if let Some(iv) = u.int_of(vidx as usize) {
                                TemplateCell::Int(iv)
                            } else {
                                let aname = u.atom(vidx as usize).unwrap_or("");
                                let bare = aname.strip_suffix('0').unwrap_or(aname);
                                if aname == "SqlTrue0" {
                                    block_parts.push(format!("{acc} = SqlTrue"));
                                    TemplateCell::Bool(true)
                                } else if aname == "SqlFalse0" {
                                    block_parts.push(format!("{acc} = SqlFalse"));
                                    TemplateCell::Bool(false)
                                } else if let Some(region_val) =
                                    imp_t.int_regions.iter().find_map(|reg| {
                                        reg.intervals
                                            .iter()
                                            .find(|(_, _, a)| a == bare)
                                            .map(|(lo, hi, _)| lo.or(*hi).unwrap_or(0))
                                    })
                                {
                                    block_parts.push(format!("{acc} = {bare}"));
                                    TemplateCell::Int(region_val)
                                } else if let Some(evals) =
                                    imp_t.enum_values.get(&(t_low.clone(), cl.clone()))
                                {
                                    // Strip `_sql` suffix added to Alloy keywords (e.g. `open_sql`).
                                    let bare_no_sql = bare.strip_suffix("_sql").unwrap_or(bare);
                                    let matched = evals
                                        .iter()
                                        .filter(|ev| {
                                            let san = sanitize_enum_ident(ev);
                                            bare.ends_with(&format!("_{san}"))
                                                || bare_no_sql.ends_with(&format!("_{san}"))
                                        })
                                        .max_by_key(|ev| ev.len())
                                        .cloned();
                                    if let Some(ev) = matched {
                                        block_parts.push(format!("{acc} = {bare}"));
                                        TemplateCell::Enum(ev)
                                    } else {
                                        block_parts.push(format!("some {acc}"));
                                        TemplateCell::NonNull
                                    }
                                } else if aname.contains("_ord")
                                    && let Some(rank_str) =
                                        aname.rsplit(|ch: char| !ch.is_ascii_digit()).next()
                                    && let Ok(rank) = rank_str.parse::<usize>()
                                {
                                    block_parts.push(format!("some {acc}"));
                                    TemplateCell::OrdRank(rank)
                                } else {
                                    block_parts.push(format!("some {acc}"));
                                    TemplateCell::NonNull
                                }
                            }
                        }
                    };
                    cells.insert(cl, cell);
                }
                Some((RowTemplate { cells }, block_parts))
            };

            // Phase 1: explicitly synthesize one template per enum value on the
            // primary enum column (e.g. every `accounts.role`) so fuzz never gets
            // stuck on the easiest role (B62).
            if let Some((ref enum_col, ref atoms)) = primary_enum {
                let acc = if use_temporal {
                    format!("(r.{enum_col})'")
                } else {
                    format!("r.{enum_col}")
                };
                for atom in atoms.iter().take(16) {
                    if deadline.is_some_and(|d| Instant::now() >= d) {
                        break;
                    }
                    if covered_enum_vals.contains(atom) {
                        continue;
                    }
                    let mut pin = vec![format!("{acc} = {atom}")];
                    // Prefer a bootstrap row (NULL self-FK) first when applicable.
                    let mut hit = None;
                    if !self_fks.is_empty() {
                        let mut boot = pin.clone();
                        for sfk in &self_fks {
                            if use_temporal {
                                boot.push(format!("no (r.{sfk})'"));
                            } else {
                                boot.push(format!("no r.{sfk}"));
                            }
                        }
                        hit = solve_one(&boot);
                    }
                    if hit.is_none() {
                        hit = solve_one(&pin);
                    }
                    pin.clear();
                    if let Some((tpl, _)) = hit {
                        covered_enum_vals.insert(atom.clone());
                        if !found_templates.contains(&tpl) {
                            found_templates.push(tpl);
                        }
                    }
                }
            }

            // Phase 2: up to 4 general blocking rounds for tables without enums
            // (or to discover additional boolean/nullable combinations).
            if found_templates.is_empty() || primary_enum.is_none() {
                let mut block_clauses: Vec<String> = Vec::new();
                let max_rounds = if primary_enum.is_some() { 2 } else { 6 };
                for round in 0..max_rounds {
                    if deadline.is_some_and(|d| Instant::now() >= d) {
                        break;
                    }
                    let mut conds: Vec<String> = Vec::new();
                    if round == 0 && !self_fks.is_empty() {
                        for sfk in &self_fks {
                            if use_temporal {
                                conds.push(format!("no (r.{sfk})'"));
                            } else {
                                conds.push(format!("no r.{sfk}"));
                            }
                        }
                    }
                    for bc in &block_clauses {
                        conds.push(format!("not ({bc})"));
                    }
                    let Some((tpl, block_parts)) = solve_one(&conds) else {
                        if round == 0 && !self_fks.is_empty() {
                            continue;
                        }
                        break;
                    };
                    if !found_templates.contains(&tpl) {
                        found_templates.push(tpl);
                    }
                    if block_parts.is_empty() {
                        break;
                    }
                    block_clauses.push(block_parts.join(" and "));
                }
            }
        }

        if !found_templates.is_empty() {
            out.insert(t_low, found_templates);
        }
    }
    // Every early stop above, and every solve stopped on time, leaves the
    // deadline passed: a partial set of templates is never used.
    if deadline.is_some_and(|d| Instant::now() >= d) {
        return None;
    }
    Some(out)
}

impl FuzzPlan {
    fn build(compiled: &CompiledSqlModel, requested: &[String]) -> Self {
        let imp = &compiled.import;
        let mut sql_by_lower = BTreeMap::new();
        for t in &imp.tables {
            sql_by_lower.insert(t.to_ascii_lowercase(), t.clone());
        }

        // Count how many FK columns of `T` reference each parent `P`.
        let mut fk_parents: BTreeMap<String, Vec<(String, usize)>> = BTreeMap::new();
        for t in &imp.tables {
            let t_low = t.to_ascii_lowercase();
            let mut counts: BTreeMap<String, usize> = BTreeMap::new();
            if let Some(cols) = imp.table_columns.get(t) {
                for c in cols {
                    let c_low = c.sql_name.to_ascii_lowercase();
                    if let Some(fk) = imp.fk_targets.get(&(t_low.clone(), c_low))
                        && let Some(parent) = sql_by_lower.get(&fk.target_table)
                        && parent != t
                    {
                        *counts.entry(parent.clone()).or_insert(0) += 1;
                    }
                }
            }
            let parents: Vec<(String, usize)> = counts
                .into_iter()
                .map(|(p, n)| (p, if n >= 2 { 2 } else { 1 }))
                .collect();
            fk_parents.insert(t.clone(), parents);
        }

        // Transitive FK ancestors (to avoid cycles when adding soft prereqs) and FK depth.
        let mut ancestors: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
        let mut fk_depth: BTreeMap<String, usize> = BTreeMap::new();
        for t in &imp.tables {
            let mut vis = BTreeSet::new();
            let mut stack: Vec<(String, usize)> = vec![(t.clone(), 0)];
            let mut max_d = 0usize;
            while let Some((cur, d)) = stack.pop() {
                if let Some(ps) = fk_parents.get(&cur) {
                    for (p, _) in ps {
                        if vis.insert(p.clone()) {
                            let nd = d + 1;
                            if nd > max_d {
                                max_d = nd;
                            }
                            stack.push((p.clone(), nd));
                        }
                    }
                }
            }
            ancestors.insert(t.clone(), vis);
            fk_depth.insert(t.clone(), max_d);
        }

        // Non-cyclic trigger-read tables as soft prerequisites (e.g. `takes` reading `consents`).
        let mut soft_prereqs: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for t in &imp.tables {
            let t_low = t.to_ascii_lowercase();
            let mut list = Vec::new();
            if let Some(reads) = imp.trigger_read_tables.get(&t_low) {
                for r_low in reads {
                    if let Some(r_canon) = sql_by_lower.get(r_low)
                        && r_canon != t
                        && !ancestors.get(r_canon).is_some_and(|a| a.contains(t))
                        && !fk_parents
                            .get(t)
                            .is_some_and(|ps| ps.iter().any(|(p, _)| p == r_canon))
                    {
                        list.push(r_canon.clone());
                    }
                }
            }
            soft_prereqs.insert(t.clone(), list);
        }

        let requested_tables: Vec<String> = requested
            .iter()
            .filter_map(|r| sql_by_lower.get(&r.to_ascii_lowercase()).cloned())
            .collect();

        // Map Alloy table names back to canonical SQL table names for rule lookup.
        let mut alloy_to_sql: BTreeMap<String, String> = BTreeMap::new();
        for (sql_t, alloy_t) in &imp.sql_to_alloy_table {
            alloy_to_sql.insert(alloy_t.clone(), sql_t.clone());
        }

        let mut rule_targets: BTreeMap<String, (String, RuleKind)> = BTreeMap::new();
        for (name, _) in compiled.model.model.all_facts_named() {
            let short = name.strip_prefix("fact ").unwrap_or(name.as_str());
            if let Some(base) = short.strip_suffix("_checks") {
                if let Some(sql_t) = alloy_to_sql.get(base) {
                    rule_targets.insert(short.to_string(), (sql_t.clone(), RuleKind::Check));
                }
            } else if let Some((base, _)) = short.split_once("_unique_")
                && let Some(sql_t) = alloy_to_sql.get(base)
            {
                rule_targets.insert(short.to_string(), (sql_t.clone(), RuleKind::Unique));
            }
        }
        for spec in compiled.model.model.step_specs() {
            let (kind, rest) = if let Some(r) = spec.name.strip_prefix("insert_") {
                (RuleKind::InsertTrigger, r)
            } else if let Some(r) = spec.name.strip_prefix("update_") {
                (RuleKind::UpdateTrigger, r)
            } else if let Some(r) = spec.name.strip_prefix("delete_") {
                (RuleKind::DeleteTrigger, r)
            } else {
                continue;
            };
            let Some(sql_t) = alloy_to_sql.get(rest) else {
                continue;
            };
            for g in &spec.guards {
                let lbl = g.label.trim();
                if !lbl.is_empty() && lbl.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
                    rule_targets.insert(lbl.to_string(), (sql_t.clone(), kind));
                }
            }
        }
        for tr in &imp.before_update_of_triggers {
            if let Some(sql_t) = sql_by_lower.get(&tr.table) {
                rule_targets.insert(tr.name.clone(), (sql_t.clone(), RuleKind::UpdateTrigger));
            }
        }

        Self {
            sql_by_lower,
            fk_parents,
            soft_prereqs,
            fk_depth,
            requested_tables,
            rule_targets,
            row_templates: BTreeMap::new(),
        }
    }

    /// Picks the target table and any unfired `RuleKind`s for script `script_idx`.
    fn choose_script_target(
        &self,
        imp: &SqlImport,
        cov: &FuzzCoverage,
        script_idx: usize,
    ) -> (String, Vec<RuleKind>) {
        // 1. Prioritize any table with 0 rows inserted (requested tables first, then shallowest).
        let mut zero_req: Vec<String> = self
            .requested_tables
            .iter()
            .filter(|t| cov.rows_inserted.get(*t).copied().unwrap_or(0) == 0)
            .cloned()
            .collect();
        if !zero_req.is_empty() {
            zero_req.sort_by_key(|t| (self.fk_depth.get(t).copied().unwrap_or(0), t.clone()));
            let t = zero_req[script_idx % zero_req.len()].clone();
            let kinds = self.unfired_kinds_for(&t, cov);
            return (t, kinds);
        }
        let mut zero_any: Vec<String> = imp
            .tables
            .iter()
            .filter(|t| cov.rows_inserted.get(*t).copied().unwrap_or(0) == 0)
            .cloned()
            .collect();
        if !zero_any.is_empty() {
            zero_any.sort_by_key(|t| (self.fk_depth.get(t).copied().unwrap_or(0), t.clone()));
            let t = zero_any[script_idx % zero_any.len()].clone();
            let kinds = self.unfired_kinds_for(&t, cov);
            return (t, kinds);
        }

        // 2. Prioritize tables that own rules that have never fired yet.
        let mut unfired_by_table: BTreeMap<String, BTreeSet<RuleKind>> = BTreeMap::new();
        for rule in cov.rules_never_fired() {
            if let Some((t, k)) = self.rule_targets.get(&rule) {
                unfired_by_table.entry(t.clone()).or_default().insert(*k);
            }
        }
        if !unfired_by_table.is_empty() {
            let candidates: Vec<String> = {
                let req_unfired: Vec<String> = self
                    .requested_tables
                    .iter()
                    .filter(|t| unfired_by_table.contains_key(*t))
                    .cloned()
                    .collect();
                if !req_unfired.is_empty() {
                    req_unfired
                } else {
                    unfired_by_table.keys().cloned().collect()
                }
            };
            let t = candidates[script_idx % candidates.len()].clone();
            let kinds = unfired_by_table
                .get(&t)
                .map(|s| s.iter().copied().collect())
                .unwrap_or_default();
            return (t, kinds);
        }

        // 3. All tables populated and all read rules fired: cycle requested tables (or all tables).
        let pool = if !self.requested_tables.is_empty() && script_idx % 3 != 2 {
            &self.requested_tables
        } else {
            &imp.tables
        };
        let t = pool[script_idx % pool.len()].clone();
        (t, Vec::new())
    }

    fn unfired_kinds_for(&self, table: &str, cov: &FuzzCoverage) -> Vec<RuleKind> {
        let mut set = BTreeSet::new();
        for rule in cov.rules_never_fired() {
            if let Some((t, k)) = self.rule_targets.get(&rule)
                && t == table
            {
                set.insert(*k);
            }
        }
        set.into_iter().collect()
    }

    /// Recursively finds the next prerequisite table to populate cleanly before
    /// `target` can receive a row (parents before children).
    fn next_setup_table(
        &self,
        target: &str,
        tracker: &ScriptTracker,
        failed_setup: &BTreeMap<String, usize>,
        include_soft: bool,
        visited: &mut BTreeSet<String>,
    ) -> Option<String> {
        if !visited.insert(target.to_string()) {
            return None;
        }
        if let Some(parents) = self.fk_parents.get(target) {
            for (p, min_needed) in parents {
                // B62: when a parent table has multiple distinct solver-synthesized
                // role/enum templates (e.g. `accounts` with listener/adult/child),
                // populate up to 3 diverse parent rows during setup so child tables
                // (`takes`, `groups`, etc.) see non-listener parents.
                let tpl_target = self
                    .row_templates
                    .get(&p.to_ascii_lowercase())
                    .map(|ts| ts.len().clamp(1, 3))
                    .unwrap_or(1);
                let needed = (*min_needed).max(tpl_target);
                if tracker.row_count(p) < needed && failed_setup.get(p).copied().unwrap_or(0) < 2 {
                    if let Some(deeper) =
                        self.next_setup_table(p, tracker, failed_setup, false, visited)
                    {
                        return Some(deeper);
                    }
                    return Some(p.clone());
                }
            }
        }
        if include_soft
            && tracker.row_count(target) == 0
            && let Some(soft) = self.soft_prereqs.get(target)
        {
            for r in soft {
                if tracker.row_count(r) == 0 && failed_setup.get(r).copied().unwrap_or(0) < 1 {
                    if let Some(deeper) =
                        self.next_setup_table(r, tracker, failed_setup, false, visited)
                    {
                        return Some(deeper);
                    }
                    return Some(r.clone());
                }
            }
        }
        if tracker.row_count(target) == 0 && failed_setup.get(target).copied().unwrap_or(0) < 2 {
            return Some(target.to_string());
        }
        None
    }

    /// Returns true when every hard FK parent of `table` has at least one live row.
    fn fk_parents_ready(&self, table: &str, tracker: &ScriptTracker) -> bool {
        self.fk_parents
            .get(table)
            .is_none_or(|ps| ps.iter().all(|(p, _)| tracker.row_count(p) > 0))
    }
}

/// Picks an integer literal inside `bounds` (inclusive) when `clean` is true,
/// or a value across the full test range otherwise.
fn pick_bounded_int(
    rng: &mut Rng,
    bounds: Option<(Option<i64>, Option<i64>)>,
    allowed: Option<&[i64]>,
) -> i64 {
    if let Some(vals) = allowed
        && !vals.is_empty()
    {
        return vals[rng.range(vals.len())];
    }
    match bounds {
        Some((Some(lo), Some(hi))) if lo <= hi => {
            let span = (hi as i128 - lo as i128) as u128;
            if span <= 8 {
                lo + (rng.range((span as usize) + 1) as i64)
            } else {
                let mid = lo + (span / 2) as i64;
                let choices = [lo, lo + 1, mid, hi - 1, hi];
                choices[rng.range(choices.len())]
            }
        }
        Some((Some(lo), None)) => {
            let choices = [
                lo,
                lo.saturating_add(1),
                lo.saturating_add(2),
                lo.saturating_add(5),
            ];
            choices[rng.range(choices.len())]
        }
        Some((None, Some(hi))) => {
            let choices = [
                hi,
                hi.saturating_sub(1),
                hi.saturating_sub(2),
                hi.saturating_sub(5),
            ];
            choices[rng.range(choices.len())]
        }
        _ => {
            let choices = [0, 1, 2, 3, 5, 18, 20];
            choices[rng.range(choices.len())]
        }
    }
}

/// Picks a SQL literal for column `col` of `table`.
///
/// When `clean` is true, the value satisfies every known FK, enum, `sample_values`,
/// `int_bounds`, and uniqueness constraint so dependency-ordered setup rows get
/// inserted cleanly (B52).
#[allow(clippy::too_many_arguments)]
fn pick_value(
    rng: &mut Rng,
    imp: &SqlImport,
    tracker: &mut ScriptTracker,
    table: &str,
    col: &SqlColInfo,
    for_pk_insert: bool,
    clean: bool,
    prefer_permissive_dates: bool,
) -> String {
    let t_low = table.to_ascii_lowercase();
    let c_low = col.sql_name.to_ascii_lowercase();

    // 1. Foreign key column: in clean mode always pick a live parent value.
    if let Some(fk) = imp.fk_targets.get(&(t_low.clone(), c_low.clone())) {
        if !col.not_null && !clean && rng.percent(12) {
            return "NULL".to_string();
        }
        let live = tracker.live_col_values(&fk.target_table, &fk.target_col);
        if !live.is_empty() && (clean || rng.percent(85)) {
            return live[rng.range(live.len())].clone();
        }
        if !col.not_null && clean {
            return "NULL".to_string();
        }
        return match col.kind {
            SqlColKind::Int => {
                let choices = [1, 2, 3, 99];
                choices[rng.range(choices.len())].to_string()
            }
            SqlColKind::Bool => if rng.percent(50) { "1" } else { "0" }.to_string(),
            SqlColKind::Text | _ => {
                let choices = ["'a'", "'b'", "'missing_fk'"];
                choices[rng.range(choices.len())].to_string()
            }
        };
    }

    // 2. Closed CHECK IN enum column: in clean mode always pick an allowed value.
    if let Some(vals) = imp.enum_values.get(&(t_low.clone(), c_low.clone()))
        && !vals.is_empty()
    {
        if !col.not_null && rng.percent(if clean { 10 } else { 15 }) {
            return "NULL".to_string();
        }
        if clean || rng.percent(85) {
            return sql_quote(&vals[rng.range(vals.len())]);
        }
        return "'__invalid_enum__'".to_string();
    }

    // 3. Inferred sample strings (e.g. from GLOB/lower/length CHECKs): pick a
    //    shape-valid sample, avoiding collisions on UNIQUE columns.
    let key = format!("{t_low}.{c_low}");
    if let Some(samples) = imp.sample_values.get(&key)
        && !samples.is_empty()
    {
        if !col.not_null && !col.primary_key && rng.percent(10) {
            return "NULL".to_string();
        }
        if clean && (col.unique || col.primary_key) {
            let used: BTreeSet<String> = tracker
                .live_col_values(&t_low, &c_low)
                .into_iter()
                .collect();
            let unused: Vec<&String> = samples
                .iter()
                .filter(|s| !used.contains(&sql_quote(s)))
                .collect();
            if !unused.is_empty() {
                return sql_quote(unused[rng.range(unused.len())]);
            }
        }
        return sql_quote(&samples[rng.range(samples.len())]);
    }

    // 4. General column value by kind.
    if !col.not_null && !col.primary_key && rng.percent(if clean { 20 } else { 15 }) {
        return "NULL".to_string();
    }
    let bounds = imp.int_bounds.get(&(t_low.clone(), c_low.clone())).copied();
    let allowed = imp
        .int_allowed
        .get(&(t_low.clone(), c_low.clone()))
        .map(Vec::as_slice);
    match col.kind {
        SqlColKind::Int => {
            if (for_pk_insert && col.primary_key) || (clean && col.unique) {
                if clean || rng.percent(80) {
                    let id = tracker.alloc_id();
                    if let Some((Some(lo), hi)) = bounds {
                        let cand = lo.saturating_add(id - 1);
                        if hi.is_none_or(|h| cand <= h) {
                            return cand.to_string();
                        }
                    }
                    id.to_string()
                } else {
                    let choices = [1, 2, 3];
                    choices[rng.range(choices.len())].to_string()
                }
            } else if imp.date_format.is_some() && !col.is_alloy_int && bounds.is_none() {
                // B48/B52: ordered time column in a schema with date guards:
                // prefer recent timestamps on first setup row so age checks pass,
                // and span decades afterwards so both allow and refuse fire.
                let choices: &[i64] = if prefer_permissive_dates {
                    &[1_700_000_000, 1_850_000_000]
                } else {
                    &[1_200_000_000, 1_500_000_000, 1_700_000_000, 1_850_000_000]
                };
                choices[rng.range(choices.len())].to_string()
            } else if clean || bounds.is_some() || allowed.is_some() {
                pick_bounded_int(rng, bounds, allowed).to_string()
            } else {
                let choices = [-1, 0, 1, 2, 3, 5, 18, 20];
                choices[rng.range(choices.len())].to_string()
            }
        }
        SqlColKind::Bool => if rng.percent(50) { "1" } else { "0" }.to_string(),
        SqlColKind::Text | _ => {
            if (for_pk_insert && col.primary_key) || (clean && col.unique) {
                if clean || rng.percent(80) {
                    let id = tracker.alloc_id();
                    format!("'k{id}'")
                } else {
                    let choices = ["'k1'", "'k2'", "'k3'"];
                    choices[rng.range(choices.len())].to_string()
                }
            } else if let Some(fmt) = imp.date_format.as_deref() {
                let choices: &[&str] = if fmt.contains("%d") {
                    if prefer_permissive_dates {
                        &["'1990-01-01'", "'2000-01-01'"]
                    } else {
                        &[
                            "'1990-01-01'",
                            "'2000-01-01'",
                            "'2006-06-15'",
                            "'2012-01-01'",
                            "'2020-03-01'",
                        ]
                    }
                } else if fmt.contains("%m") {
                    if prefer_permissive_dates {
                        &["'1990-01'", "'2000-01'"]
                    } else {
                        &[
                            "'1990-01'",
                            "'2000-01'",
                            "'2006-06'",
                            "'2012-01'",
                            "'2020-03'",
                        ]
                    }
                } else if prefer_permissive_dates {
                    &["'1990'", "'2000'"]
                } else {
                    &["'1990'", "'2000'", "'2006'", "'2012'", "'2020'"]
                };
                choices[rng.range(choices.len())].to_string()
            } else {
                let choices = ["'a'", "'b'", "'c'"];
                choices[rng.range(choices.len())].to_string()
            }
        }
    }
}

/// Adjusts an assembled clean row so same-table `col_order_checks` (`lo <= hi` /
/// `lo < hi`) and `col_neq_checks` (`a != b`) hold (B52).
fn repair_clean_row(
    rng: &mut Rng,
    imp: &SqlImport,
    tracker: &ScriptTracker,
    table: &str,
    cols: &[SqlColInfo],
    row_map: &mut BTreeMap<String, String>,
) {
    let t_low = table.to_ascii_lowercase();
    let col_by_lower: BTreeMap<String, &SqlColInfo> = cols
        .iter()
        .map(|c| (c.sql_name.to_ascii_lowercase(), c))
        .collect();

    // 1. Enforce `a != b` (e.g. `follower_id != followee_id`).
    if let Some(pairs) = imp.col_neq_checks.get(&t_low) {
        for (a_low, b_low) in pairs {
            let (Some(ca), Some(cb)) = (col_by_lower.get(a_low), col_by_lower.get(b_low)) else {
                continue;
            };
            let (Some(va), Some(vb)) = (row_map.get(&ca.sql_name), row_map.get(&cb.sql_name))
            else {
                continue;
            };
            if va == "NULL" || vb == "NULL" || va != vb {
                continue;
            }
            let va_owned = va.clone();
            if let Some(fk) = imp.fk_targets.get(&(t_low.clone(), b_low.clone())) {
                let alts: Vec<String> = tracker
                    .live_col_values(&fk.target_table, &fk.target_col)
                    .into_iter()
                    .filter(|v| v != &va_owned)
                    .collect();
                if !alts.is_empty() {
                    row_map.insert(cb.sql_name.clone(), alts[rng.range(alts.len())].clone());
                    continue;
                }
            }
            if let Ok(n) = va_owned.parse::<i64>() {
                row_map.insert(cb.sql_name.clone(), n.saturating_add(1).to_string());
            } else if let Some(vals) = imp.enum_values.get(&(t_low.clone(), b_low.clone())) {
                if let Some(alt) = vals.iter().find(|v| sql_quote(v) != va_owned) {
                    row_map.insert(cb.sql_name.clone(), sql_quote(alt));
                }
            } else if va_owned.starts_with('\'') && va_owned.ends_with('\'') {
                let alt = if va_owned == "'a'" { "'b'" } else { "'a'" };
                row_map.insert(cb.sql_name.clone(), alt.to_string());
            }
        }
    }

    // 2. Enforce `lo_col <= hi_col` (or `<` when strict).
    if let Some(pairs) = imp.col_order_checks.get(&t_low) {
        for (lo_low, hi_low, strict) in pairs {
            let (Some(clo), Some(chi)) = (col_by_lower.get(lo_low), col_by_lower.get(hi_low))
            else {
                continue;
            };
            let (Some(vlo), Some(vhi)) = (row_map.get(&clo.sql_name), row_map.get(&chi.sql_name))
            else {
                continue;
            };
            if vlo == "NULL" || vhi == "NULL" {
                continue;
            }
            if let (Ok(a), Ok(b)) = (vlo.parse::<i64>(), vhi.parse::<i64>()) {
                let bad = if *strict { a >= b } else { a > b };
                if bad {
                    let target_hi = if *strict { a.saturating_add(1) } else { a };
                    let hi_max = imp
                        .int_bounds
                        .get(&(t_low.clone(), hi_low.clone()))
                        .and_then(|(_, mx)| *mx);
                    if hi_max.is_none_or(|mx| target_hi <= mx) {
                        row_map.insert(chi.sql_name.clone(), target_hi.to_string());
                    } else {
                        let target_lo = if *strict { b.saturating_sub(1) } else { b };
                        row_map.insert(clo.sql_name.clone(), target_lo.to_string());
                    }
                }
            } else if vlo.starts_with('\'') && vhi.starts_with('\'') {
                let bad = if *strict { vlo >= vhi } else { vlo > vhi };
                if bad {
                    let a_s = vlo.clone();
                    let b_s = vhi.clone();
                    if a_s > b_s {
                        row_map.insert(clo.sql_name.clone(), b_s);
                        row_map.insert(chi.sql_name.clone(), a_s);
                    } else if *strict {
                        row_map.insert(chi.sql_name.clone(), "'2025-12-31'".to_string());
                    }
                }
            }
        }
    }
}

/// Mutates a single column of an already-valid row to probe checks, uniques,
/// FKs, or `BEFORE INSERT` triggers without tripping unrelated rules first (B52).
fn apply_single_insert_mutation(
    rng: &mut Rng,
    imp: &SqlImport,
    tracker: &ScriptTracker,
    table: &str,
    cols: &[SqlColInfo],
    row_map: &mut BTreeMap<String, String>,
    prefer_kind: Option<RuleKind>,
) {
    let t_low = table.to_ascii_lowercase();
    let mode = match prefer_kind {
        Some(RuleKind::Unique) => 0,
        Some(RuleKind::Check) => 1,
        Some(RuleKind::InsertTrigger) => 2,
        _ => {
            let r = rng.range(100);
            if r < 18 {
                0
            } else if r < 45 {
                1
            } else if r < 85 {
                2
            } else {
                3
            }
        }
    };

    // Mode 0: duplicate a live PK or UNIQUE value.
    if mode == 0
        && let Some(live_rows) = tracker.rows.get(table)
        && !live_rows.is_empty()
    {
        let existing = &live_rows[rng.range(live_rows.len())];
        let mut mutated = false;
        for c in cols {
            if (c.primary_key || c.unique)
                && let Some(v) = existing.get(&c.sql_name)
            {
                row_map.insert(c.sql_name.clone(), v.clone());
                mutated = true;
                if !c.primary_key {
                    break;
                }
            }
        }
        if mutated {
            return;
        }
    }

    // Mode 1: violate one CHECK constraint (int bound, enum, col order, or col_neq).
    if mode == 1 {
        // 1a. Violate a column order check (`hi = lo - 1`).
        if let Some(pairs) = imp.col_order_checks.get(&t_low)
            && !pairs.is_empty()
            && rng.percent(45)
        {
            let (lo_low, hi_low, _) = &pairs[rng.range(pairs.len())];
            let clo = cols
                .iter()
                .find(|c| c.sql_name.eq_ignore_ascii_case(lo_low));
            let chi = cols
                .iter()
                .find(|c| c.sql_name.eq_ignore_ascii_case(hi_low));
            if let (Some(clo), Some(chi)) = (clo, chi)
                && let Some(vlo) = row_map.get(&clo.sql_name).cloned()
                && vlo != "NULL"
            {
                if let Ok(n) = vlo.parse::<i64>() {
                    row_map.insert(chi.sql_name.clone(), n.saturating_sub(1).to_string());
                    return;
                } else if vlo.starts_with('\'') {
                    row_map.insert(chi.sql_name.clone(), "'1900-01-01'".to_string());
                    return;
                }
            }
        }
        // 1b. Violate a `a != b` check (`b = a`).
        if let Some(pairs) = imp.col_neq_checks.get(&t_low)
            && !pairs.is_empty()
            && rng.percent(45)
        {
            let (a_low, b_low) = &pairs[rng.range(pairs.len())];
            let ca = cols.iter().find(|c| c.sql_name.eq_ignore_ascii_case(a_low));
            let cb = cols.iter().find(|c| c.sql_name.eq_ignore_ascii_case(b_low));
            if let (Some(ca), Some(cb)) = (ca, cb)
                && let Some(va) = row_map.get(&ca.sql_name).cloned()
                && va != "NULL"
            {
                row_map.insert(cb.sql_name.clone(), va);
                return;
            }
        }
        // 1c. Violate an integer bound or allowed-int check.
        let bounded: Vec<&SqlColInfo> = cols
            .iter()
            .filter(|c| {
                let cl = c.sql_name.to_ascii_lowercase();
                imp.int_bounds.contains_key(&(t_low.clone(), cl.clone()))
                    || imp.int_allowed.contains_key(&(t_low.clone(), cl))
            })
            .collect();
        if !bounded.is_empty() && rng.percent(60) {
            let c = bounded[rng.range(bounded.len())];
            let cl = c.sql_name.to_ascii_lowercase();
            let bad = if let Some((lo, hi)) = imp.int_bounds.get(&(t_low.clone(), cl.clone())) {
                match (lo, hi) {
                    (Some(l), Some(h)) => {
                        if rng.percent(50) {
                            l.saturating_sub(1)
                        } else {
                            h.saturating_add(1)
                        }
                    }
                    (Some(l), None) => l.saturating_sub(1),
                    (None, Some(h)) => h.saturating_add(1),
                    (None, None) => -1,
                }
            } else {
                99
            };
            row_map.insert(c.sql_name.clone(), bad.to_string());
            return;
        }
        // 1d. Violate an enum check.
        let enums: Vec<&SqlColInfo> = cols
            .iter()
            .filter(|c| {
                imp.enum_values
                    .contains_key(&(t_low.clone(), c.sql_name.to_ascii_lowercase()))
            })
            .collect();
        if !enums.is_empty() && rng.percent(65) {
            let c = enums[rng.range(enums.len())];
            row_map.insert(c.sql_name.clone(), "'__invalid_enum__'".to_string());
            return;
        }
        // 1e. Violate a simple text-shape check (`GLOB`, `length`, `lower`, `upper`, `trim`, W26).
        if !imp.text_checks.is_empty() {
            let text_shaped: Vec<&SqlColInfo> = cols
                .iter()
                .filter(|c| {
                    let k = format!("{t_low}.{}", c.sql_name.to_ascii_lowercase());
                    imp.sample_values.contains_key(&k)
                })
                .collect();
            if !text_shaped.is_empty() {
                let c = text_shaped[rng.range(text_shaped.len())];
                let bad_choices = ["'__Bad_Text__ '", "' '", "'x'"];
                row_map.insert(
                    c.sql_name.clone(),
                    bad_choices[rng.range(bad_choices.len())].to_string(),
                );
                return;
            }
        }
        if !enums.is_empty() {
            let c = enums[rng.range(enums.len())];
            row_map.insert(c.sql_name.clone(), "'__invalid_enum__'".to_string());
            return;
        }
    }

    // Mode 2: mutate a trigger-referenced column (keeping unrelated FKs valid).
    if mode == 2
        && let Some(tcols) = imp.trigger_cols.get(&t_low)
        && !tcols.is_empty()
    {
        let candidates: Vec<&SqlColInfo> = cols
            .iter()
            .filter(|c| tcols.iter().any(|tc| tc.eq_ignore_ascii_case(&c.sql_name)))
            .collect();
        if !candidates.is_empty() {
            let c = candidates[rng.range(candidates.len())];
            let cl = c.sql_name.to_ascii_lowercase();
            if let Some(vals) = imp.enum_values.get(&(t_low.clone(), cl.clone()))
                && !vals.is_empty()
            {
                row_map.insert(c.sql_name.clone(), sql_quote(&vals[rng.range(vals.len())]));
                return;
            }
            if !c.not_null && rng.percent(30) {
                row_map.insert(c.sql_name.clone(), "NULL".to_string());
                return;
            }
            if c.kind == SqlColKind::Int {
                let v = if imp.date_format.is_some() && !c.is_alloy_int {
                    let choices = [
                        1_200_000_000i64,
                        1_500_000_000,
                        1_700_000_000,
                        1_850_000_000,
                    ];
                    choices[rng.range(choices.len())].to_string()
                } else {
                    let choices = [0, 1, 2, 5, 10, 18, 20];
                    choices[rng.range(choices.len())].to_string()
                };
                row_map.insert(c.sql_name.clone(), v);
                return;
            }
            if imp.date_format.is_some() && c.kind == SqlColKind::Text {
                let fmt = imp.date_format.as_deref().unwrap_or("%Y-%m-%d");
                let v = if fmt.contains("%d") {
                    let choices = ["'2000-01-01'", "'2010-06-15'", "'2020-03-01'"];
                    choices[rng.range(choices.len())]
                } else if fmt.contains("%m") {
                    let choices = ["'2000-01'", "'2010-06'", "'2020-03'"];
                    choices[rng.range(choices.len())]
                } else {
                    let choices = ["'2000'", "'2010'", "'2020'"];
                    choices[rng.range(choices.len())]
                };
                row_map.insert(c.sql_name.clone(), v.to_string());
                return;
            }
        }
    }

    // Mode 3 (fallback): try a missing FK on one FK column so FK rules also get tested.
    let fks: Vec<&SqlColInfo> = cols
        .iter()
        .filter(|c| {
            imp.fk_targets
                .contains_key(&(t_low.clone(), c.sql_name.to_ascii_lowercase()))
        })
        .collect();
    if !fks.is_empty() {
        let c = fks[rng.range(fks.len())];
        let missing = match c.kind {
            SqlColKind::Int => "999".to_string(),
            SqlColKind::Bool => "1".to_string(),
            SqlColKind::Text | _ => "'__missing_fk__'".to_string(),
        };
        row_map.insert(c.sql_name.clone(), missing);
    }
}

/// Records the effect of an accepted statement on `tracker`.
enum PendingEffect {
    Insert {
        table: String,
        row: BTreeMap<String, String>,
        is_setup: bool,
    },
    Update {
        table: String,
        row_idx: usize,
        col: String,
        new_val: Option<String>,
    },
    Delete {
        table: String,
        row_idx: Option<usize>,
    },
}

#[allow(clippy::too_many_arguments)]
fn build_insert_statement(
    rng: &mut Rng,
    imp: &SqlImport,
    row_templates: &BTreeMap<String, Vec<RowTemplate>>,
    tracker: &mut ScriptTracker,
    table: &str,
    clean: bool,
    is_setup: bool,
    prefer_kind: Option<RuleKind>,
) -> Option<(String, PendingEffect)> {
    let cols = imp.table_columns.get(table)?;
    let t_low = table.to_ascii_lowercase();
    let prefer_permissive_dates = is_setup && tracker.row_count(table) == 0;
    let mut row_map = BTreeMap::new();
    let mut chosen_cols = Vec::new();

    // B62: when solver-synthesized CHECK-valid row templates exist for this table,
    // use a compatible template (every NonNull FK has a live parent row) so tables
    // with multi-column CHECK constraints accept rows reliably.
    let chosen_tpl: Option<&RowTemplate> = row_templates
        .get(&t_low)
        .filter(|ts| !ts.is_empty() && (clean || rng.percent(80)))
        .map(|ts| {
            let compat: Vec<&RowTemplate> = ts
                .iter()
                .filter(|tpl| {
                    tpl.cells.iter().all(|(cl, cell)| {
                        if matches!(cell, TemplateCell::Null) {
                            return true;
                        }
                        match imp.fk_targets.get(&(t_low.clone(), cl.clone())) {
                            Some(fk) => !tracker
                                .live_col_values(&fk.target_table, &fk.target_col)
                                .is_empty(),
                            None => true,
                        }
                    })
                })
                .collect();
            if !compat.is_empty() {
                // B62: prefer compatible templates that introduce an enum value
                // (e.g. a new `accounts.role`) not yet present in live rows.
                let novel: Vec<&RowTemplate> = compat
                    .iter()
                    .copied()
                    .filter(|tpl| {
                        tpl.cells.iter().any(|(cl, cell)| {
                            if let TemplateCell::Enum(ev) = cell {
                                let q = sql_quote(ev);
                                !tracker.live_col_values(&t_low, cl).iter().any(|v| v == &q)
                            } else {
                                false
                            }
                        })
                    })
                    .collect();
                if !novel.is_empty() {
                    novel[rng.range(novel.len())]
                } else {
                    compat[rng.range(compat.len())]
                }
            } else {
                &ts[rng.range(ts.len())]
            }
        });

    if let Some(tpl) = chosen_tpl {
        for c in cols {
            let c_low = c.sql_name.to_ascii_lowercase();
            let val = match tpl.cells.get(&c_low) {
                Some(TemplateCell::Null) if !c.primary_key && !c.not_null => "NULL".to_string(),
                Some(TemplateCell::Bool(b)) => if *b { "1" } else { "0" }.to_string(),
                Some(TemplateCell::Enum(s)) => sql_quote(s),
                Some(TemplateCell::Int(n)) if !c.primary_key && !c.unique => n.to_string(),
                Some(TemplateCell::OrdRank(rank)) if !c.primary_key && !c.unique => {
                    if c.kind == SqlColKind::Int {
                        if imp.date_format.is_some() && !c.is_alloy_int {
                            (1_700_000_000i64 + (*rank as i64) * 86_400).to_string()
                        } else {
                            (100i64 + (*rank as i64) * 10).to_string()
                        }
                    } else {
                        let fmt = imp.date_format.as_deref().unwrap_or("%Y-%m");
                        let year = 1995usize.saturating_add(*rank * 5).min(2020);
                        if fmt.contains("%d") {
                            format!("'{year}-01-01'")
                        } else if fmt.contains("%m") {
                            format!("'{year}-01'")
                        } else {
                            format!("'{year}'")
                        }
                    }
                }
                _ => {
                    // NonNull (or PK/unique): pick a clean value and never substitute NULL.
                    let mut v = pick_value(
                        rng,
                        imp,
                        tracker,
                        table,
                        c,
                        true,
                        true,
                        prefer_permissive_dates,
                    );
                    if v == "NULL" {
                        let key = format!("{t_low}.{c_low}");
                        if let Some(fk) = imp.fk_targets.get(&(t_low.clone(), c_low.clone())) {
                            let live = tracker.live_col_values(&fk.target_table, &fk.target_col);
                            if !live.is_empty() {
                                v = live[rng.range(live.len())].clone();
                            }
                        } else if let Some(evals) =
                            imp.enum_values.get(&(t_low.clone(), c_low.clone()))
                            && !evals.is_empty()
                        {
                            v = sql_quote(&evals[rng.range(evals.len())]);
                        } else if let Some(samples) = imp.sample_values.get(&key)
                            && !samples.is_empty()
                        {
                            v = sql_quote(&samples[rng.range(samples.len())]);
                        } else {
                            v = match c.kind {
                                SqlColKind::Int => {
                                    if !c.primary_key
                                        && imp.date_format.is_some()
                                        && !c.is_alloy_int
                                    {
                                        "1700000000".to_string()
                                    } else {
                                        tracker.alloc_id().to_string()
                                    }
                                }
                                SqlColKind::Bool => "1".to_string(),
                                SqlColKind::Text | _ => "'a'".to_string(),
                            };
                        }
                    }
                    v
                }
            };
            chosen_cols.push(c.sql_name.clone());
            row_map.insert(c.sql_name.clone(), val);
        }
    } else {
        for c in cols {
            let c_low = c.sql_name.to_ascii_lowercase();
            let has_default = imp
                .col_defaults
                .contains_key(&(t_low.clone(), c_low.clone()));
            let is_fk = imp.fk_targets.contains_key(&(t_low.clone(), c_low));
            // Sometimes omit columns with explicit DEFAULT or nullable non-FK non-PK columns.
            if !c.primary_key
                && !is_fk
                && ((has_default && rng.percent(if clean { 35 } else { 25 }))
                    || (!c.not_null && rng.percent(if clean { 20 } else { 15 })))
            {
                continue;
            }
            let val = pick_value(
                rng,
                imp,
                tracker,
                table,
                c,
                true,
                true,
                prefer_permissive_dates,
            );
            chosen_cols.push(c.sql_name.clone());
            row_map.insert(c.sql_name.clone(), val);
        }
    }
    if chosen_cols.is_empty() {
        let c = &cols[0];
        let val = pick_value(
            rng,
            imp,
            tracker,
            table,
            c,
            true,
            true,
            prefer_permissive_dates,
        );
        chosen_cols.push(c.sql_name.clone());
        row_map.insert(c.sql_name.clone(), val);
    }
    repair_clean_row(rng, imp, tracker, table, cols, &mut row_map);

    if !clean {
        apply_single_insert_mutation(rng, imp, tracker, table, cols, &mut row_map, prefer_kind);
        // Ensure every mutated key is present in `chosen_cols`.
        for k in row_map.keys() {
            if !chosen_cols.contains(k) {
                chosen_cols.push(k.clone());
            }
        }
    }

    let chosen_vals: Vec<String> = chosen_cols
        .iter()
        .map(|k| {
            row_map
                .get(k)
                .cloned()
                .unwrap_or_else(|| "NULL".to_string())
        })
        .collect();
    let sql = format!(
        "INSERT INTO {table} ({}) VALUES ({});",
        chosen_cols.join(", "),
        chosen_vals.join(", ")
    );
    Some((
        sql,
        PendingEffect::Insert {
            table: table.to_string(),
            row: row_map,
            is_setup,
        },
    ))
}

#[allow(clippy::too_many_arguments)]
fn generate_statement(
    rng: &mut Rng,
    imp: &SqlImport,
    plan: &FuzzPlan,
    tracker: &mut ScriptTracker,
    focus_table: &str,
    unfired_kinds: &[RuleKind],
    failed_setup: &BTreeMap<String, usize>,
) -> Option<(String, PendingEffect)> {
    if imp.tables.is_empty() {
        return None;
    }

    // Phase A: Dependency-ordered clean setup for `focus_table` and its FK ancestors.
    let mut visited = BTreeSet::new();
    if let Some(setup_table) =
        plan.next_setup_table(focus_table, tracker, failed_setup, true, &mut visited)
    {
        return build_insert_statement(
            rng,
            imp,
            &plan.row_templates,
            tracker,
            &setup_table,
            true,
            true,
            None,
        );
    }

    // Phase B: `focus_table` (and its parents) are populated; exercise trigger
    // columns, checks, uniques, UPDATEs, and DELETEs on live rows.
    let populated: Vec<String> = imp
        .tables
        .iter()
        .filter(|t| tracker.row_count(t) > 0)
        .cloned()
        .collect();
    if populated.is_empty() {
        let root = imp
            .tables
            .iter()
            .min_by_key(|t| plan.fk_depth.get(*t).copied().unwrap_or(0))
            .cloned()?;
        return build_insert_statement(
            rng,
            imp,
            &plan.row_templates,
            tracker,
            &root,
            true,
            true,
            None,
        );
    }

    let active_table = if (tracker.row_count(focus_table) > 0 && rng.percent(65))
        || (plan.fk_parents_ready(focus_table, tracker) && rng.percent(55))
    {
        focus_table.to_string()
    } else {
        populated[rng.range(populated.len())].clone()
    };

    let active_has_rows = tracker.row_count(&active_table) > 0;
    let chosen_unfired = if active_table == focus_table && !unfired_kinds.is_empty() {
        Some(unfired_kinds[rng.range(unfired_kinds.len())])
    } else {
        None
    };

    let op_roll = rng.range(100);
    let (do_insert, do_update) = if !active_has_rows {
        (true, false)
    } else {
        match chosen_unfired {
            Some(RuleKind::DeleteTrigger) if rng.percent(65) => (false, false),
            Some(RuleKind::UpdateTrigger) if rng.percent(65) => (false, true),
            Some(RuleKind::InsertTrigger | RuleKind::Check | RuleKind::Unique)
                if rng.percent(65) =>
            {
                (true, false)
            }
            _ => {
                if op_roll < 42 {
                    (true, false)
                } else if op_roll < 78 {
                    (false, true)
                } else {
                    (false, false)
                }
            }
        }
    };

    if do_insert {
        let prefer_clean = chosen_unfired.is_none() && rng.percent(45);
        return build_insert_statement(
            rng,
            imp,
            &plan.row_templates,
            tracker,
            &active_table,
            prefer_clean,
            false,
            chosen_unfired,
        );
    }

    let cols = imp.table_columns.get(&active_table)?;
    let rows = tracker.rows.get(&active_table)?;
    let row_idx = rng.range(rows.len());
    let row = &rows[row_idx];
    let pk_cols: Vec<&SqlColInfo> = cols.iter().filter(|c| c.primary_key).collect();
    let where_clause = build_where_clause(&pk_cols, cols, row)?;

    if do_update {
        let t_low = active_table.to_ascii_lowercase();
        let updatable: Vec<&SqlColInfo> = cols.iter().filter(|c| !c.primary_key).collect();
        // Bias UPDATE column selection toward trigger-referenced columns (B52).
        let trigger_updatable: Vec<&SqlColInfo> = imp
            .trigger_cols
            .get(&t_low)
            .map(|tcs| {
                updatable
                    .iter()
                    .copied()
                    .filter(|c| tcs.iter().any(|tc| tc.eq_ignore_ascii_case(&c.sql_name)))
                    .collect()
            })
            .unwrap_or_default();
        let target_col = if !trigger_updatable.is_empty() && rng.percent(65) {
            trigger_updatable[rng.range(trigger_updatable.len())]
        } else if !updatable.is_empty() {
            updatable[rng.range(updatable.len())]
        } else {
            &cols[rng.range(cols.len())]
        };
        let c_low = target_col.sql_name.to_ascii_lowercase();
        let is_fk = imp.fk_targets.contains_key(&(t_low.clone(), c_low.clone()));
        // Exercise arithmetic UPDATE (`SET col = col + 1`), no-op UPDATE, toggle NULL, and value UPDATE.
        let (rhs, tracked_val) = if target_col.kind == SqlColKind::Int
            && !is_fk
            && !target_col.primary_key
            && rng.percent(25)
        {
            let delta = if rng.percent(60) { "+ 1" } else { "- 1" };
            (format!("{} {delta}", target_col.sql_name), None)
        } else if let Some(cur) = row.get(&target_col.sql_name)
            && rng.percent(18)
        {
            (cur.clone(), Some(cur.clone()))
        } else if !target_col.not_null
            && row.get(&target_col.sql_name).is_some_and(|v| v != "NULL")
            && rng.percent(25)
        {
            ("NULL".to_string(), Some("NULL".to_string()))
        } else if let Some(vals) = imp.enum_values.get(&(t_low, c_low))
            && vals.len() >= 2
            && rng.percent(75)
        {
            let cur = row.get(&target_col.sql_name);
            let diff: Vec<&String> = vals
                .iter()
                .filter(|v| cur.is_none_or(|c| c != &sql_quote(v)))
                .collect();
            let chosen = if !diff.is_empty() {
                sql_quote(diff[rng.range(diff.len())])
            } else {
                sql_quote(&vals[rng.range(vals.len())])
            };
            (chosen.clone(), Some(chosen))
        } else {
            let clean_upd = chosen_unfired != Some(RuleKind::Check) && rng.percent(70);
            let v = pick_value(
                rng,
                imp,
                tracker,
                &active_table,
                target_col,
                false,
                clean_upd,
                false,
            );
            (v.clone(), Some(v))
        };
        let sql = format!(
            "UPDATE {active_table} SET {} = {rhs} WHERE {where_clause};",
            target_col.sql_name
        );
        return Some((
            sql,
            PendingEffect::Update {
                table: active_table,
                row_idx,
                col: target_col.sql_name.clone(),
                new_val: tracked_val,
            },
        ));
    }

    // DELETE
    let sql = format!("DELETE FROM {active_table} WHERE {where_clause};");
    Some((
        sql,
        PendingEffect::Delete {
            table: active_table,
            row_idx: Some(row_idx),
        },
    ))
}

fn build_where_clause(
    pk_cols: &[&SqlColInfo],
    all_cols: &[SqlColInfo],
    row: &BTreeMap<String, String>,
) -> Option<String> {
    let mut parts = Vec::new();
    let keys: Vec<&SqlColInfo> = if !pk_cols.is_empty() {
        pk_cols.to_vec()
    } else {
        all_cols.iter().take(1).collect()
    };
    for k in keys {
        if let Some(v) = row.get(&k.sql_name)
            && v != "NULL"
        {
            parts.push(format!("{} = {v}", k.sql_name));
        }
    }
    if parts.is_empty() {
        None
    } else {
        Some(parts.join(" AND "))
    }
}

fn apply_effect(
    tracker: &mut ScriptTracker,
    imp: &SqlImport,
    plan: &FuzzPlan,
    effect: PendingEffect,
) {
    match effect {
        PendingEffect::Insert { table, row, .. } => {
            tracker.rows.entry(table).or_default().push(row);
        }
        PendingEffect::Update {
            table,
            row_idx,
            col,
            new_val,
        } => {
            if let Some(rows) = tracker.rows.get_mut(&table)
                && let Some(row) = rows.get_mut(row_idx)
                && let Some(v) = new_val
            {
                row.insert(col, v);
            }
        }
        PendingEffect::Delete { table, row_idx } => {
            let deleted_row = if let Some(idx) = row_idx
                && let Some(rows) = tracker.rows.get_mut(&table)
                && idx < rows.len()
            {
                Some(rows.remove(idx))
            } else {
                None
            };
            // Propagate ON DELETE CASCADE / SET NULL so tracker stays in sync with SQLite.
            if let Some(del) = deleted_row {
                let mut queue: Vec<(String, BTreeMap<String, String>)> =
                    vec![(table.to_ascii_lowercase(), del)];
                while let Some((parent_low, p_row)) = queue.pop() {
                    let mut cascades: Vec<(String, BTreeMap<String, String>)> = Vec::new();
                    for ((child_low, child_col_low), fk) in &imp.fk_targets {
                        if fk.target_table != parent_low {
                            continue;
                        }
                        let Some(parent_val) = p_row
                            .iter()
                            .find(|(k, _)| k.eq_ignore_ascii_case(&fk.target_col))
                            .map(|(_, v)| v.clone())
                        else {
                            continue;
                        };
                        let Some(child_canon) = plan.sql_by_lower.get(child_low) else {
                            continue;
                        };
                        match fk.on_delete {
                            SqlOnDelete::Cascade => {
                                if let Some(crows) = tracker.rows.get_mut(child_canon) {
                                    let mut kept = Vec::with_capacity(crows.len());
                                    for r in crows.drain(..) {
                                        let matches = r.iter().any(|(k, v)| {
                                            k.eq_ignore_ascii_case(child_col_low)
                                                && v == &parent_val
                                        });
                                        if matches {
                                            cascades.push((child_low.clone(), r));
                                        } else {
                                            kept.push(r);
                                        }
                                    }
                                    *crows = kept;
                                }
                            }
                            SqlOnDelete::SetNull => {
                                if let Some(crows) = tracker.rows.get_mut(child_canon) {
                                    for r in crows.iter_mut() {
                                        for (k, v) in r.iter_mut() {
                                            if k.eq_ignore_ascii_case(child_col_low)
                                                && v == &parent_val
                                            {
                                                *v = "NULL".to_string();
                                            }
                                        }
                                    }
                                }
                            }
                            SqlOnDelete::Restrict | _ => {}
                        }
                    }
                    queue.extend(cascades);
                }
            }
        }
    }
}

#[derive(Clone)]
struct Disagreement {
    prefix: Vec<String>,
    statement: String,
    db_allowed: bool,
    db_error: String,
    model_allowed: bool,
    model_rules: Vec<String>,
}

/// Greedily shrinks `dis.prefix` by removing every statement whose omission
/// still keeps all remaining prefix statements accepted by both sides and
/// preserves the disagreement on `dis.statement`.
///
/// `Err` with the reason when the deadline passes or the database fails
/// first. Law 17: time can stop shrinking, never pick a half-shrunk
/// script, so the caller then reports the script as found.
fn shrink_disagreement(
    compiled: &CompiledSqlModel,
    runner: &DbRunner,
    mut dis: Disagreement,
    deadline: Option<Instant>,
) -> Result<Disagreement, String> {
    let mut changed = true;
    while changed && !dis.prefix.is_empty() {
        changed = false;
        let mut i = 0;
        while i < dis.prefix.len() {
            if deadline.is_some_and(|d| Instant::now() >= d) {
                return Err("the time limit ran out while shrinking".to_string());
            }
            let mut candidate = dis.prefix.clone();
            candidate.remove(i);
            let Some((db_ok, db_err)) =
                runner.replay_prefix_and_last(&candidate, &dis.statement)?
            else {
                i += 1;
                continue;
            };
            // Ensure candidate prefix alone is still accepted by the model.
            if !candidate.is_empty() {
                let pref_sql = candidate.join("\n");
                let Ok((pref_ok, _)) = eval_sql_script_on_compiled(compiled, &pref_sql) else {
                    i += 1;
                    continue;
                };
                if !pref_ok {
                    i += 1;
                    continue;
                }
            }
            let mut full = candidate.clone();
            full.push(dis.statement.clone());
            let Ok((model_ok, model_rules)) =
                eval_sql_script_on_compiled(compiled, &full.join("\n"))
            else {
                i += 1;
                continue;
            };
            if db_ok != model_ok {
                dis.prefix = candidate;
                dis.db_allowed = db_ok;
                dis.db_error = db_err;
                dis.model_allowed = model_ok;
                dis.model_rules = model_rules;
                changed = true;
            } else {
                i += 1;
            }
        }
    }
    Ok(dis)
}

fn normalize_sql(s: &str) -> String {
    s.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_ascii_lowercase()
}

fn strip_outer_parens(mut s: &str) -> &str {
    loop {
        let t = s.trim();
        if t.starts_with('(') && t.ends_with(')') {
            let mut depth = 0i32;
            let mut wraps = true;
            for (i, ch) in t.char_indices() {
                match ch {
                    '(' => depth += 1,
                    ')' => {
                        depth -= 1;
                        if depth == 0 && i + 1 < t.len() {
                            wraps = false;
                            break;
                        }
                    }
                    _ => {}
                }
            }
            if wraps && depth == 0 {
                s = &t[1..t.len() - 1];
                continue;
            }
        }
        return t;
    }
}

/// B41: checks whether a database refusal (`db_err`) is explained by one of
/// Elinvar's unread SQL rules (`skipped`), returning the matched rule snippet.
fn match_unread_rule(db_err: &str, skipped: &[elinvar_als::SqlSkipped]) -> Option<String> {
    let err_norm = normalize_sql(db_err);
    if err_norm.is_empty() {
        return None;
    }
    let check_detail = err_norm
        .split("check constraint failed:")
        .nth(1)
        .map(str::trim)
        .map(strip_outer_parens);

    for sk in skipped {
        let sk_norm = normalize_sql(&sk.sql);
        // 1. CHECK constraint: compare the inner expression against SQLite's error detail.
        if let Some(rest) = sk_norm.strip_prefix("check") {
            let inner = strip_outer_parens(rest);
            if !inner.is_empty() {
                if err_norm.contains(inner) {
                    return Some(sk.sql.clone());
                }
                if let Some(detail) = check_detail
                    && !detail.is_empty()
                    && (inner.contains(detail) || detail.contains(inner))
                {
                    return Some(sk.sql.clone());
                }
            }
        }
        // 2. Named constraint (`CONSTRAINT name ...`).
        if let Some(pos) = sk_norm.find("constraint ") {
            let after = &sk_norm[pos + "constraint ".len()..];
            if let Some(cname) = after.split_whitespace().next()
                && cname.len() >= 2
                && err_norm.contains(cname)
            {
                return Some(sk.sql.clone());
            }
        }
        // 3. Unread trigger: match `RAISE(ABORT|FAIL|ROLLBACK, 'message')` literal.
        if let Some(rpos) = sk_norm.find("raise(") {
            let after = &sk_norm[rpos..];
            if let Some(q1) = after.find('\'')
                && let Some(q2) = after[q1 + 1..].find('\'')
            {
                let msg = &after[q1 + 1..q1 + 1 + q2];
                if !msg.is_empty() && err_norm.contains(msg) {
                    return Some(sk.sql.clone());
                }
            }
        }
    }
    None
}

fn format_explained(explained: &BTreeMap<String, usize>) -> String {
    if explained.is_empty() {
        return String::new();
    }
    let total: usize = explained.values().sum();
    let mut out = format!("  explained by unread rules ({total} skipped):\n");
    for (rule, count) in explained {
        out.push_str(&format!("    {count}x {rule}\n"));
    }
    out
}

/// Collects all declared SQL check, unique, and trigger rule names in the
/// compiled model so `fuzz` can report which rules refused statements and
/// which never fired (W22).
fn collect_known_rules(compiled: &CompiledSqlModel) -> Vec<String> {
    let mut rules = std::collections::BTreeSet::new();
    for (name, _) in compiled.model.model.all_facts_named() {
        let short = name.strip_prefix("fact ").unwrap_or(name.as_str());
        if short.ends_with("_checks") || short.contains("_unique_") {
            rules.insert(short.to_string());
        }
    }
    for spec in compiled.model.model.step_specs() {
        for g in &spec.guards {
            let lbl = g.label.trim();
            if !lbl.is_empty() && lbl.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
                rules.insert(lbl.to_string());
            }
        }
    }
    for tr in &compiled.import.before_update_of_triggers {
        rules.insert(tr.name.clone());
    }
    rules.into_iter().collect()
}

/// Extracts concise rule names (trigger names, `<table_checks>`, `<table_unique_*>`,
/// etc.) from `eval_sql_script_on_compiled`'s refusal descriptions (W22).
fn extract_refused_rule_names(model_rules: &[String]) -> Vec<String> {
    let mut out = Vec::new();
    let mut push_unique = |s: String| {
        if !s.is_empty() && !out.contains(&s) {
            out.push(s);
        }
    };
    for raw in model_rules {
        if let Some(inner) = raw
            .strip_prefix("fact trace (")
            .and_then(|s| s.strip_suffix(')'))
        {
            for part in inner.split(", ") {
                if let Some((_, guard)) = part.split_once(": ") {
                    let trimmed = guard.trim().trim_matches('`');
                    if trimmed
                        .chars()
                        .all(|c| c.is_ascii_alphanumeric() || c == '_')
                    {
                        push_unique(trimmed.to_string());
                    } else {
                        push_unique(part.trim().to_string());
                    }
                } else {
                    push_unique(part.trim().to_string());
                }
            }
        } else if let Some((_, guard)) = raw.split_once(": `")
            && let Some(name) = guard.strip_suffix('`')
            && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
        {
            push_unique(name.to_string());
        } else if let Some(short) = raw.strip_prefix("fact ") {
            if let Some((head, _)) = short.split_once(" (")
                && !head.is_empty()
                && head.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
            {
                push_unique(head.to_string());
            } else {
                push_unique(short.to_string());
            }
        } else if let Some((head, _)) = raw.split_once(" (")
            && !head.is_empty()
            && head.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
        {
            push_unique(head.to_string());
        } else {
            push_unique(raw.clone());
        }
    }
    out
}

/// Coverage counters accumulated during `elinvar fuzz` (W22).
struct FuzzCoverage {
    db_allowed: usize,
    db_refused: usize,
    model_allowed: usize,
    model_refused: usize,
    rows_inserted: BTreeMap<String, usize>,
    rule_refusals: BTreeMap<String, usize>,
    known_rules: Vec<String>,
}

impl FuzzCoverage {
    fn new(compiled: &CompiledSqlModel) -> Self {
        let mut rows_inserted = BTreeMap::new();
        for t in &compiled.import.tables {
            rows_inserted.insert(t.clone(), 0);
        }
        Self {
            db_allowed: 0,
            db_refused: 0,
            model_allowed: 0,
            model_refused: 0,
            rows_inserted,
            rule_refusals: BTreeMap::new(),
            known_rules: collect_known_rules(compiled),
        }
    }

    fn rules_never_fired(&self) -> Vec<String> {
        self.known_rules
            .iter()
            .filter(|r| self.rule_refusals.get(*r).copied().unwrap_or(0) == 0)
            .cloned()
            .collect()
    }

    fn format_text(&self) -> String {
        let mut out = format!(
            "  statements: database allowed {}, refused {}; model allowed {}, refused {}\n",
            self.db_allowed, self.db_refused, self.model_allowed, self.model_refused
        );
        if !self.rows_inserted.is_empty() {
            let parts: Vec<String> = self
                .rows_inserted
                .iter()
                .map(|(t, c)| format!("{t} {c}"))
                .collect();
            out.push_str(&format!("  rows inserted: {}\n", parts.join(", ")));
        }
        if !self.rule_refusals.is_empty() {
            let parts: Vec<String> = self
                .rule_refusals
                .iter()
                .map(|(r, c)| format!("{r} ({c})"))
                .collect();
            out.push_str(&format!("  rule refusals: {}\n", parts.join(", ")));
        }
        let never = self.rules_never_fired();
        if !never.is_empty() {
            out.push_str(&format!("  rules never fired: {}\n", never.join(", ")));
        }
        out
    }
}

/// Extracts a `PendingEffect::Insert` from an aimed `INSERT INTO t (c1, ...) VALUES (v1, ...);`
/// statement so `cov.rows_inserted` and `tracker` stay synchronized for follow-up mutations (B62).
fn parse_aimed_insert_effect(stmt: &str, imp: &SqlImport) -> Option<PendingEffect> {
    let trimmed = stmt.trim().trim_end_matches(';').trim();
    let rest = trimmed
        .strip_prefix("INSERT INTO ")
        .or_else(|| trimmed.strip_prefix("insert into "))?;
    let (tbl_raw, after_tbl) = rest.split_once('(')?;
    let tbl_clean = tbl_raw.trim().trim_matches('"').trim_matches('`');
    let table = imp
        .tables
        .iter()
        .find(|t| t.eq_ignore_ascii_case(tbl_clean))?
        .clone();
    let (cols_part, after_cols) = after_tbl.split_once(')')?;
    let vals_idx = after_cols.to_ascii_uppercase().find("VALUES")?;
    let after_vals = &after_cols[vals_idx + "VALUES".len()..];
    let (_, inner_vals) = after_vals.split_once('(')?;
    let vals_part = inner_vals.rsplit_once(')')?.0;

    let col_names: Vec<String> = cols_part
        .split(',')
        .map(|s| s.trim().trim_matches('"').trim_matches('`').to_string())
        .filter(|s| !s.is_empty())
        .collect();
    // Split VALUES respecting single-quoted strings.
    let mut vals: Vec<String> = Vec::new();
    let mut cur = String::new();
    let mut in_str = false;
    let mut chars = vals_part.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '\'' {
            cur.push(ch);
            if in_str && chars.peek() == Some(&'\'') {
                if let Some(next) = chars.next() {
                    cur.push(next);
                }
            } else {
                in_str = !in_str;
            }
        } else if ch == ',' && !in_str {
            vals.push(cur.trim().to_string());
            cur.clear();
        } else {
            cur.push(ch);
        }
    }
    if !cur.trim().is_empty() {
        vals.push(cur.trim().to_string());
    }
    if col_names.len() != vals.len() {
        return None;
    }
    let mut row = BTreeMap::new();
    for (c, v) in col_names.into_iter().zip(vals) {
        row.insert(c, v);
    }
    Some(PendingEffect::Insert {
        table,
        row,
        is_setup: false,
    })
}

/// Uses Elinvar's solver (`generate_tests_for_tables`, same engine as `elinvar tests --sql`)
/// to synthesize aimed seed scripts that reach and refuse each table's rules, bounded by a
/// fraction of the fuzz budget so random variations always run too (B62).
fn synthesize_aimed_scripts(
    compiled: &CompiledSqlModel,
    plan: &FuzzPlan,
    opts: &FuzzOptions,
    deadline: Option<Instant>,
) -> Option<Vec<Vec<String>>> {
    let aimed_limit = (opts.scripts / 3).min(24);
    // Schemas with `SqlDateFn` date shifts have expensive 4-ary shift tables and
    // abstract ordered date atoms that `render_trace_as_sql` cannot turn back
    // into calendar date strings; skip aimed test synthesis on them (B54).
    if aimed_limit == 0
        || compiled.import.tables.is_empty()
        || compiled.import.date_format.is_some()
    {
        return Some(Vec::new());
    }
    // Law 16/17: the scripts depend on conflict budgets only, so the same
    // `--seed` gives the same scripts with or without `--timeout`. Time can
    // stop the synthesis, and then no aimed script is used.
    let synth_deadline = deadline;

    let mut sql_to_alloy: BTreeMap<String, String> = BTreeMap::new();
    for (a, s) in &compiled.import.alloy_to_sql_table {
        sql_to_alloy.insert(s.clone(), a.clone());
    }
    let mut trigger_targets: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for tr in &compiled.import.after_triggers {
        let src_alloy = sql_to_alloy
            .get(&tr.source_table)
            .cloned()
            .unwrap_or_else(|| tr.source_table.clone());
        let tgt_alloy = sql_to_alloy
            .get(&tr.target_table)
            .cloned()
            .unwrap_or_else(|| tr.target_table.clone());
        let entry = trigger_targets.entry(src_alloy).or_default();
        if !entry.contains(&tgt_alloy) {
            entry.push(tgt_alloy);
        }
    }

    // Prioritize explicitly requested `--tables`, then deeper tables with triggers/checks.
    let mut target_tables: Vec<String> = Vec::new();
    for req in &opts.tables {
        if let Some(t) = compiled
            .import
            .tables
            .iter()
            .find(|t| t.eq_ignore_ascii_case(req))
            && !target_tables.contains(t)
        {
            target_tables.push(t.clone());
        }
    }
    let mut rest: Vec<String> = compiled
        .import
        .tables
        .iter()
        .filter(|t| !target_tables.contains(t))
        .cloned()
        .collect();
    rest.sort_by(|a, b| {
        let da = plan.fk_depth.get(a).copied().unwrap_or(0);
        let db = plan.fk_depth.get(b).copied().unwrap_or(0);
        db.cmp(&da).then_with(|| a.cmp(b))
    });
    target_tables.extend(rest);

    let steps = (compiled.import.max_fk_depth + 2).clamp(4, 7);
    let mut per_case_budget = elinvar_engine::sat::Budget::conflicts(15_000);

    let mut scripts: Vec<Vec<String>> = Vec::new();
    let mut seen: BTreeSet<Vec<String>> = BTreeSet::new();

    for table in target_tables {
        if scripts.len() >= aimed_limit || synth_deadline.is_some_and(|d| Instant::now() >= d) {
            break;
        }
        if let Some(d) = synth_deadline {
            per_case_budget.time = Some(d.saturating_duration_since(Instant::now()));
        }
        let _ = compiled.model.model.generate_tests_for_tables(
            2,
            steps,
            per_case_budget,
            true,
            &compiled.import.sample_values,
            &[table],
            &trigger_targets,
            |tc| {
                if scripts.len() >= aimed_limit
                    || synth_deadline.is_some_and(|d| Instant::now() >= d)
                {
                    return;
                }
                if !matches!(
                    tc.kind,
                    elinvar_engine::TestKind::Allowed | elinvar_engine::TestKind::Refused
                ) {
                    return;
                }
                let Some(sql_block) = tc.sql.as_deref() else {
                    return;
                };
                let stmts: Vec<String> = sql_block
                    .lines()
                    .map(str::trim)
                    .filter(|l| {
                        let up = l.to_ascii_uppercase();
                        (up.starts_with("INSERT ")
                            || up.starts_with("UPDATE ")
                            || up.starts_with("DELETE "))
                            && l.ends_with(';')
                    })
                    .map(ToString::to_string)
                    .collect();
                let valid_types = stmts.iter().all(|s| {
                    if !s.to_ascii_uppercase().starts_with("INSERT ") {
                        return true;
                    }
                    let Some(PendingEffect::Insert { table, row, .. }) =
                        parse_aimed_insert_effect(s, &compiled.import)
                    else {
                        return false;
                    };
                    let Some(cols) = compiled.import.table_columns.get(&table) else {
                        return false;
                    };
                    row.iter().all(|(cn, val)| {
                        let Some(c) = cols.iter().find(|c| c.sql_name.eq_ignore_ascii_case(cn))
                        else {
                            return true;
                        };
                        if c.kind == SqlColKind::Text {
                            val.eq_ignore_ascii_case("NULL") || val.starts_with('\'')
                        } else {
                            true
                        }
                    })
                });
                if !stmts.is_empty() && valid_types && seen.insert(stmts.clone()) {
                    scripts.push(stmts);
                }
            },
        );
    }
    // As for the row templates: a partial set is never used.
    if synth_deadline.is_some_and(|d| Instant::now() >= d) {
        return None;
    }
    Some(scripts)
}

/// Runs `elinvar fuzz` on a SQL schema against an external database (N25).
pub fn fuzz(
    file: &str,
    sql_text: &str,
    opts: &FuzzOptions,
    on_progress: Option<&dyn Fn(&str)>,
) -> Output {
    let compiled = match compile_sql_for_fuzz(
        file,
        sql_text,
        opts.extra_als.as_deref(),
        &opts.tables,
        opts.with_referencing,
    ) {
        Ok(c) => c,
        Err(out) => return out,
    };
    if compiled.import.tables.is_empty() {
        return error_output(
            "fuzz",
            vec![Error::with_fix(
                "als.syntax",
                "the schema has no tables to fuzz",
                "provide a SQL file with at least one `CREATE TABLE` statement",
            )],
        );
    }
    let runner = match DbRunner::new(&opts.against, sql_text) {
        Ok(r) => r,
        Err(msg) => {
            return error_output(
                "fuzz",
                vec![Error::with_fix(
                    "sql.database",
                    msg,
                    "check `--against` (for example `--against sqlite3`) and that the schema loads cleanly",
                )],
            );
        }
    };

    let deadline = opts
        .timeout_ms
        .map(|ms| Instant::now() + Duration::from_millis(ms));
    let mut rng = Rng::new(opts.seed);
    let mut scripts_run = 0usize;
    let mut statements_run = 0usize;
    let unread_rules = compiled.import.skipped.len();
    let mut explained_by_unread: BTreeMap<String, usize> = BTreeMap::new();
    let mut cov = FuzzCoverage::new(&compiled);
    let mut plan = FuzzPlan::build(&compiled, &opts.tables);
    let planned = solve_row_templates(file, sql_text, &compiled.import, deadline).and_then(|t| {
        plan.row_templates = t;
        synthesize_aimed_scripts(&compiled, &plan, opts, deadline)
    });

    let timeout_output = |scripts_run: usize,
                          statements_run: usize,
                          cov: &FuzzCoverage,
                          explained_by_unread: &BTreeMap<String, usize>| {
        let note = format!(
            "time limit ran out after {scripts_run} of {} script(s) ({statements_run} statement(s)); no disagreement seen so far",
            opts.scripts
        );
        let mut story = format!("fuzz: UNKNOWN ({note})\n");
        story.push_str(&cov.format_text());
        story.push_str(&format_explained(explained_by_unread));
        Output {
            json: json!({
                "elinvar": 1,
                "command": "fuzz",
                "verdict": "unknown",
                "against": opts.against,
                "seed": opts.seed,
                "scripts_run": scripts_run,
                "statements_run": statements_run,
                "database_allowed": cov.db_allowed,
                "database_refused": cov.db_refused,
                "model_allowed": cov.model_allowed,
                "model_refused": cov.model_refused,
                "rows_inserted": cov.rows_inserted,
                "rule_refusals": cov.rule_refusals,
                "rules_never_fired": cov.rules_never_fired(),
                "unread_rules": unread_rules,
                "explained_by_unread": explained_by_unread,
                "disagreement": null,
                "note": note,
                "story": story,
            }),
            text: story,
            status: 2,
        }
    };

    // Time ran out while planning: no script runs from a partial plan.
    let Some(aimed_scripts) = planned else {
        return timeout_output(0, 0, &cov, &explained_by_unread);
    };

    for script_idx in 0..opts.scripts {
        if deadline.is_some_and(|d| Instant::now() >= d) {
            return timeout_output(scripts_run, statements_run, &cov, &explained_by_unread);
        }
        if let Some(cb) = on_progress {
            cb(&format!(
                "fuzz {file} ({}/{}, {statements_run} stmts)",
                script_idx + 1,
                opts.scripts
            ));
        }
        if let Err(msg) = runner.reset_run_db() {
            return error_output(
                "fuzz",
                vec![Error::with_fix(
                    "sql.database",
                    msg,
                    "check temporary directory permissions and `--against`",
                )],
            );
        }
        let mut accepted_prefix: Vec<String> = Vec::new();
        let mut tracker = ScriptTracker::new();
        let mut failed_setup: BTreeMap<String, usize> = BTreeMap::new();
        let (focus_table, _) = plan.choose_script_target(&compiled.import, &cov, script_idx);
        let aimed_stmts: &[String] = aimed_scripts
            .get(script_idx)
            .map(Vec::as_slice)
            .unwrap_or(&[]);
        let mut aimed_cursor = 0usize;

        for _step_idx in 0..opts.length {
            if deadline.is_some_and(|d| Instant::now() >= d) {
                return timeout_output(scripts_run, statements_run, &cov, &explained_by_unread);
            }
            let (stmt, effect, from_aimed) = if aimed_cursor < aimed_stmts.len() {
                let s = aimed_stmts[aimed_cursor].clone();
                aimed_cursor += 1;
                let eff = parse_aimed_insert_effect(&s, &compiled.import);
                (s, eff, true)
            } else {
                let unfired_kinds = plan.unfired_kinds_for(&focus_table, &cov);
                let Some((s, eff)) = generate_statement(
                    &mut rng,
                    &compiled.import,
                    &plan,
                    &mut tracker,
                    &focus_table,
                    &unfired_kinds,
                    &failed_setup,
                ) else {
                    break;
                };
                (s, Some(eff), false)
            };
            let mut full = accepted_prefix.clone();
            full.push(stmt.clone());
            let (model_ok, model_rules) =
                match eval_sql_script_on_compiled(&compiled, &full.join("\n")) {
                    Ok(pair) => pair,
                    Err(msg) => {
                        if from_aimed {
                            // Aimed SQL shape unsupported by `accepts`: abandon the
                            // rest of this aimed prefix and fall back to mutations.
                            aimed_cursor = aimed_stmts.len();
                            continue;
                        }
                        return error_output(
                            "fuzz",
                            vec![Error::with_fix(
                                "sql.script",
                                format!(
                                    "fuzzer generated an unsupported statement `{stmt}`: {msg}"
                                ),
                                "report this fuzzer generator bug",
                            )],
                        );
                    }
                };
            let (db_ok, db_err) = match runner.step(&accepted_prefix, &stmt) {
                Ok(pair) => pair,
                Err(msg) => {
                    return error_output(
                        "fuzz",
                        vec![Error::with_fix(
                            "sql.database",
                            msg,
                            "check `--against` database executable",
                        )],
                    );
                }
            };
            if deadline.is_some_and(|d| Instant::now() >= d) {
                return timeout_output(scripts_run, statements_run, &cov, &explained_by_unread);
            }
            statements_run += 1;
            if db_ok {
                cov.db_allowed += 1;
            } else {
                cov.db_refused += 1;
            }
            if model_ok {
                cov.model_allowed += 1;
            } else {
                cov.model_refused += 1;
                for rname in extract_refused_rule_names(&model_rules) {
                    *cov.rule_refusals.entry(rname).or_insert(0) += 1;
                }
            }

            if db_ok != model_ok {
                // B41: if the database refused because of an unread rule that
                // Elinvar explicitly skipped, count it and keep fuzzing instead
                // of masking real disagreements.
                if !db_ok
                    && model_ok
                    && let Some(rule) = match_unread_rule(&db_err, &compiled.import.skipped)
                {
                    *explained_by_unread.entry(rule).or_insert(0) += 1;
                    continue;
                }
                scripts_run = script_idx + 1;
                let initial = Disagreement {
                    prefix: accepted_prefix,
                    statement: stmt,
                    db_allowed: db_ok,
                    db_error: db_err,
                    model_allowed: model_ok,
                    model_rules,
                };
                // Shrinking that stops reports the script as found, never an
                // empty or half-shrunk one, and says why (law 20).
                let (shrunk, not_shrunk) =
                    match shrink_disagreement(&compiled, &runner, initial.clone(), deadline) {
                        Ok(d) => (d, None),
                        Err(why) => (initial, Some(format!("the script is not shrunk: {why}"))),
                    };
                let mut script = shrunk.prefix.clone();
                script.push(shrunk.statement.clone());
                let line = script.len();
                let mut story = format!(
                    "fuzz: DISAGREED after {scripts_run} script(s) ({statements_run} statement(s), seed {})\n",
                    opts.seed
                );
                if unread_rules > 0 {
                    story.push_str(&format!(
                        "  note: {unread_rules} rule(s) of the schema were not read by Elinvar\n"
                    ));
                }
                story.push_str(&cov.format_text());
                story.push_str(&format_explained(&explained_by_unread));
                match &not_shrunk {
                    None => story.push_str(&format!("  minimal script ({line} statement(s)):\n")),
                    Some(why) => {
                        story
                            .push_str(&format!("  note: {why}\n  script ({line} statement(s)):\n"));
                    }
                }
                for (idx, s) in script.iter().enumerate() {
                    let marker = if idx + 1 == line {
                        "  <-- disagrees"
                    } else {
                        ""
                    };
                    story.push_str(&format!("    {}. {s}{marker}\n", idx + 1));
                }
                story.push_str(&format!(
                    "  database ({}): {}{}\n",
                    opts.against,
                    if shrunk.db_allowed {
                        "ALLOWED"
                    } else {
                        "REFUSED"
                    },
                    if !shrunk.db_allowed && !shrunk.db_error.is_empty() {
                        format!(" ({})", first_line(&shrunk.db_error))
                    } else {
                        String::new()
                    }
                ));
                story.push_str(&format!(
                    "  model:         {}{}\n",
                    if shrunk.model_allowed {
                        "ALLOWED"
                    } else {
                        "REFUSED"
                    },
                    if !shrunk.model_allowed && !shrunk.model_rules.is_empty() {
                        format!(" ({})", shrunk.model_rules.join(", "))
                    } else {
                        String::new()
                    }
                ));
                return Output {
                    json: json!({
                        "elinvar": 1,
                        "command": "fuzz",
                        "verdict": "disagreed",
                        "against": opts.against,
                        "seed": opts.seed,
                        "scripts_run": scripts_run,
                        "statements_run": statements_run,
                        "database_allowed": cov.db_allowed,
                        "database_refused": cov.db_refused,
                        "model_allowed": cov.model_allowed,
                        "model_refused": cov.model_refused,
                        "rows_inserted": cov.rows_inserted,
                        "rule_refusals": cov.rule_refusals,
                        "rules_never_fired": cov.rules_never_fired(),
                        "unread_rules": unread_rules,
                        "explained_by_unread": explained_by_unread,
                        "disagreement": {
                            "script": script,
                            "line": line,
                            "statement": shrunk.statement,
                            "database_allowed": shrunk.db_allowed,
                            "database_error": if shrunk.db_allowed { serde_json::Value::Null } else { json!(first_line(&shrunk.db_error)) },
                            "model_allowed": shrunk.model_allowed,
                            "model_rules": shrunk.model_rules,
                            "shrunk": not_shrunk.is_none(),
                        },
                        "note": not_shrunk,
                        "story": story,
                    }),
                    text: story,
                    status: 1,
                };
            }

            if db_ok && model_ok {
                if let Some(PendingEffect::Insert { ref table, .. }) = effect {
                    *cov.rows_inserted.entry(table.clone()).or_insert(0) += 1;
                }
                accepted_prefix.push(stmt);
                if let Some(eff) = effect {
                    apply_effect(&mut tracker, &compiled.import, &plan, eff);
                }
            } else if let Some(PendingEffect::Insert {
                ref table,
                is_setup: true,
                ..
            }) = effect
            {
                *failed_setup.entry(table.clone()).or_insert(0) += 1;
            }
        }
        scripts_run = script_idx + 1;
    }

    if opts.require_coverage {
        let zero_tables: Vec<String> = cov
            .rows_inserted
            .iter()
            .filter(|(_, c)| **c == 0)
            .map(|(t, _)| t.clone())
            .collect();
        let never_fired = cov.rules_never_fired();
        if !zero_tables.is_empty() || !never_fired.is_empty() {
            let mut reasons = Vec::new();
            if !zero_tables.is_empty() {
                reasons.push(format!("0 rows inserted in {}", zero_tables.join(", ")));
            }
            if !never_fired.is_empty() {
                reasons.push(format!(
                    "{} read rule(s) never fired: {}",
                    never_fired.len(),
                    never_fired.join(", ")
                ));
            }
            let note = format!("coverage requirement not met: {}", reasons.join("; "));
            let mut story = format!("fuzz: UNKNOWN ({note})\n");
            if unread_rules > 0 {
                story.push_str(&format!(
                    "  warning: {unread_rules} rule(s) of the schema were not read by Elinvar\n"
                ));
            }
            story.push_str(&cov.format_text());
            story.push_str(&format_explained(&explained_by_unread));
            return Output {
                json: json!({
                    "elinvar": 1,
                    "command": "fuzz",
                    "verdict": "unknown",
                    "against": opts.against,
                    "seed": opts.seed,
                    "scripts_run": scripts_run,
                    "statements_run": statements_run,
                    "database_allowed": cov.db_allowed,
                    "database_refused": cov.db_refused,
                    "model_allowed": cov.model_allowed,
                    "model_refused": cov.model_refused,
                    "rows_inserted": cov.rows_inserted,
                    "rule_refusals": cov.rule_refusals,
                    "rules_never_fired": never_fired,
                    "unread_rules": unread_rules,
                    "explained_by_unread": explained_by_unread,
                    "disagreement": null,
                    "note": note,
                    "story": story,
                }),
                text: story,
                status: 2,
            };
        }
    }

    let mut story = format!(
        "fuzz: AGREED on {scripts_run} script(s) ({statements_run} statement(s)) against `{}` (seed {})\n",
        opts.against, opts.seed
    );
    if unread_rules > 0 {
        story.push_str(&format!(
            "  warning: {unread_rules} rule(s) of the schema were not read by Elinvar\n"
        ));
    }
    story.push_str(&cov.format_text());
    story.push_str(&format_explained(&explained_by_unread));
    Output {
        json: json!({
            "elinvar": 1,
            "command": "fuzz",
            "verdict": "agreed",
            "against": opts.against,
            "seed": opts.seed,
            "scripts_run": scripts_run,
            "statements_run": statements_run,
            "database_allowed": cov.db_allowed,
            "database_refused": cov.db_refused,
            "model_allowed": cov.model_allowed,
            "model_refused": cov.model_refused,
            "rows_inserted": cov.rows_inserted,
            "rule_refusals": cov.rule_refusals,
            "rules_never_fired": cov.rules_never_fired(),
            "unread_rules": unread_rules,
            "explained_by_unread": explained_by_unread,
            "disagreement": null,
            "note": null,
            "story": story,
        }),
        text: story,
        status: 0,
    }
}
