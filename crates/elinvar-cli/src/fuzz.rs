//! `elinvar fuzz`: run seeded random SQL scripts against both a real database
//! (`--against "sqlite3"`, `psql`, or a custom runner) and Elinvar's imported
//! model, shrinking the first statement they judge differently (N25).
//!
//! Process spawning stays strictly in `elinvar-cli` (AGENTS.md law 23); the
//! random generator is a fixed seeded SplitMix64 (AGENTS.md law 16).

use crate::verbs::{
    CompiledSqlModel, Output, compile_sql_for_fuzz, error_output, eval_sql_script_on_compiled,
};
use elinvar::logic::Error;
use elinvar_als::{SqlColInfo, SqlColKind, SqlImport};
use serde_json::json;
use std::collections::BTreeMap;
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

/// Picks a SQL literal for column `col` of `table`.
fn pick_value(
    rng: &mut Rng,
    imp: &SqlImport,
    tracker: &mut ScriptTracker,
    table: &str,
    col: &SqlColInfo,
    for_pk_insert: bool,
) -> String {
    let t_low = table.to_ascii_lowercase();
    let c_low = col.sql_name.to_ascii_lowercase();

    // 1. Foreign key column: usually pick a live target row, sometimes a missing FK or NULL.
    if let Some(fk) = imp.fk_targets.get(&(t_low.clone(), c_low.clone())) {
        if !col.not_null && rng.percent(12) {
            return "NULL".to_string();
        }
        let live = tracker.live_col_values(&fk.target_table, &fk.target_col);
        if !live.is_empty() && rng.percent(75) {
            return live[rng.range(live.len())].clone();
        }
        // Missing FK or fallback small int/text.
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

    // 2. Closed CHECK IN enum column: mostly pick an allowed value, sometimes invalid or NULL.
    if let Some(vals) = imp.enum_values.get(&(t_low.clone(), c_low.clone()))
        && !vals.is_empty()
    {
        if !col.not_null && rng.percent(10) {
            return "NULL".to_string();
        }
        if rng.percent(82) {
            return sql_quote(&vals[rng.range(vals.len())]);
        }
        return "'__invalid_enum__'".to_string();
    }

    // 3. Inferred sample strings (e.g. from GLOB/lower/length CHECKs): always
    //    pick a shape-valid sample so inserts get past unread formatting checks (B41).
    let key = format!("{t_low}.{c_low}");
    if let Some(samples) = imp.sample_values.get(&key)
        && !samples.is_empty()
    {
        if !col.not_null && rng.percent(10) {
            return "NULL".to_string();
        }
        return sql_quote(&samples[rng.range(samples.len())]);
    }

    // 4. General column value by kind.
    if !col.not_null && !col.primary_key && rng.percent(15) {
        return "NULL".to_string();
    }
    match col.kind {
        SqlColKind::Int => {
            if for_pk_insert && col.primary_key {
                if rng.percent(72) {
                    tracker.alloc_id().to_string()
                } else {
                    let choices = [1, 2, 3];
                    choices[rng.range(choices.len())].to_string()
                }
            } else if imp.date_format.is_some() && !col.is_alloy_int {
                // B48: ordered time column in a schema with date guards: generate
                // realistic Unix timestamps spanning decades so age/date guards
                // exercise both allow and refuse branches against SQLite.
                let choices = [
                    1_200_000_000i64,
                    1_500_000_000,
                    1_700_000_000,
                    1_850_000_000,
                ];
                choices[rng.range(choices.len())].to_string()
            } else {
                let choices = [-1, 0, 1, 2, 3, 5, 18, 20];
                choices[rng.range(choices.len())].to_string()
            }
        }
        SqlColKind::Bool => if rng.percent(50) { "1" } else { "0" }.to_string(),
        SqlColKind::Text | _ => {
            if for_pk_insert && col.primary_key {
                if rng.percent(72) {
                    let id = tracker.alloc_id();
                    format!("'k{id}'")
                } else {
                    let choices = ["'k1'", "'k2'", "'k3'"];
                    choices[rng.range(choices.len())].to_string()
                }
            } else if let Some(fmt) = imp.date_format.as_deref() {
                let choices: &[&str] = if fmt.contains("%d") {
                    &[
                        "'2000-01-01'",
                        "'2006-06-15'",
                        "'2012-01-01'",
                        "'2020-03-01'",
                    ]
                } else if fmt.contains("%m") {
                    &["'2000-01'", "'2006-06'", "'2012-01'", "'2020-03'"]
                } else {
                    &["'2000'", "'2006'", "'2012'", "'2020'"]
                };
                choices[rng.range(choices.len())].to_string()
            } else {
                let choices = ["'a'", "'b'", "'c'"];
                choices[rng.range(choices.len())].to_string()
            }
        }
    }
}

/// Records the effect of an accepted statement on `tracker`.
enum PendingEffect {
    Insert {
        table: String,
        row: BTreeMap<String, String>,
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

fn generate_statement(
    rng: &mut Rng,
    imp: &SqlImport,
    tracker: &mut ScriptTracker,
    step_idx: usize,
) -> Option<(String, PendingEffect)> {
    if imp.tables.is_empty() {
        return None;
    }
    let has_any_rows = tracker.rows.values().any(|r| !r.is_empty());

    // Early steps bias heavily toward INSERT so tables get populated first.
    let op_roll = rng.range(100);
    let do_insert = !has_any_rows || step_idx < 2 || op_roll < 55;
    let do_update = !do_insert && op_roll < 82;

    if do_insert {
        // Prefer tables with fewer FKs early on so parents exist before children.
        let table = if step_idx == 0 {
            imp.tables
                .iter()
                .min_by_key(|t| {
                    let tl = t.to_ascii_lowercase();
                    imp.fk_targets.keys().filter(|(ft, _)| ft == &tl).count()
                })
                .cloned()
                .unwrap_or_else(|| imp.tables[0].clone())
        } else {
            imp.tables[rng.range(imp.tables.len())].clone()
        };
        let cols = imp.table_columns.get(&table)?;
        let t_low = table.to_ascii_lowercase();
        let mut chosen_cols = Vec::new();
        let mut chosen_vals = Vec::new();
        let mut row_map = BTreeMap::new();
        for c in cols {
            let c_low = c.sql_name.to_ascii_lowercase();
            let has_default = imp.col_defaults.contains_key(&(t_low.clone(), c_low));
            // Sometimes omit columns with explicit DEFAULT or nullable non-PK columns.
            if !c.primary_key
                && ((has_default && rng.percent(40)) || (!c.not_null && rng.percent(20)))
            {
                continue;
            }
            let val = pick_value(rng, imp, tracker, &table, c, true);
            chosen_cols.push(c.sql_name.clone());
            chosen_vals.push(val.clone());
            row_map.insert(c.sql_name.clone(), val);
        }
        if chosen_cols.is_empty() {
            let c = &cols[0];
            let val = pick_value(rng, imp, tracker, &table, c, true);
            chosen_cols.push(c.sql_name.clone());
            chosen_vals.push(val.clone());
            row_map.insert(c.sql_name.clone(), val);
        }
        let sql = format!(
            "INSERT INTO {table} ({}) VALUES ({});",
            chosen_cols.join(", "),
            chosen_vals.join(", ")
        );
        return Some((
            sql,
            PendingEffect::Insert {
                table,
                row: row_map,
            },
        ));
    }

    // Collect tables that currently have at least one live row.
    let populated: Vec<String> = imp
        .tables
        .iter()
        .filter(|t| tracker.rows.get(*t).is_some_and(|r| !r.is_empty()))
        .cloned()
        .collect();
    if populated.is_empty() {
        return generate_statement(rng, imp, tracker, 0);
    }
    let table = populated[rng.range(populated.len())].clone();
    let cols = imp.table_columns.get(&table)?;
    let rows = tracker.rows.get(&table)?;
    let row_idx = rng.range(rows.len());
    let row = &rows[row_idx];
    let pk_cols: Vec<&SqlColInfo> = cols.iter().filter(|c| c.primary_key).collect();
    let where_clause = build_where_clause(&pk_cols, cols, row)?;

    if do_update {
        // Pick a non-PK column if available, else any column.
        let updatable: Vec<&SqlColInfo> = cols.iter().filter(|c| !c.primary_key).collect();
        let target_col = if !updatable.is_empty() {
            updatable[rng.range(updatable.len())]
        } else {
            &cols[rng.range(cols.len())]
        };
        let t_low = table.to_ascii_lowercase();
        let c_low = target_col.sql_name.to_ascii_lowercase();
        let is_fk = imp.fk_targets.contains_key(&(t_low, c_low));
        // Exercise arithmetic UPDATE (`SET col = col + 1`), no-op UPDATE, and value UPDATE.
        let (rhs, tracked_val) = if target_col.kind == SqlColKind::Int
            && !is_fk
            && !target_col.primary_key
            && rng.percent(25)
        {
            let delta = if rng.percent(60) { "+ 1" } else { "- 1" };
            (format!("{} {delta}", target_col.sql_name), None)
        } else if let Some(cur) = row.get(&target_col.sql_name)
            && rng.percent(20)
        {
            (cur.clone(), Some(cur.clone()))
        } else {
            let v = pick_value(rng, imp, tracker, &table, target_col, false);
            (v.clone(), Some(v))
        };
        let sql = format!(
            "UPDATE {table} SET {} = {rhs} WHERE {where_clause};",
            target_col.sql_name
        );
        return Some((
            sql,
            PendingEffect::Update {
                table,
                row_idx,
                col: target_col.sql_name.clone(),
                new_val: tracked_val,
            },
        ));
    }

    // DELETE
    let sql = format!("DELETE FROM {table} WHERE {where_clause};");
    Some((
        sql,
        PendingEffect::Delete {
            table,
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

fn apply_effect(tracker: &mut ScriptTracker, effect: PendingEffect) {
    match effect {
        PendingEffect::Insert { table, row } => {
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
            if let Some(idx) = row_idx
                && let Some(rows) = tracker.rows.get_mut(&table)
                && idx < rows.len()
            {
                rows.remove(idx);
            }
        }
    }
}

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
fn shrink_disagreement(
    compiled: &CompiledSqlModel,
    runner: &DbRunner,
    mut dis: Disagreement,
    deadline: Option<Instant>,
) -> Result<Disagreement, String> {
    let mut changed = true;
    while changed && !dis.prefix.is_empty() {
        if deadline.is_some_and(|d| Instant::now() >= d) {
            break;
        }
        changed = false;
        let mut i = 0;
        while i < dis.prefix.len() {
            if deadline.is_some_and(|d| Instant::now() >= d) {
                return Ok(dis);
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
            push_unique(short.to_string());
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

        for step_idx in 0..opts.length {
            if deadline.is_some_and(|d| Instant::now() >= d) {
                return timeout_output(scripts_run, statements_run, &cov, &explained_by_unread);
            }
            let Some((stmt, effect)) =
                generate_statement(&mut rng, &compiled.import, &mut tracker, step_idx)
            else {
                break;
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
            let mut full = accepted_prefix.clone();
            full.push(stmt.clone());
            let (model_ok, model_rules) =
                match eval_sql_script_on_compiled(&compiled, &full.join("\n")) {
                    Ok(pair) => pair,
                    Err(msg) => {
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
                let shrunk = shrink_disagreement(&compiled, &runner, initial, deadline)
                    .unwrap_or_else(|_| Disagreement {
                        prefix: Vec::new(),
                        statement: String::new(),
                        db_allowed: db_ok,
                        db_error: String::new(),
                        model_allowed: model_ok,
                        model_rules: Vec::new(),
                    });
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
                story.push_str(&format!("  minimal script ({line} statement(s)):\n"));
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
                        },
                        "note": null,
                        "story": story,
                    }),
                    text: story,
                    status: 1,
                };
            }

            if db_ok && model_ok {
                if let PendingEffect::Insert { ref table, .. } = effect {
                    *cov.rows_inserted.entry(table.clone()).or_insert(0) += 1;
                }
                accepted_prefix.push(stmt);
                apply_effect(&mut tracker, effect);
            }
        }
        scripts_run = script_idx + 1;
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
