//! Imports SQL DDL (`CREATE TABLE`, `CREATE UNIQUE INDEX`, and with
//! `--temporal`, `CREATE TRIGGER` statements) into an Alloy 6 model in
//! Elinvar's subset (REQUIREMENTS.md section 8).

use elinvar_engine::logic::{Error, Place};
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;

/// One SQL statement, constraint, or clause that the importer did not carry
/// into the generated model.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct SqlSkipped {
    /// Where the skipped SQL started in the input file.
    pub place: Place,
    /// Single-line snippet of the original SQL that was not read.
    pub sql: String,
    /// Why it was not read.
    pub reason: String,
}

/// Options controlling SQL DDL import.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct SqlImportOptions {
    /// Emit stateful `var` tables, insert/update/delete steps, and triggers.
    pub temporal: bool,
    /// When `temporal` is true, add `fact StartEmpty` so every table begins
    /// empty and every state is reached by guarded steps (N17).
    pub from_empty: bool,
    /// When non-empty, import only these tables and the tables they
    /// transitively reference via foreign keys.
    pub tables: Vec<String>,
    /// When `tables` is non-empty, also keep tables that reference the slice
    /// via foreign keys (plus their own foreign-key targets) so deletes remain
    /// constrained (N19).
    pub with_referencing: bool,
    /// When true, omit columns not referenced by any key, unique constraint
    /// or index, CHECK constraint, or trigger.
    pub only_ruled: bool,
}

impl SqlImportOptions {
    /// Default static import options.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Enable or disable stateful temporal import.
    #[must_use]
    pub fn temporal(mut self, yes: bool) -> Self {
        self.temporal = yes;
        self
    }

    /// Require every table to start empty when importing with `--temporal` (N17).
    #[must_use]
    pub fn from_empty(mut self, yes: bool) -> Self {
        self.from_empty = yes;
        self
    }

    /// Restrict import to these tables and their transitive foreign-key targets.
    #[must_use]
    pub fn tables(mut self, tables: Vec<String>) -> Self {
        self.tables = tables;
        self
    }

    /// Also keep tables that point into `--tables` via foreign keys (N19).
    #[must_use]
    pub fn with_referencing(mut self, yes: bool) -> Self {
        self.with_referencing = yes;
        self
    }

    /// Omit columns not mentioned in any key, constraint, index, or trigger.
    #[must_use]
    pub fn only_ruled(mut self, yes: bool) -> Self {
        self.only_ruled = yes;
        self
    }
}

/// Trigger event kind for an `AFTER` writing trigger (`SqlAfterTrigger`, B24).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum SqlTriggerEvent {
    /// `AFTER INSERT`
    Insert,
    /// `AFTER UPDATE`
    Update,
    /// `AFTER DELETE`
    Delete,
}

/// One column value written by an `AFTER` trigger `INSERT INTO` action (B24).
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum SqlTriggerValue {
    /// Copies `NEW.<col>` from the triggering row (lowercase column name).
    NewCol(String),
    /// Copies `OLD.<col>` from the triggering row (lowercase column name).
    OldCol(String),
    /// Constant integer literal.
    Int(i64),
    /// Constant text literal.
    Str(String),
    /// Constant boolean literal.
    Bool(bool),
    /// SQL `NULL`.
    Null,
}

/// Simple `WHEN` condition for a trigger evaluated by `accepts` (B24, B33).
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum SqlTriggerWhen {
    /// Fires unconditionally.
    Always,
    /// Condition too complex for direct row evaluation (falls back to Alloy).
    Unknown,
    /// Fires when `NEW.<col>` differs from `OLD.<col>`.
    NewNeqOld(String),
    /// Fires when `NEW.<col>` is not `NULL`.
    NewIsNotNull(String),
    /// Fires when `NEW.<col>` is `NULL`.
    NewIsNull(String),
    /// Fires when `OLD.<col>` is not `NULL`.
    OldIsNotNull(String),
    /// Fires when `OLD.<col>` is `NULL`.
    OldIsNull(String),
    /// Comparison between two row values (`=`, `!=`, `<>`, `<`, `<=`, `>`, `>=`).
    Cmp {
        /// Left-hand operand.
        lhs: SqlTriggerValue,
        /// SQL comparison operator.
        op: String,
        /// Right-hand operand.
        rhs: SqlTriggerValue,
    },
    /// Fires when all sub-conditions hold.
    And(Vec<SqlTriggerWhen>),
    /// Fires when any sub-condition holds.
    Or(Vec<SqlTriggerWhen>),
    /// Negation of a sub-condition.
    Not(Box<SqlTriggerWhen>),
}

/// Foreign-key `ON DELETE` action exposed for SQL script replay (B29).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum SqlOnDelete {
    /// Refuse parent deletion while referencing child rows exist.
    Restrict,
    /// Delete referencing child rows automatically.
    Cascade,
    /// Set referencing child foreign-key column to `NULL`.
    SetNull,
}

/// Single-column foreign-key target exposed for SQL script replay (B29).
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct SqlFkTarget {
    /// Lowercase SQL target table name.
    pub target_table: String,
    /// Lowercase SQL target column name.
    pub target_col: String,
    /// `ON DELETE` action.
    pub on_delete: SqlOnDelete,
}

/// Column `DEFAULT` literal exposed for SQL script replay (B30).
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum SqlDefault {
    /// Integer default literal.
    Int(i64),
    /// Text default literal.
    Str(String),
    /// Boolean default literal.
    Bool(bool),
    /// Explicit `NULL` default.
    Null,
}

/// A refusing `BEFORE UPDATE OF col, ...` trigger exposed so `accepts`
/// fires it even on no-op updates (`SET col = same_val`), matching SQLite (B33).
#[derive(Clone, Debug)]
#[non_exhaustive]
pub struct SqlBeforeUpdateOfTrigger {
    /// Trigger name.
    pub name: String,
    /// Lowercase SQL table name.
    pub table: String,
    /// Lowercase column names listed in `UPDATE OF`.
    pub cols: Vec<String>,
    /// Condition guarding whether the trigger fires.
    pub when: SqlTriggerWhen,
}

/// An `AFTER` trigger that automatically inserts a row into `target_table`
/// whenever a row is written to `source_table` (B24).
#[derive(Clone, Debug)]
#[non_exhaustive]
pub struct SqlAfterTrigger {
    /// Trigger name.
    pub name: String,
    /// Lowercase SQL source table name.
    pub source_table: String,
    /// Event that fires this trigger (`Insert`, `Update`, or `Delete`).
    pub event: SqlTriggerEvent,
    /// Lowercase SQL target table name that receives the automatic `INSERT`.
    pub target_table: String,
    /// Target column names (lowercase) paired with their value expressions.
    pub assignments: Vec<(String, SqlTriggerValue)>,
    /// Optional `UPDATE OF col1, col2` filter (lowercase); empty means any column.
    pub update_cols: Vec<String>,
    /// Condition guarding whether the trigger fires.
    pub when: SqlTriggerWhen,
}

/// Column value kind exposed for SQL fuzzing and invariant discovery (N25, N27).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum SqlColKind {
    /// Integer or numeric/timestamp column.
    Int,
    /// Boolean column.
    Bool,
    /// Text or domain/enum column.
    Text,
}

/// Column metadata exposed for SQL fuzzing and invariant discovery (N25, N27).
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct SqlColInfo {
    /// Original SQL column name.
    pub sql_name: String,
    /// Alloy field name emitted by the importer.
    pub alloy_name: String,
    /// Value kind for generating SQL literals.
    pub kind: SqlColKind,
    /// Whether the column is `NOT NULL` (or part of a primary key).
    pub not_null: bool,
    /// Whether the column is part of the table's primary key.
    pub primary_key: bool,
    /// Whether the column has a single-column `UNIQUE` constraint.
    pub unique: bool,
    /// Whether the column is modeled as an Alloy `Int` (requiring `int[r.col]`).
    pub is_alloy_int: bool,
}

/// Partial `CREATE UNIQUE INDEX ... ON table(cols) WHERE col IS NULL`
/// metadata exposed for invariant discovery (B43).
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct SqlPartialUnique {
    /// Index name.
    pub name: String,
    /// Original SQL table name.
    pub table: String,
    /// Key column names (original SQL names).
    pub cols: Vec<String>,
    /// Nullable marker column constrained by `WHERE col IS NULL`.
    pub null_col: String,
}

/// Metadata for one date-shift field on `SqlDateFn` (B48, N30).
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct SqlDateShift {
    /// Field name on `SqlDateFn` (for example `"add_pos"`, `"add_neg"`, `"add_Int"`).
    pub field: String,
    /// Constant shift amount when fixed (`Some(16)` for `'+16 years'`), or `None` for dynamic shifts.
    pub amount: Option<i64>,
    /// Calendar unit: `"years"`, `"months"`, or `"days"`.
    pub unit: String,
}

/// Metadata for a large-constant integer column abstracted into ordered
/// intervals cut by its compared constants (B63).
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct SqlIntRegion {
    /// Alloy `enum` signature name (ending in `_enum`).
    pub sig_name: String,
    /// Ordered disjoint intervals `(lo_inclusive, hi_inclusive, alloy_atom_sig_name)`.
    pub intervals: Vec<(Option<i64>, Option<i64>, String)>,
}

/// Metadata for one constant-offset shift field on `SqlOrdFn` (B61).
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct SqlOrdShift {
    /// Field name on `SqlOrdFn` (for example `"add_time_ord_pos_2419200"`).
    pub field: String,
    /// Ordered Alloy signature name (for example `"time_ord"`).
    pub ordered_sig: String,
    /// Signed integer offset added to the ordered column (`+2419200` or `-3600`).
    pub delta: i64,
}

/// Simple text-shape predicate read from SQL `CHECK` constraints (W26).
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
#[non_exhaustive]
pub enum SqlTextCheckKind {
    /// SQLite `col GLOB 'pattern'`.
    Glob(String),
    /// `length(col)` (or `length(trim(col))` when `trimmed` is true) compared
    /// against an integer literal (`"="`, `"!="`, `"<"`, `"<="`, `">"`, `">="`).
    LengthCmp {
        /// True for `length(trim(col))`, false for `length(col)`.
        trimmed: bool,
        /// Comparison operator (`"="`, `"!="`, `"<"`, `"<="`, `">"`, `">="`).
        op: String,
        /// Integer literal bound.
        value: i64,
    },
    /// `length(col)` (or `length(trim(col))`) `BETWEEN lo AND hi`.
    LengthBetween {
        /// True for `length(trim(col))`, false for `length(col)`.
        trimmed: bool,
        /// Inclusive lower bound.
        lo: i64,
        /// Inclusive upper bound.
        hi: i64,
    },
    /// `col = lower(col)`.
    Lower,
    /// `col = upper(col)`.
    Upper,
    /// `col = trim(col)`.
    Trim,
    /// SQLite case-insensitive ASCII `col LIKE 'pattern'` (W28).
    Like(String),
    /// `substr(col, start[, len]) BETWEEN lo AND hi` (W28).
    SubstrBetween {
        /// 1-based SQLite start offset (negative counts from end).
        start: i64,
        /// Optional substring length.
        len: Option<i64>,
        /// Inclusive lower bound string.
        lo: String,
        /// Inclusive upper bound string.
        hi: String,
    },
    /// `substr(col, start[, len]) OP value` (W28).
    SubstrCmp {
        /// 1-based SQLite start offset (negative counts from end).
        start: i64,
        /// Optional substring length.
        len: Option<i64>,
        /// Comparison operator (`"="`, `"!="`, `"<"`, `"<="`, `">"`, `">="`).
        op: String,
        /// String literal bound.
        value: String,
    },
}

/// One subset signature emitted for a simple SQL text-shape check (W26).
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct SqlTextCheck {
    /// Alloy subset signature name (for example `users_country_val_chk_0`).
    pub sig_name: String,
    /// Parent Alloy domain or ordered-string signature name.
    pub domain_sig: String,
    /// Predicate evaluated on concrete strings in `accepts`, `fuzz`, and `audit`.
    pub kind: SqlTextCheckKind,
    /// Registered `one sig` literal names on `domain_sig` that satisfy `kind`.
    pub literal_sigs: Vec<String>,
}

/// Evaluates a [`SqlTextCheckKind`] predicate on a concrete SQL string `s`,
/// matching SQLite's built-in `GLOB`, `length`, `lower`, `upper`, and `trim`
/// semantics (W26).
#[must_use]
pub fn eval_sql_text_check(s: &str, kind: &SqlTextCheckKind) -> bool {
    match kind {
        SqlTextCheckKind::Glob(pat) => sqlite_glob_match(pat, s),
        SqlTextCheckKind::LengthCmp { trimmed, op, value } => {
            let target = if *trimmed { s.trim_matches(' ') } else { s };
            let len = target.chars().count() as i64;
            match op.as_str() {
                "=" => len == *value,
                "!=" | "<>" => len != *value,
                "<" => len < *value,
                "<=" => len <= *value,
                ">" => len > *value,
                ">=" => len >= *value,
                _ => false,
            }
        }
        SqlTextCheckKind::LengthBetween { trimmed, lo, hi } => {
            let target = if *trimmed { s.trim_matches(' ') } else { s };
            let len = target.chars().count() as i64;
            len >= *lo && len <= *hi
        }
        SqlTextCheckKind::Lower => s == s.to_ascii_lowercase(),
        SqlTextCheckKind::Upper => s == s.to_ascii_uppercase(),
        SqlTextCheckKind::Trim => s == s.trim_matches(' '),
        SqlTextCheckKind::Like(pat) => sqlite_like_match(pat, s),
        SqlTextCheckKind::SubstrBetween { start, len, lo, hi } => {
            let sub = sqlite_substr(s, *start, *len);
            sub.as_str() >= lo.as_str() && sub.as_str() <= hi.as_str()
        }
        SqlTextCheckKind::SubstrCmp {
            start,
            len,
            op,
            value,
        } => {
            let sub = sqlite_substr(s, *start, *len);
            match op.as_str() {
                "=" => sub.as_str() == value.as_str(),
                "!=" | "<>" => sub.as_str() != value.as_str(),
                "<" => sub.as_str() < value.as_str(),
                "<=" => sub.as_str() <= value.as_str(),
                ">" => sub.as_str() > value.as_str(),
                ">=" => sub.as_str() >= value.as_str(),
                _ => false,
            }
        }
    }
}

/// SQLite `substr(s, start[, len])` semantics over Unicode scalar values (W28).
fn sqlite_substr(s: &str, start: i64, len: Option<i64>) -> String {
    let chars: Vec<char> = s.chars().collect();
    let n = chars.len() as i64;
    let mut p = if start > 0 {
        start - 1
    } else if start < 0 {
        n + start
    } else {
        -1
    };
    let mut rem = len;
    if let Some(l) = rem
        && l < 0
    {
        p += l;
        rem = Some(-l);
    }
    if p < 0 {
        if let Some(l) = rem {
            let adj = l + p;
            if adj <= 0 {
                return String::new();
            }
            rem = Some(adj);
        }
        p = 0;
    }
    if p >= n {
        return String::new();
    }
    let start_idx = p as usize;
    let end_idx = match rem {
        Some(l) if l <= 0 => start_idx,
        Some(l) => (start_idx.saturating_add(l as usize)).min(chars.len()),
        None => chars.len(),
    };
    chars[start_idx..end_idx].iter().collect()
}

/// Iterative O(|pat| * |s|) SQLite `LIKE` matcher (ASCII case-insensitive,
/// `%` matches any sequence, `_` matches any single character, W28).
fn sqlite_like_match(pat: &str, s: &str) -> bool {
    let pchars: Vec<char> = pat.chars().map(|c| c.to_ascii_lowercase()).collect();
    let schars: Vec<char> = s.chars().map(|c| c.to_ascii_lowercase()).collect();
    let mut pi = 0usize;
    let mut si = 0usize;
    let mut star_pi: Option<usize> = None;
    let mut star_si = 0usize;
    while si < schars.len() {
        if pi < pchars.len() && (pchars[pi] == '_' || pchars[pi] == schars[si]) {
            pi += 1;
            si += 1;
        } else if pi < pchars.len() && pchars[pi] == '%' {
            star_pi = Some(pi);
            pi += 1;
            star_si = si;
        } else if let Some(sp) = star_pi {
            pi = sp + 1;
            star_si += 1;
            si = star_si;
        } else {
            return false;
        }
    }
    while pi < pchars.len() && pchars[pi] == '%' {
        pi += 1;
    }
    pi == pchars.len()
}

/// Iterative O(|pat| * |s|) SQLite `GLOB` matcher supporting `*`, `?`, and
/// `[abc]` / `[a-z]` / `[^...]` character classes (W26).
fn sqlite_glob_match(pat: &str, s: &str) -> bool {
    #[derive(Clone)]
    enum GlobTok {
        Star,
        Any,
        Lit(char),
        Class {
            negated: bool,
            chars: Vec<char>,
            ranges: Vec<(char, char)>,
        },
    }
    let pchars: Vec<char> = pat.chars().collect();
    let mut toks = Vec::new();
    let mut i = 0;
    while i < pchars.len() {
        match pchars[i] {
            '*' => {
                if !matches!(toks.last(), Some(GlobTok::Star)) {
                    toks.push(GlobTok::Star);
                }
                i += 1;
            }
            '?' => {
                toks.push(GlobTok::Any);
                i += 1;
            }
            '[' => {
                let mut j = i + 1;
                let negated = j < pchars.len() && pchars[j] == '^';
                if negated {
                    j += 1;
                }
                let start = j;
                while j < pchars.len() && (pchars[j] != ']' || j == start) {
                    j += 1;
                }
                if j >= pchars.len() {
                    // Unclosed '[' matches literally in SQLite.
                    toks.push(GlobTok::Lit('['));
                    i += 1;
                    continue;
                }
                let mut chars = Vec::new();
                let mut ranges = Vec::new();
                let mut k = start;
                while k < j {
                    if k + 2 < j && pchars[k + 1] == '-' {
                        ranges.push((pchars[k], pchars[k + 2]));
                        k += 3;
                    } else {
                        chars.push(pchars[k]);
                        k += 1;
                    }
                }
                toks.push(GlobTok::Class {
                    negated,
                    chars,
                    ranges,
                });
                i = j + 1;
            }
            ch => {
                toks.push(GlobTok::Lit(ch));
                i += 1;
            }
        }
    }

    let schars: Vec<char> = s.chars().collect();
    let m = toks.len();
    let n = schars.len();
    let mut dp = vec![false; n + 1];
    dp[0] = true;
    for tok in &toks {
        let mut next = vec![false; n + 1];
        match tok {
            GlobTok::Star => {
                let mut seen = false;
                for j in 0..=n {
                    if dp[j] {
                        seen = true;
                    }
                    next[j] = seen;
                }
            }
            GlobTok::Any => {
                for j in 0..n {
                    if dp[j] {
                        next[j + 1] = true;
                    }
                }
            }
            GlobTok::Lit(c) => {
                for j in 0..n {
                    if dp[j] && schars[j] == *c {
                        next[j + 1] = true;
                    }
                }
            }
            GlobTok::Class {
                negated,
                chars,
                ranges,
            } => {
                for j in 0..n {
                    if dp[j] {
                        let ch = schars[j];
                        let hit = chars.contains(&ch)
                            || ranges.iter().any(|&(lo, hi)| ch >= lo && ch <= hi);
                        if hit != *negated {
                            next[j + 1] = true;
                        }
                    }
                }
            }
        }
        dp = next;
    }
    let _ = m;
    dp[n]
}

/// Result of importing SQL DDL into an Alloy 6 model.
#[derive(Clone, Debug)]
#[non_exhaustive]
#[must_use]
pub struct SqlImport {
    /// Generated Alloy 6 model text.
    pub model: String,
    /// Table names imported, in declaration order.
    pub tables: Vec<String>,
    /// Rules or constraint-bearing statements that were not carried into the
    /// model (`--strict` fails on these).
    pub skipped: Vec<SqlSkipped>,
    /// Non-rule statements with nothing to constrain rows (such as non-unique
    /// `CREATE INDEX`, `PRAGMA`, or `DROP`), kept apart from `skipped` (B9).
    pub ignored: Vec<SqlSkipped>,
    /// When `--tables` sliced the schema, tables left outside the slice that
    /// have foreign keys pointing into kept tables (N19).
    pub outside_referencing_tables: Vec<String>,
    /// When `--tables` sliced the schema, triggers dropped because they live on
    /// or write to a table outside the slice (N19).
    pub dropped_triggers: Vec<String>,
    /// Database-valid sample strings inferred from simple string-shape CHECK
    /// constraints (`GLOB`, `lower`, `length`, `trim`), keyed by `table.col`
    /// in lowercase (B16).
    pub sample_values: BTreeMap<String, Vec<String>>,
    /// Map from lowercase Alloy table name to lowercase SQL table name when
    /// import renamed a table (B18).
    pub alloy_to_sql_table: BTreeMap<String, String>,
    /// Map from `(lowercase Alloy table name, lowercase Alloy field name)` to
    /// lowercase SQL column name when import renamed a column (B18).
    pub alloy_to_sql_col: BTreeMap<(String, String), String>,
    /// Maximum foreign-key dependency depth among imported tables (0 when no
    /// table references another table; self-references add 1) (B22).
    pub max_fk_depth: usize,
    /// `AFTER` triggers that automatically write a row into another table (B24).
    pub after_triggers: Vec<SqlAfterTrigger>,
    /// Single-column foreign-key targets keyed by `(lowercase SQL table, lowercase SQL col)` (B29).
    pub fk_targets: BTreeMap<(String, String), SqlFkTarget>,
    /// Literal column `DEFAULT` values keyed by `(lowercase SQL table, lowercase SQL col)` (B30).
    pub col_defaults: BTreeMap<(String, String), SqlDefault>,
    /// Closed `CHECK (col IN (...))` string domains keyed by `(lowercase SQL table, lowercase SQL col)` (B31).
    pub enum_values: BTreeMap<(String, String), Vec<String>>,
    /// Refusing `BEFORE UPDATE OF col, ...` triggers (B33).
    pub before_update_of_triggers: Vec<SqlBeforeUpdateOfTrigger>,
    /// View or named `SELECT` query names imported as Alloy `fun`s (N22).
    pub views: Vec<String>,
    /// Per-table column metadata keyed by original SQL table name (N25, N27).
    pub table_columns: BTreeMap<String, Vec<SqlColInfo>>,
    /// Map from original SQL table name to the Alloy signature name (N27).
    pub sql_to_alloy_table: BTreeMap<String, String>,
    /// Partial unique indexes of the form `UNIQUE INDEX ... ON t(cols) WHERE m IS NULL` (B43).
    pub partial_unique_indexes: Vec<SqlPartialUnique>,
    /// Multi-column `UNIQUE (c1, c2, ...)` table constraints keyed by original SQL table name (W30).
    pub table_uniques: BTreeMap<String, Vec<Vec<String>>>,
    /// Unfiltered `CREATE UNIQUE INDEX` constraints `(table, index_name, cols)` without `ifnull` fallbacks (W30).
    pub unique_indexes: Vec<(String, String, Vec<String>)>,
    /// Map from lowercase retired-row Alloy sig name (`t_retired`) to lowercase
    /// SQL table name in `--temporal` mode (N24).
    pub alloy_retired_to_sql_table: BTreeMap<String, String>,
    /// Date format string (`"%Y-%m"`, `"%Y-%m-%d"`, `"%Y"`) when `strftime` / `date`
    /// is used in the schema (B48, N30).
    pub date_format: Option<String>,
    /// Shift fields emitted on `SqlDateFn` with their real calendar units/amounts (B48, N30).
    pub date_shifts: Vec<SqlDateShift>,
    /// Constant-offset shift fields emitted on `SqlOrdFn` for ordered columns (B61).
    pub ord_shifts: Vec<SqlOrdShift>,
    /// Large-constant integer columns abstracted into finite ordered intervals (B63).
    pub int_regions: Vec<SqlIntRegion>,
    /// Minimum `Int` bitwidth needed to represent every integer literal in the
    /// schema without wrapping (at least 4, B53).
    pub bitwidth: u32,
    /// Inclusive integer bounds `(min, max)` inferred from table `CHECK`
    /// constraints, keyed by `(lowercase SQL table, lowercase SQL col)` (B52).
    pub int_bounds: BTreeMap<(String, String), (Option<i64>, Option<i64>)>,
    /// Allowed integer literal lists inferred from `CHECK (col IN (...))`,
    /// keyed by `(lowercase SQL table, lowercase SQL col)` (B52).
    pub int_allowed: BTreeMap<(String, String), Vec<i64>>,
    /// Same-table column ordering constraints `(lo_col, hi_col, strict)` from
    /// table `CHECK`s (`lo_col < hi_col` when `strict`, else `<=`), keyed by
    /// lowercase SQL table name (B52).
    pub col_order_checks: BTreeMap<String, Vec<(String, String, bool)>>,
    /// Same-table column distinctness constraints `(col_a, col_b)` from
    /// `CHECK (col_a != col_b)`, keyed by lowercase SQL table name (B52).
    pub col_neq_checks: BTreeMap<String, Vec<(String, String)>>,
    /// Columns (lowercase) referenced by triggers on each table, keyed by
    /// lowercase SQL table name (B52).
    pub trigger_cols: BTreeMap<String, Vec<String>>,
    /// Other tables (lowercase) read inside `BEFORE INSERT` triggers on each
    /// table, keyed by lowercase SQL table name (B52).
    pub trigger_read_tables: BTreeMap<String, Vec<String>>,
    /// Subset signatures emitted for simple text-shape CHECK constraints
    /// (`GLOB`, `length`, `lower`, `upper`, `trim`, W26).
    pub text_checks: Vec<SqlTextCheck>,
}

impl std::fmt::Display for SqlImport {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.model)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Tok {
    Word(String),
    Str(String),
    Num(i64),
    Sym(String),
}

#[derive(Clone, Debug)]
struct Spanned {
    tok: Tok,
    line: u32,
    col: u32,
    start: usize,
    end: usize,
}

fn lex(file: &str, src: &str) -> Result<Vec<Spanned>, Error> {
    let bytes = src.as_bytes();
    let mut i = 0;
    let mut line = 1u32;
    let mut col = 1u32;
    let mut out = Vec::new();
    while i < bytes.len() {
        let b = bytes[i];
        if b == b'\n' {
            i += 1;
            line += 1;
            col = 1;
            continue;
        }
        if b.is_ascii_whitespace() {
            i += 1;
            col += 1;
            continue;
        }
        if b == b'-' && bytes.get(i + 1) == Some(&b'-') {
            while i < bytes.len() && bytes[i] != b'\n' {
                i += 1;
                col += 1;
            }
            continue;
        }
        // N29: psql meta-commands emitted by `pg_dump` (such as `\restrict` / `\connect`).
        if b == b'\\' && col == 1 {
            while i < bytes.len() && bytes[i] != b'\n' {
                i += 1;
                col += 1;
            }
            continue;
        }
        if b == b'/' && bytes.get(i + 1) == Some(&b'*') {
            i += 2;
            col += 2;
            while i + 1 < bytes.len() && !(bytes[i] == b'*' && bytes[i + 1] == b'/') {
                if bytes[i] == b'\n' {
                    line += 1;
                    col = 1;
                } else {
                    col += 1;
                }
                i += 1;
            }
            i = (i + 2).min(bytes.len());
            col += 2;
            continue;
        }
        let (sl, sc, start) = (line, col, i);
        if b == b'\'' {
            i += 1;
            col += 1;
            let mut s = String::new();
            let mut closed = false;
            while i < bytes.len() {
                if bytes[i] == b'\'' {
                    if bytes.get(i + 1) == Some(&b'\'') {
                        s.push('\'');
                        i += 2;
                        col += 2;
                        continue;
                    }
                    i += 1;
                    col += 1;
                    closed = true;
                    break;
                }
                if bytes[i] == b'\n' {
                    line += 1;
                    col = 1;
                } else {
                    col += 1;
                }
                s.push(bytes[i] as char);
                i += 1;
            }
            if !closed {
                return Err(Error::with_fix(
                    "als.syntax",
                    "unterminated SQL string literal",
                    "close the single-quoted string literal",
                )
                .at(Place::new(file, sl, sc)));
            }
            out.push(Spanned {
                tok: Tok::Str(s),
                line: sl,
                col: sc,
                start,
                end: i,
            });
            continue;
        }
        let is_pg_array_bracket = b == b'['
            && (bytes.get(i + 1) == Some(&b']')
                || matches!(
                    out.last(),
                    Some(Spanned { tok: Tok::Word(w), .. }) if w.eq_ignore_ascii_case("ARRAY")
                ));
        if b == b'"' || b == b'`' || (b == b'[' && !is_pg_array_bracket) {
            let close = if b == b'[' { b']' } else { b };
            i += 1;
            col += 1;
            let mut s = String::new();
            while i < bytes.len() && bytes[i] != close {
                s.push(bytes[i] as char);
                i += 1;
                col += 1;
            }
            if i >= bytes.len() {
                return Err(Error::with_fix(
                    "als.syntax",
                    "unterminated quoted SQL identifier",
                    "close the quoted identifier",
                )
                .at(Place::new(file, sl, sc)));
            }
            i += 1;
            col += 1;
            out.push(Spanned {
                tok: Tok::Word(s),
                line: sl,
                col: sc,
                start,
                end: i,
            });
            continue;
        }
        if b.is_ascii_digit() || (b == b'-' && bytes.get(i + 1).is_some_and(u8::is_ascii_digit)) {
            if b == b'-' {
                i += 1;
                col += 1;
            }
            while i < bytes.len() && bytes[i].is_ascii_digit() {
                i += 1;
                col += 1;
            }
            let text = &src[start..i];
            let n: i64 = text.parse().map_err(|_| {
                Error::with_fix(
                    "als.syntax",
                    format!("invalid integer literal `{text}` in SQL"),
                    "use a signed 64-bit integer in SQL CHECK expressions",
                )
                .at(Place::new(file, sl, sc))
            })?;
            out.push(Spanned {
                tok: Tok::Num(n),
                line: sl,
                col: sc,
                start,
                end: i,
            });
            continue;
        }
        if b.is_ascii_alphabetic() || b == b'_' {
            while i < bytes.len() && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
                i += 1;
                col += 1;
            }
            out.push(Spanned {
                tok: Tok::Word(src[start..i].to_string()),
                line: sl,
                col: sc,
                start,
                end: i,
            });
            continue;
        }
        let two = src.get(i..i + 2);
        if let Some(op) = two.filter(|s| matches!(*s, "<=" | ">=" | "<>" | "!=" | "||" | "::")) {
            i += 2;
            col += 2;
            out.push(Spanned {
                tok: Tok::Sym(op.to_string()),
                line: sl,
                col: sc,
                start,
                end: i,
            });
            continue;
        }
        i += 1;
        col += 1;
        out.push(Spanned {
            tok: Tok::Sym((b as char).to_string()),
            line: sl,
            col: sc,
            start,
            end: i,
        });
    }
    Ok(out)
}

fn compact_sql(raw: &str) -> String {
    let mut out = String::new();
    let mut prev_ws = false;
    for ch in raw.trim().chars() {
        if ch.is_whitespace() {
            if !prev_ws {
                out.push(' ');
                prev_ws = true;
            }
        } else {
            out.push(ch);
            prev_ws = false;
        }
    }
    out
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum FkDeleteAction {
    Restrict,
    Cascade,
    SetNull,
}

#[derive(Clone, Debug)]
enum BaseColKind {
    Int,
    Timestamp,
    Bool,
    Domain,
}

#[derive(Clone, Debug)]
struct ParsedCol {
    name: String,
    base: BaseColKind,
    not_null: bool,
    unique: bool,
    primary_key: bool,
    inline_fk: Option<ParsedFk>,
    default_val: Option<SqlDefault>,
}

#[derive(Clone, Debug)]
struct ParsedFk {
    constraint_name: Option<String>,
    cols: Vec<String>,
    target_table: String,
    target_cols: Vec<String>,
    on_delete: FkDeleteAction,
    place: Place,
    sql: String,
}

#[derive(Clone, Debug)]
struct ParsedCheck {
    constraint_name: Option<String>,
    expr: SqlExpr,
    place: Place,
    sql: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum TriggerTiming {
    Before,
    After,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum TriggerEvent {
    Insert,
    Delete,
    Update { cols: Vec<String> },
}

#[derive(Clone, Debug)]
enum TriggerAction {
    Raise,
    Insert {
        target_table: String,
        cols: Vec<String>,
        values: Vec<SqlExpr>,
    },
}

#[derive(Clone, Debug)]
struct ParsedTrigger {
    #[allow(dead_code)]
    name: String,
    #[allow(dead_code)]
    timing: TriggerTiming,
    event: TriggerEvent,
    table: String,
    when: Option<SqlExpr>,
    action: TriggerAction,
    place: Place,
    sql: String,
}

#[derive(Clone, Debug)]
struct ParsedUniqueIndex {
    name: String,
    table: String,
    cols: Vec<String>,
    /// Columns wrapped in `ifnull(col, lit)` / `coalesce(col, lit)` (W28),
    /// keyed by lowercased column name.
    ifnull_fallbacks: BTreeMap<String, SqlLit>,
    filter: Option<SqlExpr>,
    place: Place,
    sql: String,
}

#[derive(Clone, Debug)]
struct ParsedTable {
    name: String,
    columns: Vec<ParsedCol>,
    pks: Vec<String>,
    pk_constraint_name: Option<String>,
    uniques: Vec<Vec<String>>,
    named_uniques: BTreeMap<String, Vec<String>>,
    fks: Vec<ParsedFk>,
    checks: Vec<ParsedCheck>,
    skipped: Vec<SqlSkipped>,
}

#[derive(Clone, Debug)]
enum SqlLit {
    Num(i64),
    Str(String),
    Bool(bool),
    Null,
}

#[derive(Clone, Debug)]
enum SqlFromSource {
    Table(String),
    Subquery {
        select: Box<SqlSelect>,
        cols: Vec<(SqlExpr, String)>,
    },
}

#[derive(Clone, Debug)]
struct SqlFromItem {
    source: SqlFromSource,
    alias: Option<String>,
    on: Option<SqlExpr>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SqlAggFunc {
    Min,
    Max,
}

#[derive(Clone, Debug)]
enum SqlSelectProj {
    Any,
    Expr(Box<SqlExpr>),
    Agg {
        func: SqlAggFunc,
        expr: Box<SqlExpr>,
    },
}

#[derive(Clone, Debug)]
struct SqlSelect {
    proj: SqlSelectProj,
    from: Vec<SqlFromItem>,
    filter: Option<Box<SqlExpr>>,
    order_by: Option<(Box<SqlExpr>, bool)>,
    limit: Option<i64>,
}

impl SqlSelect {
    fn collect_qualified_new_old(&self, out: &mut BTreeSet<String>) {
        match &self.proj {
            SqlSelectProj::Any => {}
            SqlSelectProj::Expr(e) | SqlSelectProj::Agg { expr: e, .. } => {
                e.collect_qualified_new_old(out);
            }
        }
        for item in &self.from {
            if let SqlFromSource::Subquery { select, cols } = &item.source {
                select.collect_qualified_new_old(out);
                for (e, _) in cols {
                    e.collect_qualified_new_old(out);
                }
            }
            if let Some(on) = &item.on {
                on.collect_qualified_new_old(out);
            }
        }
        if let Some(f) = &self.filter {
            f.collect_qualified_new_old(out);
        }
        if let Some((ord, _)) = &self.order_by {
            ord.collect_qualified_new_old(out);
        }
    }

    fn collect_table_cols(&self, out: &mut BTreeMap<String, BTreeSet<String>>) {
        let mut alias_to_table: BTreeMap<String, String> = BTreeMap::new();
        for item in &self.from {
            match &item.source {
                SqlFromSource::Table(table) => {
                    let tkey = table.to_ascii_lowercase();
                    alias_to_table.insert(tkey.clone(), tkey.clone());
                    if let Some(a) = &item.alias {
                        alias_to_table.insert(a.to_ascii_lowercase(), tkey);
                    }
                }
                SqlFromSource::Subquery { select, cols } => {
                    select.collect_table_cols(out);
                    // Also collect columns referenced inside derived-table projections.
                    let mut inner_aliases: BTreeMap<String, String> = BTreeMap::new();
                    for fi in &select.from {
                        if let SqlFromSource::Table(t) = &fi.source {
                            let tk = t.to_ascii_lowercase();
                            inner_aliases.insert(tk.clone(), tk.clone());
                            if let Some(a) = &fi.alias {
                                inner_aliases.insert(a.to_ascii_lowercase(), tk);
                            }
                        }
                    }
                    let inner_default = if select.from.len() == 1 {
                        match &select.from[0].source {
                            SqlFromSource::Table(t) => Some(t.to_ascii_lowercase()),
                            SqlFromSource::Subquery { .. } => None,
                        }
                    } else {
                        None
                    };
                    for (e, _) in cols {
                        collect_select_expr_cols(e, inner_default.as_deref(), &inner_aliases, out);
                        e.collect_exists_table_cols(out);
                    }
                }
            }
        }
        let default_table = if self.from.len() == 1 {
            match &self.from[0].source {
                SqlFromSource::Table(t) => Some(t.to_ascii_lowercase()),
                SqlFromSource::Subquery { .. } => None,
            }
        } else {
            None
        };
        let mut visit = |e: &SqlExpr| {
            collect_select_expr_cols(e, default_table.as_deref(), &alias_to_table, out);
            e.collect_exists_table_cols(out);
        };
        match &self.proj {
            SqlSelectProj::Any => {}
            SqlSelectProj::Expr(e) | SqlSelectProj::Agg { expr: e, .. } => visit(e),
        }
        for item in &self.from {
            if let Some(on) = &item.on {
                visit(on);
            }
        }
        if let Some(f) = &self.filter {
            visit(f);
        }
        if let Some((ord, _)) = &self.order_by {
            visit(ord);
        }
    }

    fn collect_referenced_tables(&self, out: &mut BTreeSet<String>) {
        for item in &self.from {
            match &item.source {
                SqlFromSource::Table(table) => {
                    out.insert(table.to_ascii_lowercase());
                }
                SqlFromSource::Subquery { select, cols } => {
                    select.collect_referenced_tables(out);
                    for (e, _) in cols {
                        e.collect_referenced_tables(out);
                    }
                }
            }
            if let Some(on) = &item.on {
                on.collect_referenced_tables(out);
            }
        }
        if let Some(f) = &self.filter {
            f.collect_referenced_tables(out);
        }
        match &self.proj {
            SqlSelectProj::Any => {}
            SqlSelectProj::Expr(e) | SqlSelectProj::Agg { expr: e, .. } => {
                e.collect_referenced_tables(out);
            }
        }
        if let Some((ord, _)) = &self.order_by {
            ord.collect_referenced_tables(out);
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TextFnKind {
    Lower,
    Upper,
    Trim,
    Length,
    LengthTrim,
    Substr { start: i64, len: Option<i64> },
}

#[derive(Clone, Debug)]
enum SqlExpr {
    And(Box<SqlExpr>, Box<SqlExpr>),
    Or(Box<SqlExpr>, Box<SqlExpr>),
    Not(Box<SqlExpr>),
    IsNull(Box<SqlExpr>, bool),
    Is(Box<SqlExpr>, Box<SqlExpr>, bool),
    InList {
        expr: Box<SqlExpr>,
        list: Vec<SqlLit>,
        negated: bool,
    },
    InSubquery {
        expr: Box<SqlExpr>,
        select: Box<SqlSelect>,
        negated: bool,
    },
    Between {
        expr: Box<SqlExpr>,
        lo: Box<SqlExpr>,
        hi: Box<SqlExpr>,
        negated: bool,
    },
    /// Simple text-shape predicate (`GLOB`, `length`, `lower`, `upper`, `trim`, W26).
    TextCheck {
        col: Box<SqlExpr>,
        kind: SqlTextCheckKind,
        negated: bool,
    },
    /// Intermediate text function call folded into `TextCheck` inside `parse_cmp` (W26).
    TextFn {
        func: TextFnKind,
        arg: Box<SqlExpr>,
    },
    Cmp(Box<SqlExpr>, String, Box<SqlExpr>),
    Exists(Box<SqlSelect>),
    ScalarSubquery(Box<SqlSelect>),
    Coalesce(Vec<SqlExpr>),
    Case {
        whens: Vec<(SqlExpr, SqlExpr)>,
        else_expr: Option<Box<SqlExpr>>,
    },
    Add(Vec<SqlExpr>),
    Col {
        qual: Option<String>,
        name: String,
    },
    /// Named or positional query parameter (`:name`, `$name`, `$1`, `?1`, `?`, B44).
    Param(String),
    /// SQLite date/month formatting and shifting (`strftime('%Y-%m', ...)`, N30).
    Strftime {
        format: String,
        base: Box<SqlExpr>,
        unixepoch: bool,
        shift: Option<Box<SqlExpr>>,
        shift_unit: Option<String>,
    },
    Lit(SqlLit),
}

impl SqlExpr {
    fn is_boolean_expr(&self) -> bool {
        matches!(
            self,
            SqlExpr::And(_, _)
                | SqlExpr::Or(_, _)
                | SqlExpr::Not(_)
                | SqlExpr::IsNull(_, _)
                | SqlExpr::Is(_, _, _)
                | SqlExpr::InList { .. }
                | SqlExpr::InSubquery { .. }
                | SqlExpr::Between { .. }
                | SqlExpr::TextCheck { .. }
                | SqlExpr::Cmp(_, _, _)
                | SqlExpr::Exists(_)
                | SqlExpr::Lit(SqlLit::Bool(_))
        )
    }

    fn collect_cols(&self, out: &mut BTreeSet<String>) {
        match self {
            SqlExpr::And(a, b)
            | SqlExpr::Or(a, b)
            | SqlExpr::Is(a, b, _)
            | SqlExpr::Cmp(a, _, b) => {
                a.collect_cols(out);
                b.collect_cols(out);
            }
            SqlExpr::Not(a)
            | SqlExpr::IsNull(a, _)
            | SqlExpr::InList { expr: a, .. }
            | SqlExpr::TextCheck { col: a, .. }
            | SqlExpr::TextFn { arg: a, .. } => {
                a.collect_cols(out);
            }
            SqlExpr::InSubquery { expr, select, .. } => {
                expr.collect_cols(out);
                select.collect_qualified_new_old(out);
            }
            SqlExpr::Between { expr, lo, hi, .. } => {
                expr.collect_cols(out);
                lo.collect_cols(out);
                hi.collect_cols(out);
            }
            SqlExpr::Coalesce(args) | SqlExpr::Add(args) => {
                for a in args {
                    a.collect_cols(out);
                }
            }
            SqlExpr::Case { whens, else_expr } => {
                for (w, t) in whens {
                    w.collect_cols(out);
                    t.collect_cols(out);
                }
                if let Some(e) = else_expr {
                    e.collect_cols(out);
                }
            }
            SqlExpr::Col { qual: None, name } => {
                out.insert(name.to_ascii_lowercase());
            }
            SqlExpr::Col {
                qual: Some(q),
                name,
            } if q.eq_ignore_ascii_case("new") || q.eq_ignore_ascii_case("old") => {
                out.insert(name.to_ascii_lowercase());
            }
            SqlExpr::Exists(sel) | SqlExpr::ScalarSubquery(sel) => {
                sel.collect_qualified_new_old(out);
            }
            SqlExpr::Strftime { base, shift, .. } => {
                base.collect_cols(out);
                if let Some(sh) = shift {
                    sh.collect_cols(out);
                }
            }
            SqlExpr::Col { .. } | SqlExpr::Param(_) | SqlExpr::Lit(_) => {}
        }
    }

    fn collect_qualified_new_old(&self, out: &mut BTreeSet<String>) {
        match self {
            SqlExpr::And(a, b)
            | SqlExpr::Or(a, b)
            | SqlExpr::Is(a, b, _)
            | SqlExpr::Cmp(a, _, b) => {
                a.collect_qualified_new_old(out);
                b.collect_qualified_new_old(out);
            }
            SqlExpr::Not(a)
            | SqlExpr::IsNull(a, _)
            | SqlExpr::InList { expr: a, .. }
            | SqlExpr::TextCheck { col: a, .. }
            | SqlExpr::TextFn { arg: a, .. } => {
                a.collect_qualified_new_old(out);
            }
            SqlExpr::InSubquery { expr, select, .. } => {
                expr.collect_qualified_new_old(out);
                select.collect_qualified_new_old(out);
            }
            SqlExpr::Between { expr, lo, hi, .. } => {
                expr.collect_qualified_new_old(out);
                lo.collect_qualified_new_old(out);
                hi.collect_qualified_new_old(out);
            }
            SqlExpr::Coalesce(args) | SqlExpr::Add(args) => {
                for a in args {
                    a.collect_qualified_new_old(out);
                }
            }
            SqlExpr::Case { whens, else_expr } => {
                for (w, t) in whens {
                    w.collect_qualified_new_old(out);
                    t.collect_qualified_new_old(out);
                }
                if let Some(e) = else_expr {
                    e.collect_qualified_new_old(out);
                }
            }
            SqlExpr::Col {
                qual: Some(q),
                name,
            } if q.eq_ignore_ascii_case("new") || q.eq_ignore_ascii_case("old") => {
                out.insert(name.to_ascii_lowercase());
            }
            SqlExpr::Exists(sel) | SqlExpr::ScalarSubquery(sel) => {
                sel.collect_qualified_new_old(out);
            }
            SqlExpr::Strftime { base, shift, .. } => {
                base.collect_qualified_new_old(out);
                if let Some(sh) = shift {
                    sh.collect_qualified_new_old(out);
                }
            }
            _ => {}
        }
    }

    fn collect_exists_table_cols(&self, out: &mut BTreeMap<String, BTreeSet<String>>) {
        match self {
            SqlExpr::And(a, b)
            | SqlExpr::Or(a, b)
            | SqlExpr::Is(a, b, _)
            | SqlExpr::Cmp(a, _, b) => {
                a.collect_exists_table_cols(out);
                b.collect_exists_table_cols(out);
            }
            SqlExpr::Not(a)
            | SqlExpr::IsNull(a, _)
            | SqlExpr::InList { expr: a, .. }
            | SqlExpr::TextCheck { col: a, .. }
            | SqlExpr::TextFn { arg: a, .. } => {
                a.collect_exists_table_cols(out);
            }
            SqlExpr::InSubquery { expr, select, .. } => {
                expr.collect_exists_table_cols(out);
                select.collect_table_cols(out);
            }
            SqlExpr::Between { expr, lo, hi, .. } => {
                expr.collect_exists_table_cols(out);
                lo.collect_exists_table_cols(out);
                hi.collect_exists_table_cols(out);
            }
            SqlExpr::Coalesce(args) | SqlExpr::Add(args) => {
                for a in args {
                    a.collect_exists_table_cols(out);
                }
            }
            SqlExpr::Case { whens, else_expr } => {
                for (w, t) in whens {
                    w.collect_exists_table_cols(out);
                    t.collect_exists_table_cols(out);
                }
                if let Some(e) = else_expr {
                    e.collect_exists_table_cols(out);
                }
            }
            SqlExpr::Exists(sel) | SqlExpr::ScalarSubquery(sel) => {
                sel.collect_table_cols(out);
            }
            SqlExpr::Strftime { base, shift, .. } => {
                base.collect_exists_table_cols(out);
                if let Some(sh) = shift {
                    sh.collect_exists_table_cols(out);
                }
            }
            _ => {}
        }
    }

    /// Collects every SQL table name (lowercase) referenced in any subquery
    /// (`EXISTS`, `IN (SELECT ...)`, scalar subquery, derived table, or `JOIN`)
    /// inside this expression (B23).
    fn collect_referenced_tables(&self, out: &mut BTreeSet<String>) {
        match self {
            SqlExpr::And(a, b)
            | SqlExpr::Or(a, b)
            | SqlExpr::Is(a, b, _)
            | SqlExpr::Cmp(a, _, b) => {
                a.collect_referenced_tables(out);
                b.collect_referenced_tables(out);
            }
            SqlExpr::Not(a)
            | SqlExpr::IsNull(a, _)
            | SqlExpr::InList { expr: a, .. }
            | SqlExpr::TextCheck { col: a, .. }
            | SqlExpr::TextFn { arg: a, .. } => {
                a.collect_referenced_tables(out);
            }
            SqlExpr::InSubquery { expr, select, .. } => {
                expr.collect_referenced_tables(out);
                select.collect_referenced_tables(out);
            }
            SqlExpr::Between { expr, lo, hi, .. } => {
                expr.collect_referenced_tables(out);
                lo.collect_referenced_tables(out);
                hi.collect_referenced_tables(out);
            }
            SqlExpr::Coalesce(args) | SqlExpr::Add(args) => {
                for a in args {
                    a.collect_referenced_tables(out);
                }
            }
            SqlExpr::Case { whens, else_expr } => {
                for (w, t) in whens {
                    w.collect_referenced_tables(out);
                    t.collect_referenced_tables(out);
                }
                if let Some(e) = else_expr {
                    e.collect_referenced_tables(out);
                }
            }
            SqlExpr::Exists(sel) | SqlExpr::ScalarSubquery(sel) => {
                sel.collect_referenced_tables(out);
            }
            SqlExpr::Strftime { base, shift, .. } => {
                base.collect_referenced_tables(out);
                if let Some(sh) = shift {
                    sh.collect_referenced_tables(out);
                }
            }
            _ => {}
        }
    }
}

fn collect_select_expr_cols(
    expr: &SqlExpr,
    default_table: Option<&str>,
    alias_to_table: &BTreeMap<String, String>,
    out: &mut BTreeMap<String, BTreeSet<String>>,
) {
    match expr {
        SqlExpr::And(a, b) | SqlExpr::Or(a, b) | SqlExpr::Is(a, b, _) | SqlExpr::Cmp(a, _, b) => {
            collect_select_expr_cols(a, default_table, alias_to_table, out);
            collect_select_expr_cols(b, default_table, alias_to_table, out);
        }
        SqlExpr::Not(a)
        | SqlExpr::IsNull(a, _)
        | SqlExpr::InList { expr: a, .. }
        | SqlExpr::InSubquery { expr: a, .. }
        | SqlExpr::TextCheck { col: a, .. }
        | SqlExpr::TextFn { arg: a, .. } => {
            collect_select_expr_cols(a, default_table, alias_to_table, out);
        }
        SqlExpr::Between { expr, lo, hi, .. } => {
            collect_select_expr_cols(expr, default_table, alias_to_table, out);
            collect_select_expr_cols(lo, default_table, alias_to_table, out);
            collect_select_expr_cols(hi, default_table, alias_to_table, out);
        }
        SqlExpr::Coalesce(args) | SqlExpr::Add(args) => {
            for a in args {
                collect_select_expr_cols(a, default_table, alias_to_table, out);
            }
        }
        SqlExpr::Case { whens, else_expr } => {
            for (w, t) in whens {
                collect_select_expr_cols(w, default_table, alias_to_table, out);
                collect_select_expr_cols(t, default_table, alias_to_table, out);
            }
            if let Some(e) = else_expr {
                collect_select_expr_cols(e, default_table, alias_to_table, out);
            }
        }
        SqlExpr::Exists(sel) | SqlExpr::ScalarSubquery(sel) => {
            sel.collect_table_cols(out);
        }
        SqlExpr::Strftime { base, shift, .. } => {
            collect_select_expr_cols(base, default_table, alias_to_table, out);
            if let Some(sh) = shift {
                collect_select_expr_cols(sh, default_table, alias_to_table, out);
            }
        }
        SqlExpr::Col { qual: None, name } => {
            if let Some(t) = default_table {
                out.entry(t.to_string())
                    .or_default()
                    .insert(name.to_ascii_lowercase());
            }
        }
        SqlExpr::Col {
            qual: Some(q),
            name,
        } => {
            if let Some(t) = alias_to_table.get(&q.to_ascii_lowercase()) {
                out.entry(t.clone())
                    .or_default()
                    .insert(name.to_ascii_lowercase());
            }
        }
        _ => {}
    }
}

#[derive(Clone, Debug)]
enum SqlViewProj {
    /// `SELECT *` or `SELECT alias.*`.
    Star(Option<String>),
    /// `SELECT e1 [AS a1], e2 [AS a2], ...`.
    Exprs(Vec<(SqlExpr, Option<String>)>),
}

#[derive(Clone, Debug)]
struct SqlViewSelect {
    proj: SqlViewProj,
    from: Vec<SqlFromItem>,
    filter: Option<Box<SqlExpr>>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SqlSetOp {
    Union,
    Intersect,
    Except,
}

#[derive(Clone, Debug)]
enum SqlViewQuery {
    Select(SqlViewSelect),
    SetOp {
        op: SqlSetOp,
        lhs: Box<SqlViewQuery>,
        rhs: Box<SqlViewQuery>,
    },
}

impl SqlViewQuery {
    fn collect_referenced_tables(&self, out: &mut BTreeSet<String>) {
        match self {
            SqlViewQuery::Select(vs) => {
                let dummy = SqlSelect {
                    proj: SqlSelectProj::Any,
                    from: vs.from.clone(),
                    filter: vs.filter.clone(),
                    order_by: None,
                    limit: None,
                };
                dummy.collect_referenced_tables(out);
                if let SqlViewProj::Exprs(es) = &vs.proj {
                    for (e, _) in es {
                        e.collect_referenced_tables(out);
                    }
                }
            }
            SqlViewQuery::SetOp { lhs, rhs, .. } => {
                lhs.collect_referenced_tables(out);
                rhs.collect_referenced_tables(out);
            }
        }
    }

    fn collect_table_cols(&self, out: &mut BTreeMap<String, BTreeSet<String>>) {
        match self {
            SqlViewQuery::Select(vs) => {
                let dummy = SqlSelect {
                    proj: SqlSelectProj::Any,
                    from: vs.from.clone(),
                    filter: vs.filter.clone(),
                    order_by: None,
                    limit: None,
                };
                dummy.collect_table_cols(out);
                if let SqlViewProj::Exprs(es) = &vs.proj {
                    let mut alias_to_table: BTreeMap<String, String> = BTreeMap::new();
                    for item in &vs.from {
                        if let SqlFromSource::Table(table) = &item.source {
                            let tkey = table.to_ascii_lowercase();
                            alias_to_table.insert(tkey.clone(), tkey.clone());
                            if let Some(a) = &item.alias {
                                alias_to_table.insert(a.to_ascii_lowercase(), tkey);
                            }
                        }
                    }
                    let default_table = if vs.from.len() == 1 {
                        match &vs.from[0].source {
                            SqlFromSource::Table(t) => Some(t.to_ascii_lowercase()),
                            _ => None,
                        }
                    } else {
                        None
                    };
                    for (e, _) in es {
                        collect_select_expr_cols(e, default_table.as_deref(), &alias_to_table, out);
                    }
                }
            }
            SqlViewQuery::SetOp { lhs, rhs, .. } => {
                lhs.collect_table_cols(out);
                rhs.collect_table_cols(out);
            }
        }
    }
}

fn rename_col_in_expr(expr: &mut SqlExpr, old_col: &str, new_col: &str) {
    match expr {
        SqlExpr::And(a, b) | SqlExpr::Or(a, b) | SqlExpr::Is(a, b, _) | SqlExpr::Cmp(a, _, b) => {
            rename_col_in_expr(a, old_col, new_col);
            rename_col_in_expr(b, old_col, new_col);
        }
        SqlExpr::Not(a)
        | SqlExpr::IsNull(a, _)
        | SqlExpr::InList { expr: a, .. }
        | SqlExpr::InSubquery { expr: a, .. }
        | SqlExpr::TextCheck { col: a, .. }
        | SqlExpr::TextFn { arg: a, .. } => {
            rename_col_in_expr(a, old_col, new_col);
        }
        SqlExpr::Between { expr, lo, hi, .. } => {
            rename_col_in_expr(expr, old_col, new_col);
            rename_col_in_expr(lo, old_col, new_col);
            rename_col_in_expr(hi, old_col, new_col);
        }
        SqlExpr::Coalesce(args) | SqlExpr::Add(args) => {
            for a in args {
                rename_col_in_expr(a, old_col, new_col);
            }
        }
        SqlExpr::Case { whens, else_expr } => {
            for (w, t) in whens {
                rename_col_in_expr(w, old_col, new_col);
                rename_col_in_expr(t, old_col, new_col);
            }
            if let Some(e) = else_expr {
                rename_col_in_expr(e, old_col, new_col);
            }
        }
        SqlExpr::Strftime { base, shift, .. } => {
            rename_col_in_expr(base, old_col, new_col);
            if let Some(sh) = shift {
                rename_col_in_expr(sh, old_col, new_col);
            }
        }
        SqlExpr::Col { qual: None, name } if name.eq_ignore_ascii_case(old_col) => {
            *name = new_col.to_string();
        }
        _ => {}
    }
}

#[derive(Clone, Debug)]
struct ParsedView {
    name: String,
    col_names: Vec<String>,
    query: SqlViewQuery,
    place: Place,
    sql: String,
}

struct ParsedSchema {
    tables: Vec<ParsedTable>,
    unique_indexes: Vec<ParsedUniqueIndex>,
    triggers: Vec<ParsedTrigger>,
    views: Vec<ParsedView>,
}

#[derive(Clone, Debug)]
struct ParsedDomain {
    base: BaseColKind,
    enum_vals: Option<Vec<String>>,
    not_null: bool,
    default_val: Option<SqlDefault>,
    checks: Vec<ParsedCheck>,
}

struct Parser<'a> {
    file: &'a str,
    src: &'a str,
    toks: Vec<Spanned>,
    pos: usize,
    furthest_pos: usize,
    temporal: bool,
    anon_param_counter: usize,
    /// Postgres `CREATE TYPE name AS ENUM (...)` definitions keyed by lowercase type name (N29).
    enum_types: BTreeMap<String, Vec<String>>,
    domain_types: BTreeMap<String, ParsedDomain>,
    top_skipped: Vec<SqlSkipped>,
    top_ignored: Vec<SqlSkipped>,
    /// In static mode, each trigger skipped so far: its name, its table, and
    /// the place of its entry in `top_skipped`, so a later `DROP TRIGGER`
    /// takes the entry back.
    static_triggers: Vec<(String, Option<String>, Place)>,
    /// Nesting plus `AND`, `OR`, and `NOT` links on the path being parsed,
    /// bounded by `parse::MAX_HEIGHT` so later passes cannot overflow the
    /// stack.
    height: usize,
    /// Whether the last expression stopped at that bound.
    too_tall: bool,
}

impl<'a> Parser<'a> {
    fn bump(&mut self) {
        self.pos += 1;
        if self.pos > self.furthest_pos {
            self.furthest_pos = self.pos;
        }
    }

    fn reset_furthest(&mut self) {
        self.furthest_pos = self.pos;
        self.too_tall = false;
    }

    fn stop_detail(&self, from: usize) -> String {
        if self.too_tall {
            return format!(
                "taller than the maximum height of {}: nesting plus chained AND, OR, NOT",
                crate::parse::MAX_HEIGHT
            );
        }
        let idx = self.furthest_pos.max(from);
        match self.toks.get(idx) {
            Some(t) => {
                let text = match &t.tok {
                    Tok::Word(w) => w.clone(),
                    Tok::Str(s) => format!("'{s}'"),
                    Tok::Num(n) => n.to_string(),
                    Tok::Sym(s) => s.clone(),
                };
                format!(
                    "stopped at {}:{}:{} near `{text}`",
                    self.file, t.line, t.col
                )
            }
            None => "stopped at end of input".to_string(),
        }
    }

    fn peek(&self) -> Option<&Spanned> {
        self.toks.get(self.pos)
    }

    fn peek_at(&self, offset: usize) -> Option<&Spanned> {
        self.toks.get(self.pos + offset)
    }

    fn is_kw(&self, kw: &str) -> bool {
        matches!(self.peek(), Some(Spanned { tok: Tok::Word(w), .. }) if w.eq_ignore_ascii_case(kw))
    }

    fn is_sym(&self, s: &str) -> bool {
        matches!(self.peek(), Some(Spanned { tok: Tok::Sym(x), .. }) if x == s)
    }

    fn eat_kw(&mut self, kw: &str) -> bool {
        if self.is_kw(kw) {
            self.bump();
            true
        } else {
            false
        }
    }

    fn eat_sym(&mut self, s: &str) -> bool {
        if self.is_sym(s) {
            self.bump();
            true
        } else {
            false
        }
    }

    fn place_at(&self, idx: usize) -> Place {
        match self.toks.get(idx).or_else(|| self.toks.last()) {
            Some(t) => Place::new(self.file, t.line, t.col),
            None => Place::new(self.file, 1, 1),
        }
    }

    fn place(&self) -> Place {
        self.place_at(self.pos)
    }

    fn slice_sql(&self, start_tok: usize, end_tok: usize) -> String {
        if start_tok >= end_tok || start_tok >= self.toks.len() {
            return String::new();
        }
        let end_idx = (end_tok - 1).min(self.toks.len() - 1);
        let a = self.toks[start_tok].start;
        let b = self.toks[end_idx].end;
        compact_sql(&self.src[a..b])
    }

    fn err(&self, msg: impl Into<String>) -> Error {
        Error::with_fix(
            "als.syntax",
            msg,
            "provide standard SQL CREATE TABLE statements",
        )
        .at(self.place())
    }

    fn word(&mut self) -> Result<String, Error> {
        match self.peek().cloned() {
            Some(Spanned {
                tok: Tok::Word(w), ..
            }) => {
                self.bump();
                Ok(w)
            }
            _ => Err(self.err("expected an identifier in SQL")),
        }
    }

    fn table_name(&mut self) -> Result<String, Error> {
        let mut name = self.word()?;
        while self.eat_sym(".") {
            name = self.word()?;
        }
        Ok(name)
    }

    fn skip_parens(&mut self) {
        if !self.eat_sym("(") {
            return;
        }
        let mut depth = 1usize;
        while self.pos < self.toks.len() && depth > 0 {
            if self.is_sym("(") {
                depth += 1;
            } else if self.is_sym(")") {
                depth -= 1;
            }
            self.pos += 1;
        }
    }

    fn col_list(&mut self) -> Result<Vec<String>, Error> {
        if !self.eat_sym("(") {
            return Err(self.err("expected `(` before column list"));
        }
        let mut cols = Vec::new();
        while !self.is_sym(")") && self.pos < self.toks.len() {
            cols.push(self.word()?);
            if !self.eat_sym(",") {
                break;
            }
        }
        if !self.eat_sym(")") {
            return Err(self.err("expected `)` after column list"));
        }
        Ok(cols)
    }

    fn parse_expr(&mut self) -> Option<SqlExpr> {
        // The links of this expression's chains end with it.
        let height = self.height;
        let out = self.parse_or();
        self.height = height;
        out
    }

    /// One more level under the expression being parsed; `None` once the
    /// tree would be taller than `parse::MAX_HEIGHT`.
    fn deeper(&mut self) -> Option<()> {
        self.height += 1;
        if self.height > crate::parse::MAX_HEIGHT {
            self.too_tall = true;
            return None;
        }
        Some(())
    }

    fn parse_or(&mut self) -> Option<SqlExpr> {
        let mut lhs = self.parse_and()?;
        while self.eat_kw("OR") {
            self.deeper()?;
            let rhs = self.parse_and()?;
            lhs = SqlExpr::Or(Box::new(lhs), Box::new(rhs));
        }
        Some(lhs)
    }

    fn parse_and(&mut self) -> Option<SqlExpr> {
        let mut lhs = self.parse_not()?;
        while self.eat_kw("AND") {
            self.deeper()?;
            let rhs = self.parse_not()?;
            lhs = SqlExpr::And(Box::new(lhs), Box::new(rhs));
        }
        Some(lhs)
    }

    fn parse_not(&mut self) -> Option<SqlExpr> {
        if self.eat_kw("NOT") {
            self.deeper()?;
            return Some(SqlExpr::Not(Box::new(self.parse_not()?)));
        }
        self.parse_cmp()
    }

    fn parse_cmp(&mut self) -> Option<SqlExpr> {
        let lhs = self.parse_add()?;
        if self.eat_kw("IS") {
            let negated = self.eat_kw("NOT");
            if self.eat_kw("NULL") {
                return Some(SqlExpr::IsNull(Box::new(lhs), !negated));
            }
            let rhs = self.parse_add()?;
            return Some(SqlExpr::Is(Box::new(lhs), Box::new(rhs), !negated));
        }
        let not_prefix = if self.is_kw("NOT")
            && matches!(
                self.peek_at(1),
                Some(Spanned { tok: Tok::Word(w), .. })
                    if w.eq_ignore_ascii_case("IN")
                        || w.eq_ignore_ascii_case("BETWEEN")
                        || w.eq_ignore_ascii_case("GLOB")
                        || w.eq_ignore_ascii_case("LIKE")
            ) {
            self.bump();
            true
        } else {
            false
        };
        if self.eat_kw("GLOB") {
            let SqlLit::Str(pat) = self.parse_lit()? else {
                return None;
            };
            return Some(SqlExpr::TextCheck {
                col: Box::new(lhs),
                kind: SqlTextCheckKind::Glob(pat),
                negated: not_prefix,
            });
        }
        if self.eat_kw("LIKE") {
            let SqlLit::Str(pat) = self.parse_lit()? else {
                return None;
            };
            return Some(SqlExpr::TextCheck {
                col: Box::new(lhs),
                kind: SqlTextCheckKind::Like(pat),
                negated: not_prefix,
            });
        }
        if self.eat_kw("IN") {
            if !self.eat_sym("(") {
                return None;
            }
            if self.eat_kw("SELECT") {
                let select = self.parse_select(false)?;
                if !self.eat_sym(")") {
                    return None;
                }
                return Some(SqlExpr::InSubquery {
                    expr: Box::new(lhs),
                    select: Box::new(select),
                    negated: not_prefix,
                });
            }
            let mut list = Vec::new();
            while !self.is_sym(")") && self.pos < self.toks.len() {
                list.push(self.parse_lit()?);
                if !self.eat_sym(",") {
                    break;
                }
            }
            if !self.eat_sym(")") || list.is_empty() {
                return None;
            }
            return Some(SqlExpr::InList {
                expr: Box::new(lhs),
                list,
                negated: not_prefix,
            });
        }
        if self.eat_kw("BETWEEN") {
            let lo = self.parse_add()?;
            if !self.eat_kw("AND") {
                return None;
            }
            let hi = self.parse_add()?;
            // W26: fold `length(col) BETWEEN a AND b` / `length(trim(col)) BETWEEN a AND b`.
            if let (
                SqlExpr::TextFn {
                    func: f @ (TextFnKind::Length | TextFnKind::LengthTrim),
                    arg,
                },
                SqlExpr::Lit(SqlLit::Num(a)),
                SqlExpr::Lit(SqlLit::Num(b)),
            ) = (&lhs, &lo, &hi)
            {
                return Some(SqlExpr::TextCheck {
                    col: arg.clone(),
                    kind: SqlTextCheckKind::LengthBetween {
                        trimmed: *f == TextFnKind::LengthTrim,
                        lo: *a,
                        hi: *b,
                    },
                    negated: not_prefix,
                });
            }
            // W28: fold `substr(col, start[, len]) BETWEEN 'lo' AND 'hi'`.
            if let (
                SqlExpr::TextFn {
                    func: TextFnKind::Substr { start, len },
                    arg,
                },
                SqlExpr::Lit(SqlLit::Str(a)),
                SqlExpr::Lit(SqlLit::Str(b)),
            ) = (&lhs, &lo, &hi)
            {
                return Some(SqlExpr::TextCheck {
                    col: arg.clone(),
                    kind: SqlTextCheckKind::SubstrBetween {
                        start: *start,
                        len: *len,
                        lo: a.clone(),
                        hi: b.clone(),
                    },
                    negated: not_prefix,
                });
            }
            return Some(SqlExpr::Between {
                expr: Box::new(lhs),
                lo: Box::new(lo),
                hi: Box::new(hi),
                negated: not_prefix,
            });
        }
        if not_prefix {
            return None;
        }
        let op = match self.peek().cloned() {
            Some(Spanned {
                tok: Tok::Sym(s), ..
            }) if matches!(s.as_str(), "=" | "!=" | "<>" | "<" | "<=" | ">" | ">=") => {
                self.bump();
                s
            }
            _ => return Some(lhs),
        };
        // N29: Postgres `pg_dump` rewrites `col IN ('a', 'b')` as
        // `col = ANY ((ARRAY['a'::character varying, 'b'::character varying])::text[])`.
        if matches!(op.as_str(), "=" | "!=" | "<>") && self.eat_kw("ANY") {
            let mut open_parens = 0usize;
            while self.eat_sym("(") {
                open_parens += 1;
            }
            if open_parens == 0 || !self.eat_kw("ARRAY") || !self.eat_sym("[") {
                return None;
            }
            let mut list = Vec::new();
            while !self.is_sym("]") && self.pos < self.toks.len() {
                list.push(self.parse_lit()?);
                if !self.eat_sym(",") {
                    break;
                }
            }
            if !self.eat_sym("]") || list.is_empty() {
                return None;
            }
            self.skip_pg_type_cast();
            while open_parens > 0 {
                if !self.eat_sym(")") {
                    return None;
                }
                open_parens -= 1;
                self.skip_pg_type_cast();
            }
            return Some(SqlExpr::InList {
                expr: Box::new(lhs),
                list,
                negated: op != "=",
            });
        }
        let rhs = self.parse_add()?;
        // W26: fold `length(col) OP N`, `N OP length(col)`, `col = lower(col)`,
        // `col = upper(col)`, and `col = trim(col)` into `SqlExpr::TextCheck`.
        if let Some(folded) = fold_text_check_cmp(&lhs, &op, &rhs) {
            return Some(folded);
        }
        Some(SqlExpr::Cmp(Box::new(lhs), op, Box::new(rhs)))
    }

    fn parse_add(&mut self) -> Option<SqlExpr> {
        let first = self.parse_primary()?;
        if !self.is_sym("+") && !self.is_sym("-") {
            return Some(first);
        }
        let mut terms = vec![first];
        loop {
            if self.eat_sym("+") {
                terms.push(self.parse_primary()?);
            } else if self.is_sym("-") {
                // B61: support `col - N` as `col + (-N)`.
                let saved = self.pos;
                self.bump();
                if let Some(SqlExpr::Lit(SqlLit::Num(n))) = self.parse_primary()
                    && let Some(neg) = n.checked_neg()
                {
                    terms.push(SqlExpr::Lit(SqlLit::Num(neg)));
                } else {
                    self.pos = saved;
                    break;
                }
            } else {
                break;
            }
        }
        if terms.len() == 1 {
            return terms.pop();
        }
        Some(SqlExpr::Add(terms))
    }

    /// Consumes trailing Postgres type casts `::[schema.]type[(...)][[]]` (N29).
    fn skip_pg_type_cast(&mut self) {
        while self.eat_sym("::") {
            if self.word().is_err() {
                break;
            }
            while self.eat_sym(".") {
                if self.word().is_err() {
                    break;
                }
            }
            while self.eat_kw("PRECISION")
                || self.eat_kw("VARYING")
                || self.eat_kw("WITH")
                || self.eat_kw("WITHOUT")
                || self.eat_kw("TIME")
                || self.eat_kw("ZONE")
            {}
            if self.is_sym("(") {
                self.skip_parens();
            }
            while self.eat_kw("WITH")
                || self.eat_kw("WITHOUT")
                || self.eat_kw("TIME")
                || self.eat_kw("ZONE")
            {}
            while self.is_sym("[")
                && matches!(self.peek_at(1), Some(Spanned { tok: Tok::Sym(s), .. }) if s == "]")
            {
                self.bump();
                self.bump();
            }
        }
    }

    fn parse_lit(&mut self) -> Option<SqlLit> {
        let lit = match self.peek().cloned()? {
            Spanned {
                tok: Tok::Num(n), ..
            } => {
                self.bump();
                SqlLit::Num(n)
            }
            Spanned {
                tok: Tok::Str(s), ..
            } => {
                self.bump();
                SqlLit::Str(s)
            }
            Spanned {
                tok: Tok::Word(w), ..
            } if w.eq_ignore_ascii_case("TRUE") => {
                self.bump();
                SqlLit::Bool(true)
            }
            Spanned {
                tok: Tok::Word(w), ..
            } if w.eq_ignore_ascii_case("FALSE") => {
                self.bump();
                SqlLit::Bool(false)
            }
            Spanned {
                tok: Tok::Word(w), ..
            } if w.eq_ignore_ascii_case("NULL") => {
                self.bump();
                SqlLit::Null
            }
            _ => return None,
        };
        self.skip_pg_type_cast();
        Some(lit)
    }

    fn is_clause_kw(&self) -> bool {
        let Some(Spanned {
            tok: Tok::Word(w), ..
        }) = self.peek()
        else {
            return false;
        };
        matches!(
            w.to_ascii_uppercase().as_str(),
            "FROM"
                | "WHERE"
                | "JOIN"
                | "INNER"
                | "LEFT"
                | "RIGHT"
                | "FULL"
                | "CROSS"
                | "OUTER"
                | "ON"
                | "ORDER"
                | "GROUP"
                | "HAVING"
                | "LIMIT"
                | "UNION"
                | "EXCEPT"
                | "INTERSECT"
                | "AND"
                | "OR"
                | "END"
                | "THEN"
                | "ELSE"
                | "WHEN"
                | "BEGIN"
        )
    }

    fn parse_alias_opt(&mut self) -> Option<String> {
        if self.eat_kw("AS") {
            return self.word().ok();
        }
        if !self.is_clause_kw()
            && matches!(
                self.peek(),
                Some(Spanned {
                    tok: Tok::Word(_),
                    ..
                })
            )
        {
            return self.word().ok();
        }
        None
    }

    /// Parses the body of a `SELECT ...` after `SELECT` has already been consumed.
    fn parse_select(&mut self, for_exists: bool) -> Option<SqlSelect> {
        let proj = if for_exists {
            let mut paren_depth = 0usize;
            while self.pos < self.toks.len() {
                if paren_depth == 0 && (self.is_kw("FROM") || self.is_sym(")")) {
                    break;
                }
                if self.is_sym("(") {
                    paren_depth += 1;
                } else if self.is_sym(")") {
                    paren_depth = paren_depth.saturating_sub(1);
                }
                self.bump();
            }
            SqlSelectProj::Any
        } else if (self.is_kw("MIN") || self.is_kw("MAX"))
            && matches!(self.peek_at(1), Some(Spanned { tok: Tok::Sym(s), .. }) if s == "(")
        {
            let func = if self.eat_kw("MIN") {
                SqlAggFunc::Min
            } else {
                let _ = self.eat_kw("MAX");
                SqlAggFunc::Max
            };
            let _ = self.eat_sym("(");
            let inner = self.parse_expr()?;
            if !self.eat_sym(")") {
                return None;
            }
            SqlSelectProj::Agg {
                func,
                expr: Box::new(inner),
            }
        } else {
            let e = self.parse_expr()?;
            SqlSelectProj::Expr(Box::new(e))
        };

        if !self.eat_kw("FROM") {
            return None;
        }
        let first_item = self.parse_from_item(None)?;
        let mut from = vec![first_item];

        loop {
            if self.eat_sym(",") {
                from.push(self.parse_from_item(None)?);
                continue;
            }
            let is_join = self.eat_kw("JOIN")
                || ((self.eat_kw("INNER") || self.eat_kw("CROSS")) && self.eat_kw("JOIN"));
            if is_join {
                let mut item = self.parse_from_item(None)?;
                if self.eat_kw("ON") {
                    item.on = Some(self.parse_expr()?);
                }
                from.push(item);
                continue;
            }
            break;
        }

        let filter = if self.eat_kw("WHERE") {
            Some(Box::new(self.parse_expr()?))
        } else {
            None
        };

        let order_by = if self.eat_kw("ORDER") {
            if !self.eat_kw("BY") {
                return None;
            }
            let ord_expr = self.parse_add()?;
            let desc = if self.eat_kw("DESC") {
                true
            } else {
                let _ = self.eat_kw("ASC");
                false
            };
            Some((Box::new(ord_expr), desc))
        } else {
            None
        };

        let limit = if self.eat_kw("LIMIT") {
            match self.parse_lit()? {
                SqlLit::Num(n) => Some(n),
                _ => return None,
            }
        } else {
            None
        };

        Some(SqlSelect {
            proj,
            from,
            filter,
            order_by,
            limit,
        })
    }

    /// Parses one `FROM` item: either a table name or a derived table
    /// `(SELECT expr [AS col], ... FROM ... [WHERE ...]) [AS] alias` (N18).
    fn parse_from_item(&mut self, on: Option<SqlExpr>) -> Option<SqlFromItem> {
        if self.eat_sym("(") {
            if !self.eat_kw("SELECT") {
                return None;
            }
            let mut cols = Vec::new();
            loop {
                let expr = self.parse_expr()?;
                let alias = if self.eat_kw("AS")
                    || (!self.is_clause_kw()
                        && !self.is_sym(",")
                        && !self.is_sym(")")
                        && !self.is_kw("FROM")
                        && matches!(
                            self.peek(),
                            Some(Spanned {
                                tok: Tok::Word(_),
                                ..
                            })
                        )) {
                    self.word().ok()?
                } else if let SqlExpr::Col { name, .. } = &expr {
                    name.clone()
                } else {
                    format!("col{}", cols.len() + 1)
                };
                cols.push((expr, alias));
                if !self.eat_sym(",") {
                    break;
                }
            }
            if !self.eat_kw("FROM") {
                return None;
            }
            let mut from = vec![self.parse_from_item(None)?];
            loop {
                if self.eat_sym(",") {
                    from.push(self.parse_from_item(None)?);
                    continue;
                }
                let is_join = self.eat_kw("JOIN")
                    || ((self.eat_kw("INNER") || self.eat_kw("CROSS")) && self.eat_kw("JOIN"));
                if is_join {
                    let mut item = self.parse_from_item(None)?;
                    if self.eat_kw("ON") {
                        item.on = Some(self.parse_expr()?);
                    }
                    from.push(item);
                    continue;
                }
                break;
            }
            let filter = if self.eat_kw("WHERE") {
                Some(Box::new(self.parse_expr()?))
            } else {
                None
            };
            let order_by = if self.eat_kw("ORDER") {
                if !self.eat_kw("BY") {
                    return None;
                }
                let ord_expr = self.parse_add()?;
                let desc = if self.eat_kw("DESC") {
                    true
                } else {
                    let _ = self.eat_kw("ASC");
                    false
                };
                Some((Box::new(ord_expr), desc))
            } else {
                None
            };
            let limit = if self.eat_kw("LIMIT") {
                match self.parse_lit()? {
                    SqlLit::Num(n) => Some(n),
                    _ => return None,
                }
            } else {
                None
            };
            if !self.eat_sym(")") {
                return None;
            }
            let alias = self.parse_alias_opt();
            let select = SqlSelect {
                proj: SqlSelectProj::Any,
                from,
                filter,
                order_by,
                limit,
            };
            return Some(SqlFromItem {
                source: SqlFromSource::Subquery {
                    select: Box::new(select),
                    cols,
                },
                alias,
                on,
            });
        }
        let table = self.table_name().ok()?;
        let alias = self.parse_alias_opt();
        Some(SqlFromItem {
            source: SqlFromSource::Table(table),
            alias,
            on,
        })
    }

    fn parse_primary(&mut self) -> Option<SqlExpr> {
        let height = self.height;
        let expr = self.deeper().and_then(|()| self.parse_primary_inner());
        self.height = height;
        let expr = expr?;
        self.skip_pg_type_cast();
        Some(expr)
    }

    fn parse_primary_inner(&mut self) -> Option<SqlExpr> {
        if self.eat_kw("EXISTS") {
            if !self.eat_sym("(") || !self.eat_kw("SELECT") {
                return None;
            }
            let sel = self.parse_select(true)?;
            if !self.eat_sym(")") {
                return None;
            }
            return Some(SqlExpr::Exists(Box::new(sel)));
        }
        if self.eat_kw("CASE") {
            let subject = if !self.is_kw("WHEN") {
                Some(self.parse_add()?)
            } else {
                None
            };
            let mut whens = Vec::new();
            while self.eat_kw("WHEN") {
                let cond = if let Some(subj) = &subject {
                    let val = self.parse_add()?;
                    SqlExpr::Cmp(Box::new(subj.clone()), "=".to_string(), Box::new(val))
                } else {
                    self.parse_expr()?
                };
                if !self.eat_kw("THEN") {
                    return None;
                }
                let then_expr = self.parse_expr()?;
                whens.push((cond, then_expr));
            }
            if whens.is_empty() {
                return None;
            }
            let else_expr = if self.eat_kw("ELSE") {
                Some(Box::new(self.parse_expr()?))
            } else {
                None
            };
            if !self.eat_kw("END") {
                return None;
            }
            return Some(SqlExpr::Case { whens, else_expr });
        }
        if self.eat_sym("(") {
            if self.eat_kw("SELECT") {
                let sel = self.parse_select(false)?;
                if !self.eat_sym(")") {
                    return None;
                }
                return Some(SqlExpr::ScalarSubquery(Box::new(sel)));
            }
            let inner = self.parse_expr()?;
            if !self.eat_sym(")") {
                return None;
            }
            return Some(inner);
        }
        if let Some(lit) = self.parse_lit() {
            return Some(SqlExpr::Lit(lit));
        }
        // B44: query parameters (`:name`, `$name`, `$1`, `?1`, `?`).
        if self.eat_sym(":") {
            if let Ok(name) = self.word() {
                return Some(SqlExpr::Param(name));
            }
            return None;
        }
        if self.eat_sym("$") {
            if let Ok(name) = self.word() {
                return Some(SqlExpr::Param(name));
            }
            if let Some(Spanned {
                tok: Tok::Num(n), ..
            }) = self.peek().cloned()
            {
                self.bump();
                return Some(SqlExpr::Param(format!("p{n}")));
            }
            return None;
        }
        if self.eat_sym("?") {
            if let Some(Spanned {
                tok: Tok::Num(n), ..
            }) = self.peek().cloned()
            {
                self.bump();
                return Some(SqlExpr::Param(format!("p{n}")));
            }
            self.anon_param_counter += 1;
            return Some(SqlExpr::Param(format!("p{}", self.anon_param_counter)));
        }
        match self.peek().cloned()? {
            Spanned {
                tok: Tok::Word(w), ..
            } => {
                // Reject SQL keywords that should not be mistaken for column names.
                let upper = w.to_ascii_uppercase();
                if matches!(
                    upper.as_str(),
                    "AND"
                        | "OR"
                        | "NOT"
                        | "IS"
                        | "IN"
                        | "BETWEEN"
                        | "CASE"
                        | "WHEN"
                        | "THEN"
                        | "ELSE"
                        | "END"
                        | "SELECT"
                        | "EXISTS"
                        | "GLOB"
                        | "LIKE"
                        | "REGEXP"
                        | "MATCH"
                ) {
                    return None;
                }
                // Supported scalar functions: IFNULL(a, b), COALESCE(a, b, ...),
                // STRFTIME(fmt, base, ...), and DATE(base, ...) (N30).
                if matches!(upper.as_str(), "STRFTIME" | "DATE")
                    && matches!(self.peek_at(1), Some(Spanned { tok: Tok::Sym(s), .. }) if s == "(")
                {
                    return self.parse_strftime_call(&upper);
                }
                if matches!(upper.as_str(), "IFNULL" | "COALESCE")
                    && matches!(self.peek_at(1), Some(Spanned { tok: Tok::Sym(s), .. }) if s == "(")
                {
                    self.bump();
                    let _ = self.eat_sym("(");
                    let mut args = Vec::new();
                    while !self.is_sym(")") && self.pos < self.toks.len() {
                        args.push(self.parse_expr()?);
                        if !self.eat_sym(",") {
                            break;
                        }
                    }
                    if !self.eat_sym(")") || args.len() < 2 {
                        return None;
                    }
                    if upper == "IFNULL" && args.len() != 2 {
                        return None;
                    }
                    return Some(SqlExpr::Coalesce(args));
                }
                // W26: simple text-shape functions `lower(col)`, `upper(col)`,
                // `trim(col)`, `length(col)`, `length(trim(col))`.
                if matches!(
                    upper.as_str(),
                    "LOWER" | "UPPER" | "TRIM" | "LENGTH" | "CHAR_LENGTH" | "CHARACTER_LENGTH"
                ) && matches!(self.peek_at(1), Some(Spanned { tok: Tok::Sym(s), .. }) if s == "(")
                {
                    self.bump();
                    let _ = self.eat_sym("(");
                    let inner = self.parse_expr()?;
                    if !self.eat_sym(")") {
                        return None;
                    }
                    let (func, arg) = match upper.as_str() {
                        "LOWER" => (TextFnKind::Lower, inner),
                        "UPPER" => (TextFnKind::Upper, inner),
                        "TRIM" => (TextFnKind::Trim, inner),
                        _ => match inner {
                            SqlExpr::TextFn {
                                func: TextFnKind::Trim,
                                arg,
                            } => (TextFnKind::LengthTrim, *arg),
                            other => (TextFnKind::Length, other),
                        },
                    };
                    return Some(SqlExpr::TextFn {
                        func,
                        arg: Box::new(arg),
                    });
                }
                // W28: `substr(col, start[, len])` / `substring(col, start[, len])`.
                if matches!(upper.as_str(), "SUBSTR" | "SUBSTRING")
                    && matches!(self.peek_at(1), Some(Spanned { tok: Tok::Sym(s), .. }) if s == "(")
                {
                    let saved = self.pos;
                    self.bump();
                    let _ = self.eat_sym("(");
                    if let Some(arg) = self.parse_expr()
                        && self.eat_sym(",")
                        && let Some(SqlLit::Num(start)) = self.parse_lit()
                    {
                        let len = if self.eat_sym(",") {
                            match self.parse_lit() {
                                Some(SqlLit::Num(l)) => Some(l),
                                _ => {
                                    self.pos = saved;
                                    return None;
                                }
                            }
                        } else {
                            None
                        };
                        if self.eat_sym(")") {
                            return Some(SqlExpr::TextFn {
                                func: TextFnKind::Substr { start, len },
                                arg: Box::new(arg),
                            });
                        }
                    }
                    self.pos = saved;
                    return None;
                }
                // Reject unsupported function calls before advancing
                // so `furthest_pos` points at the function name.
                if matches!(self.peek_at(1), Some(Spanned { tok: Tok::Sym(s), .. }) if s == "(") {
                    return None;
                }
                self.bump();
                if self.eat_sym(".") {
                    let col = match self.peek().cloned()? {
                        Spanned {
                            tok: Tok::Word(c), ..
                        } => {
                            self.bump();
                            c
                        }
                        _ => return None,
                    };
                    return Some(SqlExpr::Col {
                        qual: Some(w),
                        name: col,
                    });
                }
                Some(SqlExpr::Col {
                    qual: None,
                    name: w,
                })
            }
            _ => None,
        }
    }

    /// Parses one `||`-concatenated argument inside `strftime(...)` / `date(...)` (N30).
    fn parse_concat_parts(&mut self) -> Option<Vec<SqlExpr>> {
        let mut parts = vec![self.parse_add()?];
        while self.eat_sym("||") {
            parts.push(self.parse_add()?);
        }
        Some(parts)
    }

    /// Parses `strftime('%Y-%m', base [|| '-01'], ['unixepoch'], ['+N years' | '+' || expr || ' years'])`
    /// and `date(base, ...)` (N30).
    fn parse_strftime_call(&mut self, fn_upper: &str) -> Option<SqlExpr> {
        self.bump();
        if !self.eat_sym("(") {
            return None;
        }
        let format = if fn_upper == "STRFTIME" {
            match self.parse_lit()? {
                SqlLit::Str(s) if s.contains("%Y") || s.contains("%m") || s.contains("%d") => s,
                _ => return None,
            }
        } else {
            "%Y-%m-%d".to_string()
        };
        if fn_upper == "STRFTIME" && !self.eat_sym(",") {
            return None;
        }

        let base_parts = self.parse_concat_parts()?;
        let base = match base_parts.as_slice() {
            [single] => single.clone(),
            [col_expr, SqlExpr::Lit(SqlLit::Str(suf))] if suf.starts_with('-') => col_expr.clone(),
            _ => return None,
        };

        let mut unixepoch = false;
        let mut shift: Option<Box<SqlExpr>> = None;
        let mut shift_unit: Option<String> = None;
        while self.eat_sym(",") {
            let mod_parts = self.parse_concat_parts()?;
            match mod_parts.as_slice() {
                [SqlExpr::Lit(SqlLit::Str(m))] => {
                    let low = m.trim().to_ascii_lowercase();
                    if low == "unixepoch" {
                        unixepoch = true;
                    } else if matches!(
                        low.as_str(),
                        "start of month" | "start of year" | "start of day" | "utc" | "localtime"
                    ) {
                        // Formatting/calendar modifier compatible with monotone abstraction.
                    } else {
                        let (n, unit) = parse_date_shift_literal(&low)?;
                        shift = Some(Box::new(SqlExpr::Lit(SqlLit::Num(n))));
                        shift_unit = Some(unit);
                    }
                }
                [
                    SqlExpr::Lit(SqlLit::Str(sign)),
                    amt,
                    SqlExpr::Lit(SqlLit::Str(unit)),
                ] if sign.trim() == "+" && is_date_unit(unit) => {
                    shift = Some(Box::new(amt.clone()));
                    shift_unit = Some(normalize_date_unit(unit));
                }
                _ => return None,
            }
        }
        if !self.eat_sym(")") {
            return None;
        }
        Some(SqlExpr::Strftime {
            format,
            base: Box::new(base),
            unixepoch,
            shift,
            shift_unit,
        })
    }

    fn parse_check_paren(
        &mut self,
        check_start: usize,
        constraint_name: Option<String>,
    ) -> Result<ParsedCheck, SqlSkipped> {
        let place = self.place_at(check_start);
        if !self.is_sym("(") {
            let sql = self.slice_sql(check_start, self.pos.max(check_start + 1));
            return Err(SqlSkipped {
                place,
                sql,
                reason: "CHECK constraint is missing `(...)`".to_string(),
            });
        }
        let saved = self.pos;
        self.pos += 1;
        self.reset_furthest();
        if let Some(expr) = self.parse_expr()
            && self.eat_sym(")")
        {
            let sql = self.slice_sql(check_start, self.pos);
            return Ok(ParsedCheck {
                constraint_name,
                expr,
                place,
                sql,
            });
        }
        let detail = self.stop_detail(saved + 1);
        self.pos = saved;
        self.skip_parens();
        let sql = self.slice_sql(check_start, self.pos);
        Err(SqlSkipped {
            place,
            sql,
            reason: format!("unsupported CHECK expression ({detail})"),
        })
    }

    fn parse_fk_actions(&mut self) -> (FkDeleteAction, Option<String>) {
        let mut on_delete = FkDeleteAction::Restrict;
        let mut unsupported: Option<String> = None;
        while self.eat_kw("ON") {
            let is_delete = self.eat_kw("DELETE");
            let is_update = !is_delete && self.eat_kw("UPDATE");
            if !is_delete && !is_update {
                break;
            }
            let action = if self.eat_kw("CASCADE") {
                Some(FkDeleteAction::Cascade)
            } else if self.eat_kw("RESTRICT") {
                Some(FkDeleteAction::Restrict)
            } else if self.eat_kw("NO") {
                let _ = self.eat_kw("ACTION");
                Some(FkDeleteAction::Restrict)
            } else if self.eat_kw("SET") {
                if self.eat_kw("NULL") {
                    Some(FkDeleteAction::SetNull)
                } else {
                    let _ = self.eat_kw("DEFAULT");
                    None
                }
            } else {
                None
            };
            if is_delete {
                match action {
                    Some(a) => on_delete = a,
                    None => {
                        unsupported = Some(
                            "ON DELETE SET DEFAULT is not read: a delete of a referenced row \
                             is read as refused"
                                .to_string(),
                        )
                    }
                }
            }
        }
        (on_delete, unsupported)
    }

    /// Parses one column definition inside `CREATE TABLE (...)` or `ALTER TABLE ADD COLUMN ...`.
    fn parse_column_def(
        &mut self,
        checks: &mut Vec<ParsedCheck>,
        skipped: &mut Vec<SqlSkipped>,
        stop_at_semi: bool,
    ) -> Result<ParsedCol, Error> {
        let col_start = self.pos;
        let col_name = self.word()?;
        // N29: support schema-qualified types such as `public.order_status`
        // as well as multi-word Postgres types (`character varying(n)`,
        // `timestamp with time zone`, `double precision`).
        let mut raw_ty = self.word().unwrap_or_default();
        while self.eat_sym(".") {
            if let Ok(next_w) = self.word() {
                raw_ty = next_w;
            }
        }
        let ty = raw_ty.to_ascii_uppercase();
        if matches!(ty.as_str(), "DOUBLE" | "CHARACTER" | "TIMESTAMP" | "TIME")
            && (self.is_kw("PRECISION")
                || self.is_kw("VARYING")
                || self.is_kw("WITH")
                || self.is_kw("WITHOUT"))
        {
            while self.eat_kw("PRECISION")
                || self.eat_kw("VARYING")
                || self.eat_kw("WITH")
                || self.eat_kw("WITHOUT")
                || self.eat_kw("TIME")
                || self.eat_kw("ZONE")
            {}
        }
        if self.is_sym("(") {
            self.skip_parens();
        }
        // `timestamp(6) with time zone` places `with time zone` after `(6)`.
        if matches!(ty.as_str(), "TIMESTAMP" | "TIME") {
            while self.eat_kw("WITH")
                || self.eat_kw("WITHOUT")
                || self.eat_kw("TIME")
                || self.eat_kw("ZONE")
            {}
        }
        // Skip optional array brackets `[]` on Postgres array columns.
        while self.is_sym("[")
            && matches!(self.peek_at(1), Some(Spanned { tok: Tok::Sym(s), .. }) if s == "]")
        {
            self.bump();
            self.bump();
        }
        let domain_opt = self.domain_types.get(&raw_ty.to_ascii_lowercase()).cloned();
        let enum_vals_opt = domain_opt
            .as_ref()
            .and_then(|d| d.enum_vals.clone())
            .or_else(|| self.enum_types.get(&raw_ty.to_ascii_lowercase()).cloned());
        let base = if let Some(d) = &domain_opt {
            d.base.clone()
        } else if enum_vals_opt.is_some() {
            BaseColKind::Domain
        } else {
            match ty.as_str() {
                "INT" | "INTEGER" | "INT2" | "INT4" | "INT8" | "BIGINT" | "SMALLINT"
                | "TINYINT" | "SERIAL" | "BIGSERIAL" | "SMALLSERIAL" | "NUMERIC" | "DECIMAL"
                | "REAL" | "DOUBLE" => BaseColKind::Int,
                "TIMESTAMP" | "TIMESTAMPTZ" | "DATETIME" | "DATE" | "TIME" | "TIMETZ" => {
                    BaseColKind::Timestamp
                }
                "BOOL" | "BOOLEAN" => BaseColKind::Bool,
                _ => BaseColKind::Domain,
            }
        };
        if let Some(evals) = enum_vals_opt
            && !evals.is_empty()
        {
            let list = evals.into_iter().map(SqlLit::Str).collect();
            checks.push(ParsedCheck {
                constraint_name: None,
                expr: SqlExpr::InList {
                    expr: Box::new(SqlExpr::Col {
                        qual: None,
                        name: col_name.clone(),
                    }),
                    list,
                    negated: false,
                },
                place: self.place_at(col_start),
                sql: format!("{col_name} {raw_ty}"),
            });
        }

        let mut not_null = domain_opt.as_ref().is_some_and(|d| d.not_null);
        let mut unique = false;
        let mut primary_key = false;
        let mut inline_fk = None;
        let mut default_val = domain_opt.as_ref().and_then(|d| d.default_val.clone());
        if let Some(d) = &domain_opt {
            for chk in &d.checks {
                let mut cloned = chk.clone();
                rename_col_in_expr(&mut cloned.expr, "value", &col_name);
                checks.push(cloned);
            }
        }
        // A default that is not a literal: where it is written, and whether
        // it draws from a sequence.
        let mut dropped_default: Option<(usize, usize, bool)> = None;
        let mut pending_cname: Option<String> = None;
        while !self.is_sym(",")
            && !self.is_sym(")")
            && !(stop_at_semi && self.is_sym(";"))
            && self.pos < self.toks.len()
        {
            let clause_start = self.pos;
            if self.eat_kw("CONSTRAINT") {
                pending_cname = self.word().ok();
                continue;
            }
            if self.eat_kw("NOT") {
                if self.eat_kw("NULL") {
                    not_null = true;
                }
                pending_cname = None;
            } else if self.eat_kw("NULL") {
                not_null = false;
                pending_cname = None;
            } else if self.eat_kw("PRIMARY") {
                let _ = self.eat_kw("KEY");
                not_null = true;
                unique = true;
                primary_key = true;
                let _ = self.eat_kw("AUTOINCREMENT");
                pending_cname = None;
            } else if self.eat_kw("UNIQUE") {
                unique = true;
                pending_cname = None;
            } else if self.eat_kw("REFERENCES") {
                let target_table = self.table_name()?;
                let target_cols = if self.is_sym("(") {
                    self.col_list()?
                } else {
                    Vec::new()
                };
                let (on_delete, unread) = self.parse_fk_actions();
                let sql = self.slice_sql(clause_start, self.pos);
                // AGENTS.md law 20: the key is read, its action is not.
                if let Some(reason) = unread {
                    skipped.push(SqlSkipped {
                        place: self.place_at(clause_start),
                        sql: sql.clone(),
                        reason,
                    });
                }
                inline_fk = Some(ParsedFk {
                    constraint_name: pending_cname.take(),
                    cols: vec![col_name.clone()],
                    target_table,
                    target_cols,
                    on_delete,
                    place: self.place_at(clause_start),
                    sql,
                });
            } else if self.eat_kw("CHECK") {
                match self.parse_check_paren(clause_start, pending_cname.take()) {
                    Ok(c) => checks.push(c),
                    Err(s) => skipped.push(s),
                }
            } else if self.eat_kw("DEFAULT") {
                pending_cname = None;
                if self.is_sym("(") {
                    let saved = self.pos;
                    self.pos += 1;
                    let neg = self.eat_sym("-");
                    let inner = self.parse_default_atom(neg);
                    self.skip_pg_type_cast();
                    if inner.is_some() && self.eat_sym(")") {
                        self.skip_pg_type_cast();
                        default_val = inner;
                    } else {
                        self.pos = saved;
                        self.skip_parens();
                        self.skip_pg_type_cast();
                    }
                } else {
                    let neg = self.eat_sym("-");
                    if let Some(d) = self.parse_default_atom(neg) {
                        self.skip_pg_type_cast();
                        default_val = Some(d);
                    } else if self.pos < self.toks.len() {
                        // Skip function/expression default such as `nextval('seq'::regclass)` or `now()`.
                        let nextval = self.is_kw("NEXTVAL");
                        self.pos += 1;
                        while self.eat_sym(".") {
                            if self.pos < self.toks.len() {
                                self.pos += 1;
                            }
                        }
                        if self.is_sym("(") {
                            self.skip_parens();
                        }
                        self.skip_pg_type_cast();
                        dropped_default = Some((clause_start, self.pos, nextval));
                    }
                }
            } else if self.eat_kw("GENERATED") {
                let cname = pending_cname.take();
                let is_always = self.eat_kw("ALWAYS");
                let is_by_default = !is_always && self.eat_kw("BY") && self.eat_kw("DEFAULT");
                let has_as = (is_always || is_by_default) && self.eat_kw("AS");
                if has_as && self.eat_kw("IDENTITY") {
                    if self.is_sym("(") {
                        self.skip_parens();
                    }
                    not_null = true;
                } else if has_as && is_always && self.eat_sym("(") {
                    let parsed = self.parse_expr();
                    if let Some(expr) = parsed
                        && self.eat_sym(")")
                    {
                        let _ = self.eat_kw("STORED") || self.eat_kw("VIRTUAL");
                        checks.push(ParsedCheck {
                            constraint_name: cname,
                            expr: SqlExpr::Is(
                                Box::new(SqlExpr::Col {
                                    qual: None,
                                    name: col_name.clone(),
                                }),
                                Box::new(expr),
                                true,
                            ),
                            place: self.place_at(clause_start),
                            sql: self.slice_sql(clause_start, self.pos),
                        });
                    } else {
                        while !self.is_sym(",")
                            && !self.is_sym(")")
                            && !(stop_at_semi && self.is_sym(";"))
                            && self.pos < self.toks.len()
                        {
                            if self.is_sym("(") {
                                self.skip_parens();
                            } else {
                                self.pos += 1;
                            }
                        }
                        skipped.push(SqlSkipped {
                            place: self.place_at(clause_start),
                            sql: self.slice_sql(clause_start, self.pos),
                            reason: "GENERATED column expression is not read".to_string(),
                        });
                    }
                } else {
                    while !self.is_sym(",")
                        && !self.is_sym(")")
                        && !(stop_at_semi && self.is_sym(";"))
                        && self.pos < self.toks.len()
                    {
                        if self.is_sym("(") {
                            self.skip_parens();
                        } else {
                            self.pos += 1;
                        }
                    }
                    skipped.push(SqlSkipped {
                        place: self.place_at(clause_start),
                        sql: self.slice_sql(clause_start, self.pos),
                        reason: "GENERATED column expression is not read".to_string(),
                    });
                }
            } else if self.eat_kw("COLLATE") {
                let _ = self.word();
            } else if self.eat_kw("STORAGE") || self.eat_kw("COMPRESSION") {
                // Postgres: how a value is stored, not which values are allowed.
                let _ = self.word();
            } else if [
                "ASC",
                "DESC",
                "DEFERRABLE",
                "INITIALLY",
                "DEFERRED",
                "IMMEDIATE",
            ]
            .iter()
            .any(|k| self.is_kw(k))
            {
                self.pos += 1;
            } else {
                // AGENTS.md law 20: a clause not read is said, up to the
                // next clause that is.
                let start = self.pos;
                while !self.is_sym(",")
                    && !self.is_sym(")")
                    && !(stop_at_semi && self.is_sym(";"))
                    && self.pos < self.toks.len()
                    && (self.pos == start
                        || ![
                            "NOT",
                            "NULL",
                            "PRIMARY",
                            "UNIQUE",
                            "REFERENCES",
                            "CHECK",
                            "DEFAULT",
                            "GENERATED",
                            "COLLATE",
                            "CONSTRAINT",
                        ]
                        .iter()
                        .any(|k| self.is_kw(k)))
                {
                    if self.is_sym("(") {
                        self.skip_parens();
                    } else {
                        self.pos += 1;
                    }
                }
                skipped.push(SqlSkipped {
                    place: self.place_at(start),
                    sql: self.slice_sql(start, self.pos),
                    reason: "column clause is not read".to_string(),
                });
            }
        }
        // AGENTS.md law 20. A sequence on a primary key gives each new row a
        // fresh key, which is what `accepts` and `fuzz` do for one.
        if let Some((start, end, nextval)) = dropped_default
            && !(nextval && primary_key)
        {
            skipped.push(SqlSkipped {
                place: self.place_at(start),
                sql: self.slice_sql(start, end),
                reason: "DEFAULT that is not a literal is not read: an INSERT that leaves the \
                         column out gives it no value in accepts, fuzz, and audit"
                    .to_string(),
            });
        }
        Ok(ParsedCol {
            name: col_name,
            base,
            not_null,
            unique,
            primary_key,
            inline_fk,
            default_val,
        })
    }

    fn parse_table_foreign_key(
        &mut self,
        item_start: usize,
        cname: Option<String>,
        fks: &mut Vec<ParsedFk>,
        skipped: &mut Vec<SqlSkipped>,
    ) -> Result<(), Error> {
        let _ = self.eat_kw("KEY");
        let cols = self.col_list()?;
        if self.eat_kw("REFERENCES") {
            let target_table = self.table_name()?;
            let target_cols = if self.is_sym("(") {
                self.col_list()?
            } else {
                Vec::new()
            };
            let (on_delete, unread) = self.parse_fk_actions();
            self.skip_item_tail();
            let sql = self.slice_sql(item_start, self.pos);
            if let Some(reason) = unread {
                skipped.push(SqlSkipped {
                    place: self.place_at(item_start),
                    sql: sql.clone(),
                    reason,
                });
            }
            fks.push(ParsedFk {
                constraint_name: cname,
                cols,
                target_table,
                target_cols,
                on_delete,
                place: self.place_at(item_start),
                sql,
            });
        } else {
            self.skip_item_tail();
            skipped.push(SqlSkipped {
                place: self.place_at(item_start),
                sql: self.slice_sql(item_start, self.pos),
                reason: "FOREIGN KEY is missing REFERENCES clause".to_string(),
            });
        }
        Ok(())
    }

    fn is_table_exclude_constraint(&self) -> bool {
        self.is_kw("EXCLUDE")
            && (matches!(self.peek_at(1), Some(Spanned { tok: Tok::Word(w), .. }) if w.eq_ignore_ascii_case("USING"))
                || matches!(self.peek_at(1), Some(Spanned { tok: Tok::Sym(x), .. }) if x == "("))
    }

    fn parse_table(&mut self) -> Result<ParsedTable, Error> {
        if self.eat_kw("IF") {
            let _ = self.eat_kw("NOT");
            let _ = self.eat_kw("EXISTS");
        }
        let name = self.table_name()?;
        if !self.eat_sym("(") {
            return Err(self.err(format!("expected `(` after table `{name}`")));
        }
        let mut columns: Vec<ParsedCol> = Vec::new();
        let mut uniques: Vec<Vec<String>> = Vec::new();
        let mut named_uniques: BTreeMap<String, Vec<String>> = BTreeMap::new();
        let mut fks: Vec<ParsedFk> = Vec::new();
        let mut pks: Vec<String> = Vec::new();
        let mut pk_constraint_name: Option<String> = None;
        let mut checks: Vec<ParsedCheck> = Vec::new();
        let mut skipped: Vec<SqlSkipped> = Vec::new();

        while !self.is_sym(")") && self.pos < self.toks.len() {
            let item_start = self.pos;
            let cname = if self.eat_kw("CONSTRAINT") {
                self.word().ok()
            } else {
                None
            };
            if self.eat_kw("PRIMARY") {
                let _ = self.eat_kw("KEY");
                let cols = self.col_list()?;
                if cols.len() > 1 {
                    uniques.push(cols.clone());
                }
                if pk_constraint_name.is_none() {
                    pk_constraint_name = cname;
                }
                pks.extend(cols);
                self.skip_item_tail();
            } else if self.eat_kw("UNIQUE") {
                let cols = self.col_list()?;
                if !cols.is_empty() {
                    if let Some(cn) = cname {
                        named_uniques.insert(cn.to_ascii_lowercase(), cols.clone());
                    }
                    uniques.push(cols);
                }
                self.skip_item_tail();
            } else if self.eat_kw("FOREIGN") {
                self.parse_table_foreign_key(item_start, cname, &mut fks, &mut skipped)?;
            } else if self.eat_kw("CHECK") {
                match self.parse_check_paren(item_start, cname) {
                    Ok(c) => checks.push(c),
                    Err(s) => skipped.push(s),
                }
                self.skip_item_tail();
            } else if self.is_table_exclude_constraint() {
                // A Postgres exclusion constraint is a rule the model lacks;
                // a column may still be named `exclude`.
                self.skip_item_tail();
                skipped.push(SqlSkipped {
                    place: self.place_at(item_start),
                    sql: self.slice_sql(item_start, self.pos),
                    reason: "EXCLUDE constraint is not read".to_string(),
                });
            } else {
                let col = self.parse_column_def(&mut checks, &mut skipped, false)?;
                columns.push(col);
            }
            if !self.eat_sym(",") {
                break;
            }
        }
        let _ = self.eat_sym(")");
        // Skip optional SQLite/Postgres table options like WITHOUT ROWID, STRICT, WITH (...).
        while !self.is_sym(";") && self.pos < self.toks.len() {
            if self.is_kw("CREATE") || self.is_kw("DROP") || self.is_kw("ALTER") {
                break;
            }
            self.pos += 1;
        }
        let _ = self.eat_sym(";");

        Ok(ParsedTable {
            name,
            columns,
            pks,
            pk_constraint_name,
            uniques,
            named_uniques,
            fks,
            checks,
            skipped,
        })
    }

    fn parse_default_atom(&mut self, neg: bool) -> Option<SqlDefault> {
        let t = self.toks.get(self.pos)?;
        match &t.tok {
            Tok::Num(n) => {
                let val = if neg { n.saturating_neg() } else { *n };
                self.pos += 1;
                Some(SqlDefault::Int(val))
            }
            Tok::Str(s) if !neg => {
                let s = s.clone();
                self.pos += 1;
                Some(SqlDefault::Str(s))
            }
            Tok::Word(w) if !neg => {
                let up = w.to_ascii_uppercase();
                match up.as_str() {
                    "TRUE" => {
                        self.pos += 1;
                        Some(SqlDefault::Bool(true))
                    }
                    "FALSE" => {
                        self.pos += 1;
                        Some(SqlDefault::Bool(false))
                    }
                    "NULL" => {
                        self.pos += 1;
                        Some(SqlDefault::Null)
                    }
                    "CURRENT_TIMESTAMP" | "CURRENT_DATE" | "CURRENT_TIME" => {
                        self.pos += 1;
                        Some(SqlDefault::Str("2025-01-01T00:00:00Z".to_string()))
                    }
                    _ => None,
                }
            }
            _ => None,
        }
    }

    fn skip_item_tail(&mut self) {
        while !self.is_sym(",") && !self.is_sym(")") && self.pos < self.toks.len() {
            if self.is_sym("(") {
                self.skip_parens();
            } else {
                self.pos += 1;
            }
        }
    }

    fn parse_unique_index(&mut self, stmt_start: usize) -> Result<ParsedUniqueIndex, SqlSkipped> {
        let place = self.place_at(stmt_start);
        if self.eat_kw("IF") {
            let _ = self.eat_kw("NOT");
            let _ = self.eat_kw("EXISTS");
        }
        let Ok(name) = self.table_name() else {
            return Err(self.skip_stmt_rest(stmt_start, place, "malformed CREATE UNIQUE INDEX"));
        };
        if !self.eat_kw("ON") {
            return Err(self.skip_stmt_rest(
                stmt_start,
                place,
                "CREATE UNIQUE INDEX is missing ON clause",
            ));
        }
        let Ok(table) = self.table_name() else {
            return Err(self.skip_stmt_rest(
                stmt_start,
                place,
                "CREATE UNIQUE INDEX is missing table name",
            ));
        };
        // N29: Postgres `USING btree` / `USING hash` index method clause.
        if self.eat_kw("USING") {
            let _ = self.word();
        }
        if !self.eat_sym("(") {
            return Err(self.skip_stmt_rest(
                stmt_start,
                place,
                "CREATE UNIQUE INDEX is missing column list",
            ));
        }
        let mut cols = Vec::new();
        let mut ifnull_fallbacks = BTreeMap::new();
        let mut expr_index = false;
        while !self.is_sym(")") && self.pos < self.toks.len() {
            if let Ok(col) = self.word() {
                if self.is_sym("(") {
                    // W28: support `ifnull(col, lit)` / `coalesce(col, lit)` in unique indexes.
                    if col.eq_ignore_ascii_case("IFNULL") || col.eq_ignore_ascii_case("COALESCE") {
                        let saved = self.pos;
                        let _ = self.eat_sym("(");
                        if let Ok(inner_col) = self.word()
                            && self.eat_sym(",")
                            && let Some(lit) = self.parse_lit()
                            && self.eat_sym(")")
                        {
                            ifnull_fallbacks.insert(inner_col.to_ascii_lowercase(), lit);
                            cols.push(inner_col);
                        } else {
                            self.pos = saved;
                            expr_index = true;
                            self.skip_parens();
                        }
                    } else {
                        // Other functional index like `lower(email)`.
                        expr_index = true;
                        self.skip_parens();
                    }
                } else {
                    cols.push(col);
                }
                let _ = self.eat_kw("ASC") || self.eat_kw("DESC");
                if self.eat_kw("NULLS") {
                    let _ = self.eat_kw("FIRST") || self.eat_kw("LAST");
                }
                if self.eat_kw("COLLATE") {
                    let _ = self.word();
                    expr_index = true;
                }
            } else {
                expr_index = true;
                self.pos += 1;
            }
            if !self.eat_sym(",") {
                break;
            }
        }
        let _ = self.eat_sym(")");
        if expr_index || cols.is_empty() {
            return Err(self.skip_stmt_rest(
                stmt_start,
                place,
                "unique index over expressions or collations is not read",
            ));
        }
        let filter = if self.eat_kw("WHERE") {
            let saved = self.pos;
            self.reset_furthest();
            if let Some(expr) = self.parse_expr()
                && (self.is_sym(";") || self.pos >= self.toks.len())
            {
                Some(expr)
            } else {
                let detail = self.stop_detail(saved);
                self.pos = saved;
                return Err(self.skip_stmt_rest(
                    stmt_start,
                    place,
                    &format!("unsupported WHERE expression in CREATE UNIQUE INDEX ({detail})"),
                ));
            }
        } else {
            None
        };
        let end_before_semi = self.pos;
        let _ = self.eat_sym(";");
        let sql = self.slice_sql(stmt_start, end_before_semi);
        Ok(ParsedUniqueIndex {
            name,
            table,
            cols,
            ifnull_fallbacks,
            filter,
            place,
            sql,
        })
    }

    fn skip_stmt_rest(&mut self, stmt_start: usize, place: Place, reason: &str) -> SqlSkipped {
        self.advance_past_stmt();
        let sql = self.slice_sql(stmt_start, self.pos);
        SqlSkipped {
            place,
            sql,
            reason: reason.to_string(),
        }
    }

    /// Advances past the current SQL statement, respecting `BEGIN ... END;`
    /// blocks inside `CREATE TRIGGER` and nested `CASE ... END` expressions.
    fn advance_past_stmt(&mut self) {
        let mut begin_depth = 0usize;
        let mut case_depth = 0usize;
        while self.pos < self.toks.len() {
            if self.is_kw("BEGIN") {
                begin_depth += 1;
                self.pos += 1;
                continue;
            }
            if self.is_kw("CASE") && begin_depth > 0 {
                case_depth += 1;
                self.pos += 1;
                continue;
            }
            if self.is_kw("END") {
                if case_depth > 0 {
                    case_depth -= 1;
                    self.pos += 1;
                    continue;
                }
                if begin_depth > 0 {
                    begin_depth -= 1;
                    self.pos += 1;
                    if begin_depth == 0 {
                        let _ = self.eat_sym(";");
                        break;
                    }
                    continue;
                }
            }
            if begin_depth == 0 && self.eat_sym(";") {
                break;
            }
            self.pos += 1;
        }
    }

    fn parse_trigger(&mut self, stmt_start: usize) -> Result<ParsedTrigger, SqlSkipped> {
        let place = self.place_at(stmt_start);
        if self.eat_kw("IF") {
            let _ = self.eat_kw("NOT");
            let _ = self.eat_kw("EXISTS");
        }
        let Ok(name) = self.table_name() else {
            return Err(self.skip_stmt_rest(stmt_start, place, "malformed CREATE TRIGGER name"));
        };
        let timing = if self.eat_kw("BEFORE") {
            TriggerTiming::Before
        } else if self.eat_kw("AFTER") {
            TriggerTiming::After
        } else {
            return Err(self.skip_stmt_rest(
                stmt_start,
                place,
                "trigger timing must be BEFORE or AFTER",
            ));
        };
        let event = if self.eat_kw("INSERT") {
            TriggerEvent::Insert
        } else if self.eat_kw("DELETE") {
            TriggerEvent::Delete
        } else if self.eat_kw("UPDATE") {
            let mut cols = Vec::new();
            if self.eat_kw("OF") {
                while !self.is_kw("ON") && self.pos < self.toks.len() {
                    if let Ok(c) = self.word() {
                        cols.push(c);
                    } else {
                        break;
                    }
                    if !self.eat_sym(",") {
                        break;
                    }
                }
            }
            TriggerEvent::Update { cols }
        } else {
            return Err(self.skip_stmt_rest(
                stmt_start,
                place,
                "trigger event must be INSERT, UPDATE, or DELETE",
            ));
        };
        if !self.eat_kw("ON") {
            return Err(self.skip_stmt_rest(
                stmt_start,
                place,
                "CREATE TRIGGER is missing ON table clause",
            ));
        }
        let Ok(table) = self.table_name() else {
            return Err(self.skip_stmt_rest(
                stmt_start,
                place,
                "CREATE TRIGGER is missing table name",
            ));
        };
        if self.eat_kw("FOR") {
            let _ = self.eat_kw("EACH");
            let _ = self.eat_kw("ROW");
        }
        let mut when = if self.eat_kw("WHEN") {
            let saved = self.pos;
            self.reset_furthest();
            if let Some(expr) = self.parse_expr()
                && self.is_kw("BEGIN")
            {
                Some(expr)
            } else {
                let detail = self.stop_detail(saved);
                self.pos = saved;
                return Err(self.skip_stmt_rest(
                    stmt_start,
                    place,
                    &format!("unsupported WHEN expression in CREATE TRIGGER ({detail})"),
                ));
            }
        } else {
            None
        };
        if !self.eat_kw("BEGIN") {
            return Err(self.skip_stmt_rest(
                stmt_start,
                place,
                "CREATE TRIGGER is missing BEGIN ... END block",
            ));
        }
        let action = if self.eat_kw("SELECT") && self.eat_kw("RAISE") && self.eat_sym("(") {
            let ok_kind = self.eat_kw("ABORT") || self.eat_kw("ROLLBACK") || self.eat_kw("FAIL");
            if !ok_kind {
                return Err(self.skip_stmt_rest(
                    stmt_start,
                    place,
                    "only RAISE(ABORT|ROLLBACK|FAIL, ...) triggers are read",
                ));
            }
            if self.eat_sym(",") {
                // Skip error message literal.
                while !self.is_sym(")") && self.pos < self.toks.len() {
                    self.pos += 1;
                }
            }
            if !self.eat_sym(")") {
                return Err(self.skip_stmt_rest(
                    stmt_start,
                    place,
                    "malformed SELECT RAISE(...) in trigger body",
                ));
            }
            if self.eat_kw("WHERE") {
                let saved = self.pos;
                self.reset_furthest();
                if let Some(cond) = self.parse_expr()
                    && self.is_sym(";")
                {
                    when = Some(match when {
                        Some(w) => SqlExpr::And(Box::new(w), Box::new(cond)),
                        None => cond,
                    });
                } else {
                    let detail = self.stop_detail(saved);
                    self.pos = saved;
                    return Err(self.skip_stmt_rest(
                        stmt_start,
                        place,
                        &format!("unsupported WHERE expression in SELECT RAISE ({detail})"),
                    ));
                }
            }
            if !self.eat_sym(";") || !self.eat_kw("END") {
                return Err(self.skip_stmt_rest(
                    stmt_start,
                    place,
                    "trigger body must contain a single SELECT RAISE(...) statement",
                ));
            }
            TriggerAction::Raise
        } else if self.eat_kw("INSERT") && self.eat_kw("INTO") {
            let Ok(target_table) = self.table_name() else {
                return Err(self.skip_stmt_rest(
                    stmt_start,
                    place,
                    "trigger INSERT INTO is missing target table",
                ));
            };
            let cols = if self.is_sym("(") {
                match self.col_list() {
                    Ok(c) => c,
                    Err(_) => {
                        return Err(self.skip_stmt_rest(
                            stmt_start,
                            place,
                            "malformed column list in trigger INSERT INTO",
                        ));
                    }
                }
            } else {
                Vec::new()
            };
            if !self.eat_kw("VALUES") || !self.eat_sym("(") {
                return Err(self.skip_stmt_rest(
                    stmt_start,
                    place,
                    "trigger INSERT INTO must use VALUES (...)",
                ));
            }
            let mut values = Vec::new();
            while !self.is_sym(")") && self.pos < self.toks.len() {
                let Some(v) = self.parse_primary() else {
                    return Err(self.skip_stmt_rest(
                        stmt_start,
                        place,
                        "unsupported value expression in trigger INSERT INTO",
                    ));
                };
                values.push(v);
                if !self.eat_sym(",") {
                    break;
                }
            }
            if !self.eat_sym(")") || !self.eat_sym(";") || !self.eat_kw("END") {
                return Err(self.skip_stmt_rest(
                    stmt_start,
                    place,
                    "trigger body must contain a single INSERT INTO ... VALUES (...) statement",
                ));
            }
            TriggerAction::Insert {
                target_table,
                cols,
                values,
            }
        } else {
            return Err(self.skip_stmt_rest(
                stmt_start,
                place,
                "trigger body is outside the supported subset (SELECT RAISE or INSERT INTO)",
            ));
        };
        let end_before_semi = self.pos;
        let _ = self.eat_sym(";");
        let sql = self.slice_sql(stmt_start, end_before_semi);
        Ok(ParsedTrigger {
            name,
            timing,
            event,
            table,
            when,
            action,
            place,
            sql,
        })
    }

    fn parse_view_select(&mut self) -> Option<SqlViewSelect> {
        let _ = self.eat_kw("DISTINCT") || self.eat_kw("ALL");
        let proj = if self.eat_sym("*") {
            SqlViewProj::Star(None)
        } else if matches!(
            self.peek(),
            Some(Spanned {
                tok: Tok::Word(_),
                ..
            })
        ) && matches!(self.peek_at(1), Some(Spanned { tok: Tok::Sym(s), .. }) if s == ".")
            && matches!(self.peek_at(2), Some(Spanned { tok: Tok::Sym(s), .. }) if s == "*")
        {
            let alias = self.word().ok()?;
            let _ = self.eat_sym(".");
            let _ = self.eat_sym("*");
            SqlViewProj::Star(Some(alias))
        } else {
            let mut exprs = Vec::new();
            loop {
                let e = self.parse_expr()?;
                // Optional projection alias (`AS alias` or bare `alias`).
                let alias = self.parse_alias_opt();
                exprs.push((e, alias));
                if !self.eat_sym(",") {
                    break;
                }
            }
            SqlViewProj::Exprs(exprs)
        };

        if !self.eat_kw("FROM") {
            return None;
        }
        let first_item = self.parse_from_item(None)?;
        let mut from = vec![first_item];
        loop {
            if self.eat_sym(",") {
                from.push(self.parse_from_item(None)?);
                continue;
            }
            let is_join = self.eat_kw("JOIN")
                || ((self.eat_kw("INNER") || self.eat_kw("CROSS")) && self.eat_kw("JOIN"));
            if is_join {
                let mut item = self.parse_from_item(None)?;
                if self.eat_kw("ON") {
                    item.on = Some(self.parse_expr()?);
                }
                from.push(item);
                continue;
            }
            break;
        }

        let filter = if self.eat_kw("WHERE") {
            Some(Box::new(self.parse_expr()?))
        } else {
            None
        };

        // Allow `LIMIT 1` only on constant existence queries (`SELECT 1 ... LIMIT 1`)
        // since set semantics (`{1}` iff any matching row exists) are identical.
        if self.eat_kw("LIMIT") {
            let is_const_proj = matches!(
                &proj,
                SqlViewProj::Exprs(es) if es.len() == 1 && matches!(es[0].0, SqlExpr::Lit(_))
            );
            match self.parse_lit() {
                Some(SqlLit::Num(1)) if is_const_proj => {}
                _ => return None,
            }
        }

        // Reject clauses outside set semantics (GROUP BY, HAVING, ORDER BY, LIMIT > 1, LEFT JOIN).
        if self.is_kw("GROUP")
            || self.is_kw("HAVING")
            || self.is_kw("ORDER")
            || self.is_kw("LIMIT")
            || self.is_kw("LEFT")
            || self.is_kw("RIGHT")
            || self.is_kw("FULL")
        {
            return None;
        }

        Some(SqlViewSelect { proj, from, filter })
    }

    fn parse_view_query(&mut self) -> Option<SqlViewQuery> {
        self.anon_param_counter = 0;
        if !self.eat_kw("SELECT") {
            return None;
        }
        let mut lhs = SqlViewQuery::Select(self.parse_view_select()?);
        loop {
            let op = if self.eat_kw("UNION") {
                let _ = self.eat_kw("ALL");
                SqlSetOp::Union
            } else if self.eat_kw("INTERSECT") {
                SqlSetOp::Intersect
            } else if self.eat_kw("EXCEPT") {
                SqlSetOp::Except
            } else {
                break;
            };
            if !self.eat_kw("SELECT") {
                return None;
            }
            let rhs = SqlViewQuery::Select(self.parse_view_select()?);
            lhs = SqlViewQuery::SetOp {
                op,
                lhs: Box::new(lhs),
                rhs: Box::new(rhs),
            };
        }
        Some(lhs)
    }

    fn parse_view(&mut self, stmt_start: usize) -> Result<ParsedView, SqlSkipped> {
        let place = self.place_at(stmt_start);
        if self.eat_kw("IF") {
            let _ = self.eat_kw("NOT");
            let _ = self.eat_kw("EXISTS");
        }
        let Ok(name) = self.table_name() else {
            return Err(self.skip_stmt_rest(stmt_start, place, "CREATE VIEW is missing view name"));
        };
        let col_names = if self.is_sym("(") {
            self.col_list().unwrap_or_default()
        } else {
            Vec::new()
        };
        if !self.eat_kw("AS") {
            return Err(self.skip_stmt_rest(stmt_start, place, "CREATE VIEW is missing AS SELECT"));
        }
        let saved = self.pos;
        self.reset_furthest();
        let Some(query) = self.parse_view_query() else {
            let detail = self.stop_detail(saved);
            self.pos = saved;
            return Err(self.skip_stmt_rest(
                stmt_start,
                place,
                &format!("unsupported SELECT query in CREATE VIEW ({detail})"),
            ));
        };
        if self.pos < self.toks.len() && !self.is_sym(";") {
            let detail = self.stop_detail(saved);
            self.pos = saved;
            return Err(self.skip_stmt_rest(
                stmt_start,
                place,
                &format!("unsupported trailing clause in CREATE VIEW ({detail})"),
            ));
        }
        let end_before_semi = self.pos;
        let _ = self.eat_sym(";");
        let sql = self.slice_sql(stmt_start, end_before_semi);
        Ok(ParsedView {
            name,
            col_names,
            query,
            place,
            sql,
        })
    }

    /// Checks whether a `-- name: <ident>` or `-- query: <ident>` comment
    /// appears immediately before `tok_start` in `self.src` (N22).
    fn named_query_comment_before(&self, prev_byte_end: usize, tok_start: usize) -> Option<String> {
        let between = self.src.get(prev_byte_end..tok_start)?;
        for line in between.lines().rev() {
            let t = line.trim();
            if t.is_empty() {
                continue;
            }
            if let Some(rest) = t.strip_prefix("--") {
                let rest = rest.trim();
                let after = rest
                    .strip_prefix("name:")
                    .or_else(|| rest.strip_prefix("query:"))
                    .or_else(|| rest.strip_prefix("NAME:"))
                    .or_else(|| rest.strip_prefix("QUERY:"));
                if let Some(a) = after {
                    let ident: String = a
                        .trim()
                        .chars()
                        .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
                        .collect();
                    if !ident.is_empty() {
                        return Some(ident);
                    }
                }
                continue;
            }
            break;
        }
        None
    }

    /// Parses `CREATE TYPE [schema.]name AS ENUM ('a', 'b', ...);` (N29).
    fn parse_type_enum(&mut self, stmt_start: usize) {
        let place = self.place_at(stmt_start);
        let Ok(tname) = self.table_name() else {
            let sk = self.skip_stmt_rest(stmt_start, place, "malformed CREATE TYPE");
            self.top_skipped.push(sk);
            return;
        };
        if self.eat_kw("AS") && self.eat_kw("ENUM") && self.eat_sym("(") {
            let mut vals = Vec::new();
            while !self.is_sym(")") && self.pos < self.toks.len() {
                if let Some(Spanned {
                    tok: Tok::Str(s), ..
                }) = self.peek().cloned()
                {
                    self.bump();
                    vals.push(s);
                } else {
                    break;
                }
                if !self.eat_sym(",") {
                    break;
                }
            }
            if self.eat_sym(")") && !vals.is_empty() {
                let _ = self.eat_sym(";");
                self.enum_types.insert(tname.to_ascii_lowercase(), vals);
                return;
            }
        }
        let sk = self.skip_stmt_rest(
            stmt_start,
            place,
            "unsupported CREATE TYPE definition (only AS ENUM is read)",
        );
        self.top_skipped.push(sk);
    }

    /// Parses `CREATE DOMAIN [schema.]name [AS] base_type [NOT NULL] [DEFAULT lit] [CHECK (...)];`.
    fn parse_create_domain(&mut self, stmt_start: usize) {
        let place = self.place_at(stmt_start);
        let Ok(dname) = self.table_name() else {
            let sk = self.skip_stmt_rest(stmt_start, place, "malformed CREATE DOMAIN");
            self.top_skipped.push(sk);
            return;
        };
        let _ = self.eat_kw("AS");
        let Ok(mut raw_ty) = self.word() else {
            let sk = self.skip_stmt_rest(stmt_start, place, "malformed CREATE DOMAIN");
            self.top_skipped.push(sk);
            return;
        };
        while self.eat_sym(".") {
            if let Ok(next_w) = self.word() {
                raw_ty = next_w;
            }
        }
        let ty = raw_ty.to_ascii_uppercase();
        if matches!(ty.as_str(), "DOUBLE" | "CHARACTER" | "TIMESTAMP" | "TIME") {
            while self.eat_kw("PRECISION")
                || self.eat_kw("VARYING")
                || self.eat_kw("WITH")
                || self.eat_kw("WITHOUT")
                || self.eat_kw("TIME")
                || self.eat_kw("ZONE")
            {}
        }
        if self.is_sym("(") {
            self.skip_parens();
        }
        if matches!(ty.as_str(), "TIMESTAMP" | "TIME") {
            while self.eat_kw("WITH")
                || self.eat_kw("WITHOUT")
                || self.eat_kw("TIME")
                || self.eat_kw("ZONE")
            {}
        }
        while self.is_sym("[")
            && matches!(self.peek_at(1), Some(Spanned { tok: Tok::Sym(s), .. }) if s == "]")
        {
            self.bump();
            self.bump();
        }
        let parent_dom = self.domain_types.get(&raw_ty.to_ascii_lowercase()).cloned();
        let enum_vals = parent_dom
            .as_ref()
            .and_then(|d| d.enum_vals.clone())
            .or_else(|| self.enum_types.get(&raw_ty.to_ascii_lowercase()).cloned());
        let base = if let Some(d) = &parent_dom {
            d.base.clone()
        } else if enum_vals.is_some() {
            BaseColKind::Domain
        } else {
            match ty.as_str() {
                "INT" | "INTEGER" | "INT2" | "INT4" | "INT8" | "BIGINT" | "SMALLINT"
                | "TINYINT" | "SERIAL" | "BIGSERIAL" | "SMALLSERIAL" | "NUMERIC" | "DECIMAL"
                | "REAL" | "DOUBLE" => BaseColKind::Int,
                "TIMESTAMP" | "TIMESTAMPTZ" | "DATETIME" | "DATE" | "TIME" | "TIMETZ" => {
                    BaseColKind::Timestamp
                }
                "BOOL" | "BOOLEAN" => BaseColKind::Bool,
                _ => BaseColKind::Domain,
            }
        };
        let mut not_null = parent_dom.as_ref().is_some_and(|d| d.not_null);
        let mut default_val = parent_dom.as_ref().and_then(|d| d.default_val.clone());
        let mut checks = parent_dom.map_or_else(Vec::new, |d| d.checks);
        let mut pending_cname: Option<String> = None;
        while !self.is_sym(";") && self.pos < self.toks.len() {
            let clause_start = self.pos;
            if self.eat_kw("CONSTRAINT") {
                pending_cname = self.word().ok();
            } else if self.eat_kw("NOT") && self.eat_kw("NULL") {
                not_null = true;
                pending_cname = None;
            } else if self.eat_kw("NULL") {
                not_null = false;
                pending_cname = None;
            } else if self.eat_kw("DEFAULT") {
                pending_cname = None;
                let neg = self.eat_sym("-");
                if let Some(d) = self.parse_default_atom(neg) {
                    self.skip_pg_type_cast();
                    default_val = Some(d);
                } else {
                    self.skip_alter_action_tail();
                    self.top_skipped.push(SqlSkipped {
                        place: self.place_at(clause_start),
                        sql: self.slice_sql(clause_start, self.pos),
                        reason: "DEFAULT that is not a literal is not read".to_string(),
                    });
                }
            } else if self.eat_kw("CHECK") {
                let cname = pending_cname.take();
                match self.parse_check_paren(clause_start, cname) {
                    Ok(c) => checks.push(c),
                    Err(s) => self.top_skipped.push(s),
                }
            } else if self.eat_kw("COLLATE") {
                let _ = self.word();
                pending_cname = None;
            } else {
                pending_cname = None;
                self.pos += 1;
            }
        }
        let _ = self.eat_sym(";");
        self.domain_types.insert(
            dname.to_ascii_lowercase(),
            ParsedDomain {
                base,
                enum_vals,
                not_null,
                default_val,
                checks,
            },
        );
    }

    fn skip_alter_action_tail(&mut self) {
        while !self.is_sym(",") && !self.is_sym(";") && self.pos < self.toks.len() {
            if self.is_sym("(") {
                self.skip_parens();
            } else {
                self.pos += 1;
            }
        }
    }

    /// Applies `ALTER TABLE [ONLY] [schema.]name ...` to already-parsed schema items (N28, N29).
    fn parse_alter_table(
        &mut self,
        stmt_start: usize,
        tables: &mut [ParsedTable],
        unique_indexes: &mut [ParsedUniqueIndex],
        triggers: &mut [ParsedTrigger],
    ) {
        let place = self.place_at(stmt_start);
        if self.eat_kw("IF") {
            let _ = self.eat_kw("EXISTS");
        }
        let _ = self.eat_kw("ONLY");
        let Ok(tname) = self.table_name() else {
            let sk = self.skip_stmt_rest(stmt_start, place, "malformed ALTER TABLE");
            self.top_skipped.push(sk);
            return;
        };
        let tname_low = tname.to_ascii_lowercase();
        let Some(ti) = tables
            .iter()
            .position(|t| t.name.eq_ignore_ascii_case(&tname_low))
        else {
            // Non-rule OWNER TO on a view/sequence/untracked table is ignored cleanly.
            if self.is_kw("OWNER") {
                self.advance_past_stmt();
                let sql = self.slice_sql(stmt_start, self.pos);
                self.top_ignored.push(SqlSkipped {
                    place,
                    sql,
                    reason: "non-rule ownership statement (nothing to model)".to_string(),
                });
                return;
            }
            let sk = self.skip_stmt_rest(
                stmt_start,
                place,
                &format!("ALTER TABLE targets unknown table `{tname}`"),
            );
            self.top_skipped.push(sk);
            return;
        };

        loop {
            let action_start = self.pos;
            if self.is_sym(";") || self.pos >= self.toks.len() {
                break;
            }
            if self.eat_kw("OWNER") {
                self.skip_alter_action_tail();
                let sql = self.slice_sql(action_start, self.pos);
                self.top_ignored.push(SqlSkipped {
                    place: self.place_at(action_start),
                    sql,
                    reason: "non-rule ownership statement (nothing to model)".to_string(),
                });
            } else if self.eat_kw("ADD") {
                self.alter_add(action_start, &mut tables[ti]);
            } else if self.eat_kw("RENAME") {
                self.alter_rename(ti, tables, unique_indexes, triggers);
            } else if self.eat_kw("DROP") {
                self.alter_drop(&mut tables[ti], unique_indexes);
            } else if self.eat_kw("ALTER") {
                self.alter_column(action_start, &mut tables[ti]);
            } else if self.eat_kw("VALIDATE")
                || self.eat_kw("ENABLE")
                || self.eat_kw("DISABLE")
                || self.eat_kw("CLUSTER")
                || self.eat_kw("REPLICA")
            {
                self.skip_alter_action_tail();
                let sql = self.slice_sql(action_start, self.pos);
                self.top_ignored.push(SqlSkipped {
                    place: self.place_at(action_start),
                    sql,
                    reason: "non-rule ALTER TABLE statement (nothing to model)".to_string(),
                });
            } else {
                self.skip_alter_action_tail();
                tables[ti].skipped.push(SqlSkipped {
                    place: self.place_at(action_start),
                    sql: self.slice_sql(action_start, self.pos),
                    reason: "unsupported ALTER TABLE clause".to_string(),
                });
            }
            if !self.eat_sym(",") {
                break;
            }
        }
        let _ = self.eat_sym(";");
    }

    fn alter_add(&mut self, action_start: usize, tbl: &mut ParsedTable) {
        let cname = if self.eat_kw("CONSTRAINT") {
            self.word().ok()
        } else {
            None
        };
        if self.eat_kw("PRIMARY") {
            let _ = self.eat_kw("KEY");
            if let Ok(cols) = self.col_list() {
                if cols.len() > 1 {
                    tbl.uniques.push(cols.clone());
                }
                if let Some(cn) = cname {
                    tbl.pk_constraint_name = Some(cn.to_ascii_lowercase());
                }
                for c in &cols {
                    if let Some(col) = tbl
                        .columns
                        .iter_mut()
                        .find(|col| col.name.eq_ignore_ascii_case(c))
                    {
                        col.not_null = true;
                        if cols.len() == 1 {
                            col.primary_key = true;
                            col.unique = true;
                        }
                    }
                }
                tbl.pks.extend(cols);
                self.skip_alter_action_tail();
            } else {
                self.skip_alter_action_tail();
                tbl.skipped.push(SqlSkipped {
                    place: self.place_at(action_start),
                    sql: self.slice_sql(action_start, self.pos),
                    reason: "malformed ALTER TABLE ADD PRIMARY KEY".to_string(),
                });
            }
        } else if self.eat_kw("UNIQUE") {
            if let Ok(cols) = self.col_list() {
                if !cols.is_empty() {
                    if let Some(cn) = cname {
                        tbl.named_uniques
                            .insert(cn.to_ascii_lowercase(), cols.clone());
                    }
                    tbl.uniques.push(cols);
                }
                self.skip_alter_action_tail();
            } else {
                self.skip_alter_action_tail();
                tbl.skipped.push(SqlSkipped {
                    place: self.place_at(action_start),
                    sql: self.slice_sql(action_start, self.pos),
                    reason: "malformed ALTER TABLE ADD UNIQUE".to_string(),
                });
            }
        } else if self.eat_kw("FOREIGN") {
            let _ = self.eat_kw("KEY");
            if let Ok(cols) = self.col_list()
                && self.eat_kw("REFERENCES")
                && let Ok(target_table) = self.table_name()
            {
                let target_cols = if self.is_sym("(") {
                    self.col_list().unwrap_or_default()
                } else {
                    Vec::new()
                };
                let (on_delete, unread) = self.parse_fk_actions();
                self.skip_alter_action_tail();
                let sql = self.slice_sql(action_start, self.pos);
                if let Some(reason) = unread {
                    tbl.skipped.push(SqlSkipped {
                        place: self.place_at(action_start),
                        sql: sql.clone(),
                        reason,
                    });
                }
                tbl.fks.push(ParsedFk {
                    constraint_name: cname,
                    cols,
                    target_table,
                    target_cols,
                    on_delete,
                    place: self.place_at(action_start),
                    sql,
                });
            } else {
                self.skip_alter_action_tail();
                tbl.skipped.push(SqlSkipped {
                    place: self.place_at(action_start),
                    sql: self.slice_sql(action_start, self.pos),
                    reason: "malformed ALTER TABLE ADD FOREIGN KEY".to_string(),
                });
            }
        } else if self.eat_kw("CHECK") {
            match self.parse_check_paren(action_start, cname) {
                Ok(c) => tbl.checks.push(c),
                Err(s) => tbl.skipped.push(s),
            }
            self.skip_alter_action_tail();
        } else {
            // `ALTER TABLE t ADD [COLUMN] [IF NOT EXISTS] col_def`
            let _ = self.eat_kw("COLUMN");
            if self.eat_kw("IF") {
                let _ = self.eat_kw("NOT");
                let _ = self.eat_kw("EXISTS");
            }
            let mut new_checks = Vec::new();
            let mut new_skipped = Vec::new();
            match self.parse_column_def(&mut new_checks, &mut new_skipped, true) {
                Ok(col) => {
                    if !tbl
                        .columns
                        .iter()
                        .any(|c| c.name.eq_ignore_ascii_case(&col.name))
                    {
                        tbl.columns.push(col);
                    }
                    tbl.checks.extend(new_checks);
                    tbl.skipped.extend(new_skipped);
                }
                Err(_) => {
                    self.skip_alter_action_tail();
                    tbl.skipped.push(SqlSkipped {
                        place: self.place_at(action_start),
                        sql: self.slice_sql(action_start, self.pos),
                        reason: "unsupported ALTER TABLE ADD clause".to_string(),
                    });
                }
            }
        }
    }

    fn alter_rename(
        &mut self,
        ti: usize,
        tables: &mut [ParsedTable],
        unique_indexes: &mut [ParsedUniqueIndex],
        triggers: &mut [ParsedTrigger],
    ) {
        if self.eat_kw("TO") {
            if let Ok(new_name) = self.table_name() {
                let old_name = tables[ti].name.clone();
                tables[ti].name = new_name.clone();
                for t in tables.iter_mut() {
                    for fk in &mut t.fks {
                        if fk.target_table.eq_ignore_ascii_case(&old_name) {
                            fk.target_table = new_name.clone();
                        }
                    }
                    for c in &mut t.columns {
                        if let Some(fk) = &mut c.inline_fk
                            && fk.target_table.eq_ignore_ascii_case(&old_name)
                        {
                            fk.target_table = new_name.clone();
                        }
                    }
                }
                for idx in unique_indexes.iter_mut() {
                    if idx.table.eq_ignore_ascii_case(&old_name) {
                        idx.table = new_name.clone();
                    }
                }
                for tr in triggers.iter_mut() {
                    if tr.table.eq_ignore_ascii_case(&old_name) {
                        tr.table = new_name.clone();
                    }
                }
            }
            self.skip_alter_action_tail();
        } else {
            let _ = self.eat_kw("COLUMN");
            if let Ok(old_col) = self.word()
                && self.eat_kw("TO")
                && let Ok(new_col) = self.word()
            {
                let tbl = &mut tables[ti];
                let tname_cur = tbl.name.clone();
                for c in &mut tbl.columns {
                    if c.name.eq_ignore_ascii_case(&old_col) {
                        c.name = new_col.clone();
                    }
                    if let Some(fk) = &mut c.inline_fk {
                        for fc in &mut fk.cols {
                            if fc.eq_ignore_ascii_case(&old_col) {
                                *fc = new_col.clone();
                            }
                        }
                    }
                }
                for pk in &mut tbl.pks {
                    if pk.eq_ignore_ascii_case(&old_col) {
                        *pk = new_col.clone();
                    }
                }
                for u in &mut tbl.uniques {
                    for uc in u {
                        if uc.eq_ignore_ascii_case(&old_col) {
                            *uc = new_col.clone();
                        }
                    }
                }
                for u in tbl.named_uniques.values_mut() {
                    for uc in u {
                        if uc.eq_ignore_ascii_case(&old_col) {
                            *uc = new_col.clone();
                        }
                    }
                }
                for fk in &mut tbl.fks {
                    for fc in &mut fk.cols {
                        if fc.eq_ignore_ascii_case(&old_col) {
                            *fc = new_col.clone();
                        }
                    }
                }
                for chk in &mut tbl.checks {
                    rename_col_in_expr(&mut chk.expr, &old_col, &new_col);
                }
                for idx in unique_indexes.iter_mut() {
                    if idx.table.eq_ignore_ascii_case(&tname_cur) {
                        for ic in &mut idx.cols {
                            if ic.eq_ignore_ascii_case(&old_col) {
                                *ic = new_col.clone();
                            }
                        }
                        if let Some(flt) = &mut idx.filter {
                            rename_col_in_expr(flt, &old_col, &new_col);
                        }
                    }
                }
            }
            self.skip_alter_action_tail();
        }
    }

    fn alter_drop(&mut self, tbl: &mut ParsedTable, unique_indexes: &mut [ParsedUniqueIndex]) {
        if self.eat_kw("CONSTRAINT") {
            if self.eat_kw("IF") {
                let _ = self.eat_kw("EXISTS");
            }
            if let Ok(cname) = self.word() {
                let cn_low = cname.to_ascii_lowercase();
                tbl.checks.retain(|c| {
                    !c.constraint_name
                        .as_ref()
                        .is_some_and(|n| n.eq_ignore_ascii_case(&cn_low))
                });
                tbl.fks.retain(|fk| {
                    !fk.constraint_name
                        .as_ref()
                        .is_some_and(|n| n.eq_ignore_ascii_case(&cn_low))
                });
                for col in &mut tbl.columns {
                    if col
                        .inline_fk
                        .as_ref()
                        .and_then(|fk| fk.constraint_name.as_ref())
                        .is_some_and(|n| n.eq_ignore_ascii_case(&cn_low))
                    {
                        col.inline_fk = None;
                    }
                }
                if let Some(ucols) = tbl.named_uniques.remove(&cn_low) {
                    tbl.uniques.retain(|u| u != &ucols);
                }
                if tbl
                    .pk_constraint_name
                    .as_ref()
                    .is_some_and(|n| n.eq_ignore_ascii_case(&cn_low))
                {
                    tbl.pk_constraint_name = None;
                    tbl.pks.clear();
                }
            }
            self.skip_alter_action_tail();
        } else {
            let _ = self.eat_kw("COLUMN");
            if self.eat_kw("IF") {
                let _ = self.eat_kw("EXISTS");
            }
            if let Ok(col_name) = self.word() {
                let tname_cur = tbl.name.clone();
                tbl.columns
                    .retain(|c| !c.name.eq_ignore_ascii_case(&col_name));
                tbl.pks.retain(|c| !c.eq_ignore_ascii_case(&col_name));
                tbl.uniques
                    .retain(|u| !u.iter().any(|c| c.eq_ignore_ascii_case(&col_name)));
                tbl.fks
                    .retain(|fk| !fk.cols.iter().any(|c| c.eq_ignore_ascii_case(&col_name)));
                tbl.checks.retain(|chk| {
                    let mut refs = BTreeSet::new();
                    chk.expr.collect_cols(&mut refs);
                    !refs.contains(&col_name.to_ascii_lowercase())
                });
                for idx in unique_indexes.iter_mut() {
                    if idx.table.eq_ignore_ascii_case(&tname_cur)
                        && idx.cols.iter().any(|c| c.eq_ignore_ascii_case(&col_name))
                    {
                        idx.cols.clear();
                    }
                }
            }
            self.skip_alter_action_tail();
        }
    }

    fn alter_column(&mut self, action_start: usize, tbl: &mut ParsedTable) {
        let _ = self.eat_kw("COLUMN");
        if let Ok(col_name) = self.word() {
            if self.eat_kw("SET") {
                if self.eat_kw("NOT") && self.eat_kw("NULL") {
                    if let Some(c) = tbl
                        .columns
                        .iter_mut()
                        .find(|c| c.name.eq_ignore_ascii_case(&col_name))
                    {
                        c.not_null = true;
                    }
                    self.skip_alter_action_tail();
                } else if self.eat_kw("DEFAULT") {
                    let neg = self.eat_sym("-");
                    if let Some(d) = self.parse_default_atom(neg) {
                        self.skip_pg_type_cast();
                        if let Some(c) = tbl
                            .columns
                            .iter_mut()
                            .find(|c| c.name.eq_ignore_ascii_case(&col_name))
                        {
                            c.default_val = Some(d);
                        }
                        self.skip_alter_action_tail();
                    } else {
                        // `SET DEFAULT nextval(...)` from `pg_dump` is non-rule sequence plumbing.
                        self.skip_alter_action_tail();
                        let sql = self.slice_sql(action_start, self.pos);
                        self.top_ignored.push(SqlSkipped {
                            place: self.place_at(action_start),
                            sql,
                            reason: "non-literal DEFAULT expression (nothing to model)".to_string(),
                        });
                    }
                } else {
                    self.skip_alter_action_tail();
                    let sql = self.slice_sql(action_start, self.pos);
                    self.top_ignored.push(SqlSkipped {
                        place: self.place_at(action_start),
                        sql,
                        reason: "non-rule ALTER COLUMN setting (nothing to model)".to_string(),
                    });
                }
            } else if self.eat_kw("DROP") {
                if self.eat_kw("NOT") && self.eat_kw("NULL") {
                    if let Some(c) = tbl
                        .columns
                        .iter_mut()
                        .find(|c| c.name.eq_ignore_ascii_case(&col_name))
                    {
                        c.not_null = false;
                    }
                } else if self.eat_kw("DEFAULT")
                    && let Some(c) = tbl
                        .columns
                        .iter_mut()
                        .find(|c| c.name.eq_ignore_ascii_case(&col_name))
                {
                    c.default_val = None;
                }
                self.skip_alter_action_tail();
            } else {
                self.skip_alter_action_tail();
                tbl.skipped.push(SqlSkipped {
                    place: self.place_at(action_start),
                    sql: self.slice_sql(action_start, self.pos),
                    reason: "unsupported ALTER COLUMN clause".to_string(),
                });
            }
        } else {
            self.skip_alter_action_tail();
        }
    }

    /// Applies `DROP TRIGGER / DROP INDEX / DROP TABLE` migrations to parsed state (N28).
    fn parse_drop_stmt(
        &mut self,
        stmt_start: usize,
        tables: &mut Vec<ParsedTable>,
        unique_indexes: &mut Vec<ParsedUniqueIndex>,
        triggers: &mut Vec<ParsedTrigger>,
        views: &mut Vec<ParsedView>,
    ) {
        let place = self.place_at(stmt_start);
        if self.eat_kw("VIEW") {
            // `DROP VIEW [IF EXISTS] v, w`: later statements no longer see them.
            if self.eat_kw("IF") {
                let _ = self.eat_kw("EXISTS");
            }
            let before = views.len();
            while let Ok(name) = self.table_name() {
                views.retain(|v| !v.name.eq_ignore_ascii_case(&name));
                if !self.eat_sym(",") {
                    break;
                }
            }
            self.advance_past_stmt();
            if views.len() == before {
                let sql = self.slice_sql(stmt_start, self.pos);
                self.top_ignored.push(SqlSkipped {
                    place,
                    sql,
                    reason: "non-rule statement (nothing to model)".to_string(),
                });
            }
            return;
        }
        if self.eat_kw("TRIGGER") {
            if self.eat_kw("IF") {
                let _ = self.eat_kw("EXISTS");
            }
            let before = triggers.len();
            if let Ok(tr_name) = self.table_name() {
                let on_table = if self.eat_kw("ON") {
                    self.table_name().ok()
                } else {
                    None
                };
                triggers.retain(|tr| {
                    let name_eq = tr.name.eq_ignore_ascii_case(&tr_name);
                    let tbl_ok = on_table
                        .as_ref()
                        .is_none_or(|t| tr.table.eq_ignore_ascii_case(t));
                    !(name_eq && tbl_ok)
                });
                // A trigger static mode skipped is gone too: it is no longer
                // a rule the model lacks.
                let dropped: Vec<Place> = self
                    .static_triggers
                    .iter()
                    .filter(|(n, t, _)| {
                        n.eq_ignore_ascii_case(&tr_name)
                            && match (&on_table, t) {
                                (Some(on), Some(t)) => on.eq_ignore_ascii_case(t),
                                _ => true,
                            }
                    })
                    .map(|(_, _, p)| p.clone())
                    .collect();
                if !dropped.is_empty() {
                    self.static_triggers
                        .retain(|(_, _, p)| !dropped.contains(p));
                    self.top_skipped.retain(|sk| !dropped.contains(&sk.place));
                    self.advance_past_stmt();
                    return;
                }
            }
            self.advance_past_stmt();
            if triggers.len() == before {
                let sql = self.slice_sql(stmt_start, self.pos);
                self.top_ignored.push(SqlSkipped {
                    place,
                    sql,
                    reason: "non-rule statement (nothing to model)".to_string(),
                });
            }
            return;
        }
        if self.eat_kw("INDEX") {
            let _ = self.eat_kw("CONCURRENTLY");
            if self.eat_kw("IF") {
                let _ = self.eat_kw("EXISTS");
            }
            let before = unique_indexes.len();
            if let Ok(idx_name) = self.table_name() {
                unique_indexes.retain(|idx| !idx.name.eq_ignore_ascii_case(&idx_name));
            }
            self.advance_past_stmt();
            if unique_indexes.len() == before {
                let sql = self.slice_sql(stmt_start, self.pos);
                self.top_ignored.push(SqlSkipped {
                    place,
                    sql,
                    reason: "non-rule statement (nothing to model)".to_string(),
                });
            }
            return;
        }
        if self.eat_kw("TABLE") {
            if self.eat_kw("IF") {
                let _ = self.eat_kw("EXISTS");
            }
            let before = tables.len();
            if let Ok(tname) = self.table_name() {
                tables.retain(|t| !t.name.eq_ignore_ascii_case(&tname));
                unique_indexes.retain(|idx| !idx.table.eq_ignore_ascii_case(&tname));
                triggers.retain(|tr| !tr.table.eq_ignore_ascii_case(&tname));
            }
            self.advance_past_stmt();
            if tables.len() == before {
                let sql = self.slice_sql(stmt_start, self.pos);
                self.top_ignored.push(SqlSkipped {
                    place,
                    sql,
                    reason: "non-rule statement (nothing to model)".to_string(),
                });
            }
            return;
        }
        self.advance_past_stmt();
        let sql = self.slice_sql(stmt_start, self.pos);
        self.top_ignored.push(SqlSkipped {
            place,
            sql,
            reason: "non-rule statement (nothing to model)".to_string(),
        });
    }

    fn parse_all(&mut self) -> Result<ParsedSchema, Error> {
        let mut tables = Vec::new();
        let mut unique_indexes = Vec::new();
        let mut triggers = Vec::new();
        let mut views = Vec::new();
        let mut prev_byte_end = 0usize;
        while self.pos < self.toks.len() {
            if self.eat_sym(";") {
                prev_byte_end = self.toks[self.pos - 1].end;
                continue;
            }
            let stmt_start = self.pos;
            let place = self.place_at(stmt_start);
            let tok_start = self.toks[stmt_start].start;
            if self.eat_kw("CREATE") {
                if self.eat_kw("OR") {
                    let _ = self.eat_kw("REPLACE");
                }
                let _ = self.eat_kw("TEMP") || self.eat_kw("TEMPORARY");
                if self.eat_kw("TABLE") {
                    tables.push(self.parse_table()?);
                    prev_byte_end = self
                        .toks
                        .get(self.pos.saturating_sub(1))
                        .map_or(prev_byte_end, |t| t.end);
                    continue;
                }
                if self.eat_kw("TYPE") {
                    self.parse_type_enum(stmt_start);
                    prev_byte_end = self
                        .toks
                        .get(self.pos.saturating_sub(1))
                        .map_or(prev_byte_end, |t| t.end);
                    continue;
                }
                if self.eat_kw("DOMAIN") {
                    self.parse_create_domain(stmt_start);
                    prev_byte_end = self
                        .toks
                        .get(self.pos.saturating_sub(1))
                        .map_or(prev_byte_end, |t| t.end);
                    continue;
                }
                if self.eat_kw("SEQUENCE") || self.eat_kw("SCHEMA") || self.eat_kw("EXTENSION") {
                    self.advance_past_stmt();
                    let sql = self.slice_sql(stmt_start, self.pos);
                    self.top_ignored.push(SqlSkipped {
                        place,
                        sql,
                        reason: "non-rule statement (nothing to model)".to_string(),
                    });
                    prev_byte_end = self
                        .toks
                        .get(self.pos.saturating_sub(1))
                        .map_or(prev_byte_end, |t| t.end);
                    continue;
                }
                if self.eat_kw("VIEW") {
                    match self.parse_view(stmt_start) {
                        Ok(v) => {
                            views
                                .retain(|old: &ParsedView| !old.name.eq_ignore_ascii_case(&v.name));
                            views.push(v);
                        }
                        Err(s) => self.top_skipped.push(s),
                    }
                    prev_byte_end = self
                        .toks
                        .get(self.pos.saturating_sub(1))
                        .map_or(prev_byte_end, |t| t.end);
                    continue;
                }
                if self.eat_kw("UNIQUE") && self.eat_kw("INDEX") {
                    match self.parse_unique_index(stmt_start) {
                        Ok(idx) => unique_indexes.push(idx),
                        Err(s) => self.top_skipped.push(s),
                    }
                    prev_byte_end = self
                        .toks
                        .get(self.pos.saturating_sub(1))
                        .map_or(prev_byte_end, |t| t.end);
                    continue;
                }
                if self.eat_kw("INDEX") {
                    self.advance_past_stmt();
                    let sql = self.slice_sql(stmt_start, self.pos);
                    self.top_ignored.push(SqlSkipped {
                        place,
                        sql,
                        reason: "non-unique index holds no constraint".to_string(),
                    });
                    prev_byte_end = self
                        .toks
                        .get(self.pos.saturating_sub(1))
                        .map_or(prev_byte_end, |t| t.end);
                    continue;
                }
                if self.eat_kw("TRIGGER") {
                    if self.temporal {
                        match self.parse_trigger(stmt_start) {
                            Ok(tr) => triggers.push(tr),
                            Err(mut s) => {
                                // The trigger may have stopped inside its body:
                                // skip it whole, to the `END` of its `BEGIN`, so
                                // the rest of the body is not read as statements.
                                self.pos = stmt_start;
                                self.advance_past_stmt();
                                s.sql = self.slice_sql(stmt_start, self.pos);
                                self.top_skipped.push(s);
                            }
                        }
                    } else {
                        let header = self.pos;
                        if self.eat_kw("IF") {
                            let _ = self.eat_kw("NOT");
                            let _ = self.eat_kw("EXISTS");
                        }
                        let name = self.table_name().ok();
                        // The header's first `ON` names the table.
                        while self.pos < self.toks.len()
                            && !self.is_kw("ON")
                            && !self.is_kw("BEGIN")
                            && !self.is_sym(";")
                        {
                            self.pos += 1;
                        }
                        let table = if self.eat_kw("ON") {
                            self.table_name().ok()
                        } else {
                            None
                        };
                        if let Some(name) = name {
                            self.static_triggers.push((name, table, place.clone()));
                        }
                        self.pos = header;
                        self.advance_past_stmt();
                        let sql = self.slice_sql(stmt_start, self.pos);
                        self.top_skipped.push(SqlSkipped {
                            place,
                            sql,
                            reason: "triggers are not read in static mode (use --temporal)"
                                .to_string(),
                        });
                    }
                    prev_byte_end = self
                        .toks
                        .get(self.pos.saturating_sub(1))
                        .map_or(prev_byte_end, |t| t.end);
                    continue;
                }
            }
            if self.eat_kw("ALTER") {
                if self.eat_kw("TABLE") {
                    self.parse_alter_table(
                        stmt_start,
                        &mut tables,
                        &mut unique_indexes,
                        &mut triggers,
                    );
                    unique_indexes.retain(|idx| !idx.cols.is_empty());
                    prev_byte_end = self
                        .toks
                        .get(self.pos.saturating_sub(1))
                        .map_or(prev_byte_end, |t| t.end);
                    continue;
                }
                if self.eat_kw("SEQUENCE")
                    || self.eat_kw("TYPE")
                    || self.eat_kw("SCHEMA")
                    || self.eat_kw("VIEW")
                    || self.eat_kw("FUNCTION")
                    || self.eat_kw("DATABASE")
                {
                    self.advance_past_stmt();
                    let sql = self.slice_sql(stmt_start, self.pos);
                    self.top_ignored.push(SqlSkipped {
                        place,
                        sql,
                        reason: "non-rule statement (nothing to model)".to_string(),
                    });
                    prev_byte_end = self
                        .toks
                        .get(self.pos.saturating_sub(1))
                        .map_or(prev_byte_end, |t| t.end);
                    continue;
                }
            }
            if self.eat_kw("DROP") {
                self.parse_drop_stmt(
                    stmt_start,
                    &mut tables,
                    &mut unique_indexes,
                    &mut triggers,
                    &mut views,
                );
                prev_byte_end = self
                    .toks
                    .get(self.pos.saturating_sub(1))
                    .map_or(prev_byte_end, |t| t.end);
                continue;
            }
            let first_kw = match self.toks.get(stmt_start) {
                Some(Spanned {
                    tok: Tok::Word(w), ..
                }) => w.to_ascii_uppercase(),
                _ => String::new(),
            };
            // N22: top-level `-- name: foo` followed by `SELECT ...;` becomes a view `fun`.
            if first_kw == "SELECT"
                && let Some(qname) = self.named_query_comment_before(prev_byte_end, tok_start)
            {
                let saved = self.pos;
                self.reset_furthest();
                if let Some(query) = self.parse_view_query()
                    && (self.pos >= self.toks.len() || self.is_sym(";"))
                {
                    let end_before_semi = self.pos;
                    let _ = self.eat_sym(";");
                    let sql = self.slice_sql(stmt_start, end_before_semi);
                    views.push(ParsedView {
                        name: qname,
                        col_names: Vec::new(),
                        query,
                        place,
                        sql,
                    });
                    prev_byte_end = self
                        .toks
                        .get(self.pos.saturating_sub(1))
                        .map_or(prev_byte_end, |t| t.end);
                    continue;
                }
                let detail = self.stop_detail(saved);
                self.pos = saved;
                let sk = self.skip_stmt_rest(
                    stmt_start,
                    place,
                    &format!("unsupported named SELECT query `{qname}` ({detail})"),
                );
                self.top_skipped.push(sk);
                prev_byte_end = self
                    .toks
                    .get(self.pos.saturating_sub(1))
                    .map_or(prev_byte_end, |t| t.end);
                continue;
            }
            self.advance_past_stmt();
            prev_byte_end = self
                .toks
                .get(self.pos.saturating_sub(1))
                .map_or(prev_byte_end, |t| t.end);
            let sql = self.slice_sql(stmt_start, self.pos);
            if !sql.is_empty() {
                // B9/N29: non-rule statements (PRAGMA, SET, SELECT set_config,
                // transaction wrappers, ANALYZE, VACUUM, COMMENT, GRANT, REVOKE)
                // hold no constraint on rows.
                let is_pg_set_config =
                    first_kw == "SELECT" && sql.to_ascii_lowercase().contains("set_config(");
                if is_pg_set_config
                    || matches!(
                        first_kw.as_str(),
                        "PRAGMA"
                            | "DROP"
                            | "BEGIN"
                            | "COMMIT"
                            | "END"
                            | "ANALYZE"
                            | "VACUUM"
                            | "COMMENT"
                            | "SET"
                            | "GRANT"
                            | "REVOKE"
                    )
                {
                    self.top_ignored.push(SqlSkipped {
                        place,
                        sql,
                        reason: "non-rule statement (nothing to model)".to_string(),
                    });
                } else {
                    self.top_skipped.push(SqlSkipped {
                        place,
                        sql,
                        reason: "statement is not read by SQL import".to_string(),
                    });
                }
            }
        }
        Ok(ParsedSchema {
            tables,
            unique_indexes,
            triggers,
            views,
        })
    }
}

const RESERVED: &[&str] = &[
    "abstract",
    "after",
    "all",
    "always",
    "and",
    "as",
    "assert",
    "before",
    "but",
    "check",
    "disj",
    "else",
    "enum",
    "eventually",
    "exactly",
    "expect",
    "extends",
    "fact",
    "for",
    "fun",
    "historically",
    "iden",
    "iff",
    "implies",
    "in",
    "int",
    "Int",
    "let",
    "lone",
    "module",
    "no",
    "none",
    "not",
    "once",
    "one",
    "open",
    "or",
    "pred",
    "private",
    "releases",
    "run",
    "seq",
    "set",
    "sig",
    "since",
    "some",
    "steps",
    "String",
    "sum",
    "this",
    "triggered",
    "univ",
    "until",
    "var",
];

/// The names the generated model binds itself (`all x: T_row | ...`,
/// `all disj a, b: T | ...`, a trigger's row `r` or `w`, a subquery's `qN`,
/// a comprehension's `vN`, a query parameter's `pN`). A bound variable hides
/// a field of its name, as in Alloy (`CompModule.java`, `resolve`, looks up
/// local names first, at `59ba203`), so a table or column of one of these
/// names is renamed with `_sql`, as a keyword is. Enum values need no such
/// care: their atoms carry the table and column as a prefix.
const BOUND_NAMES: &[&str] = &["a", "b", "d", "r", "w", "x"];

fn is_bound_name(s: &str) -> bool {
    BOUND_NAMES.contains(&s)
        || s.strip_prefix(['q', 'v', 'p'])
            .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
}

/// A table's or column's name, with `_sql` added when the generated model
/// binds a variable of that name.
fn unbound_ident(raw: &str) -> String {
    let s = sanitize_ident(raw);
    if is_bound_name(&s) {
        format!("{s}_sql")
    } else {
        s
    }
}

fn sanitize_ident(raw: &str) -> String {
    let mut s = String::new();
    for (i, c) in raw.chars().enumerate() {
        if c.is_ascii_alphanumeric() || c == '_' {
            if i == 0 && c.is_ascii_digit() {
                s.push('_');
            }
            s.push(c);
        } else {
            s.push('_');
        }
    }
    if s.is_empty() || RESERVED.contains(&s.as_str()) {
        format!("{s}_sql")
    } else {
        s
    }
}

fn alloc_unique(base: &str, used: &mut BTreeSet<String>) -> String {
    let clean = sanitize_ident(base);
    if used.insert(clean.clone()) {
        return clean;
    }
    let mut n = 2usize;
    loop {
        let candidate = format!("{clean}_{n}");
        if !RESERVED.contains(&candidate.as_str()) && used.insert(candidate.clone()) {
            return candidate;
        }
        n += 1;
    }
}

/// Alloy formula AST with lightweight algebraic simplification so 3-valued SQL
/// translations emit clean, readable Alloy.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum AlloyF {
    True,
    False,
    Atom { text: String, neg: Option<String> },
    Not(Box<AlloyF>),
    And(Vec<AlloyF>),
    Or(Vec<AlloyF>),
}

impl AlloyF {
    fn atom(text: impl Into<String>, neg: Option<String>) -> Self {
        AlloyF::Atom {
            text: text.into(),
            neg,
        }
    }

    fn not(self) -> Self {
        match self {
            AlloyF::True => AlloyF::False,
            AlloyF::False => AlloyF::True,
            AlloyF::Not(inner) => *inner,
            AlloyF::Atom {
                text,
                neg: Some(neg),
            } => AlloyF::Atom {
                text: neg,
                neg: Some(text),
            },
            other => AlloyF::Not(Box::new(other)),
        }
    }

    fn and(self, other: Self) -> Self {
        AlloyF::and_all([self, other])
    }

    fn or(self, other: Self) -> Self {
        AlloyF::or_all([self, other])
    }

    /// The conjunction of `parts`, as folding `and` over them gives: nested
    /// conjunctions flattened one level, `true` dropped, duplicates kept
    /// once in first-seen order. A set finds the duplicates, so a long list
    /// costs `n log n`, not `n^2` per step.
    fn and_all(parts: impl IntoIterator<Item = AlloyF>) -> Self {
        match AlloyF::junction(parts, AlloyF::False, AlloyF::True, |f| match f {
            AlloyF::And(sub) => Ok(sub),
            other => Err(other),
        }) {
            Ok(items) => AlloyF::And(items),
            Err(f) => f,
        }
    }

    /// The disjunction of `parts`; see `and_all`.
    fn or_all(parts: impl IntoIterator<Item = AlloyF>) -> Self {
        match AlloyF::junction(parts, AlloyF::True, AlloyF::False, |f| match f {
            AlloyF::Or(sub) => Ok(sub),
            other => Err(other),
        }) {
            Ok(items) => AlloyF::Or(items),
            Err(f) => f,
        }
    }

    /// The distinct items of a junction, or the formula it reduces to:
    /// `absorbing` if any part is, `identity` if no item is left, the item
    /// itself if one is.
    fn junction(
        parts: impl IntoIterator<Item = AlloyF>,
        absorbing: AlloyF,
        identity: AlloyF,
        split: impl Fn(AlloyF) -> Result<Vec<AlloyF>, AlloyF>,
    ) -> Result<Vec<AlloyF>, AlloyF> {
        let mut items = Vec::new();
        let mut seen = BTreeSet::new();
        for part in parts {
            if part == absorbing {
                return Err(absorbing);
            }
            if part == identity {
                continue;
            }
            let sub = match split(part) {
                Ok(sub) => sub,
                Err(x) => vec![x],
            };
            for x in sub {
                if seen.insert(x.clone()) {
                    items.push(x);
                }
            }
        }
        match items.len() {
            0 => Err(identity),
            1 => Err(items.pop().expect("len is 1")),
            _ => Ok(items),
        }
    }

    fn render(&self) -> String {
        match self {
            // W27: use `no none` (0 relations, 0 clauses) instead of `univ = univ`,
            // which expands to the union of every top-level signature in the model
            // and defeats cone-of-influence slicing.
            AlloyF::True => "no none".to_string(),
            AlloyF::False => "some none".to_string(),
            AlloyF::Atom { text, .. } => text.clone(),
            AlloyF::Not(inner) => format!("not ({})", inner.render()),
            AlloyF::And(items) => {
                let parts: Vec<String> = items
                    .iter()
                    .map(|x| match x {
                        AlloyF::Or(_) => format!("({})", x.render()),
                        _ => x.render(),
                    })
                    .collect();
                parts.join(" and ")
            }
            AlloyF::Or(items) => {
                let parts: Vec<String> = items
                    .iter()
                    .map(|x| match x {
                        AlloyF::And(_) => format!("({})", x.render()),
                        _ => x.render(),
                    })
                    .collect();
                parts.join(" or ")
            }
        }
    }
}

/// 3-valued SQL result: `(is_true, is_false)`, mutually exclusive; neither
/// holds when the SQL expression evaluates to UNKNOWN (NULL).
#[derive(Clone, Debug)]
struct Tv {
    t: AlloyF,
    f: AlloyF,
}

#[derive(Clone, Debug)]
enum ResolvedKind {
    Int,
    Bool,
    Ordered(usize),
    Ref {
        target_table: usize,
        target_col: usize,
    },
    Enum {
        sig_name: String,
        /// Map from original SQL string value -> allocated Alloy constant name.
        values: BTreeMap<String, String>,
    },
    Domain {
        sig_name: String,
        /// Named string literals referenced in rules on this domain column.
        literals: BTreeMap<String, String>,
    },
    /// Large-constant integer column abstracted into finite ordered intervals (B63).
    IntRegion {
        sig_name: String,
        /// Ordered disjoint intervals `(lo_inclusive, hi_inclusive, alloy_const_name)`.
        intervals: Vec<(Option<i64>, Option<i64>, String)>,
    },
}

#[derive(Clone, Debug)]
struct ResolvedCol {
    sql_name: String,
    alloy_name: String,
    not_null: bool,
    unique: bool,
    kind: ResolvedKind,
}

#[derive(Clone, Debug)]
struct ResolvedTable {
    sql_name: String,
    alloy_name: String,
    /// Pool signature `{tid}_row` used in `--temporal` mode.
    row_sig_name: String,
    /// Retired-row signature `{tid}_retired` used in `--temporal` mode so a
    /// deleted row atom is never reused by a later `INSERT` (N24).
    retired_sig_name: String,
    columns: Vec<ResolvedCol>,
    col_by_lower: BTreeMap<String, usize>,
    #[allow(dead_code)]
    pks: Vec<usize>,
    uniques: Vec<Vec<usize>>,
    single_fk_actions: BTreeMap<usize, FkDeleteAction>,
    composite_fks: Vec<ResolvedCompositeFk>,
}

#[derive(Clone, Debug)]
struct ResolvedCompositeFk {
    cols: Vec<usize>,
    target_table: usize,
    target_cols: Vec<usize>,
    on_delete: FkDeleteAction,
    place: Place,
    sql: String,
}

#[derive(Clone, Debug)]
struct OrderedGroup {
    sig_name: String,
    alias: String,
}

/// Disjoint-set union over `(table_idx, col_idx)` keys for unifying shared
/// domain signatures and comparison-only ordered columns.
struct UnionFind {
    parent: BTreeMap<(usize, usize), (usize, usize)>,
}

impl UnionFind {
    fn new() -> Self {
        Self {
            parent: BTreeMap::new(),
        }
    }

    fn find(&mut self, x: (usize, usize)) -> (usize, usize) {
        let p = *self.parent.entry(x).or_insert(x);
        if p == x {
            return x;
        }
        let root = self.find(p);
        self.parent.insert(x, root);
        root
    }

    fn union(&mut self, a: (usize, usize), b: (usize, usize)) {
        let ra = self.find(a);
        let rb = self.find(b);
        if ra != rb {
            if ra < rb {
                self.parent.insert(rb, ra);
            } else {
                self.parent.insert(ra, rb);
            }
        }
    }
}

#[derive(Clone, Debug)]
struct RowBinding {
    table_idx: usize,
    row_var: Option<String>,
    primed: bool,
}

impl RowBinding {
    fn self_expr(&self) -> String {
        self.row_var.clone().unwrap_or_else(|| "this".to_string())
    }

    fn col_access(&self, tables: &[ResolvedTable], col_idx: usize) -> String {
        let cname = &tables[self.table_idx].columns[col_idx].alloy_name;
        match (&self.row_var, self.primed) {
            (Some(v), true) => format!("({v}.{cname})'"),
            (Some(v), false) => format!("{v}.{cname}"),
            (None, true) => format!("{cname}'"),
            (None, false) => cname.clone(),
        }
    }

    fn col_nonnull(&self, tables: &[ResolvedTable], col_idx: usize) -> AlloyF {
        let col = &tables[self.table_idx].columns[col_idx];
        if col.not_null {
            AlloyF::True
        } else {
            let acc = self.col_access(tables, col_idx);
            AlloyF::atom(format!("some {acc}"), Some(format!("no {acc}")))
        }
    }
}

#[derive(Clone, Debug)]
struct ResolvedColRef {
    binding: RowBinding,
    col_idx: usize,
}

/// Resolved Alloy type of a SQL query parameter (`:name`, `$1`, `?1`, B44).
#[derive(Clone, Debug, PartialEq, Eq)]
enum ParamKind {
    /// Row atom of table `ti` (`T_row` in temporal mode, `T` in static mode).
    Row(usize),
    Int,
    Bool,
    Ordered(usize),
    Atom(String),
}

impl ParamKind {
    fn alloy_type(&self, tables: &[ResolvedTable], ordered: &[OrderedGroup]) -> String {
        match self {
            ParamKind::Row(ti) => tables[*ti].row_sig_name.clone(),
            ParamKind::Int => "Int".to_string(),
            ParamKind::Bool => "SqlBool".to_string(),
            ParamKind::Ordered(gid) => ordered[*gid].sig_name.clone(),
            ParamKind::Atom(sig) => sig.clone(),
        }
    }
}

fn is_date_unit(raw: &str) -> bool {
    matches!(
        raw.trim().to_ascii_lowercase().as_str(),
        "year" | "years" | "month" | "months" | "day" | "days"
    )
}

fn normalize_date_unit(raw: &str) -> String {
    match raw.trim().to_ascii_lowercase().as_str() {
        "year" | "years" => "years".to_string(),
        "month" | "months" => "months".to_string(),
        _ => "days".to_string(),
    }
}

fn parse_date_shift_literal(low: &str) -> Option<(i64, String)> {
    let mut parts = low.split_whitespace();
    let num_s = parts.next()?;
    let unit = parts.next()?;
    if parts.next().is_some() || !is_date_unit(unit) {
        return None;
    }
    let clean = num_s.strip_prefix('+').unwrap_or(num_s);
    Some((clean.parse::<i64>().ok()?, normalize_date_unit(unit)))
}

struct EmitCtx<'a> {
    tables: &'a [ResolvedTable],
    table_by_lower: &'a BTreeMap<String, usize>,
    ordered: &'a [OrderedGroup],
    /// Index of the shared ordered date/month group when `strftime` is used (N30).
    date_ord_gid: Option<usize>,
    /// Date format string (`"%Y-%m"`, `"%Y-%m-%d"`, etc.) seen in `strftime` (B48).
    date_format: Option<String>,
    /// Source sig names mapped to the date order via `unixepoch` (`"Int"` or ordered sig name, N30).
    date_maps: BTreeSet<String>,
    /// Shift kinds applied to dates: key -> `(constant amount if fixed, unit)` (B48, N30).
    date_shifts: BTreeMap<String, (Option<i64>, String)>,
    /// Constant-offset shifts on ordered columns: `field -> (ordered_gid, delta)` (B61).
    ord_shifts: BTreeMap<String, (usize, i64)>,
    /// Default row binding for unqualified column names (e.g. `this` or subquery row).
    default: Option<RowBinding>,
    /// Default derived-table alias for unqualified column names when the sole `FROM` item is a subquery/view (B55).
    default_derived_alias: Option<String>,
    /// Named qualifier bindings (lowercased), such as `"new"`, `"old"`, table name, or alias.
    quals: BTreeMap<String, RowBinding>,
    /// Derived-table column definitions `(alias_lower, col_lower) -> rewritten SqlExpr` (N18).
    derived_cols: BTreeMap<(String, String), SqlExpr>,
    /// Bound query parameters: lowercase SQL param name -> `(alloy_var, ParamKind)` (B44).
    params: BTreeMap<String, (String, ParamKind)>,
    /// Whether `EXISTS (SELECT ...)` subqueries are allowed (triggers only).
    allow_exists: bool,
    /// True inside `AFTER` triggers so `EXISTS`/`SELECT` subqueries read post-state
    /// tables (`T'`) and post-state columns (`(q.c)'`).
    subquery_primed: bool,
    /// Counter for unique subquery variable names `q1`, `q2`, ...
    sub_counter: usize,
    /// Collected integer literals for bitwidth calculation.
    int_lits: Vec<i64>,
    /// Subset signatures for simple text-shape checks `(domain_sig, kind) -> chk_sig` (W26).
    text_check_sigs: &'a BTreeMap<(String, SqlTextCheckKind), String>,
}

impl<'a> EmitCtx<'a> {
    fn for_table(
        tables: &'a [ResolvedTable],
        table_by_lower: &'a BTreeMap<String, usize>,
        ordered: &'a [OrderedGroup],
        text_check_sigs: &'a BTreeMap<(String, SqlTextCheckKind), String>,
        table_idx: usize,
        row_var: Option<&str>,
    ) -> Self {
        let binding = RowBinding {
            table_idx,
            row_var: row_var.map(str::to_string),
            primed: false,
        };
        let mut quals = BTreeMap::new();
        quals.insert(
            tables[table_idx].sql_name.to_ascii_lowercase(),
            binding.clone(),
        );
        Self {
            tables,
            table_by_lower,
            ordered,
            date_ord_gid: None,
            date_format: None,
            date_maps: BTreeSet::new(),
            date_shifts: BTreeMap::new(),
            ord_shifts: BTreeMap::new(),
            default: Some(binding),
            default_derived_alias: None,
            quals,
            derived_cols: BTreeMap::new(),
            params: BTreeMap::new(),
            allow_exists: false,
            subquery_primed: false,
            sub_counter: 0,
            int_lits: Vec::new(),
            text_check_sigs,
        }
    }

    fn lookup_derived(&self, qual: &Option<String>, name: &str) -> Option<SqlExpr> {
        match qual {
            Some(q) => self
                .derived_cols
                .get(&(q.to_ascii_lowercase(), name.to_ascii_lowercase()))
                .cloned(),
            None => {
                let da = self.default_derived_alias.as_ref()?;
                self.derived_cols
                    .get(&(da.clone(), name.to_ascii_lowercase()))
                    .cloned()
            }
        }
    }

    fn is_complex_value(&self, expr: &SqlExpr) -> bool {
        if is_complex_value(expr) {
            return true;
        }
        if let SqlExpr::Col { qual, name } = expr {
            return self.lookup_derived(qual, name).is_some();
        }
        false
    }

    fn resolve_col(&self, qual: &Option<String>, name: &str) -> Result<ResolvedColRef, String> {
        // B55: unwrap derived-table / expanded-view column aliases transparently.
        let mut cur_q = qual.clone();
        let mut cur_n = name.to_string();
        for _ in 0..16 {
            if let Some(SqlExpr::Col { qual: dq, name: dn }) = self.lookup_derived(&cur_q, &cur_n) {
                cur_q = dq;
                cur_n = dn;
            } else {
                break;
            }
        }
        let binding = match &cur_q {
            Some(q) => self
                .quals
                .get(&q.to_ascii_lowercase())
                .cloned()
                .ok_or_else(|| format!("unknown qualifier `{q}` in `{q}.{cur_n}`"))?,
            None => self
                .default
                .clone()
                .ok_or_else(|| format!("unqualified column `{cur_n}` requires NEW. or OLD."))?,
        };
        let t = &self.tables[binding.table_idx];
        let col_idx = t
            .col_by_lower
            .get(&cur_n.to_ascii_lowercase())
            .copied()
            .ok_or_else(|| format!("unknown column `{cur_n}` on table `{}`", t.sql_name))?;
        Ok(ResolvedColRef { binding, col_idx })
    }

    fn merge_sub_ctx(&mut self, sub: &EmitCtx<'_>) {
        self.sub_counter = self.sub_counter.max(sub.sub_counter);
        self.int_lits.extend(sub.int_lits.iter().copied());
        if self.date_format.is_none() {
            self.date_format = sub.date_format.clone();
        }
        self.date_maps.extend(sub.date_maps.iter().cloned());
        for (k, v) in &sub.date_shifts {
            self.date_shifts
                .entry(k.clone())
                .or_insert_with(|| v.clone());
        }
        for (k, v) in &sub.ord_shifts {
            self.ord_shifts.entry(k.clone()).or_insert(*v);
        }
    }

    fn note_int(&mut self, n: i64) -> Result<(), String> {
        // LOGIC.md 16.1 / MODEL_CODES: max bitwidth is 16 (-32768..32767).
        if !(-32768..=32767).contains(&n) {
            return Err(format!(
                "integer literal {n} exceeds Elinvar's 16-bit Int range (-32768..32767)"
            ));
        }
        self.int_lits.push(n);
        Ok(())
    }

    fn emit_tv_in_list(
        &mut self,
        expr: &SqlExpr,
        list: &[SqlLit],
        negated: bool,
    ) -> Result<Tv, String> {
        if self.is_complex_value(expr) {
            let list_c = list.to_vec();
            return self.emit_with_value(expr, &mut |ctx, val| {
                ctx.emit_tv(&SqlExpr::InList {
                    expr: Box::new(val.clone()),
                    list: list_c.clone(),
                    negated,
                })
            });
        }
        if matches!(expr, SqlExpr::Lit(SqlLit::Null)) {
            return Ok(Tv {
                t: AlloyF::False,
                f: AlloyF::False,
            });
        }
        let SqlExpr::Col { qual, name } = expr else {
            return Err("IN requires a column on the left-hand side".to_string());
        };
        let cr = self.resolve_col(qual, name)?;
        let has_null = list.iter().any(|l| matches!(l, SqlLit::Null));
        if has_null {
            // Desugar to OR of comparisons so NULL in the IN list keeps SQL semantics.
            let mut iter = list.iter();
            let first = iter.next().expect("non-empty IN list");
            let mut acc = SqlExpr::Cmp(
                Box::new(expr.clone()),
                "=".to_string(),
                Box::new(SqlExpr::Lit(first.clone())),
            );
            for item in iter {
                let c = SqlExpr::Cmp(
                    Box::new(expr.clone()),
                    "=".to_string(),
                    Box::new(SqlExpr::Lit(item.clone())),
                );
                acc = SqlExpr::Or(Box::new(acc), Box::new(c));
            }
            let full = if negated {
                SqlExpr::Not(Box::new(acc))
            } else {
                acc
            };
            return self.emit_tv(&full);
        }
        let nonnull = cr.binding.col_nonnull(self.tables, cr.col_idx);
        let col = &self.tables[cr.binding.table_idx].columns[cr.col_idx];
        let acc = cr.binding.col_access(self.tables, cr.col_idx);
        let in_set = match &col.kind {
            ResolvedKind::Enum { values, .. } => {
                let mut names = Vec::new();
                for lit in list {
                    let SqlLit::Str(s) = lit else {
                        return Err(format!(
                            "non-string literal in IN list for enum column `{}`",
                            col.sql_name
                        ));
                    };
                    let Some(ev) = values.get(s) else {
                        return Err(format!(
                            "string `{s}` is not in column `{}`'s declared values",
                            col.sql_name
                        ));
                    };
                    names.push(ev.clone());
                }
                let set = names.join(" + ");
                AlloyF::atom(
                    format!("{acc} in ({set})"),
                    Some(format!("{acc} not in ({set})")),
                )
            }
            ResolvedKind::Domain { literals, .. } => {
                let mut names = Vec::new();
                for lit in list {
                    let SqlLit::Str(s) = lit else {
                        return Err(format!(
                            "non-string literal in IN list for text column `{}`",
                            col.sql_name
                        ));
                    };
                    let Some(ev) = literals.get(s) else {
                        return Err(format!(
                            "string `{s}` was not registered for column `{}`",
                            col.sql_name
                        ));
                    };
                    names.push(ev.clone());
                }
                let set = names.join(" + ");
                AlloyF::atom(
                    format!("{acc} in ({set})"),
                    Some(format!("{acc} not in ({set})")),
                )
            }
            ResolvedKind::Int => {
                let mut eqs = Vec::new();
                for lit in list {
                    let SqlLit::Num(n) = lit else {
                        return Err(format!(
                            "non-integer literal in IN list for integer column `{}`",
                            col.sql_name
                        ));
                    };
                    self.note_int(*n)?;
                    let eq = AlloyF::atom(
                        format!("int[{acc}] = {n}"),
                        Some(format!("int[{acc}] != {n}")),
                    );
                    eqs.push(eq);
                }
                AlloyF::or_all(eqs)
            }
            ResolvedKind::IntRegion { intervals, .. } => {
                let mut names = Vec::new();
                for lit in list {
                    let SqlLit::Num(n) = lit else {
                        return Err(format!(
                            "non-integer literal in IN list for integer column `{}`",
                            col.sql_name
                        ));
                    };
                    if let Some((_, _, atom)) = intervals
                        .iter()
                        .find(|(lo, hi, _)| *lo == Some(*n) && *hi == Some(*n))
                    {
                        names.push(atom.clone());
                    } else if let Some((_, _, atom)) = intervals.iter().find(|(lo, hi, _)| {
                        lo.is_none_or(|l| *n >= l) && hi.is_none_or(|h| *n <= h)
                    }) {
                        names.push(atom.clone());
                    }
                }
                if names.is_empty() {
                    AlloyF::False
                } else {
                    let set = names.join(" + ");
                    AlloyF::atom(
                        format!("{acc} in ({set})"),
                        Some(format!("{acc} not in ({set})")),
                    )
                }
            }
            ResolvedKind::Bool => {
                let mut disj = AlloyF::False;
                for lit in list {
                    let b = match lit {
                        SqlLit::Bool(b) => *b,
                        SqlLit::Num(0) => false,
                        SqlLit::Num(1) => true,
                        _ => {
                            return Err(format!(
                                "non-boolean literal in IN list for boolean column `{}`",
                                col.sql_name
                            ));
                        }
                    };
                    let bname = if b { "SqlTrue" } else { "SqlFalse" };
                    disj = disj.or(AlloyF::atom(
                        format!("{acc} = {bname}"),
                        Some(format!("{acc} != {bname}")),
                    ));
                }
                disj
            }
            _ => {
                return Err(format!(
                    "IN list is not supported on column `{}`",
                    col.sql_name
                ));
            }
        };
        let t = nonnull.clone().and(in_set.clone());
        let f = nonnull.and(in_set.not());
        if negated {
            Ok(Tv { t: f, f: t })
        } else {
            Ok(Tv { t, f })
        }
    }

    fn emit_tv_text_check(
        &mut self,
        col: &SqlExpr,
        kind: &SqlTextCheckKind,
        negated: bool,
    ) -> Result<Tv, String> {
        if self.is_complex_value(col) {
            let kind_c = kind.clone();
            return self.emit_with_value(col, &mut |ctx, val| {
                ctx.emit_tv(&SqlExpr::TextCheck {
                    col: Box::new(val.clone()),
                    kind: kind_c.clone(),
                    negated,
                })
            });
        }
        let SqlExpr::Col { qual, name } = col else {
            return Err("text check requires a column operand".to_string());
        };
        let r = self.resolve_col(qual, name)?;
        let col_def = &self.tables[r.binding.table_idx].columns[r.col_idx];
        let acc = r.binding.col_access(self.tables, r.col_idx);
        let nonnull = r.binding.col_nonnull(self.tables, r.col_idx);
        let in_set = match &col_def.kind {
            ResolvedKind::Enum { values, .. } => {
                let matched: Vec<String> = values
                    .iter()
                    .filter(|(raw, _)| eval_sql_text_check(raw, kind))
                    .map(|(_, sym)| sym.clone())
                    .collect();
                if matched.is_empty() {
                    AlloyF::False
                } else {
                    let set = matched.join(" + ");
                    AlloyF::atom(
                        format!("{acc} in ({set})"),
                        Some(format!("{acc} not in ({set})")),
                    )
                }
            }
            ResolvedKind::Domain { sig_name, .. } => {
                let Some(chk_sig) = self.text_check_sigs.get(&(sig_name.clone(), kind.clone()))
                else {
                    return Err(format!(
                        "text check subset signature missing for column `{}`",
                        col_def.sql_name
                    ));
                };
                AlloyF::atom(
                    format!("{acc} in {chk_sig}"),
                    Some(format!("{acc} not in {chk_sig}")),
                )
            }
            ResolvedKind::Ordered(gid) => {
                let sig_name = &self.ordered[*gid].sig_name;
                let Some(chk_sig) = self.text_check_sigs.get(&(sig_name.clone(), kind.clone()))
                else {
                    return Err(format!(
                        "text check on non-text column `{}` is not supported",
                        col_def.sql_name
                    ));
                };
                AlloyF::atom(
                    format!("{acc} in {chk_sig}"),
                    Some(format!("{acc} not in {chk_sig}")),
                )
            }
            _ => {
                return Err(format!(
                    "text check on non-text column `{}` is not supported",
                    col_def.sql_name
                ));
            }
        };
        let t = nonnull.clone().and(in_set.clone());
        let f = nonnull.and(in_set.not());
        if negated {
            Ok(Tv { t: f, f: t })
        } else {
            Ok(Tv { t, f })
        }
    }

    fn emit_tv_in_subquery(
        &mut self,
        expr: &SqlExpr,
        select: &SqlSelect,
        negated: bool,
    ) -> Result<Tv, String> {
        if !self.allow_exists {
            return Err("IN (SELECT ...) subqueries are only supported in triggers".to_string());
        }
        if self.is_complex_value(expr) {
            let sel_c = select.clone();
            return self.emit_with_value(expr, &mut |ctx, val| {
                ctx.emit_tv(&SqlExpr::InSubquery {
                    expr: Box::new(val.clone()),
                    select: Box::new(sel_c.clone()),
                    negated,
                })
            });
        }
        let SqlSelectProj::Expr(proj_expr) = &select.proj else {
            return Err("IN (SELECT ...) requires a column projection in SELECT".to_string());
        };
        let (decls, match_cond, mut sub_ctx) = self.build_select_scope(select)?;
        let cmp_tv = sub_ctx.emit_tv(&SqlExpr::Cmp(
            Box::new(expr.clone()),
            "=".to_string(),
            proj_expr.clone(),
        ))?;
        let proj_null = sub_ctx
            .emit_tv(&SqlExpr::IsNull(proj_expr.clone(), true))?
            .t;
        self.merge_sub_ctx(&sub_ctx);
        let decl_str = decls.join(", ");
        let empty_sub = AlloyF::atom(
            format!("(no {decl_str} | {})", match_cond.render()),
            Some(format!("(some {decl_str} | {})", match_cond.render())),
        );
        let match_eq = match_cond.clone().and(cmp_tv.t.clone());
        let some_eq = AlloyF::atom(
            format!("(some {decl_str} | {})", match_eq.render()),
            Some(format!("(no {decl_str} | {})", match_eq.render())),
        );
        let match_eq_or_null = match_cond.and(cmp_tv.t.or(proj_null));
        let no_eq_or_null = AlloyF::atom(
            format!("(no {decl_str} | {})", match_eq_or_null.render()),
            Some(format!("(some {decl_str} | {})", match_eq_or_null.render())),
        );
        let lhs_nn = self
            .emit_tv(&SqlExpr::IsNull(Box::new(expr.clone()), false))?
            .t;
        // SQL 3-valued IN semantics:
        // TRUE  iff some row matches and equals lhs;
        // FALSE iff subquery is empty OR (lhs is non-null and no matching row equals lhs or is NULL).
        let t = some_eq;
        let f = empty_sub.or(lhs_nn.and(no_eq_or_null));
        if negated {
            Ok(Tv { t: f, f: t })
        } else {
            Ok(Tv { t, f })
        }
    }

    fn emit_tv(&mut self, expr: &SqlExpr) -> Result<Tv, String> {
        match expr {
            SqlExpr::And(a, b) => {
                let ta = self.emit_tv(a)?;
                let tb = self.emit_tv(b)?;
                Ok(Tv {
                    t: ta.t.and(tb.t),
                    f: ta.f.or(tb.f),
                })
            }
            SqlExpr::Or(a, b) => {
                let ta = self.emit_tv(a)?;
                let tb = self.emit_tv(b)?;
                Ok(Tv {
                    t: ta.t.or(tb.t),
                    f: ta.f.and(tb.f),
                })
            }
            SqlExpr::Not(a) => {
                let ta = self.emit_tv(a)?;
                Ok(Tv { t: ta.f, f: ta.t })
            }
            SqlExpr::Lit(SqlLit::Bool(true)) => Ok(Tv {
                t: AlloyF::True,
                f: AlloyF::False,
            }),
            SqlExpr::Lit(SqlLit::Bool(false)) => Ok(Tv {
                t: AlloyF::False,
                f: AlloyF::True,
            }),
            SqlExpr::Lit(SqlLit::Null) => Ok(Tv {
                t: AlloyF::False,
                f: AlloyF::False,
            }),
            SqlExpr::IsNull(inner, is_null) => {
                if self.is_complex_value(inner) {
                    let flag = *is_null;
                    return self.emit_with_value(inner, &mut |ctx, val| {
                        ctx.emit_tv(&SqlExpr::IsNull(Box::new(val.clone()), flag))
                    });
                }
                let null_f = match inner.as_ref() {
                    SqlExpr::Col { qual, name } => {
                        let cr = self.resolve_col(qual, name)?;
                        cr.binding.col_nonnull(self.tables, cr.col_idx).not()
                    }
                    SqlExpr::Lit(SqlLit::Null) => AlloyF::True,
                    SqlExpr::Lit(_) | SqlExpr::Param(_) => AlloyF::False,
                    SqlExpr::Strftime { base, shift, .. } => {
                        let base_null = self.emit_tv(&SqlExpr::IsNull(base.clone(), true))?.t;
                        if let Some(sh) = shift {
                            let sh_null = self.emit_tv(&SqlExpr::IsNull(sh.clone(), true))?.t;
                            base_null.or(sh_null)
                        } else {
                            base_null
                        }
                    }
                    other if other.is_boolean_expr() => {
                        let tv = self.emit_tv(other)?;
                        tv.t.not().and(tv.f.not())
                    }
                    _ => return Err("unsupported expression in IS NULL".to_string()),
                };
                if *is_null {
                    Ok(Tv {
                        t: null_f.clone(),
                        f: null_f.not(),
                    })
                } else {
                    Ok(Tv {
                        t: null_f.clone().not(),
                        f: null_f,
                    })
                }
            }
            SqlExpr::Between {
                expr,
                lo,
                hi,
                negated,
            } => {
                let ge = SqlExpr::Cmp(expr.clone(), ">=".to_string(), lo.clone());
                let le = SqlExpr::Cmp(expr.clone(), "<=".to_string(), hi.clone());
                let both = SqlExpr::And(Box::new(ge), Box::new(le));
                let full = if *negated {
                    SqlExpr::Not(Box::new(both))
                } else {
                    both
                };
                self.emit_tv(&full)
            }
            SqlExpr::InList {
                expr,
                list,
                negated,
            } => self.emit_tv_in_list(expr, list, *negated),
            SqlExpr::TextCheck { col, kind, negated } => {
                self.emit_tv_text_check(col, kind, *negated)
            }
            SqlExpr::TextFn { .. } => Err("unsupported text function expression".to_string()),
            SqlExpr::InSubquery {
                expr,
                select,
                negated,
            } => self.emit_tv_in_subquery(expr, select, *negated),
            SqlExpr::Is(a, b, positive) => {
                if self.is_complex_value(a) {
                    let b_c = b.clone();
                    let pos = *positive;
                    return self.emit_with_value(a, &mut |ctx, va| {
                        ctx.emit_tv(&SqlExpr::Is(Box::new(va.clone()), b_c.clone(), pos))
                    });
                }
                if self.is_complex_value(b) {
                    let a_c = a.clone();
                    let pos = *positive;
                    return self.emit_with_value(b, &mut |ctx, vb| {
                        ctx.emit_tv(&SqlExpr::Is(a_c.clone(), Box::new(vb.clone()), pos))
                    });
                }
                let eq_f = if a.is_boolean_expr() || b.is_boolean_expr() {
                    let ta = self.emit_bool_operand(a)?;
                    let tb = self.emit_bool_operand(b)?;
                    let both_t = ta.t.clone().and(tb.t.clone());
                    let both_f = ta.f.clone().and(tb.f.clone());
                    let both_u = ta.t.not().and(ta.f.not()).and(tb.t.not()).and(tb.f.not());
                    both_t.or(both_f).or(both_u)
                } else if matches!(a.as_ref(), SqlExpr::Lit(SqlLit::Null)) {
                    self.emit_tv(&SqlExpr::IsNull(b.clone(), true))?.t
                } else if matches!(b.as_ref(), SqlExpr::Lit(SqlLit::Null)) {
                    self.emit_tv(&SqlExpr::IsNull(a.clone(), true))?.t
                } else {
                    let (nn_a, nn_b, eq_atom, _) = self.emit_value_cmp(a, "=", b)?;
                    let both_null = nn_a.clone().not().and(nn_b.clone().not());
                    let both_eq = nn_a.and(nn_b).and(eq_atom);
                    both_null.or(both_eq)
                };
                if *positive {
                    Ok(Tv {
                        t: eq_f.clone(),
                        f: eq_f.not(),
                    })
                } else {
                    Ok(Tv {
                        t: eq_f.clone().not(),
                        f: eq_f,
                    })
                }
            }
            SqlExpr::Cmp(a, op, b) => {
                if self.is_complex_value(a) {
                    let op_c = op.clone();
                    let b_c = b.clone();
                    return self.emit_with_value(a, &mut |ctx, va| {
                        ctx.emit_tv(&SqlExpr::Cmp(
                            Box::new(va.clone()),
                            op_c.clone(),
                            b_c.clone(),
                        ))
                    });
                }
                if self.is_complex_value(b) {
                    let a_c = a.clone();
                    let op_c = op.clone();
                    return self.emit_with_value(b, &mut |ctx, vb| {
                        ctx.emit_tv(&SqlExpr::Cmp(
                            a_c.clone(),
                            op_c.clone(),
                            Box::new(vb.clone()),
                        ))
                    });
                }
                // N30: evaluate looked-up / conditional shift or base expressions
                // inside `strftime(...)` via CPS (`ifnull`, scalar subquery, `CASE`).
                if let SqlExpr::Strftime {
                    format,
                    base,
                    unixepoch,
                    shift,
                    shift_unit,
                } = a.as_ref()
                {
                    if self.is_complex_value(base) {
                        let fmt_c = format.clone();
                        let unix = *unixepoch;
                        let sh_c = shift.clone();
                        let unit_c = shift_unit.clone();
                        let op_c = op.clone();
                        let b_c = b.clone();
                        return self.emit_with_value(base, &mut |ctx, base_val| {
                            if matches!(base_val, SqlExpr::Lit(SqlLit::Null)) {
                                return Ok(Tv {
                                    t: AlloyF::False,
                                    f: AlloyF::False,
                                });
                            }
                            let new_a = SqlExpr::Strftime {
                                format: fmt_c.clone(),
                                base: Box::new(base_val.clone()),
                                unixepoch: unix,
                                shift: sh_c.clone(),
                                shift_unit: unit_c.clone(),
                            };
                            ctx.emit_tv(&SqlExpr::Cmp(Box::new(new_a), op_c.clone(), b_c.clone()))
                        });
                    }
                    if let Some(sh) = shift
                        && self.is_complex_value(sh)
                    {
                        let fmt_c = format.clone();
                        let base_c = base.clone();
                        let unix = *unixepoch;
                        let unit_c = shift_unit.clone();
                        let op_c = op.clone();
                        let b_c = b.clone();
                        return self.emit_with_value(sh, &mut |ctx, sh_val| {
                            if matches!(sh_val, SqlExpr::Lit(SqlLit::Null)) {
                                return Ok(Tv {
                                    t: AlloyF::False,
                                    f: AlloyF::False,
                                });
                            }
                            let new_a = SqlExpr::Strftime {
                                format: fmt_c.clone(),
                                base: base_c.clone(),
                                unixepoch: unix,
                                shift: Some(Box::new(sh_val.clone())),
                                shift_unit: unit_c.clone(),
                            };
                            ctx.emit_tv(&SqlExpr::Cmp(Box::new(new_a), op_c.clone(), b_c.clone()))
                        });
                    }
                }
                if let SqlExpr::Strftime {
                    format,
                    base,
                    unixepoch,
                    shift,
                    shift_unit,
                } = b.as_ref()
                {
                    if self.is_complex_value(base) {
                        let fmt_c = format.clone();
                        let unix = *unixepoch;
                        let sh_c = shift.clone();
                        let unit_c = shift_unit.clone();
                        let a_c = a.clone();
                        let op_c = op.clone();
                        return self.emit_with_value(base, &mut |ctx, base_val| {
                            if matches!(base_val, SqlExpr::Lit(SqlLit::Null)) {
                                return Ok(Tv {
                                    t: AlloyF::False,
                                    f: AlloyF::False,
                                });
                            }
                            let new_b = SqlExpr::Strftime {
                                format: fmt_c.clone(),
                                base: Box::new(base_val.clone()),
                                unixepoch: unix,
                                shift: sh_c.clone(),
                                shift_unit: unit_c.clone(),
                            };
                            ctx.emit_tv(&SqlExpr::Cmp(a_c.clone(), op_c.clone(), Box::new(new_b)))
                        });
                    }
                    if let Some(sh) = shift
                        && self.is_complex_value(sh)
                    {
                        let fmt_c = format.clone();
                        let base_c = base.clone();
                        let unix = *unixepoch;
                        let unit_c = shift_unit.clone();
                        let a_c = a.clone();
                        let op_c = op.clone();
                        return self.emit_with_value(sh, &mut |ctx, sh_val| {
                            if matches!(sh_val, SqlExpr::Lit(SqlLit::Null)) {
                                return Ok(Tv {
                                    t: AlloyF::False,
                                    f: AlloyF::False,
                                });
                            }
                            let new_b = SqlExpr::Strftime {
                                format: fmt_c.clone(),
                                base: base_c.clone(),
                                unixepoch: unix,
                                shift: Some(Box::new(sh_val.clone())),
                                shift_unit: unit_c.clone(),
                            };
                            ctx.emit_tv(&SqlExpr::Cmp(a_c.clone(), op_c.clone(), Box::new(new_b)))
                        });
                    }
                }
                if matches!(a.as_ref(), SqlExpr::Lit(SqlLit::Null))
                    || matches!(b.as_ref(), SqlExpr::Lit(SqlLit::Null))
                {
                    return Ok(Tv {
                        t: AlloyF::False,
                        f: AlloyF::False,
                    });
                }
                if let (SqlExpr::Add(terms), SqlExpr::Lit(SqlLit::Num(k))) =
                    (a.as_ref(), b.as_ref())
                {
                    return self.emit_bool_sum_cmp(terms, op, *k);
                }
                if let (SqlExpr::Lit(SqlLit::Num(k)), SqlExpr::Add(terms)) =
                    (a.as_ref(), b.as_ref())
                {
                    let norm = if op == "<>" { "!=" } else { op.as_str() };
                    return self.emit_bool_sum_cmp(terms, flip_op(norm), *k);
                }
                if a.is_boolean_expr() || b.is_boolean_expr() {
                    let ta = self.emit_bool_operand(a)?;
                    let tb = self.emit_bool_operand(b)?;
                    return self.emit_bool_cmp(&ta, op, &tb);
                }
                let (nn_a, nn_b, cmp_t, cmp_f) = self.emit_value_cmp(a, op, b)?;
                let both = nn_a.and(nn_b);
                Ok(Tv {
                    t: both.clone().and(cmp_t),
                    f: both.and(cmp_f),
                })
            }
            SqlExpr::Exists(sel) => {
                if !self.allow_exists {
                    return Err("EXISTS subqueries are only supported in triggers".to_string());
                }
                let (decls, body, sub_ctx) = self.build_select_scope(sel)?;
                self.merge_sub_ctx(&sub_ctx);
                let decl_str = decls.join(", ");
                let (pos, neg) = if decls.len() == 1 && body == AlloyF::True {
                    let tname = decls[0].split(": ").nth(1).unwrap_or("");
                    (format!("some {tname}"), format!("no {tname}"))
                } else {
                    (
                        format!("(some {decl_str} | {})", body.render()),
                        format!("(no {decl_str} | {})", body.render()),
                    )
                };
                Ok(Tv {
                    t: AlloyF::atom(pos.clone(), Some(neg.clone())),
                    f: AlloyF::atom(neg, Some(pos)),
                })
            }
            SqlExpr::ScalarSubquery(_) | SqlExpr::Coalesce(_) | SqlExpr::Case { .. } => {
                self.emit_with_value(expr, &mut |ctx, val| ctx.emit_tv(val))
            }
            SqlExpr::Add(_) => Err("sum expression must be compared with a number".to_string()),
            SqlExpr::Col { qual, name } => {
                let cr = self.resolve_col(qual, name)?;
                let col = &self.tables[cr.binding.table_idx].columns[cr.col_idx];
                if matches!(col.kind, ResolvedKind::Bool) {
                    let nn = cr.binding.col_nonnull(self.tables, cr.col_idx);
                    let acc = cr.binding.col_access(self.tables, cr.col_idx);
                    return Ok(Tv {
                        t: nn.clone().and(AlloyF::atom(
                            format!("{acc} = SqlTrue"),
                            Some(format!("{acc} != SqlTrue")),
                        )),
                        f: nn.and(AlloyF::atom(
                            format!("{acc} = SqlFalse"),
                            Some(format!("{acc} != SqlFalse")),
                        )),
                    });
                }
                Err(format!(
                    "non-boolean column `{}` used directly as a condition",
                    col.sql_name
                ))
            }
            SqlExpr::Lit(SqlLit::Num(0)) => Ok(Tv {
                t: AlloyF::False,
                f: AlloyF::True,
            }),
            SqlExpr::Lit(SqlLit::Num(_)) => Ok(Tv {
                t: AlloyF::True,
                f: AlloyF::False,
            }),
            SqlExpr::Lit(SqlLit::Str(_)) => {
                Err("string literal cannot be used directly as a condition".to_string())
            }
            SqlExpr::Strftime { .. } => {
                Err("strftime expression cannot be used directly as a condition".to_string())
            }
            SqlExpr::Param(pname) => {
                let Some((pvar, pkind)) = self.params.get(&pname.to_ascii_lowercase()) else {
                    return Err(format!("untyped query parameter `:{pname}`"));
                };
                if *pkind == ParamKind::Bool {
                    Ok(Tv {
                        t: AlloyF::atom(format!("{pvar} = SqlTrue"), None),
                        f: AlloyF::atom(format!("{pvar} = SqlFalse"), None),
                    })
                } else {
                    Err(format!(
                        "query parameter `:{pname}` cannot be used directly as a condition"
                    ))
                }
            }
        }
    }

    /// Builds quantifier declarations, combined `ON`/`WHERE` condition, and a
    /// child [`EmitCtx`] for a `SELECT ... FROM ... [JOIN ...] [WHERE ...]`,
    /// including derived tables `FROM (SELECT ... AS col FROM ...) alias` (N18).
    fn build_select_scope(
        &mut self,
        sel: &SqlSelect,
    ) -> Result<(Vec<String>, AlloyF, EmitCtx<'a>), String> {
        let mut sub_quals = self.quals.clone();
        let mut sub_derived = self.derived_cols.clone();
        let mut decls = Vec::new();
        let mut cond = AlloyF::True;
        let mut first_bind: Option<RowBinding> = None;
        let mut first_derived_alias: Option<String> = None;
        let mut seen_tables: BTreeSet<String> = BTreeSet::new();

        for item in &sel.from {
            match &item.source {
                SqlFromSource::Table(table) => {
                    let tkey = table.to_ascii_lowercase();
                    let Some(&sub_ti) = self.table_by_lower.get(&tkey) else {
                        return Err(format!("subquery references unknown table `{table}`"));
                    };
                    self.sub_counter += 1;
                    let qvar = format!("q{}", self.sub_counter);
                    let sub_t = &self.tables[sub_ti];
                    let bind = RowBinding {
                        table_idx: sub_ti,
                        row_var: Some(qvar.clone()),
                        primed: self.subquery_primed,
                    };
                    if first_bind.is_none() {
                        first_bind = Some(bind.clone());
                    }
                    if seen_tables.insert(tkey.clone()) {
                        sub_quals.insert(tkey, bind.clone());
                    }
                    if let Some(a) = &item.alias {
                        sub_quals.insert(a.to_ascii_lowercase(), bind.clone());
                    }
                    if self.subquery_primed {
                        decls.push(format!("{qvar}: {}'", sub_t.alloy_name));
                    } else {
                        decls.push(format!("{qvar}: {}", sub_t.alloy_name));
                    }
                }
                SqlFromSource::Subquery { select, cols } => {
                    let (inner_decls, inner_cond, inner_ctx) = self.build_select_scope(select)?;
                    self.sub_counter = inner_ctx.sub_counter + 1;
                    self.int_lits.extend(inner_ctx.int_lits);
                    decls.extend(inner_decls);
                    cond = cond.and(inner_cond);
                    let tag = self.sub_counter;
                    let mut remap: BTreeMap<String, String> = BTreeMap::new();
                    for (k, v) in &inner_ctx.quals {
                        let new_k = format!("__sub{tag}_{k}");
                        sub_quals.insert(new_k.clone(), v.clone());
                        remap.insert(k.clone(), new_k);
                    }
                    // Register all derived alias remaps first so nested view chains
                    // rewrite cleanly regardless of BTreeMap key order (B55).
                    for (dk, _) in inner_ctx.derived_cols.keys() {
                        remap
                            .entry(dk.clone())
                            .or_insert_with(|| format!("__sub{tag}_{dk}"));
                    }
                    let default_qual = inner_ctx
                        .default
                        .as_ref()
                        .map(|b| {
                            let dk = format!("__sub{tag}_default");
                            sub_quals.insert(dk.clone(), b.clone());
                            dk
                        })
                        .or_else(|| {
                            inner_ctx
                                .default_derived_alias
                                .as_ref()
                                .and_then(|da| remap.get(da).cloned())
                        });
                    for ((dk, dc), dexpr) in &inner_ctx.derived_cols {
                        let new_dk = remap
                            .get(dk)
                            .cloned()
                            .unwrap_or_else(|| format!("__sub{tag}_{dk}"));
                        sub_derived.insert(
                            (new_dk, dc.clone()),
                            rewrite_sql_expr_quals(dexpr, &remap, default_qual.as_deref()),
                        );
                    }
                    let outer_alias = item
                        .alias
                        .as_deref()
                        .unwrap_or("__derived")
                        .to_ascii_lowercase();
                    if first_derived_alias.is_none() {
                        first_derived_alias = Some(outer_alias.clone());
                    }
                    for (proj_expr, proj_alias) in cols {
                        let rewritten =
                            rewrite_sql_expr_quals(proj_expr, &remap, default_qual.as_deref());
                        sub_derived.insert(
                            (outer_alias.clone(), proj_alias.to_ascii_lowercase()),
                            rewritten,
                        );
                    }
                }
            }
        }

        let default = if sel.from.len() == 1 {
            first_bind
        } else {
            None
        };
        let default_derived_alias = if sel.from.len() == 1 && default.is_none() {
            first_derived_alias
        } else {
            None
        };
        let mut sub_ctx = EmitCtx {
            tables: self.tables,
            table_by_lower: self.table_by_lower,
            ordered: self.ordered,
            date_ord_gid: self.date_ord_gid,
            date_format: None,
            date_maps: BTreeSet::new(),
            date_shifts: BTreeMap::new(),
            ord_shifts: BTreeMap::new(),
            default,
            default_derived_alias,
            quals: sub_quals,
            derived_cols: sub_derived,
            params: self.params.clone(),
            allow_exists: true,
            subquery_primed: self.subquery_primed,
            sub_counter: self.sub_counter,
            int_lits: Vec::new(),
            text_check_sigs: self.text_check_sigs,
        };

        for item in &sel.from {
            if let Some(on) = &item.on {
                cond = cond.and(sub_ctx.emit_tv(on)?.t);
            }
        }
        if let Some(f) = &sel.filter {
            cond = cond.and(sub_ctx.emit_tv(f)?.t);
        }
        if self.date_format.is_none() {
            self.date_format = sub_ctx.date_format.clone();
        }
        self.date_maps.extend(sub_ctx.date_maps.iter().cloned());
        for (k, v) in &sub_ctx.date_shifts {
            self.date_shifts
                .entry(k.clone())
                .or_insert_with(|| v.clone());
        }
        for (k, v) in &sub_ctx.ord_shifts {
            self.ord_shifts.entry(k.clone()).or_insert(*v);
        }
        Ok((decls, cond, sub_ctx))
    }

    /// Evaluates a complex scalar value expression (`ScalarSubquery`,
    /// `Coalesce`/`ifnull`, `Case`, or derived-table column) in
    /// continuation-passing style so it works uniformly inside comparisons,
    /// `IS [NOT] NULL`, `IN`, and nested calls.
    fn emit_with_value(
        &mut self,
        expr: &SqlExpr,
        cont: &mut dyn FnMut(&mut EmitCtx<'a>, &SqlExpr) -> Result<Tv, String>,
    ) -> Result<Tv, String> {
        if let SqlExpr::Col { qual, name } = expr
            && let Some(derived) = self.lookup_derived(qual, name)
        {
            return self.emit_with_value(&derived, cont);
        }
        match expr {
            SqlExpr::Coalesce(args) => {
                if args.is_empty() {
                    return cont(self, &SqlExpr::Lit(SqlLit::Null));
                }
                if args.len() == 1 {
                    return cont(self, &args[0]);
                }
                let first = &args[0];
                let rest = if args.len() == 2 {
                    args[1].clone()
                } else {
                    SqlExpr::Coalesce(args[1..].to_vec())
                };
                let first_nn = self
                    .emit_tv(&SqlExpr::IsNull(Box::new(first.clone()), false))?
                    .t;
                let tv_first = cont(self, first)?;
                let tv_rest = cont(self, &rest)?;
                let not_nn = first_nn.clone().not();
                Ok(Tv {
                    t: first_nn
                        .clone()
                        .and(tv_first.t)
                        .or(not_nn.clone().and(tv_rest.t)),
                    f: first_nn.and(tv_first.f).or(not_nn.and(tv_rest.f)),
                })
            }
            SqlExpr::Case { whens, else_expr } => {
                let mut prev_none = AlloyF::True;
                let mut out_t = AlloyF::False;
                let mut out_f = AlloyF::False;
                for (w, then_e) in whens {
                    let wt = self.emit_tv(w)?.t;
                    let branch = prev_none.clone().and(wt.clone());
                    let tv = cont(self, then_e)?;
                    out_t = out_t.or(branch.clone().and(tv.t));
                    out_f = out_f.or(branch.and(tv.f));
                    prev_none = prev_none.and(wt.not());
                }
                let else_val = else_expr
                    .as_deref()
                    .cloned()
                    .unwrap_or(SqlExpr::Lit(SqlLit::Null));
                let tv_else = cont(self, &else_val)?;
                out_t = out_t.or(prev_none.clone().and(tv_else.t));
                out_f = out_f.or(prev_none.and(tv_else.f));
                Ok(Tv { t: out_t, f: out_f })
            }
            SqlExpr::ScalarSubquery(sel) => {
                if !self.allow_exists {
                    return Err("scalar subqueries are only supported in triggers".to_string());
                }
                if let Some(lim) = sel.limit
                    && lim != 1
                {
                    return Err(format!(
                        "scalar subquery LIMIT {lim} is not supported (only LIMIT 1)"
                    ));
                }
                let (proj_expr, extra_nonnull, eff_order) = match &sel.proj {
                    SqlSelectProj::Expr(e) => (e.as_ref().clone(), false, sel.order_by.clone()),
                    SqlSelectProj::Agg { func, expr: e } => (
                        e.as_ref().clone(),
                        true,
                        Some((e.clone(), *func == SqlAggFunc::Max)),
                    ),
                    SqlSelectProj::Any => {
                        return Err(
                            "scalar subquery requires a single column projection".to_string()
                        );
                    }
                };

                let (decls1, mut match1, mut sub1) = self.build_select_scope(sel)?;
                if extra_nonnull {
                    let nn = sub1
                        .emit_tv(&SqlExpr::IsNull(Box::new(proj_expr.clone()), false))?
                        .t;
                    match1 = match1.and(nn);
                }

                // For ORDER BY ... DESC/ASC LIMIT 1 and min()/max(): keep only
                // rows for which no strictly greater (or smaller) matching row exists.
                if let Some((ord_expr, desc)) = eff_order {
                    let SqlExpr::Col {
                        qual: ord_q,
                        name: ord_name,
                    } = ord_expr.as_ref()
                    else {
                        return Err(
                            "ORDER BY / min / max in scalar subquery requires a column".to_string()
                        );
                    };
                    let cr1 = sub1.resolve_col(ord_q, ord_name)?;
                    let nn1 = cr1.binding.col_nonnull(self.tables, cr1.col_idx);
                    let acc1 = cr1.binding.col_access(self.tables, cr1.col_idx);
                    let (eff1, kind1) = sub1.effective_col_expr(&cr1, &acc1);
                    match1 = match1.and(nn1);

                    // Build a second independent copy of the SELECT scope for comparison.
                    self.sub_counter = sub1.sub_counter;
                    let (decls2, mut match2, mut sub2) = self.build_select_scope(sel)?;
                    if extra_nonnull {
                        let nn2 = sub2
                            .emit_tv(&SqlExpr::IsNull(Box::new(proj_expr.clone()), false))?
                            .t;
                        match2 = match2.and(nn2);
                    }
                    let cr2 = sub2.resolve_col(ord_q, ord_name)?;
                    let nn2 = cr2.binding.col_nonnull(self.tables, cr2.col_idx);
                    let acc2 = cr2.binding.col_access(self.tables, cr2.col_idx);
                    let (eff2, kind2) = sub2.effective_col_expr(&cr2, &acc2);
                    let cmp_op = if desc { ">" } else { "<" };
                    let (better_t, _) = sub2.compare_typed(&eff2, &kind2, cmp_op, &eff1, &kind1)?;
                    sub1.merge_sub_ctx(&sub2);

                    let better_body = match2.and(nn2).and(better_t);
                    let decl2_str = decls2.join(", ");
                    let extremum = AlloyF::atom(
                        format!("(no {decl2_str} | {})", better_body.render()),
                        Some(format!("(some {decl2_str} | {})", better_body.render())),
                    );
                    match1 = match1.and(extremum);
                }

                let inner_tv = cont(&mut sub1, &proj_expr)?;
                self.merge_sub_ctx(&sub1);

                let null_tv = cont(self, &SqlExpr::Lit(SqlLit::Null))?;
                let decl1_str = decls1.join(", ");
                let empty_sub = AlloyF::atom(
                    format!("(no {decl1_str} | {})", match1.render()),
                    Some(format!("(some {decl1_str} | {})", match1.render())),
                );
                let some_t = if inner_tv.t == AlloyF::False {
                    AlloyF::False
                } else {
                    let body_t = match1.clone().and(inner_tv.t);
                    AlloyF::atom(
                        format!("(some {decl1_str} | {})", body_t.render()),
                        Some(format!("(no {decl1_str} | {})", body_t.render())),
                    )
                };
                let some_f = if inner_tv.f == AlloyF::False {
                    AlloyF::False
                } else {
                    let body_f = match1.and(inner_tv.f);
                    AlloyF::atom(
                        format!("(some {decl1_str} | {})", body_f.render()),
                        Some(format!("(no {decl1_str} | {})", body_f.render())),
                    )
                };
                Ok(Tv {
                    t: some_t.or(empty_sub.clone().and(null_tv.t)),
                    f: some_f.or(empty_sub.and(null_tv.f)),
                })
            }
            other => cont(self, other),
        }
    }

    /// Translates `(cond1) + (cond2) + ... op k` (N10 form 6) via exact dynamic
    /// programming over the count of true conditions.
    fn emit_bool_sum_cmp(&mut self, terms: &[SqlExpr], op: &str, k: i64) -> Result<Tv, String> {
        let n = terms.len();
        if n == 0 || n > 8 {
            return Err(format!(
                "boolean sum with {n} terms is outside supported size (1..=8)"
            ));
        }
        let mut tvs = Vec::with_capacity(n);
        let mut all_known = AlloyF::True;
        for term in terms {
            let tv = self.emit_bool_operand(term)?;
            all_known = all_known.and(tv.t.clone().or(tv.f.clone()));
            tvs.push(tv);
        }
        // dp[c] = exact formula that `c` of the processed terms are TRUE and the rest FALSE.
        let mut dp = vec![AlloyF::False; n + 1];
        dp[0] = AlloyF::True;
        for (i, tv) in tvs.iter().enumerate() {
            let mut next = vec![AlloyF::False; n + 1];
            for c in 0..=(i + 1) {
                let from_false = dp[c].clone().and(tv.f.clone());
                let from_true = if c > 0 {
                    dp[c - 1].clone().and(tv.t.clone())
                } else {
                    AlloyF::False
                };
                next[c] = from_false.or(from_true);
            }
            dp = next;
        }
        let norm = if op == "<>" { "!=" } else { op };
        let mut t = AlloyF::False;
        let mut f = AlloyF::False;
        for (c, form) in dp.into_iter().enumerate() {
            let ci = c as i64;
            let holds = match norm {
                "=" => ci == k,
                "!=" => ci != k,
                "<" => ci < k,
                "<=" => ci <= k,
                ">" => ci > k,
                ">=" => ci >= k,
                _ => return Err(format!("unsupported comparison operator `{op}` on sum")),
            };
            if holds {
                t = t.or(form);
            } else {
                f = f.or(form);
            }
        }
        Ok(Tv {
            t: all_known.clone().and(t),
            f: all_known.and(f),
        })
    }

    fn emit_bool_operand(&mut self, expr: &SqlExpr) -> Result<Tv, String> {
        match expr {
            SqlExpr::Lit(SqlLit::Num(0)) => Ok(Tv {
                t: AlloyF::False,
                f: AlloyF::True,
            }),
            SqlExpr::Lit(SqlLit::Num(1)) => Ok(Tv {
                t: AlloyF::True,
                f: AlloyF::False,
            }),
            other => self.emit_tv(other),
        }
    }

    fn emit_bool_cmp(&self, a: &Tv, op: &str, b: &Tv) -> Result<Tv, String> {
        let eq_t =
            a.t.clone()
                .and(b.t.clone())
                .or(a.f.clone().and(b.f.clone()));
        let eq_f =
            a.t.clone()
                .and(b.f.clone())
                .or(a.f.clone().and(b.t.clone()));
        let known_b = b.t.clone().or(b.f.clone());
        match op {
            "=" => Ok(Tv { t: eq_t, f: eq_f }),
            "!=" | "<>" => Ok(Tv { t: eq_f, f: eq_t }),
            "<" => Ok(Tv {
                t: a.f.clone().and(b.t.clone()),
                f: a.t.clone().and(known_b).or(a.f.clone().and(b.f.clone())),
            }),
            "<=" => Ok(Tv {
                t: a.f.clone().and(known_b).or(a.t.clone().and(b.t.clone())),
                f: a.t.clone().and(b.f.clone()),
            }),
            ">" => Ok(Tv {
                t: a.t.clone().and(b.f.clone()),
                f: a.f.clone().and(known_b).or(a.t.clone().and(b.t.clone())),
            }),
            ">=" => Ok(Tv {
                t: a.t.clone().and(known_b).or(a.f.clone().and(b.f.clone())),
                f: a.f.clone().and(b.t.clone()),
            }),
            _ => Err(format!("unsupported boolean comparison operator `{op}`")),
        }
    }

    /// Emits `(nonnull_a, nonnull_b, cmp_true, cmp_false)` for a comparison of
    /// two value expressions (`Col` or `Lit`).
    fn emit_int_term(&mut self, expr: &SqlExpr) -> Result<Option<(AlloyF, String)>, String> {
        match expr {
            SqlExpr::Lit(SqlLit::Num(n)) => {
                self.note_int(*n)?;
                Ok(Some((AlloyF::True, n.to_string())))
            }
            SqlExpr::Col { qual, name } => {
                let cr = self.resolve_col(qual, name)?;
                let col = &self.tables[cr.binding.table_idx].columns[cr.col_idx];
                if !matches!(col.kind, ResolvedKind::Int) {
                    return Ok(None);
                }
                let nn = cr.binding.col_nonnull(self.tables, cr.col_idx);
                let acc = cr.binding.col_access(self.tables, cr.col_idx);
                Ok(Some((nn, format!("int[{acc}]"))))
            }
            SqlExpr::Add(terms) if !terms.is_empty() => {
                let mut iter = terms.iter();
                let first = iter.next().expect("non-empty Add");
                let Some((mut nn, mut acc)) = self.emit_int_term(first)? else {
                    return Ok(None);
                };
                for t in iter {
                    let Some((tnn, te)) = self.emit_int_term(t)? else {
                        return Ok(None);
                    };
                    nn = nn.and(tnn);
                    acc = format!("plus[{acc}, {te}]");
                }
                Ok(Some((nn, acc)))
            }
            _ => Ok(None),
        }
    }

    fn emit_value_cmp(
        &mut self,
        a: &SqlExpr,
        op: &str,
        b: &SqlExpr,
    ) -> Result<(AlloyF, AlloyF, AlloyF, AlloyF), String> {
        let norm_op = match op {
            "<>" => "!=",
            other => other,
        };
        let is_eq_op = matches!(norm_op, "=" | "!=");

        // Integer addition on either side (e.g. `total = price + tax`, `a + b >= c`).
        if (matches!(a, SqlExpr::Add(_)) || matches!(b, SqlExpr::Add(_)))
            && let (Some((nna, ea)), Some((nnb, eb))) =
                (self.emit_int_term(a)?, self.emit_int_term(b)?)
        {
            let (ct, cf) = int_cmp_atoms(&ea, norm_op, &eb)?;
            return Ok((nna, nnb, ct, cf));
        }

        // Handle Col vs Col (including B3 FK-vs-PK and FK-vs-FK).
        if let (SqlExpr::Col { qual: qa, name: na }, SqlExpr::Col { qual: qb, name: nb }) = (a, b) {
            let ca = self.resolve_col(qa, na)?;
            let cb = self.resolve_col(qb, nb)?;
            let nna = ca.binding.col_nonnull(self.tables, ca.col_idx);
            let nnb = cb.binding.col_nonnull(self.tables, cb.col_idx);
            let acc_a = ca.binding.col_access(self.tables, ca.col_idx);
            let acc_b = cb.binding.col_access(self.tables, cb.col_idx);
            let ka = &self.tables[ca.binding.table_idx].columns[ca.col_idx].kind;
            let kb = &self.tables[cb.binding.table_idx].columns[cb.col_idx].kind;

            // B3: FK referencing `cb`'s table and key compared with that key column.
            if let ResolvedKind::Ref {
                target_table,
                target_col,
            } = ka
                && *target_table == cb.binding.table_idx
                && *target_col == cb.col_idx
                && is_eq_op
            {
                let (ct, cf) = eq_atoms(&acc_a, &cb.binding.self_expr(), norm_op);
                return Ok((nna, nnb, ct, cf));
            }
            if let ResolvedKind::Ref {
                target_table,
                target_col,
            } = kb
                && *target_table == ca.binding.table_idx
                && *target_col == ca.col_idx
                && is_eq_op
            {
                let (ct, cf) = eq_atoms(&ca.binding.self_expr(), &acc_b, norm_op);
                return Ok((nna, nnb, ct, cf));
            }

            // Two FKs pointing to the same target table and column.
            if let (
                ResolvedKind::Ref {
                    target_table: ta,
                    target_col: tca,
                },
                ResolvedKind::Ref {
                    target_table: tb,
                    target_col: tcb,
                },
            ) = (ka, kb)
                && ta == tb
                && tca == tcb
                && is_eq_op
            {
                let (ct, cf) = eq_atoms(&acc_a, &acc_b, norm_op);
                return Ok((nna, nnb, ct, cf));
            }

            // General case: dereference any FK to its target column (`fk.target_col`).
            let (expr_a, eff_ka) = self.effective_col_expr(&ca, &acc_a);
            let (expr_b, eff_kb) = self.effective_col_expr(&cb, &acc_b);
            let (ct, cf) = self.compare_typed(&expr_a, &eff_ka, norm_op, &expr_b, &eff_kb)?;
            return Ok((nna, nnb, ct, cf));
        }

        // N30: `strftime(...)` / `date(...)` comparisons on the shared monotone date order.
        if matches!(a, SqlExpr::Strftime { .. }) || matches!(b, SqlExpr::Strftime { .. }) {
            let Some(date_gid) = self.date_ord_gid else {
                return Err("strftime date comparison requires an ordered date domain".to_string());
            };
            let (nna, expr_a) = self.emit_date_expr(a)?;
            let (nnb, expr_b) = self.emit_date_expr(b)?;
            let alias = self.ordered[date_gid].alias.clone();
            let (ct, cf) = ordered_cmp_atoms(&alias, &expr_a, norm_op, &expr_b)?;
            return Ok((nna, nnb, ct, cf));
        }

        // Col vs Param (or Param vs Col) for parameterized named queries (B44).
        if let (SqlExpr::Col { qual, name }, SqlExpr::Param(pname)) = (a, b) {
            return self.emit_col_vs_param(qual, name, norm_op, pname, false);
        }
        if let (SqlExpr::Param(pname), SqlExpr::Col { qual, name }) = (a, b) {
            return self.emit_col_vs_param(qual, name, norm_op, pname, true);
        }
        if let (SqlExpr::Param(pa), SqlExpr::Param(pb)) = (a, b) {
            let (va, ka) = self
                .params
                .get(&pa.to_ascii_lowercase())
                .cloned()
                .ok_or_else(|| format!("untyped query parameter `:{pa}`"))?;
            let (vb, kb) = self
                .params
                .get(&pb.to_ascii_lowercase())
                .cloned()
                .ok_or_else(|| format!("untyped query parameter `:{pb}`"))?;
            if ka != kb {
                return Err(format!(
                    "query parameters `:{pa}` and `:{pb}` have incompatible types"
                ));
            }
            let (ct, cf) = match ka {
                ParamKind::Int => {
                    int_cmp_atoms(&format!("int[{va}]"), norm_op, &format!("int[{vb}]"))?
                }
                ParamKind::Ordered(gid) => {
                    ordered_cmp_atoms(&self.ordered[gid].alias, &va, norm_op, &vb)?
                }
                ParamKind::Row(_) | ParamKind::Bool | ParamKind::Atom(_) => {
                    if !is_eq_op {
                        return Err(format!(
                            "ordering comparison `{norm_op}` is not supported on parameter `:{pa}`"
                        ));
                    }
                    eq_atoms(&va, &vb, norm_op)
                }
            };
            return Ok((AlloyF::True, AlloyF::True, ct, cf));
        }

        // Col vs Literal (or Literal vs Col).
        if let (SqlExpr::Col { qual, name }, SqlExpr::Lit(lit)) = (a, b) {
            return self.emit_col_vs_lit(qual, name, norm_op, lit, false);
        }
        if let (SqlExpr::Lit(lit), SqlExpr::Col { qual, name }) = (a, b) {
            return self.emit_col_vs_lit(qual, name, norm_op, lit, true);
        }

        // Literal vs Literal.
        if let (SqlExpr::Lit(SqlLit::Num(x)), SqlExpr::Lit(SqlLit::Num(y))) = (a, b) {
            self.note_int(*x)?;
            self.note_int(*y)?;
            let holds = match norm_op {
                "=" => x == y,
                "!=" => x != y,
                "<" => x < y,
                "<=" => x <= y,
                ">" => x > y,
                ">=" => x >= y,
                _ => return Err(format!("unsupported comparison operator `{norm_op}`")),
            };
            let (ct, cf) = if holds {
                (AlloyF::True, AlloyF::False)
            } else {
                (AlloyF::False, AlloyF::True)
            };
            return Ok((AlloyF::True, AlloyF::True, ct, cf));
        }
        if let (SqlExpr::Lit(SqlLit::Str(x)), SqlExpr::Lit(SqlLit::Str(y))) = (a, b) {
            let holds = match norm_op {
                "=" => x == y,
                "!=" => x != y,
                "<" => x < y,
                "<=" => x <= y,
                ">" => x > y,
                ">=" => x >= y,
                _ => return Err(format!("unsupported comparison operator `{norm_op}`")),
            };
            let (ct, cf) = if holds {
                (AlloyF::True, AlloyF::False)
            } else {
                (AlloyF::False, AlloyF::True)
            };
            return Ok((AlloyF::True, AlloyF::True, ct, cf));
        }
        if let (SqlExpr::Lit(SqlLit::Bool(x)), SqlExpr::Lit(SqlLit::Bool(y))) = (a, b)
            && is_eq_op
        {
            let holds = if norm_op == "=" { x == y } else { x != y };
            let (ct, cf) = if holds {
                (AlloyF::True, AlloyF::False)
            } else {
                (AlloyF::False, AlloyF::True)
            };
            return Ok((AlloyF::True, AlloyF::True, ct, cf));
        }

        // B61: ordered column +/- constant integer offset (`remove_after <= asked_at + 2419200`).
        let a_shift = extract_col_plus_const(a);
        let b_shift = extract_col_plus_const(b);
        if a_shift.is_some() || b_shift.is_some() {
            let lhs_part = match a_shift {
                Some((c, d)) => Some((c, d)),
                None if matches!(a, SqlExpr::Col { .. }) => Some((a, 0)),
                None => None,
            };
            let rhs_part = match b_shift {
                Some((c, d)) => Some((c, d)),
                None if matches!(b, SqlExpr::Col { .. }) => Some((b, 0)),
                None => None,
            };
            if let (
                Some((SqlExpr::Col { qual: qa, name: na }, da)),
                Some((SqlExpr::Col { qual: qb, name: nb }, db)),
            ) = (lhs_part, rhs_part)
            {
                let cra = self.resolve_col(qa, na)?;
                let crb = self.resolve_col(qb, nb)?;
                let nna = cra.binding.col_nonnull(self.tables, cra.col_idx);
                let nnb = crb.binding.col_nonnull(self.tables, crb.col_idx);
                let acc_a = cra.binding.col_access(self.tables, cra.col_idx);
                let acc_b = crb.binding.col_access(self.tables, crb.col_idx);
                let (ea, ka) = self.effective_col_expr(&cra, &acc_a);
                let (eb, kb) = self.effective_col_expr(&crb, &acc_b);
                if let (ResolvedKind::Ordered(ga), ResolvedKind::Ordered(gb)) = (&ka, &kb)
                    && ga == gb
                {
                    let gid = *ga;
                    let sig_name = self.ordered[gid].sig_name.clone();
                    let alias = self.ordered[gid].alias.clone();
                    let mut apply_shift = |expr: String, delta: i64| -> String {
                        if delta == 0 {
                            return expr;
                        }
                        let field = if delta > 0 {
                            format!("shift_{sig_name}_pos_{delta}")
                        } else {
                            format!("shift_{sig_name}_neg_{}", delta.unsigned_abs())
                        };
                        self.ord_shifts.entry(field.clone()).or_insert((gid, delta));
                        format!("({expr}).(SqlOrdFn.{field})")
                    };
                    let lhs_expr = apply_shift(ea, da);
                    let rhs_expr = apply_shift(eb, db);
                    let (ct, cf) = ordered_cmp_atoms(&alias, &lhs_expr, norm_op, &rhs_expr)?;
                    return Ok((nna, nnb, ct, cf));
                }
            }
        }

        Err("unsupported operands in SQL comparison".to_string())
    }

    fn effective_col_expr(&self, cr: &ResolvedColRef, acc: &str) -> (String, ResolvedKind) {
        let col = &self.tables[cr.binding.table_idx].columns[cr.col_idx];
        match &col.kind {
            ResolvedKind::Ref {
                target_table,
                target_col,
            } => {
                let target = &self.tables[*target_table].columns[*target_col];
                if cr.binding.primed {
                    let raw = cr.binding.row_var.as_deref().map_or_else(
                        || format!("({}.{})'", col.alloy_name, target.alloy_name),
                        |v| format!("({v}.{}.{})'", col.alloy_name, target.alloy_name),
                    );
                    (raw, target.kind.clone())
                } else {
                    (format!("{acc}.{}", target.alloy_name), target.kind.clone())
                }
            }
            other => (acc.to_string(), other.clone()),
        }
    }

    /// Translates a `strftime(...)` / `date(...)` or ordered date-string column
    /// into `(nonnull_guard, alloy_date_atom)` in the shared `date_ord_gid` order (N30).
    fn emit_date_expr(&mut self, expr: &SqlExpr) -> Result<(AlloyF, String), String> {
        let Some(date_gid) = self.date_ord_gid else {
            return Err("strftime requires an ordered date domain".to_string());
        };
        match expr {
            SqlExpr::Col { qual, name } => {
                let cr = self.resolve_col(qual, name)?;
                let nn = cr.binding.col_nonnull(self.tables, cr.col_idx);
                let acc = cr.binding.col_access(self.tables, cr.col_idx);
                let (eff_expr, eff_kind) = self.effective_col_expr(&cr, &acc);
                match eff_kind {
                    ResolvedKind::Ordered(gid) if gid == date_gid => Ok((nn, eff_expr)),
                    _ => Err(format!(
                        "column `{name}` is not compatible with the strftime date order"
                    )),
                }
            }
            SqlExpr::Strftime {
                format,
                base,
                unixepoch,
                shift,
                shift_unit,
            } => {
                if self.date_format.is_none() {
                    self.date_format = Some(format.clone());
                }
                let unit = shift_unit.clone().unwrap_or_else(|| "years".to_string());
                let (mut nn, mut cur) = match base.as_ref() {
                    SqlExpr::Col { qual, name } => {
                        let cr = self.resolve_col(qual, name)?;
                        let bnn = cr.binding.col_nonnull(self.tables, cr.col_idx);
                        let acc = cr.binding.col_access(self.tables, cr.col_idx);
                        let (eff_expr, eff_kind) = self.effective_col_expr(&cr, &acc);
                        if *unixepoch {
                            let src_sig = match eff_kind {
                                ResolvedKind::Int => "Int".to_string(),
                                ResolvedKind::Ordered(gid) => self.ordered[gid].sig_name.clone(),
                                _ => {
                                    return Err(format!(
                                        "strftime(..., 'unixepoch') expects an integer or ordered time column, got `{name}`"
                                    ));
                                }
                            };
                            self.date_maps.insert(src_sig.clone());
                            (bnn, format!("({eff_expr}).(SqlDateFn.to_date_{src_sig})"))
                        } else {
                            match eff_kind {
                                ResolvedKind::Ordered(gid) if gid == date_gid => (bnn, eff_expr),
                                _ => {
                                    return Err(format!(
                                        "strftime base column `{name}` is not in the ordered date domain"
                                    ));
                                }
                            }
                        }
                    }
                    _ => return Err("strftime base argument must be a column".to_string()),
                };

                if let Some(sh) = shift {
                    match sh.as_ref() {
                        SqlExpr::Lit(SqlLit::Num(0)) => {}
                        SqlExpr::Lit(SqlLit::Num(n)) if *n > 0 => {
                            let key = if let Some((Some(prev_n), prev_u)) =
                                self.date_shifts.get("pos")
                                && (*prev_n != *n || prev_u != &unit)
                            {
                                format!("pos_{n}_{unit}")
                            } else {
                                "pos".to_string()
                            };
                            self.date_shifts
                                .entry(key.clone())
                                .or_insert((Some(*n), unit.clone()));
                            cur = format!("({cur}).(SqlDateFn.add_{key})");
                        }
                        SqlExpr::Lit(SqlLit::Num(n)) => {
                            let abs_n = n.unsigned_abs();
                            let key = if let Some((Some(prev_n), prev_u)) =
                                self.date_shifts.get("neg")
                                && (*prev_n != *n || prev_u != &unit)
                            {
                                format!("neg_{abs_n}_{unit}")
                            } else {
                                "neg".to_string()
                            };
                            self.date_shifts
                                .entry(key.clone())
                                .or_insert((Some(*n), unit.clone()));
                            cur = format!("({cur}).(SqlDateFn.add_{key})");
                        }
                        SqlExpr::Col { qual, name } => {
                            let cr = self.resolve_col(qual, name)?;
                            let sh_nn = cr.binding.col_nonnull(self.tables, cr.col_idx);
                            let acc = cr.binding.col_access(self.tables, cr.col_idx);
                            let (sh_expr, sh_kind) = self.effective_col_expr(&cr, &acc);
                            let sh_sig = match sh_kind {
                                ResolvedKind::Int => "Int".to_string(),
                                ResolvedKind::Ordered(gid) => self.ordered[gid].sig_name.clone(),
                                _ => {
                                    return Err(format!(
                                        "strftime date shift `{name}` must be an integer or ordered column"
                                    ));
                                }
                            };
                            self.date_shifts
                                .entry(sh_sig.clone())
                                .or_insert((None, unit.clone()));
                            nn = nn.and(sh_nn);
                            cur = format!("({sh_expr}).(({cur}).(SqlDateFn.add_{sh_sig}))");
                        }
                        SqlExpr::Param(pname) => {
                            let (pvar, pkind) = self
                                .params
                                .get(&pname.to_ascii_lowercase())
                                .cloned()
                                .ok_or_else(|| format!("untyped query parameter `:{pname}`"))?;
                            let sh_sig = match pkind {
                                ParamKind::Int => "Int".to_string(),
                                ParamKind::Ordered(gid) => self.ordered[gid].sig_name.clone(),
                                _ => {
                                    return Err(format!(
                                        "strftime date shift parameter `:{pname}` must be an integer or ordered type"
                                    ));
                                }
                            };
                            self.date_shifts
                                .entry(sh_sig.clone())
                                .or_insert((None, unit.clone()));
                            cur = format!("({pvar}).(({cur}).(SqlDateFn.add_{sh_sig}))");
                        }
                        _ => {
                            return Err(
                                "strftime date shift must be a constant, column, parameter, or lookup expression".to_string()
                            );
                        }
                    }
                }
                Ok((nn, cur))
            }
            _ => Err("unsupported operand in strftime date comparison".to_string()),
        }
    }

    fn emit_col_vs_param(
        &mut self,
        qual: &Option<String>,
        name: &str,
        op: &str,
        pname: &str,
        flipped: bool,
    ) -> Result<(AlloyF, AlloyF, AlloyF, AlloyF), String> {
        let cr = self.resolve_col(qual, name)?;
        let nn = cr.binding.col_nonnull(self.tables, cr.col_idx);
        let acc = cr.binding.col_access(self.tables, cr.col_idx);
        let eff_op = if flipped { flip_op(op) } else { op };
        let is_eq_op = matches!(eff_op, "=" | "!=");
        let (pvar, pkind) = self
            .params
            .get(&pname.to_ascii_lowercase())
            .cloned()
            .ok_or_else(|| format!("untyped query parameter `:{pname}`"))?;

        let t = &self.tables[cr.binding.table_idx];
        let col = &t.columns[cr.col_idx];
        // Single-column PK compared against a Row parameter of this table (`r.id = :listener`).
        if let ParamKind::Row(pti) = pkind {
            if t.pks.len() == 1 && t.pks[0] == cr.col_idx && pti == cr.binding.table_idx && is_eq_op
            {
                let (ct, cf) = eq_atoms(&cr.binding.self_expr(), &pvar, eff_op);
                return Ok((AlloyF::True, AlloyF::True, ct, cf));
            }
            if let ResolvedKind::Ref { target_table, .. } = col.kind
                && target_table == pti
                && is_eq_op
            {
                let (ct, cf) = eq_atoms(&acc, &pvar, eff_op);
                return Ok((nn, AlloyF::True, ct, cf));
            }
        }

        let (eff_expr, eff_kind) = self.effective_col_expr(&cr, &acc);
        match (&eff_kind, &pkind) {
            (ResolvedKind::Int, ParamKind::Int) => {
                let (ct, cf) =
                    int_cmp_atoms(&format!("int[{eff_expr}]"), eff_op, &format!("int[{pvar}]"))?;
                Ok((nn, AlloyF::True, ct, cf))
            }
            (ResolvedKind::Ordered(gid), ParamKind::Ordered(pgid)) if gid == pgid => {
                let (ct, cf) =
                    ordered_cmp_atoms(&self.ordered[*gid].alias, &eff_expr, eff_op, &pvar)?;
                Ok((nn, AlloyF::True, ct, cf))
            }
            (ResolvedKind::Bool, ParamKind::Bool) if is_eq_op => {
                let (ct, cf) = eq_atoms(&eff_expr, &pvar, eff_op);
                Ok((nn, AlloyF::True, ct, cf))
            }
            (
                ResolvedKind::Enum { sig_name, .. }
                | ResolvedKind::Domain { sig_name, .. }
                | ResolvedKind::IntRegion { sig_name, .. },
                ParamKind::Atom(psig),
            ) if sig_name == psig && is_eq_op => {
                let (ct, cf) = eq_atoms(&eff_expr, &pvar, eff_op);
                Ok((nn, AlloyF::True, ct, cf))
            }
            _ => Err(format!(
                "query parameter `:{pname}` has incompatible type for column `{}`",
                col.sql_name
            )),
        }
    }

    fn emit_col_vs_lit(
        &mut self,
        qual: &Option<String>,
        name: &str,
        op: &str,
        lit: &SqlLit,
        flipped: bool,
    ) -> Result<(AlloyF, AlloyF, AlloyF, AlloyF), String> {
        let cr = self.resolve_col(qual, name)?;
        let nn = cr.binding.col_nonnull(self.tables, cr.col_idx);
        let acc = cr.binding.col_access(self.tables, cr.col_idx);
        let (eff_expr, eff_kind) = self.effective_col_expr(&cr, &acc);
        let col_sql_name = self.tables[cr.binding.table_idx].columns[cr.col_idx]
            .sql_name
            .clone();
        let eff_op = if flipped { flip_op(op) } else { op };

        match (&eff_kind, lit) {
            (ResolvedKind::Int, SqlLit::Num(n)) => {
                self.note_int(*n)?;
                let (ct, cf) = int_cmp_atoms(&format!("int[{eff_expr}]"), eff_op, &n.to_string())?;
                Ok((nn, AlloyF::True, ct, cf))
            }
            (ResolvedKind::IntRegion { intervals, .. }, SqlLit::Num(n)) => {
                let matched: Vec<&str> = intervals
                    .iter()
                    .filter(|(lo, hi, _)| match eff_op {
                        "=" => *lo == Some(*n) && *hi == Some(*n),
                        "!=" => !(*lo == Some(*n) && *hi == Some(*n)),
                        "<" => hi.is_some_and(|h| h < *n),
                        "<=" => hi.is_some_and(|h| h <= *n),
                        ">" => lo.is_some_and(|l| l > *n),
                        ">=" => lo.is_some_and(|l| l >= *n),
                        _ => false,
                    })
                    .map(|(_, _, name)| name.as_str())
                    .collect();
                let (ct, cf) = if matched.is_empty() {
                    (AlloyF::False, AlloyF::True)
                } else if matched.len() == intervals.len() {
                    (AlloyF::True, AlloyF::False)
                } else if matched.len() == 1 {
                    let atom = matched[0];
                    (
                        AlloyF::atom(
                            format!("{eff_expr} = {atom}"),
                            Some(format!("{eff_expr} != {atom}")),
                        ),
                        AlloyF::atom(
                            format!("{eff_expr} != {atom}"),
                            Some(format!("{eff_expr} = {atom}")),
                        ),
                    )
                } else {
                    let set = matched.join(" + ");
                    (
                        AlloyF::atom(
                            format!("{eff_expr} in ({set})"),
                            Some(format!("{eff_expr} not in ({set})")),
                        ),
                        AlloyF::atom(
                            format!("{eff_expr} not in ({set})"),
                            Some(format!("{eff_expr} in ({set})")),
                        ),
                    )
                };
                Ok((nn, AlloyF::True, ct, cf))
            }
            (ResolvedKind::Enum { values, .. }, SqlLit::Str(s)) => {
                if !matches!(eff_op, "=" | "!=") {
                    return Err(format!(
                        "ordering comparison `{eff_op}` on string column `{col_sql_name}` is not supported"
                    ));
                }
                let Some(ev) = values.get(s) else {
                    return Err(format!(
                        "string `{s}` is not in column `{col_sql_name}`'s declared values"
                    ));
                };
                let (ct, cf) = eq_atoms(&eff_expr, ev, eff_op);
                Ok((nn, AlloyF::True, ct, cf))
            }
            (ResolvedKind::Domain { literals, .. }, SqlLit::Str(s)) => {
                if !matches!(eff_op, "=" | "!=") {
                    return Err(format!(
                        "ordering comparison `{eff_op}` on text column `{col_sql_name}` is not supported"
                    ));
                }
                let Some(ev) = literals.get(s) else {
                    return Err(format!(
                        "string `{s}` was not registered for column `{col_sql_name}`"
                    ));
                };
                let (ct, cf) = eq_atoms(&eff_expr, ev, eff_op);
                Ok((nn, AlloyF::True, ct, cf))
            }
            (ResolvedKind::Bool, SqlLit::Bool(b)) => {
                if !matches!(eff_op, "=" | "!=") {
                    return Err(format!(
                        "ordering comparison `{eff_op}` on boolean column `{col_sql_name}` is not supported"
                    ));
                }
                let bname = if *b { "SqlTrue" } else { "SqlFalse" };
                let (ct, cf) = eq_atoms(&eff_expr, bname, eff_op);
                Ok((nn, AlloyF::True, ct, cf))
            }
            (ResolvedKind::Bool, SqlLit::Num(n @ (0 | 1))) => {
                if !matches!(eff_op, "=" | "!=") {
                    return Err(format!(
                        "ordering comparison `{eff_op}` on boolean column `{col_sql_name}` is not supported"
                    ));
                }
                let bname = if *n == 1 { "SqlTrue" } else { "SqlFalse" };
                let (ct, cf) = eq_atoms(&eff_expr, bname, eff_op);
                Ok((nn, AlloyF::True, ct, cf))
            }
            _ => Err(format!(
                "incompatible literal compared with column `{col_sql_name}`"
            )),
        }
    }

    fn compare_typed(
        &self,
        a: &str,
        ka: &ResolvedKind,
        op: &str,
        b: &str,
        kb: &ResolvedKind,
    ) -> Result<(AlloyF, AlloyF), String> {
        match (ka, kb) {
            (ResolvedKind::Int, ResolvedKind::Int) => {
                int_cmp_atoms(&format!("int[{a}]"), op, &format!("int[{b}]"))
            }
            (
                ResolvedKind::IntRegion { sig_name: sa, .. },
                ResolvedKind::IntRegion { sig_name: sb, .. },
            ) if sa == sb => {
                if matches!(op, "=" | "!=") {
                    Ok(eq_atoms(a, b, op))
                } else {
                    ordered_cmp_atoms(sa, a, op, b)
                }
            }
            (ResolvedKind::Ordered(ga), ResolvedKind::Ordered(gb)) if ga == gb => {
                let alias = &self.ordered[*ga].alias;
                ordered_cmp_atoms(alias, a, op, b)
            }
            (ResolvedKind::Bool, ResolvedKind::Bool) if matches!(op, "=" | "!=") => {
                Ok(eq_atoms(a, b, op))
            }
            (
                ResolvedKind::Domain { sig_name: sa, .. },
                ResolvedKind::Domain { sig_name: sb, .. },
            ) if sa == sb && matches!(op, "=" | "!=") => Ok(eq_atoms(a, b, op)),
            (ResolvedKind::Enum { sig_name: sa, .. }, ResolvedKind::Enum { sig_name: sb, .. })
                if sa == sb && matches!(op, "=" | "!=") =>
            {
                Ok(eq_atoms(a, b, op))
            }
            // N18: comparing text/enum columns across two tables (`a.role = p.for_role`):
            // match on every string literal shared by both domains without loosening either.
            (ResolvedKind::Enum { values: va, .. }, ResolvedKind::Enum { values: vb, .. })
                if matches!(op, "=" | "!=") =>
            {
                let mut eq = AlloyF::False;
                for (s, ev_a) in va {
                    if let Some(ev_b) = vb.get(s) {
                        let both = AlloyF::atom(
                            format!("({a} = {ev_a} and {b} = {ev_b})"),
                            Some(format!("({a} != {ev_a} or {b} != {ev_b})")),
                        );
                        eq = eq.or(both);
                    }
                }
                let ne = eq.clone().not();
                Ok(if op == "=" { (eq, ne) } else { (ne, eq) })
            }
            (ResolvedKind::Enum { values: va, .. }, ResolvedKind::Domain { literals: lb, .. })
                if matches!(op, "=" | "!=") =>
            {
                let mut eq = AlloyF::False;
                for (s, ev_a) in va {
                    if let Some(ev_b) = lb.get(s) {
                        let both = AlloyF::atom(
                            format!("({a} = {ev_a} and {b} = {ev_b})"),
                            Some(format!("({a} != {ev_a} or {b} != {ev_b})")),
                        );
                        eq = eq.or(both);
                    }
                }
                let ne = eq.clone().not();
                Ok(if op == "=" { (eq, ne) } else { (ne, eq) })
            }
            (ResolvedKind::Domain { literals: la, .. }, ResolvedKind::Enum { values: vb, .. })
                if matches!(op, "=" | "!=") =>
            {
                let mut eq = AlloyF::False;
                for (s, ev_b) in vb {
                    if let Some(ev_a) = la.get(s) {
                        let both = AlloyF::atom(
                            format!("({a} = {ev_a} and {b} = {ev_b})"),
                            Some(format!("({a} != {ev_a} or {b} != {ev_b})")),
                        );
                        eq = eq.or(both);
                    }
                }
                let ne = eq.clone().not();
                Ok(if op == "=" { (eq, ne) } else { (ne, eq) })
            }
            _ => Err(format!(
                "columns `{a}` and `{b}` have incompatible types for `{op}`"
            )),
        }
    }
}

fn flip_op(op: &str) -> &str {
    match op {
        "<" => ">",
        "<=" => ">=",
        ">" => "<",
        ">=" => "<=",
        other => other,
    }
}

fn eq_atoms(a: &str, b: &str, op: &str) -> (AlloyF, AlloyF) {
    let eq = AlloyF::atom(format!("{a} = {b}"), Some(format!("{a} != {b}")));
    let ne = AlloyF::atom(format!("{a} != {b}"), Some(format!("{a} = {b}")));
    if op == "=" { (eq, ne) } else { (ne, eq) }
}

fn int_cmp_atoms(a: &str, op: &str, b: &str) -> Result<(AlloyF, AlloyF), String> {
    let (pos, neg) = match op {
        "=" => (format!("{a} = {b}"), format!("{a} != {b}")),
        "!=" => (format!("{a} != {b}"), format!("{a} = {b}")),
        "<" => (format!("{a} < {b}"), format!("{a} >= {b}")),
        "<=" => (format!("{a} =< {b}"), format!("{a} > {b}")),
        ">" => (format!("{a} > {b}"), format!("{a} =< {b}")),
        ">=" => (format!("{a} >= {b}"), format!("{a} < {b}")),
        _ => return Err(format!("unsupported integer operator `{op}`")),
    };
    Ok((
        AlloyF::atom(pos.clone(), Some(neg.clone())),
        AlloyF::atom(neg, Some(pos)),
    ))
}

fn ordered_cmp_atoms(alias: &str, a: &str, op: &str, b: &str) -> Result<(AlloyF, AlloyF), String> {
    match op {
        "=" | "!=" => Ok(eq_atoms(a, b, op)),
        "<" => Ok((
            AlloyF::atom(
                format!("{alias}/lt[{a}, {b}]"),
                Some(format!("{alias}/gte[{a}, {b}]")),
            ),
            AlloyF::atom(
                format!("{alias}/gte[{a}, {b}]"),
                Some(format!("{alias}/lt[{a}, {b}]")),
            ),
        )),
        "<=" => Ok((
            AlloyF::atom(
                format!("{alias}/lte[{a}, {b}]"),
                Some(format!("{alias}/gt[{a}, {b}]")),
            ),
            AlloyF::atom(
                format!("{alias}/gt[{a}, {b}]"),
                Some(format!("{alias}/lte[{a}, {b}]")),
            ),
        )),
        ">" => Ok((
            AlloyF::atom(
                format!("{alias}/gt[{a}, {b}]"),
                Some(format!("{alias}/lte[{a}, {b}]")),
            ),
            AlloyF::atom(
                format!("{alias}/lte[{a}, {b}]"),
                Some(format!("{alias}/gt[{a}, {b}]")),
            ),
        )),
        ">=" => Ok((
            AlloyF::atom(
                format!("{alias}/gte[{a}, {b}]"),
                Some(format!("{alias}/lt[{a}, {b}]")),
            ),
            AlloyF::atom(
                format!("{alias}/lt[{a}, {b}]"),
                Some(format!("{alias}/gte[{a}, {b}]")),
            ),
        )),
        _ => Err(format!("unsupported ordered comparison operator `{op}`")),
    }
}

fn is_complex_value(expr: &SqlExpr) -> bool {
    matches!(
        expr,
        SqlExpr::ScalarSubquery(_) | SqlExpr::Coalesce(_) | SqlExpr::Case { .. }
    )
}

fn rewrite_sql_expr_quals(
    expr: &SqlExpr,
    remap: &BTreeMap<String, String>,
    default_qual: Option<&str>,
) -> SqlExpr {
    match expr {
        SqlExpr::Col { qual, name } => {
            let new_qual = match qual {
                Some(q) => remap
                    .get(&q.to_ascii_lowercase())
                    .cloned()
                    .or_else(|| Some(q.clone())),
                None => default_qual.map(str::to_string),
            };
            SqlExpr::Col {
                qual: new_qual,
                name: name.clone(),
            }
        }
        SqlExpr::And(a, b) => SqlExpr::And(
            Box::new(rewrite_sql_expr_quals(a, remap, default_qual)),
            Box::new(rewrite_sql_expr_quals(b, remap, default_qual)),
        ),
        SqlExpr::Or(a, b) => SqlExpr::Or(
            Box::new(rewrite_sql_expr_quals(a, remap, default_qual)),
            Box::new(rewrite_sql_expr_quals(b, remap, default_qual)),
        ),
        SqlExpr::Not(a) => SqlExpr::Not(Box::new(rewrite_sql_expr_quals(a, remap, default_qual))),
        SqlExpr::IsNull(a, is_null) => SqlExpr::IsNull(
            Box::new(rewrite_sql_expr_quals(a, remap, default_qual)),
            *is_null,
        ),
        SqlExpr::Is(a, b, pos) => SqlExpr::Is(
            Box::new(rewrite_sql_expr_quals(a, remap, default_qual)),
            Box::new(rewrite_sql_expr_quals(b, remap, default_qual)),
            *pos,
        ),
        SqlExpr::InList {
            expr,
            list,
            negated,
        } => SqlExpr::InList {
            expr: Box::new(rewrite_sql_expr_quals(expr, remap, default_qual)),
            list: list.clone(),
            negated: *negated,
        },
        SqlExpr::InSubquery {
            expr,
            select,
            negated,
        } => SqlExpr::InSubquery {
            expr: Box::new(rewrite_sql_expr_quals(expr, remap, default_qual)),
            select: Box::new(rewrite_sql_select_quals(select, remap, default_qual)),
            negated: *negated,
        },
        SqlExpr::Between {
            expr,
            lo,
            hi,
            negated,
        } => SqlExpr::Between {
            expr: Box::new(rewrite_sql_expr_quals(expr, remap, default_qual)),
            lo: Box::new(rewrite_sql_expr_quals(lo, remap, default_qual)),
            hi: Box::new(rewrite_sql_expr_quals(hi, remap, default_qual)),
            negated: *negated,
        },
        SqlExpr::Cmp(a, op, b) => SqlExpr::Cmp(
            Box::new(rewrite_sql_expr_quals(a, remap, default_qual)),
            op.clone(),
            Box::new(rewrite_sql_expr_quals(b, remap, default_qual)),
        ),
        SqlExpr::Exists(sel) => {
            SqlExpr::Exists(Box::new(rewrite_sql_select_quals(sel, remap, default_qual)))
        }
        SqlExpr::ScalarSubquery(sel) => {
            SqlExpr::ScalarSubquery(Box::new(rewrite_sql_select_quals(sel, remap, default_qual)))
        }
        SqlExpr::Coalesce(args) => SqlExpr::Coalesce(
            args.iter()
                .map(|a| rewrite_sql_expr_quals(a, remap, default_qual))
                .collect(),
        ),
        SqlExpr::Case { whens, else_expr } => SqlExpr::Case {
            whens: whens
                .iter()
                .map(|(w, t)| {
                    (
                        rewrite_sql_expr_quals(w, remap, default_qual),
                        rewrite_sql_expr_quals(t, remap, default_qual),
                    )
                })
                .collect(),
            else_expr: else_expr
                .as_ref()
                .map(|e| Box::new(rewrite_sql_expr_quals(e, remap, default_qual))),
        },
        SqlExpr::Add(terms) => SqlExpr::Add(
            terms
                .iter()
                .map(|e| rewrite_sql_expr_quals(e, remap, default_qual))
                .collect(),
        ),
        SqlExpr::Param(p) => SqlExpr::Param(p.clone()),
        SqlExpr::Strftime {
            format,
            base,
            unixepoch,
            shift,
            shift_unit,
        } => SqlExpr::Strftime {
            format: format.clone(),
            base: Box::new(rewrite_sql_expr_quals(base, remap, default_qual)),
            unixepoch: *unixepoch,
            shift: shift
                .as_ref()
                .map(|s| Box::new(rewrite_sql_expr_quals(s, remap, default_qual))),
            shift_unit: shift_unit.clone(),
        },
        SqlExpr::TextCheck { col, kind, negated } => SqlExpr::TextCheck {
            col: Box::new(rewrite_sql_expr_quals(col, remap, default_qual)),
            kind: kind.clone(),
            negated: *negated,
        },
        SqlExpr::TextFn { func, arg } => SqlExpr::TextFn {
            func: *func,
            arg: Box::new(rewrite_sql_expr_quals(arg, remap, default_qual)),
        },
        SqlExpr::Lit(l) => SqlExpr::Lit(l.clone()),
    }
}

fn rewrite_sql_select_quals(
    sel: &SqlSelect,
    remap: &BTreeMap<String, String>,
    default_qual: Option<&str>,
) -> SqlSelect {
    let mut inner_remap = remap.clone();
    for item in &sel.from {
        if let SqlFromSource::Table(t) = &item.source {
            inner_remap.remove(&t.to_ascii_lowercase());
        }
        if let Some(a) = &item.alias {
            inner_remap.remove(&a.to_ascii_lowercase());
        }
    }
    let inner_default = if sel.from.is_empty() {
        default_qual
    } else {
        None
    };
    let proj = match &sel.proj {
        SqlSelectProj::Any => SqlSelectProj::Any,
        SqlSelectProj::Expr(e) => SqlSelectProj::Expr(Box::new(rewrite_sql_expr_quals(
            e,
            &inner_remap,
            inner_default,
        ))),
        SqlSelectProj::Agg { func, expr } => SqlSelectProj::Agg {
            func: *func,
            expr: Box::new(rewrite_sql_expr_quals(expr, &inner_remap, inner_default)),
        },
    };
    let from = sel
        .from
        .iter()
        .map(|item| {
            let source = match &item.source {
                SqlFromSource::Table(t) => SqlFromSource::Table(t.clone()),
                SqlFromSource::Subquery { select, cols } => SqlFromSource::Subquery {
                    select: Box::new(rewrite_sql_select_quals(
                        select,
                        &inner_remap,
                        inner_default,
                    )),
                    cols: cols
                        .iter()
                        .map(|(e, a)| {
                            (
                                rewrite_sql_expr_quals(e, &inner_remap, inner_default),
                                a.clone(),
                            )
                        })
                        .collect(),
                },
            };
            SqlFromItem {
                source,
                alias: item.alias.clone(),
                on: item
                    .on
                    .as_ref()
                    .map(|e| rewrite_sql_expr_quals(e, &inner_remap, inner_default)),
            }
        })
        .collect();
    SqlSelect {
        proj,
        from,
        filter: sel
            .filter
            .as_ref()
            .map(|e| Box::new(rewrite_sql_expr_quals(e, &inner_remap, inner_default))),
        order_by: sel.order_by.as_ref().map(|(e, d)| {
            (
                Box::new(rewrite_sql_expr_quals(e, &inner_remap, inner_default)),
                *d,
            )
        }),
        limit: sel.limit,
    }
}

struct ScanCtx<'a> {
    table_by_lower: &'a BTreeMap<String, usize>,
    col_maps: &'a [BTreeMap<String, usize>],
    uf: &'a mut UnionFind,
    ord_compared: &'a mut BTreeSet<(usize, usize)>,
    has_int_lit: &'a mut BTreeSet<(usize, usize)>,
    /// Integer literals compared against each column (B63).
    int_lits_on_col: &'a mut BTreeMap<(usize, usize), BTreeSet<i64>>,
    /// Integer columns used in arithmetic or `strftime` shifts (cannot be region-abstracted, B63).
    int_arith_cols: &'a mut BTreeSet<(usize, usize)>,
    str_lits: &'a mut BTreeMap<(usize, usize), BTreeSet<String>>,
    /// Columns in the shared `strftime` date/month order (N30).
    date_cols: &'a mut BTreeSet<(usize, usize)>,
    /// Whether any `strftime(...)` / `date(...)` expression appeared (N30).
    uses_strftime: &'a mut bool,
    /// Simple text-shape checks `(table_idx, col_idx) -> set of kinds` (W26).
    text_checks_on_col: &'a mut BTreeMap<(usize, usize), BTreeSet<SqlTextCheckKind>>,
}

#[derive(Clone, Default)]
struct ScanScope {
    quals: BTreeMap<String, usize>,
    derived: BTreeMap<(String, String), Vec<(usize, usize)>>,
    default_ti: Option<usize>,
    default_derived: Option<String>,
}

impl ScanCtx<'_> {
    fn resolve_col(
        &self,
        qual: &Option<String>,
        name: &str,
        default_ti: Option<usize>,
        quals: &BTreeMap<String, usize>,
    ) -> Option<(usize, usize)> {
        let ti = match qual {
            Some(q) => *quals.get(&q.to_ascii_lowercase())?,
            None => default_ti?,
        };
        let ci = *self.col_maps[ti].get(&name.to_ascii_lowercase())?;
        Some((ti, ci))
    }

    fn resolve_col_scope(
        &self,
        qual: &Option<String>,
        name: &str,
        scope: &ScanScope,
        out: &mut Vec<(usize, usize)>,
    ) {
        let low = name.to_ascii_lowercase();
        match qual {
            Some(q) => {
                if let Some(cols) = scope.derived.get(&(q.to_ascii_lowercase(), low)) {
                    out.extend(cols.iter().copied());
                    return;
                }
            }
            None => {
                if let Some(da) = &scope.default_derived
                    && let Some(cols) = scope.derived.get(&(da.clone(), low))
                {
                    out.extend(cols.iter().copied());
                    return;
                }
            }
        }
        if let Some(tc) = self.resolve_col(qual, name, scope.default_ti, &scope.quals) {
            out.push(tc);
        }
    }

    /// Collects all `(table_idx, col_idx)` values that a value expression can
    /// produce (traversing `Coalesce`, `Case`, `ScalarSubquery`, and derived columns).
    fn collect_value_cols_scope(
        &mut self,
        expr: &SqlExpr,
        scope: &ScanScope,
        out: &mut Vec<(usize, usize)>,
    ) {
        match expr {
            SqlExpr::Col { qual, name } => {
                self.resolve_col_scope(qual, name, scope, out);
            }
            SqlExpr::Coalesce(args) => {
                for a in args {
                    self.collect_value_cols_scope(a, scope, out);
                }
            }
            SqlExpr::Case { whens, else_expr } => {
                for (w, t) in whens {
                    self.scan_expr_scope(w, scope);
                    self.collect_value_cols_scope(t, scope, out);
                }
                if let Some(e) = else_expr {
                    self.collect_value_cols_scope(e, scope, out);
                }
            }
            SqlExpr::ScalarSubquery(sel) => {
                if let Some(tc) = self.scan_select_scope(sel, scope).0 {
                    out.push(tc);
                }
            }
            _ => {}
        }
    }

    fn build_from_scope(&mut self, from: &[SqlFromItem], outer: &ScanScope) -> ScanScope {
        let mut sub_quals = outer.quals.clone();
        let mut sub_derived = outer.derived.clone();
        let mut first_ti = None;
        let mut first_derived = None;
        for item in from {
            match &item.source {
                SqlFromSource::Table(table) => {
                    let tkey = table.to_ascii_lowercase();
                    if let Some(&ti) = self.table_by_lower.get(&tkey) {
                        if first_ti.is_none() {
                            first_ti = Some(ti);
                        }
                        sub_quals.entry(tkey).or_insert(ti);
                        if let Some(a) = &item.alias {
                            sub_quals.insert(a.to_ascii_lowercase(), ti);
                        }
                    }
                }
                SqlFromSource::Subquery { select, cols } => {
                    let outer_so_far = ScanScope {
                        quals: sub_quals.clone(),
                        derived: sub_derived.clone(),
                        default_ti: None,
                        default_derived: None,
                    };
                    let (_, inner_scope) = self.scan_select_scope(select, &outer_so_far);
                    let outer_alias = item
                        .alias
                        .as_deref()
                        .unwrap_or("__derived")
                        .to_ascii_lowercase();
                    if first_derived.is_none() {
                        first_derived = Some(outer_alias.clone());
                    }
                    for (e, alias) in cols {
                        let mut proj_cols = Vec::new();
                        self.collect_value_cols_scope(e, &inner_scope, &mut proj_cols);
                        sub_derived
                            .insert((outer_alias.clone(), alias.to_ascii_lowercase()), proj_cols);
                    }
                }
            }
        }
        let default_ti = if from.len() == 1 { first_ti } else { None };
        let default_derived = if from.len() == 1 && default_ti.is_none() {
            first_derived
        } else {
            None
        };
        let scope = ScanScope {
            quals: sub_quals,
            derived: sub_derived,
            default_ti,
            default_derived,
        };
        for item in from {
            if let Some(on) = &item.on {
                self.scan_expr_scope(on, &scope);
            }
        }
        scope
    }

    fn scan_select_scope(
        &mut self,
        sel: &SqlSelect,
        outer: &ScanScope,
    ) -> (Option<(usize, usize)>, ScanScope) {
        let scope = self.build_from_scope(&sel.from, outer);
        if let Some(f) = &sel.filter {
            self.scan_expr_scope(f, &scope);
        }
        if let Some((ord, _)) = &sel.order_by {
            let mut cols = Vec::new();
            self.collect_value_cols_scope(ord, &scope, &mut cols);
            for tc in cols {
                self.ord_compared.insert(tc);
            }
        }
        let proj_col = match &sel.proj {
            SqlSelectProj::Any => None,
            SqlSelectProj::Expr(e) => {
                let mut cols = Vec::new();
                self.collect_value_cols_scope(e, &scope, &mut cols);
                cols.into_iter().next()
            }
            SqlSelectProj::Agg { expr: e, .. } => {
                let mut cols = Vec::new();
                self.collect_value_cols_scope(e, &scope, &mut cols);
                for &tc in &cols {
                    self.ord_compared.insert(tc);
                }
                cols.into_iter().next()
            }
        };
        (proj_col, scope)
    }

    fn scan_expr(
        &mut self,
        expr: &SqlExpr,
        default_ti: Option<usize>,
        quals: &BTreeMap<String, usize>,
    ) {
        let scope = ScanScope {
            quals: quals.clone(),
            derived: BTreeMap::new(),
            default_ti,
            default_derived: None,
        };
        self.scan_expr_scope(expr, &scope);
    }

    fn scan_expr_scope(&mut self, expr: &SqlExpr, scope: &ScanScope) {
        match expr {
            SqlExpr::And(a, b) | SqlExpr::Or(a, b) => {
                self.scan_expr_scope(a, scope);
                self.scan_expr_scope(b, scope);
            }
            SqlExpr::Not(a) | SqlExpr::IsNull(a, _) => {
                self.scan_expr_scope(a, scope);
            }
            SqlExpr::TextCheck { col, kind, .. } => {
                let mut cols = Vec::new();
                self.collect_value_cols_scope(col, scope, &mut cols);
                for tc in cols {
                    self.text_checks_on_col
                        .entry(tc)
                        .or_default()
                        .insert(kind.clone());
                }
            }
            SqlExpr::TextFn { arg, .. } => {
                self.scan_expr_scope(arg, scope);
            }
            SqlExpr::Between {
                expr: e, lo, hi, ..
            } => {
                self.scan_pair_scope(e, ">=", lo, scope);
                self.scan_pair_scope(e, "<=", hi, scope);
            }
            SqlExpr::InList { expr: e, list, .. } => {
                let mut cols = Vec::new();
                self.collect_value_cols_scope(e, scope, &mut cols);
                for tc in cols {
                    for lit in list {
                        match lit {
                            SqlLit::Num(n) => {
                                self.has_int_lit.insert(tc);
                                self.int_lits_on_col.entry(tc).or_default().insert(*n);
                            }
                            SqlLit::Str(s) => {
                                self.str_lits.entry(tc).or_default().insert(s.clone());
                            }
                            _ => {}
                        }
                    }
                }
            }
            SqlExpr::InSubquery {
                expr: e, select, ..
            } => {
                let mut lhs_cols = Vec::new();
                self.collect_value_cols_scope(e, scope, &mut lhs_cols);
                if let Some(rhs_tc) = self.scan_select_scope(select, scope).0 {
                    for ltc in lhs_cols {
                        self.uf.union(ltc, rhs_tc);
                    }
                }
            }
            SqlExpr::Is(a, b, _) => {
                self.scan_pair_scope(a, "=", b, scope);
            }
            SqlExpr::Cmp(a, op, b) => {
                if matches!(a.as_ref(), SqlExpr::Strftime { .. })
                    || matches!(b.as_ref(), SqlExpr::Strftime { .. })
                {
                    *self.uses_strftime = true;
                    for side in [a.as_ref(), b.as_ref()] {
                        match side {
                            SqlExpr::Strftime { .. } => {
                                self.scan_expr_scope(side, scope);
                            }
                            other => {
                                let mut cols = Vec::new();
                                self.collect_value_cols_scope(other, scope, &mut cols);
                                for tc in cols {
                                    self.date_cols.insert(tc);
                                    self.ord_compared.insert(tc);
                                }
                            }
                        }
                    }
                } else {
                    self.scan_pair_scope(a, op, b, scope);
                }
            }
            SqlExpr::Strftime {
                base,
                unixepoch,
                shift,
                ..
            } => {
                *self.uses_strftime = true;
                let mut base_cols = Vec::new();
                self.collect_value_cols_scope(base, scope, &mut base_cols);
                for tc in base_cols {
                    self.ord_compared.insert(tc);
                    if !*unixepoch {
                        self.date_cols.insert(tc);
                    }
                }
                if let Some(sh) = shift {
                    let mut sh_cols = Vec::new();
                    self.collect_value_cols_scope(sh, scope, &mut sh_cols);
                    for tc in sh_cols {
                        self.int_arith_cols.insert(tc);
                    }
                    self.scan_expr_scope(sh, scope);
                }
            }
            SqlExpr::Exists(sel) | SqlExpr::ScalarSubquery(sel) => {
                let _ = self.scan_select_scope(sel, scope);
            }
            SqlExpr::Coalesce(args) => {
                for a in args {
                    self.scan_expr_scope(a, scope);
                }
            }
            SqlExpr::Add(args) => {
                for a in args {
                    let mut cols = Vec::new();
                    self.collect_value_cols_scope(a, scope, &mut cols);
                    for tc in cols {
                        self.int_arith_cols.insert(tc);
                    }
                    self.scan_expr_scope(a, scope);
                }
            }
            SqlExpr::Case { whens, else_expr } => {
                for (w, t) in whens {
                    self.scan_expr_scope(w, scope);
                    self.scan_expr_scope(t, scope);
                }
                if let Some(e) = else_expr {
                    self.scan_expr_scope(e, scope);
                }
            }
            SqlExpr::Col { .. } | SqlExpr::Param(_) | SqlExpr::Lit(_) => {}
        }
    }

    fn scan_pair_scope(&mut self, a: &SqlExpr, op: &str, b: &SqlExpr, scope: &ScanScope) {
        // B61: unwrap `col + N` / `col - N` so `remove_after <= asked_at + 2419200`
        // unifies both columns into a shared ordered signature without forcing `Int`.
        let a_eff = extract_col_plus_const(a).map_or(a, |(c, _)| c);
        let b_eff = extract_col_plus_const(b).map_or(b, |(c, _)| c);
        if matches!(a_eff, SqlExpr::Add(_)) || matches!(b_eff, SqlExpr::Add(_)) {
            self.scan_expr_scope(a, scope);
            self.scan_expr_scope(b, scope);
            return;
        }
        let (a, b) = (a_eff, b_eff);
        if a.is_boolean_expr() || b.is_boolean_expr() {
            self.scan_expr_scope(a, scope);
            self.scan_expr_scope(b, scope);
            return;
        }
        let is_ord = matches!(op, "<" | "<=" | ">" | ">=");
        let mut a_cols = Vec::new();
        let mut b_cols = Vec::new();
        self.collect_value_cols_scope(a, scope, &mut a_cols);
        self.collect_value_cols_scope(b, scope, &mut b_cols);

        if !a_cols.is_empty() && !b_cols.is_empty() {
            for &ca in &a_cols {
                for &cb in &b_cols {
                    self.uf.union(ca, cb);
                    if is_ord {
                        self.ord_compared.insert(ca);
                        self.ord_compared.insert(cb);
                    }
                }
            }
            return;
        }
        let collect_lits = |e: &SqlExpr, out: &mut Vec<SqlLit>| match e {
            SqlExpr::Lit(l) => out.push(l.clone()),
            SqlExpr::Coalesce(args) => {
                for x in args {
                    if let SqlExpr::Lit(l) = x {
                        out.push(l.clone());
                    }
                }
            }
            SqlExpr::Case { whens, else_expr } => {
                for (_, t) in whens {
                    if let SqlExpr::Lit(l) = t {
                        out.push(l.clone());
                    }
                }
                if let Some(el) = else_expr
                    && let SqlExpr::Lit(l) = el.as_ref()
                {
                    out.push(l.clone());
                }
            }
            _ => {}
        };
        let mut a_lits = Vec::new();
        let mut b_lits = Vec::new();
        collect_lits(a, &mut a_lits);
        collect_lits(b, &mut b_lits);
        for &tc in &a_cols {
            for lit in &b_lits {
                match lit {
                    SqlLit::Num(n) => {
                        self.has_int_lit.insert(tc);
                        self.int_lits_on_col.entry(tc).or_default().insert(*n);
                    }
                    SqlLit::Str(s) => {
                        self.str_lits.entry(tc).or_default().insert(s.clone());
                    }
                    _ => {}
                }
            }
        }
        for &tc in &b_cols {
            for lit in &a_lits {
                match lit {
                    SqlLit::Num(n) => {
                        self.has_int_lit.insert(tc);
                        self.int_lits_on_col.entry(tc).or_default().insert(*n);
                    }
                    SqlLit::Str(s) => {
                        self.str_lits.entry(tc).or_default().insert(s.clone());
                    }
                    _ => {}
                }
            }
        }
    }

    /// B45: scans `CREATE VIEW` / named `SELECT` queries so columns compared
    /// across tables (e.g. `f.since <= s.created_at`) share one ordered or
    /// domain type, and set-op branches unify corresponding columns.
    fn scan_view_query(&mut self, q: &SqlViewQuery) -> Vec<Option<(usize, usize)>> {
        match q {
            SqlViewQuery::Select(vs) => {
                let empty = ScanScope::default();
                let scope = self.build_from_scope(&vs.from, &empty);
                if let Some(f) = &vs.filter {
                    self.scan_expr_scope(f, &scope);
                }
                match &vs.proj {
                    SqlViewProj::Star(_) => Vec::new(),
                    SqlViewProj::Exprs(exprs) => exprs
                        .iter()
                        .map(|(e, _)| {
                            self.scan_expr_scope(e, &scope);
                            let mut cols = Vec::new();
                            self.collect_value_cols_scope(e, &scope, &mut cols);
                            if cols.len() == 1 { Some(cols[0]) } else { None }
                        })
                        .collect(),
                }
            }
            SqlViewQuery::SetOp { lhs, rhs, .. } => {
                let lcols = self.scan_view_query(lhs);
                let rcols = self.scan_view_query(rhs);
                for (lc, rc) in lcols.iter().zip(rcols.iter()) {
                    if let (Some(a), Some(b)) = (lc, rc) {
                        self.uf.union(*a, *b);
                    }
                }
                lcols
            }
        }
    }
}

fn required_bitwidth(lits: &[i64]) -> u32 {
    let mut bw = 4u32;
    for &n in lits {
        while bw < 16 {
            let min = -(1i64 << (bw - 1));
            let max = (1i64 << (bw - 1)) - 1;
            if (min..=max).contains(&n) {
                break;
            }
            bw += 1;
        }
    }
    bw
}

/// Imports SQL DDL (`CREATE TABLE` and `CREATE UNIQUE INDEX` statements) into
/// an Alloy 6 model using the default options.
pub fn import_sql(file: &str, sql: &str) -> Result<SqlImport, Vec<Error>> {
    import_sql_with(file, sql, &SqlImportOptions::default())
}

/// Imports SQL DDL into an Alloy 6 model with explicit [`SqlImportOptions`].
pub fn import_sql_with(
    file: &str,
    sql: &str,
    opts: &SqlImportOptions,
) -> Result<SqlImport, Vec<Error>> {
    import_sql_with_peer(file, sql, opts, None)
}

/// Imports two SQL DDL schemas for `diff` with aligned ordered/domain/literal
/// types by scanning the union of comparisons from both sides (B50).
pub fn import_sql_pair(
    old_file: &str,
    old_sql: &str,
    new_file: &str,
    new_sql: &str,
    opts: &SqlImportOptions,
) -> Result<(SqlImport, SqlImport), Vec<Error>> {
    let old_imp = import_sql_with_peer(old_file, old_sql, opts, Some((new_file, new_sql)))?;
    let new_imp = import_sql_with_peer(new_file, new_sql, opts, Some((old_file, old_sql)))?;
    Ok((old_imp, new_imp))
}

fn scan_schema_into(
    scanner: &mut ScanCtx<'_>,
    tables: &[ParsedTable],
    indexes: &[ParsedUniqueIndex],
    triggers: &[ParsedTrigger],
    views: &[ParsedView],
) {
    for t in tables {
        let tlow = t.name.to_ascii_lowercase();
        let Some(&ti) = scanner.table_by_lower.get(&tlow) else {
            continue;
        };
        let mut quals = BTreeMap::new();
        quals.insert(tlow.clone(), ti);
        for chk in &t.checks {
            scanner.scan_expr(&chk.expr, Some(ti), &quals);
        }
        for fk in &t.fks {
            if fk.cols.len() > 1
                && let Some(&target_ti) = scanner
                    .table_by_lower
                    .get(&fk.target_table.to_ascii_lowercase())
            {
                for (sc_name, tc_name) in fk.cols.iter().zip(&fk.target_cols) {
                    if let (Some(&sc), Some(&tc)) = (
                        scanner.col_maps[ti].get(&sc_name.to_ascii_lowercase()),
                        scanner.col_maps[target_ti].get(&tc_name.to_ascii_lowercase()),
                    ) {
                        scanner.uf.union((ti, sc), (target_ti, tc));
                    }
                }
            }
        }
    }
    for idx in indexes {
        if let Some(&ti) = scanner.table_by_lower.get(&idx.table.to_ascii_lowercase()) {
            if let Some(filter) = &idx.filter {
                let mut quals = BTreeMap::new();
                quals.insert(idx.table.to_ascii_lowercase(), ti);
                scanner.scan_expr(filter, Some(ti), &quals);
            }
            for (col_name, lit) in &idx.ifnull_fallbacks {
                if let Some(&ci) = scanner.col_maps[ti].get(&col_name.to_ascii_lowercase()) {
                    match lit {
                        SqlLit::Str(s) => {
                            scanner
                                .str_lits
                                .entry((ti, ci))
                                .or_default()
                                .insert(s.clone());
                        }
                        SqlLit::Num(n) => {
                            scanner.has_int_lit.insert((ti, ci));
                            scanner
                                .int_lits_on_col
                                .entry((ti, ci))
                                .or_default()
                                .insert(*n);
                        }
                        SqlLit::Bool(_) | SqlLit::Null => {}
                    }
                }
            }
        }
    }
    for tr in triggers {
        if let Some(&ti) = scanner.table_by_lower.get(&tr.table.to_ascii_lowercase()) {
            if let Some(when) = &tr.when {
                let mut quals = BTreeMap::new();
                quals.insert("new".to_string(), ti);
                quals.insert("old".to_string(), ti);
                scanner.scan_expr(when, None, &quals);
            }
            if let TriggerAction::Insert {
                target_table,
                cols,
                values,
            } = &tr.action
                && let Some(&target_ti) = scanner
                    .table_by_lower
                    .get(&target_table.to_ascii_lowercase())
            {
                let target_cis: Vec<usize> = if cols.is_empty() {
                    (0..scanner.col_maps[target_ti].len()).collect()
                } else {
                    cols.iter()
                        .filter_map(|c| {
                            scanner.col_maps[target_ti]
                                .get(&c.to_ascii_lowercase())
                                .copied()
                        })
                        .collect()
                };
                for (&tci, v) in target_cis.iter().zip(values) {
                    if let SqlExpr::Col { name, .. } = v
                        && let Some(&sci) = scanner.col_maps[ti].get(&name.to_ascii_lowercase())
                    {
                        scanner.uf.union((ti, sci), (target_ti, tci));
                    }
                }
            }
        }
    }
    for v in views {
        let _ = scanner.scan_view_query(&v.query);
    }
}

/// B55: expands references to `CREATE VIEW` / named `SELECT` views in `FROM`
/// and `JOIN` clauses across triggers, named queries, and other views as
/// derived subqueries (`SqlFromSource::Subquery`), distributing `UNION` views
/// over `EXISTS`, `IN`, and outer `SELECT` queries.
fn expand_views_in_schema(
    tables: &[ParsedTable],
    triggers: &mut [ParsedTrigger],
    views: &mut [ParsedView],
) {
    if views.is_empty() {
        return;
    }
    let real_tables: BTreeSet<String> =
        tables.iter().map(|t| t.name.to_ascii_lowercase()).collect();
    let table_cols: BTreeMap<String, Vec<String>> = tables
        .iter()
        .map(|t| {
            (
                t.name.to_ascii_lowercase(),
                t.columns.iter().map(|c| c.name.clone()).collect(),
            )
        })
        .collect();
    let orig_views: BTreeMap<String, ParsedView> = views
        .iter()
        .filter(|v| !real_tables.contains(&v.name.to_ascii_lowercase()))
        .map(|v| (v.name.to_ascii_lowercase(), v.clone()))
        .collect();
    if orig_views.is_empty() {
        return;
    }

    const MAX_UNION_BRANCHES: usize = 32;

    fn flatten_union<'a>(q: &'a SqlViewQuery, out: &mut Vec<&'a SqlViewSelect>) -> bool {
        match q {
            SqlViewQuery::Select(vs) => {
                out.push(vs);
                true
            }
            SqlViewQuery::SetOp {
                op: SqlSetOp::Union,
                lhs,
                rhs,
            } => flatten_union(lhs, out) && flatten_union(rhs, out),
            SqlViewQuery::SetOp { .. } => false,
        }
    }

    fn star_cols_for_from(
        from: &[SqlFromItem],
        qual: &Option<String>,
        explicit_names: &[String],
        table_cols: &BTreeMap<String, Vec<String>>,
    ) -> Option<Vec<(SqlExpr, String)>> {
        let target = match qual {
            Some(q) => from.iter().find(|it| {
                it.alias.as_ref().is_some_and(|a| a.eq_ignore_ascii_case(q))
                    || matches!(&it.source, SqlFromSource::Table(t) if t.eq_ignore_ascii_case(q))
            })?,
            None if from.len() == 1 => &from[0],
            None => return None,
        };
        let src_qual = target
            .alias
            .clone()
            .or_else(|| match &target.source {
                SqlFromSource::Table(t) => Some(t.clone()),
                SqlFromSource::Subquery { .. } => None,
            })
            .unwrap_or_else(|| "__derived".to_string());
        let raw_cols: Vec<String> = match &target.source {
            SqlFromSource::Table(t) => table_cols.get(&t.to_ascii_lowercase())?.clone(),
            SqlFromSource::Subquery { cols, .. } => cols.iter().map(|(_, a)| a.clone()).collect(),
        };
        Some(
            raw_cols
                .into_iter()
                .enumerate()
                .map(|(idx, cname)| {
                    let out_name = explicit_names
                        .get(idx)
                        .cloned()
                        .unwrap_or_else(|| cname.clone());
                    (
                        SqlExpr::Col {
                            qual: Some(src_qual.clone()),
                            name: cname,
                        },
                        out_name,
                    )
                })
                .collect(),
        )
    }

    type ViewBranch = (SqlSelect, Vec<(SqlExpr, String)>);

    fn view_branches(
        q: &SqlViewQuery,
        col_names: &[String],
        table_cols: &BTreeMap<String, Vec<String>>,
    ) -> Option<Vec<ViewBranch>> {
        let mut raw_branches = Vec::new();
        if !flatten_union(q, &mut raw_branches) || raw_branches.is_empty() {
            return None;
        }
        let mut out = Vec::with_capacity(raw_branches.len());
        let mut first_names: Vec<String> = Vec::new();
        for (branch_idx, vs) in raw_branches.into_iter().enumerate() {
            // B56: In SQL, a compound SELECT (`UNION` / `UNION ALL`) takes its
            // output column names from the explicit view column list if given,
            // otherwise from the first arm. Later arms inherit those names
            // positionally even when they omit `AS` aliases.
            let effective_names: &[String] = if branch_idx == 0 {
                col_names
            } else {
                &first_names
            };
            let cols = match &vs.proj {
                SqlViewProj::Exprs(items) => items
                    .iter()
                    .enumerate()
                    .map(|(idx, (e, alias))| {
                        let out_name = effective_names
                            .get(idx)
                            .cloned()
                            .or_else(|| alias.clone())
                            .or_else(|| match e {
                                SqlExpr::Col { name, .. } => Some(name.clone()),
                                _ => None,
                            })
                            .unwrap_or_else(|| format!("col{idx}"));
                        (e.clone(), out_name)
                    })
                    .collect(),
                SqlViewProj::Star(qual) => {
                    star_cols_for_from(&vs.from, qual, effective_names, table_cols)?
                }
            };
            if branch_idx == 0 {
                first_names = cols.iter().map(|(_, n)| n.clone()).collect();
            }
            let sel = SqlSelect {
                proj: SqlSelectProj::Any,
                from: vs.from.clone(),
                filter: vs.filter.clone(),
                order_by: None,
                limit: None,
            };
            out.push((sel, cols));
        }
        Some(out)
    }

    fn expand_view_by_name(
        key: &str,
        orig_views: &BTreeMap<String, ParsedView>,
        real_tables: &BTreeSet<String>,
        table_cols: &BTreeMap<String, Vec<String>>,
        cache: &mut BTreeMap<String, SqlViewQuery>,
        visiting: &mut BTreeSet<String>,
    ) -> Option<SqlViewQuery> {
        if let Some(q) = cache.get(key) {
            return Some(q.clone());
        }
        let orig = orig_views.get(key)?;
        if !visiting.insert(key.to_string()) {
            return None;
        }
        let expanded = expand_view_query(
            &orig.query,
            orig_views,
            real_tables,
            table_cols,
            cache,
            visiting,
        );
        visiting.remove(key);
        cache.insert(key.to_string(), expanded.clone());
        Some(expanded)
    }

    fn expand_from_branches(
        from: &[SqlFromItem],
        orig_views: &BTreeMap<String, ParsedView>,
        real_tables: &BTreeSet<String>,
        table_cols: &BTreeMap<String, Vec<String>>,
        cache: &mut BTreeMap<String, SqlViewQuery>,
        visiting: &mut BTreeSet<String>,
    ) -> Vec<Vec<SqlFromItem>> {
        let mut variants: Vec<Vec<SqlFromItem>> = vec![Vec::with_capacity(from.len())];
        for item in from {
            let mut on = item.on.clone();
            if let Some(on_e) = &mut on {
                expand_expr(on_e, orig_views, real_tables, table_cols, cache, visiting);
            }
            let choices: Vec<SqlFromItem> = match &item.source {
                SqlFromSource::Table(name) => {
                    let key = name.to_ascii_lowercase();
                    if !real_tables.contains(&key)
                        && let Some(expanded_q) = expand_view_by_name(
                            &key,
                            orig_views,
                            real_tables,
                            table_cols,
                            cache,
                            visiting,
                        )
                        && let Some(branches) =
                            view_branches(&expanded_q, &orig_views[&key].col_names, table_cols)
                        && variants.len().saturating_mul(branches.len()) <= MAX_UNION_BRANCHES
                    {
                        branches
                            .into_iter()
                            .map(|(b_sel, b_cols)| SqlFromItem {
                                source: SqlFromSource::Subquery {
                                    select: Box::new(b_sel),
                                    cols: b_cols,
                                },
                                alias: item.alias.clone().or_else(|| Some(name.clone())),
                                on: on.clone(),
                            })
                            .collect()
                    } else {
                        vec![SqlFromItem {
                            source: item.source.clone(),
                            alias: item.alias.clone(),
                            on,
                        }]
                    }
                }
                SqlFromSource::Subquery { select, cols } => {
                    let mut exp_cols = cols.clone();
                    for (ce, _) in &mut exp_cols {
                        expand_expr(ce, orig_views, real_tables, table_cols, cache, visiting);
                    }
                    let sub_branches = expand_select_branches(
                        select,
                        orig_views,
                        real_tables,
                        table_cols,
                        cache,
                        visiting,
                    );
                    if variants.len().saturating_mul(sub_branches.len()) <= MAX_UNION_BRANCHES {
                        sub_branches
                            .into_iter()
                            .map(|b_sel| SqlFromItem {
                                source: SqlFromSource::Subquery {
                                    select: Box::new(b_sel),
                                    cols: exp_cols.clone(),
                                },
                                alias: item.alias.clone(),
                                on: on.clone(),
                            })
                            .collect()
                    } else {
                        vec![SqlFromItem {
                            source: SqlFromSource::Subquery {
                                select: select.clone(),
                                cols: exp_cols,
                            },
                            alias: item.alias.clone(),
                            on,
                        }]
                    }
                }
            };
            if choices.len() == 1 {
                let c = choices.into_iter().next().expect("checked len == 1");
                for v in &mut variants {
                    v.push(c.clone());
                }
            } else {
                let mut next = Vec::with_capacity(variants.len() * choices.len());
                for v in &variants {
                    for c in &choices {
                        let mut nv = v.clone();
                        nv.push(c.clone());
                        next.push(nv);
                    }
                }
                variants = next;
            }
        }
        variants
    }

    fn expand_select_branches(
        sel: &SqlSelect,
        orig_views: &BTreeMap<String, ParsedView>,
        real_tables: &BTreeSet<String>,
        table_cols: &BTreeMap<String, Vec<String>>,
        cache: &mut BTreeMap<String, SqlViewQuery>,
        visiting: &mut BTreeSet<String>,
    ) -> Vec<SqlSelect> {
        let mut proj = sel.proj.clone();
        match &mut proj {
            SqlSelectProj::Any => {}
            SqlSelectProj::Expr(e) | SqlSelectProj::Agg { expr: e, .. } => {
                expand_expr(e, orig_views, real_tables, table_cols, cache, visiting);
            }
        }
        let mut filter = sel.filter.clone();
        if let Some(f) = &mut filter {
            expand_expr(f, orig_views, real_tables, table_cols, cache, visiting);
        }
        let mut order_by = sel.order_by.clone();
        if let Some((ord, _)) = &mut order_by {
            expand_expr(ord, orig_views, real_tables, table_cols, cache, visiting);
        }
        let from_variants = expand_from_branches(
            &sel.from,
            orig_views,
            real_tables,
            table_cols,
            cache,
            visiting,
        );
        from_variants
            .into_iter()
            .map(|from| SqlSelect {
                proj: proj.clone(),
                from,
                filter: filter.clone(),
                order_by: order_by.clone(),
                limit: sel.limit,
            })
            .collect()
    }

    fn expand_expr(
        expr: &mut SqlExpr,
        orig_views: &BTreeMap<String, ParsedView>,
        real_tables: &BTreeSet<String>,
        table_cols: &BTreeMap<String, Vec<String>>,
        cache: &mut BTreeMap<String, SqlViewQuery>,
        visiting: &mut BTreeSet<String>,
    ) {
        match expr {
            SqlExpr::And(a, b)
            | SqlExpr::Or(a, b)
            | SqlExpr::Is(a, b, _)
            | SqlExpr::Cmp(a, _, b) => {
                expand_expr(a, orig_views, real_tables, table_cols, cache, visiting);
                expand_expr(b, orig_views, real_tables, table_cols, cache, visiting);
            }
            SqlExpr::Not(a)
            | SqlExpr::IsNull(a, _)
            | SqlExpr::InList { expr: a, .. }
            | SqlExpr::TextCheck { col: a, .. }
            | SqlExpr::TextFn { arg: a, .. } => {
                expand_expr(a, orig_views, real_tables, table_cols, cache, visiting);
            }
            SqlExpr::Between {
                expr: e, lo, hi, ..
            } => {
                expand_expr(e, orig_views, real_tables, table_cols, cache, visiting);
                expand_expr(lo, orig_views, real_tables, table_cols, cache, visiting);
                expand_expr(hi, orig_views, real_tables, table_cols, cache, visiting);
            }
            SqlExpr::Coalesce(args) | SqlExpr::Add(args) => {
                for a in args {
                    expand_expr(a, orig_views, real_tables, table_cols, cache, visiting);
                }
            }
            SqlExpr::Case { whens, else_expr } => {
                for (w, t) in whens {
                    expand_expr(w, orig_views, real_tables, table_cols, cache, visiting);
                    expand_expr(t, orig_views, real_tables, table_cols, cache, visiting);
                }
                if let Some(el) = else_expr {
                    expand_expr(el, orig_views, real_tables, table_cols, cache, visiting);
                }
            }
            SqlExpr::Strftime { base, shift, .. } => {
                expand_expr(base, orig_views, real_tables, table_cols, cache, visiting);
                if let Some(sh) = shift {
                    expand_expr(sh, orig_views, real_tables, table_cols, cache, visiting);
                }
            }
            SqlExpr::Exists(sel) => {
                let mut branches = expand_select_branches(
                    sel,
                    orig_views,
                    real_tables,
                    table_cols,
                    cache,
                    visiting,
                );
                if branches.len() == 1 {
                    **sel = branches.pop().expect("checked len == 1");
                } else if !branches.is_empty() {
                    let mut iter = branches.into_iter().map(|b| SqlExpr::Exists(Box::new(b)));
                    let mut acc = iter.next().expect("non-empty branches");
                    for next in iter {
                        acc = SqlExpr::Or(Box::new(acc), Box::new(next));
                    }
                    *expr = acc;
                }
            }
            SqlExpr::InSubquery {
                expr: lhs,
                select,
                negated,
            } => {
                expand_expr(lhs, orig_views, real_tables, table_cols, cache, visiting);
                let mut branches = expand_select_branches(
                    select,
                    orig_views,
                    real_tables,
                    table_cols,
                    cache,
                    visiting,
                );
                if branches.len() == 1 {
                    **select = branches.pop().expect("checked len == 1");
                } else if !branches.is_empty() {
                    let lhs_clone = lhs.clone();
                    let neg = *negated;
                    let mut iter = branches.into_iter().map(|b| SqlExpr::InSubquery {
                        expr: lhs_clone.clone(),
                        select: Box::new(b),
                        negated: neg,
                    });
                    let mut acc = iter.next().expect("non-empty branches");
                    for next in iter {
                        acc = if neg {
                            SqlExpr::And(Box::new(acc), Box::new(next))
                        } else {
                            SqlExpr::Or(Box::new(acc), Box::new(next))
                        };
                    }
                    *expr = acc;
                }
            }
            SqlExpr::ScalarSubquery(sel) => {
                let mut branches = expand_select_branches(
                    sel,
                    orig_views,
                    real_tables,
                    table_cols,
                    cache,
                    visiting,
                );
                if branches.len() == 1 {
                    **sel = branches.pop().expect("checked len == 1");
                }
            }
            SqlExpr::Col { .. } | SqlExpr::Param(_) | SqlExpr::Lit(_) => {}
        }
    }

    fn expand_view_query(
        q: &SqlViewQuery,
        orig_views: &BTreeMap<String, ParsedView>,
        real_tables: &BTreeSet<String>,
        table_cols: &BTreeMap<String, Vec<String>>,
        cache: &mut BTreeMap<String, SqlViewQuery>,
        visiting: &mut BTreeSet<String>,
    ) -> SqlViewQuery {
        match q {
            SqlViewQuery::SetOp { op, lhs, rhs } => SqlViewQuery::SetOp {
                op: *op,
                lhs: Box::new(expand_view_query(
                    lhs,
                    orig_views,
                    real_tables,
                    table_cols,
                    cache,
                    visiting,
                )),
                rhs: Box::new(expand_view_query(
                    rhs,
                    orig_views,
                    real_tables,
                    table_cols,
                    cache,
                    visiting,
                )),
            },
            SqlViewQuery::Select(vs) => {
                let mut proj = vs.proj.clone();
                if let SqlViewProj::Exprs(es) = &mut proj {
                    for (e, _) in es {
                        expand_expr(e, orig_views, real_tables, table_cols, cache, visiting);
                    }
                }
                let mut filter = vs.filter.clone();
                if let Some(f) = &mut filter {
                    expand_expr(f, orig_views, real_tables, table_cols, cache, visiting);
                }
                let from_variants = expand_from_branches(
                    &vs.from,
                    orig_views,
                    real_tables,
                    table_cols,
                    cache,
                    visiting,
                );
                let mut branch_queries = from_variants.into_iter().map(|from| {
                    // If `SELECT *` / `SELECT alias.*` targets an expanded view subquery,
                    // expand the star into explicit projections of its derived columns.
                    let branch_proj = match &proj {
                        SqlViewProj::Star(qual) => {
                            let is_subquery = match qual {
                                Some(qn) => from.iter().any(|it| {
                                    matches!(it.source, SqlFromSource::Subquery { .. })
                                        && it
                                            .alias
                                            .as_ref()
                                            .is_some_and(|a| a.eq_ignore_ascii_case(qn))
                                }),
                                None => {
                                    from.len() == 1
                                        && matches!(from[0].source, SqlFromSource::Subquery { .. })
                                }
                            };
                            if is_subquery
                                && let Some(cols) = star_cols_for_from(&from, qual, &[], table_cols)
                            {
                                SqlViewProj::Exprs(
                                    cols.into_iter().map(|(e, a)| (e, Some(a))).collect(),
                                )
                            } else {
                                proj.clone()
                            }
                        }
                        SqlViewProj::Exprs(_) => proj.clone(),
                    };
                    SqlViewQuery::Select(SqlViewSelect {
                        proj: branch_proj,
                        from,
                        filter: filter.clone(),
                    })
                });
                let mut acc = branch_queries.next().expect("at least one FROM variant");
                for next in branch_queries {
                    acc = SqlViewQuery::SetOp {
                        op: SqlSetOp::Union,
                        lhs: Box::new(acc),
                        rhs: Box::new(next),
                    };
                }
                acc
            }
        }
    }

    let mut cache: BTreeMap<String, SqlViewQuery> = BTreeMap::new();
    let mut visiting: BTreeSet<String> = BTreeSet::new();
    for v in views.iter_mut() {
        let key = v.name.to_ascii_lowercase();
        if let Some(exp) = expand_view_by_name(
            &key,
            &orig_views,
            &real_tables,
            &table_cols,
            &mut cache,
            &mut visiting,
        ) {
            v.query = exp;
        }
    }
    for tr in triggers.iter_mut() {
        if let Some(w) = &mut tr.when {
            expand_expr(
                w,
                &orig_views,
                &real_tables,
                &table_cols,
                &mut cache,
                &mut visiting,
            );
        }
        if let TriggerAction::Insert { values, .. } = &mut tr.action {
            for val in values {
                expand_expr(
                    val,
                    &orig_views,
                    &real_tables,
                    &table_cols,
                    &mut cache,
                    &mut visiting,
                );
            }
        }
    }
}

fn import_sql_with_peer(
    file: &str,
    sql: &str,
    opts: &SqlImportOptions,
    peer: Option<(&str, &str)>,
) -> Result<SqlImport, Vec<Error>> {
    let toks = lex(file, sql).map_err(|e| vec![e])?;
    let mut parser = Parser {
        file,
        src: sql,
        toks,
        pos: 0,
        furthest_pos: 0,
        temporal: opts.temporal,
        anon_param_counter: 0,
        enum_types: BTreeMap::new(),
        domain_types: BTreeMap::new(),
        top_skipped: Vec::new(),
        top_ignored: Vec::new(),
        static_triggers: Vec::new(),
        height: 0,
        too_tall: false,
    };
    let ParsedSchema {
        tables: mut raw_tables,
        unique_indexes: mut raw_indexes,
        triggers: mut raw_triggers,
        views: mut raw_views,
    } = parser.parse_all().map_err(|e| vec![e])?;
    let mut top_skipped = parser.top_skipped;
    let top_ignored = parser.top_ignored;
    if raw_tables.is_empty() {
        return Err(vec![
            Error::with_fix(
                "als.syntax",
                "no CREATE TABLE statements found in SQL input",
                "provide at least one SQL CREATE TABLE statement",
            )
            .at(Place::new(file, 1, 1)),
        ]);
    }
    // B55: expand `CREATE VIEW` references in `FROM`/`JOIN` across triggers,
    // queries, and other views before `--tables` slicing and type scanning.
    expand_views_in_schema(&raw_tables, &mut raw_triggers, &mut raw_views);

    // W3 & N19: filter to requested tables + transitive FK targets (and
    // optionally referencing tables) when `--tables` is given, and record any
    // outside referencing tables and dropped triggers.
    let mut outside_referencing_tables: Vec<String> = Vec::new();
    let mut dropped_triggers: Vec<String> = Vec::new();
    if !opts.tables.is_empty() {
        let by_lower: BTreeMap<String, usize> = raw_tables
            .iter()
            .enumerate()
            .map(|(i, t)| (t.name.to_ascii_lowercase(), i))
            .collect();
        let mut keep = BTreeSet::new();
        let mut queue = Vec::new();
        for want in &opts.tables {
            let key = want.to_ascii_lowercase();
            match by_lower.get(&key) {
                Some(&idx) => {
                    if keep.insert(idx) {
                        queue.push(idx);
                    }
                }
                None => {
                    // N22: allow naming a view in `--tables` to pull in all its referenced tables.
                    if let Some(v) = raw_views.iter().find(|v| v.name.eq_ignore_ascii_case(&key)) {
                        let mut vtables = BTreeSet::new();
                        v.query.collect_referenced_tables(&mut vtables);
                        for vt in vtables {
                            if let Some(&idx) = by_lower.get(&vt)
                                && keep.insert(idx)
                            {
                                queue.push(idx);
                            }
                        }
                    } else {
                        return Err(vec![
                            Error::with_fix(
                                "als.unknown_name",
                                format!("table `{want}` not found in SQL input"),
                                "name tables declared by CREATE TABLE (or views declared by CREATE VIEW) in the schema",
                            )
                            .at(Place::new(file, 1, 1)),
                        ]);
                    }
                }
            }
        }
        let close_forward = |keep: &mut BTreeSet<usize>, queue: &mut Vec<usize>| {
            while let Some(ti) = queue.pop() {
                let t = &raw_tables[ti];
                for fk in t
                    .fks
                    .iter()
                    .chain(t.columns.iter().filter_map(|c| c.inline_fk.as_ref()))
                {
                    if let Some(&target) = by_lower.get(&fk.target_table.to_ascii_lowercase())
                        && keep.insert(target)
                    {
                        queue.push(target);
                    }
                }
                // B23: in temporal mode, also pull in tables queried or written
                // by triggers attached to kept tables so those triggers are
                // read cleanly rather than skipped as unknown tables.
                if opts.temporal {
                    let t_low = t.name.to_ascii_lowercase();
                    let mut trig_tables = BTreeSet::new();
                    for tr in &raw_triggers {
                        if !tr.table.eq_ignore_ascii_case(&t_low) {
                            continue;
                        }
                        if let Some(w) = &tr.when {
                            w.collect_referenced_tables(&mut trig_tables);
                        }
                        if let TriggerAction::Insert {
                            target_table,
                            values,
                            ..
                        } = &tr.action
                        {
                            trig_tables.insert(target_table.to_ascii_lowercase());
                            for v in values {
                                v.collect_referenced_tables(&mut trig_tables);
                            }
                        }
                    }
                    for dep in trig_tables {
                        if let Some(&target) = by_lower.get(&dep)
                            && keep.insert(target)
                        {
                            queue.push(target);
                        }
                    }
                }
            }
        };
        close_forward(&mut keep, &mut queue);
        if opts.with_referencing {
            // Pull in any table that points into the slice, then close forward FKs again.
            let mut changed = true;
            while changed {
                changed = false;
                for (ti, t) in raw_tables.iter().enumerate() {
                    if keep.contains(&ti) {
                        continue;
                    }
                    let points_in = t
                        .fks
                        .iter()
                        .chain(t.columns.iter().filter_map(|c| c.inline_fk.as_ref()))
                        .any(|fk| {
                            by_lower
                                .get(&fk.target_table.to_ascii_lowercase())
                                .is_some_and(|target| keep.contains(target))
                        });
                    if points_in && keep.insert(ti) {
                        queue.push(ti);
                        changed = true;
                    }
                }
                close_forward(&mut keep, &mut queue);
            }
        }
        // N19: record tables left out that have a foreign key pointing into `keep`.
        for (ti, t) in raw_tables.iter().enumerate() {
            if keep.contains(&ti) {
                continue;
            }
            let points_in = t
                .fks
                .iter()
                .chain(t.columns.iter().filter_map(|c| c.inline_fk.as_ref()))
                .any(|fk| {
                    by_lower
                        .get(&fk.target_table.to_ascii_lowercase())
                        .is_some_and(|target| keep.contains(target))
                });
            if points_in {
                outside_referencing_tables.push(t.name.clone());
            }
        }
        let mut filtered = Vec::new();
        for (i, t) in raw_tables.into_iter().enumerate() {
            if keep.contains(&i) {
                filtered.push(t);
            }
        }
        raw_tables = filtered;
        let kept_names: BTreeSet<String> = raw_tables
            .iter()
            .map(|t| t.name.to_ascii_lowercase())
            .collect();
        raw_indexes.retain(|idx| kept_names.contains(&idx.table.to_ascii_lowercase()));
        let mut kept_triggers = Vec::new();
        for tr in raw_triggers {
            let on_kept = kept_names.contains(&tr.table.to_ascii_lowercase());
            let writes_outside = match &tr.action {
                TriggerAction::Insert { target_table, .. } => {
                    !kept_names.contains(&target_table.to_ascii_lowercase())
                }
                TriggerAction::Raise => false,
            };
            if on_kept && !writes_outside {
                kept_triggers.push(tr);
            } else if on_kept && writes_outside {
                dropped_triggers.push(format!(
                    "{} (on {}, writes outside slice)",
                    tr.name, tr.table
                ));
            } else {
                // Trigger on an outside table that references a kept table.
                let t_low = tr.table.to_ascii_lowercase();
                if outside_referencing_tables
                    .iter()
                    .any(|o| o.eq_ignore_ascii_case(&t_low))
                {
                    dropped_triggers.push(format!("{} (on dropped table {})", tr.name, tr.table));
                }
            }
        }
        raw_triggers = kept_triggers;
        raw_views.retain(|v| {
            let mut vtables = BTreeSet::new();
            v.query.collect_referenced_tables(&mut vtables);
            !vtables.is_empty() && vtables.iter().all(|vt| kept_names.contains(vt))
        });
    }

    // W3: when `--only-ruled` is set, drop columns not mentioned in any key,
    // unique constraint/index, FK (source or target), or CHECK constraint.
    if opts.only_ruled {
        let mut used_cols: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
        let pk_map: BTreeMap<String, Vec<String>> = raw_tables
            .iter()
            .map(|t| {
                let mut pks = t.pks.clone();
                for c in &t.columns {
                    if c.primary_key && !pks.iter().any(|p| p.eq_ignore_ascii_case(&c.name)) {
                        pks.push(c.name.clone());
                    }
                }
                (t.name.to_ascii_lowercase(), pks)
            })
            .collect();
        for t in &raw_tables {
            let tkey = t.name.to_ascii_lowercase();
            let entry = used_cols.entry(tkey.clone()).or_default();
            for pk in &t.pks {
                entry.insert(pk.to_ascii_lowercase());
            }
            for u in &t.uniques {
                for c in u {
                    entry.insert(c.to_ascii_lowercase());
                }
            }
            for c in &t.columns {
                if c.primary_key || c.unique || c.inline_fk.is_some() {
                    entry.insert(c.name.to_ascii_lowercase());
                }
            }
            for chk in &t.checks {
                chk.expr.collect_cols(entry);
            }
            for fk in t
                .fks
                .iter()
                .chain(t.columns.iter().filter_map(|c| c.inline_fk.as_ref()))
            {
                for c in &fk.cols {
                    used_cols
                        .entry(tkey.clone())
                        .or_default()
                        .insert(c.to_ascii_lowercase());
                }
                let target_key = fk.target_table.to_ascii_lowercase();
                let target_cols = if fk.target_cols.is_empty() {
                    pk_map.get(&target_key).cloned().unwrap_or_default()
                } else {
                    fk.target_cols.clone()
                };
                for tc in target_cols {
                    used_cols
                        .entry(target_key.clone())
                        .or_default()
                        .insert(tc.to_ascii_lowercase());
                }
            }
        }
        for idx in &raw_indexes {
            let entry = used_cols.entry(idx.table.to_ascii_lowercase()).or_default();
            for c in &idx.cols {
                entry.insert(c.to_ascii_lowercase());
            }
            if let Some(f) = &idx.filter {
                f.collect_cols(entry);
            }
        }
        for tr in &raw_triggers {
            let tkey = tr.table.to_ascii_lowercase();
            if let TriggerEvent::Update { cols } = &tr.event {
                let entry = used_cols.entry(tkey.clone()).or_default();
                for c in cols {
                    entry.insert(c.to_ascii_lowercase());
                }
            }
            if let Some(w) = &tr.when {
                w.collect_cols(used_cols.entry(tkey.clone()).or_default());
                w.collect_exists_table_cols(&mut used_cols);
            }
            if let TriggerAction::Insert {
                target_table,
                cols,
                values,
            } = &tr.action
            {
                let target_entry = used_cols
                    .entry(target_table.to_ascii_lowercase())
                    .or_default();
                for c in cols {
                    target_entry.insert(c.to_ascii_lowercase());
                }
                let src_entry = used_cols.entry(tkey).or_default();
                for v in values {
                    v.collect_cols(src_entry);
                }
            }
        }
        for v in &raw_views {
            v.query.collect_table_cols(&mut used_cols);
        }
        for t in &mut raw_tables {
            let keep = used_cols
                .get(&t.name.to_ascii_lowercase())
                .cloned()
                .unwrap_or_default();
            t.columns
                .retain(|c| keep.contains(&c.name.to_ascii_lowercase()));
        }
    }

    // Build table lookup maps and normalize PKs/columns.
    let table_by_lower: BTreeMap<String, usize> = raw_tables
        .iter()
        .enumerate()
        .map(|(i, t)| (t.name.to_ascii_lowercase(), i))
        .collect();
    let col_maps: Vec<BTreeMap<String, usize>> = raw_tables
        .iter()
        .map(|t| {
            t.columns
                .iter()
                .enumerate()
                .map(|(ci, c)| (c.name.to_ascii_lowercase(), ci))
                .collect()
        })
        .collect();
    let table_pks: Vec<Vec<usize>> = raw_tables
        .iter()
        .enumerate()
        .map(|(ti, t)| {
            let mut pks = Vec::new();
            for c in &t.columns {
                if c.primary_key
                    && let Some(&ci) = col_maps[ti].get(&c.name.to_ascii_lowercase())
                    && !pks.contains(&ci)
                {
                    pks.push(ci);
                }
            }
            for pk in &t.pks {
                if let Some(&ci) = col_maps[ti].get(&pk.to_ascii_lowercase())
                    && !pks.contains(&ci)
                {
                    pks.push(ci);
                }
            }
            pks
        })
        .collect();

    // Per-table skipped buckets (for inline `-- not read` comments).
    let mut table_skipped: Vec<Vec<SqlSkipped>> =
        raw_tables.iter().map(|t| t.skipped.clone()).collect();

    // Resolve single-column FKs and composite FKs.
    let mut single_fks: BTreeMap<(usize, usize), (usize, usize, FkDeleteAction)> = BTreeMap::new();
    let mut composite_fks: Vec<Vec<ResolvedCompositeFk>> = vec![Vec::new(); raw_tables.len()];
    for (ti, t) in raw_tables.iter().enumerate() {
        let all_fks: Vec<&ParsedFk> = t
            .columns
            .iter()
            .filter_map(|c| c.inline_fk.as_ref())
            .chain(t.fks.iter())
            .collect();
        for fk in all_fks {
            let Some(&target_ti) = table_by_lower.get(&fk.target_table.to_ascii_lowercase()) else {
                table_skipped[ti].push(SqlSkipped {
                    place: fk.place.clone(),
                    sql: fk.sql.clone(),
                    reason: format!(
                        "referenced table `{}` is not in the schema",
                        fk.target_table
                    ),
                });
                continue;
            };
            let src_cols: Option<Vec<usize>> = fk
                .cols
                .iter()
                .map(|c| col_maps[ti].get(&c.to_ascii_lowercase()).copied())
                .collect();
            let Some(src_cols) = src_cols else {
                table_skipped[ti].push(SqlSkipped {
                    place: fk.place.clone(),
                    sql: fk.sql.clone(),
                    reason: "FOREIGN KEY names an unknown column".to_string(),
                });
                continue;
            };
            let target_cols: Option<Vec<usize>> = if fk.target_cols.is_empty() {
                if table_pks[target_ti].len() == src_cols.len() {
                    Some(table_pks[target_ti].clone())
                } else {
                    None
                }
            } else {
                fk.target_cols
                    .iter()
                    .map(|c| col_maps[target_ti].get(&c.to_ascii_lowercase()).copied())
                    .collect()
            };
            let Some(target_cols) = target_cols else {
                table_skipped[ti].push(SqlSkipped {
                    place: fk.place.clone(),
                    sql: fk.sql.clone(),
                    reason: format!(
                        "FOREIGN KEY target columns on `{}` could not be resolved",
                        fk.target_table
                    ),
                });
                continue;
            };
            if src_cols.len() != target_cols.len() || src_cols.is_empty() {
                table_skipped[ti].push(SqlSkipped {
                    place: fk.place.clone(),
                    sql: fk.sql.clone(),
                    reason: "FOREIGN KEY column count does not match referenced columns"
                        .to_string(),
                });
                continue;
            }
            if src_cols.len() == 1 {
                single_fks.insert(
                    (ti, src_cols[0]),
                    (target_ti, target_cols[0], fk.on_delete.clone()),
                );
            } else {
                composite_fks[ti].push(ResolvedCompositeFk {
                    cols: src_cols,
                    target_table: target_ti,
                    target_cols,
                    on_delete: fk.on_delete.clone(),
                    place: fk.place.clone(),
                    sql: fk.sql.clone(),
                });
            }
        }
    }

    // Collect closed enum promotions from top-level positive `col IN ('a', 'b', ...)`.
    let mut enum_vals: BTreeMap<(usize, usize), Vec<String>> = BTreeMap::new();
    for (ti, t) in raw_tables.iter().enumerate() {
        for chk in &t.checks {
            if let SqlExpr::InList {
                expr,
                list,
                negated: false,
            } = &chk.expr
                && let SqlExpr::Col { qual: None, name } = expr.as_ref()
                && let Some(&ci) = col_maps[ti].get(&name.to_ascii_lowercase())
                && matches!(t.columns[ci].base, BaseColKind::Domain)
                && !single_fks.contains_key(&(ti, ci))
                && list.iter().all(|l| matches!(l, SqlLit::Str(_)))
            {
                let entry = enum_vals.entry((ti, ci)).or_default();
                for l in list {
                    if let SqlLit::Str(s) = l
                        && !entry.contains(s)
                    {
                        entry.push(s.clone());
                    }
                }
            }
        }
    }

    // Scan comparisons & composite FKs to unify shared domains and identify
    // comparison-only ordered columns (N7).
    let mut uf = UnionFind::new();
    let mut ord_compared: BTreeSet<(usize, usize)> = BTreeSet::new();
    let mut has_int_lit: BTreeSet<(usize, usize)> = BTreeSet::new();
    let mut int_lits_on_col: BTreeMap<(usize, usize), BTreeSet<i64>> = BTreeMap::new();
    let mut int_arith_cols: BTreeSet<(usize, usize)> = BTreeSet::new();
    let mut str_lits: BTreeMap<(usize, usize), BTreeSet<String>> = BTreeMap::new();
    let mut date_cols: BTreeSet<(usize, usize)> = BTreeSet::new();
    let mut uses_strftime = false;
    let mut text_checks_on_col: BTreeMap<(usize, usize), BTreeSet<SqlTextCheckKind>> =
        BTreeMap::new();

    {
        let mut scanner = ScanCtx {
            table_by_lower: &table_by_lower,
            col_maps: &col_maps,
            uf: &mut uf,
            ord_compared: &mut ord_compared,
            has_int_lit: &mut has_int_lit,
            int_lits_on_col: &mut int_lits_on_col,
            int_arith_cols: &mut int_arith_cols,
            str_lits: &mut str_lits,
            date_cols: &mut date_cols,
            uses_strftime: &mut uses_strftime,
            text_checks_on_col: &mut text_checks_on_col,
        };
        for (ti, t) in raw_tables.iter().enumerate() {
            let mut quals = BTreeMap::new();
            quals.insert(t.name.to_ascii_lowercase(), ti);
            for chk in &t.checks {
                scanner.scan_expr(&chk.expr, Some(ti), &quals);
            }
            for cfk in &composite_fks[ti] {
                for (&sc, &tc) in cfk.cols.iter().zip(&cfk.target_cols) {
                    scanner.uf.union((ti, sc), (cfk.target_table, tc));
                }
            }
        }
        for idx in &raw_indexes {
            if let Some(&ti) = table_by_lower.get(&idx.table.to_ascii_lowercase()) {
                for (cname, lit) in &idx.ifnull_fallbacks {
                    if let SqlLit::Str(s) = lit
                        && let Some(&ci) = col_maps[ti].get(cname)
                    {
                        scanner
                            .str_lits
                            .entry((ti, ci))
                            .or_default()
                            .insert(s.clone());
                    }
                }
                if let Some(filter) = &idx.filter {
                    let mut quals = BTreeMap::new();
                    quals.insert(raw_tables[ti].name.to_ascii_lowercase(), ti);
                    scanner.scan_expr(filter, Some(ti), &quals);
                }
            }
        }
        for tr in &raw_triggers {
            if let Some(&ti) = table_by_lower.get(&tr.table.to_ascii_lowercase()) {
                if let Some(when) = &tr.when {
                    let mut quals = BTreeMap::new();
                    quals.insert("new".to_string(), ti);
                    quals.insert("old".to_string(), ti);
                    scanner.scan_expr(when, None, &quals);
                }
                if let TriggerAction::Insert {
                    target_table,
                    cols,
                    values,
                } = &tr.action
                    && let Some(&target_ti) = table_by_lower.get(&target_table.to_ascii_lowercase())
                {
                    let target_cis: Vec<usize> = if cols.is_empty() {
                        (0..raw_tables[target_ti].columns.len()).collect()
                    } else {
                        cols.iter()
                            .filter_map(|c| {
                                col_maps[target_ti].get(&c.to_ascii_lowercase()).copied()
                            })
                            .collect()
                    };
                    for (&tci, v) in target_cis.iter().zip(values) {
                        if let SqlExpr::Col { name, .. } = v
                            && let Some(&sci) = col_maps[ti].get(&name.to_ascii_lowercase())
                        {
                            scanner.uf.union((ti, sci), (target_ti, tci));
                        }
                    }
                }
            }
        }
        // B45: scan views and named queries too so cross-table comparisons
        // (e.g. `f.since <= s.created_at`) unify into one shared ordered type.
        for v in &raw_views {
            let _ = scanner.scan_view_query(&v.query);
        }
        // B50: when importing one side of a schema `diff`, also scan the peer
        // schema's checks, indexes, triggers, and views so both sides merge the
        // exact same ordered/domain/literal types.
        if let Some((peer_file, peer_sql)) = peer
            && let Ok(peer_toks) = lex(peer_file, peer_sql)
        {
            let mut peer_parser = Parser {
                file: peer_file,
                src: peer_sql,
                toks: peer_toks,
                pos: 0,
                furthest_pos: 0,
                temporal: opts.temporal,
                anon_param_counter: 0,
                enum_types: BTreeMap::new(),
                domain_types: BTreeMap::new(),
                top_skipped: Vec::new(),
                top_ignored: Vec::new(),
                static_triggers: Vec::new(),
                height: 0,
                too_tall: false,
            };
            if let Ok(mut peer_schema) = peer_parser.parse_all() {
                expand_views_in_schema(
                    &peer_schema.tables,
                    &mut peer_schema.triggers,
                    &mut peer_schema.views,
                );
                // B68: align closed `CHECK (col IN (...))` enums across `diff` pairs.
                // - When BOTH schemas have a closed `IN (...)` on `(ti, ci)`, take the
                //   sorted union enum (each side's own `CHECK` fact restricts its set).
                // - When ONLY ONE schema has `CHECK (col IN (...))` and the other is
                //   unconstrained `TEXT`, demote BOTH sides to an open `Domain` with
                //   `str_lits` so the unconstrained side is never falsely closed to
                //   the enum (which would report false `equivalent`).
                let mut peer_enum_vals: BTreeMap<(usize, usize), Vec<String>> = BTreeMap::new();
                for pt in &peer_schema.tables {
                    let Some(&ti) = table_by_lower.get(&pt.name.to_ascii_lowercase()) else {
                        continue;
                    };
                    for chk in &pt.checks {
                        if let SqlExpr::InList {
                            expr,
                            list,
                            negated: false,
                        } = &chk.expr
                            && let SqlExpr::Col { qual: None, name } = expr.as_ref()
                            && let Some(&ci) = col_maps[ti].get(&name.to_ascii_lowercase())
                            && matches!(raw_tables[ti].columns[ci].base, BaseColKind::Domain)
                            && !single_fks.contains_key(&(ti, ci))
                            && list.iter().all(|l| matches!(l, SqlLit::Str(_)))
                        {
                            let entry = peer_enum_vals.entry((ti, ci)).or_default();
                            for l in list {
                                if let SqlLit::Str(s) = l
                                    && !entry.contains(s)
                                {
                                    entry.push(s.clone());
                                }
                            }
                        }
                    }
                }
                let all_enum_keys: BTreeSet<(usize, usize)> = enum_vals
                    .keys()
                    .chain(peer_enum_vals.keys())
                    .copied()
                    .collect();
                for key in all_enum_keys {
                    match (enum_vals.contains_key(&key), peer_enum_vals.get(&key)) {
                        (true, Some(pvals)) => {
                            let entry = enum_vals.entry(key).or_default();
                            for s in pvals {
                                if !entry.contains(s) {
                                    entry.push(s.clone());
                                }
                            }
                            entry.sort();
                            entry.dedup();
                        }
                        (true, None) => {
                            if let Some(own) = enum_vals.remove(&key) {
                                let lits = scanner.str_lits.entry(key).or_default();
                                for s in own {
                                    lits.insert(s);
                                }
                            }
                        }
                        (false, Some(pvals)) => {
                            let lits = scanner.str_lits.entry(key).or_default();
                            for s in pvals {
                                lits.insert(s.clone());
                            }
                        }
                        (false, None) => {}
                    }
                }
                scan_schema_into(
                    &mut scanner,
                    &peer_schema.tables,
                    &peer_schema.unique_indexes,
                    &peer_schema.triggers,
                    &peer_schema.views,
                );
            }
        }
    }

    // N30: unify all date-string columns participating in `strftime` into one ordered group.
    if let Some(&first_dc) = date_cols.iter().next() {
        for &dc in date_cols.iter().skip(1) {
            uf.union(first_dc, dc);
        }
    }

    // Group connected components and decide which become Ordered or shared Domain.
    let mut comps: BTreeMap<(usize, usize), Vec<(usize, usize)>> = BTreeMap::new();
    for (ti, t) in raw_tables.iter().enumerate() {
        for ci in 0..t.columns.len() {
            let root = uf.find((ti, ci));
            comps.entry(root).or_default().push((ti, ci));
        }
    }
    // N18: when an Enum column is compared with an open Domain column,
    // propagate the Enum's string literals into the Domain's `str_lits` so
    // singleton atoms exist for equality comparison without closing the Domain.
    for members in comps.values() {
        let mut comp_enum_lits: Vec<String> = Vec::new();
        for m in members {
            if let Some(vals) = enum_vals.get(m) {
                for v in vals {
                    if !comp_enum_lits.contains(v) {
                        comp_enum_lits.push(v.clone());
                    }
                }
            }
        }
        if !comp_enum_lits.is_empty() {
            for &m in members {
                if !enum_vals.contains_key(&m) {
                    let entry = str_lits.entry(m).or_default();
                    for v in &comp_enum_lits {
                        entry.insert(v.clone());
                    }
                }
            }
        }
    }

    // Allocate collision-free top-level Alloy names (N8).
    let mut used_top: BTreeSet<String> = RESERVED.iter().map(|s| (*s).to_string()).collect();
    let uses_bool = raw_tables.iter().any(|t| {
        t.columns
            .iter()
            .any(|c| matches!(c.base, BaseColKind::Bool))
    });
    if uses_bool {
        used_top.insert("SqlBool".to_string());
        used_top.insert("SqlTrue".to_string());
        used_top.insert("SqlFalse".to_string());
    }

    let table_alloy_names: Vec<String> = raw_tables
        .iter()
        .map(|t| alloc_unique(&unbound_ident(&t.name), &mut used_top))
        .collect();
    let table_row_sig_names: Vec<String> = if opts.temporal {
        table_alloy_names
            .iter()
            .map(|tid| alloc_unique(&format!("{tid}_row"), &mut used_top))
            .collect()
    } else {
        table_alloy_names.clone()
    };
    let table_retired_sig_names: Vec<String> = if opts.temporal {
        table_alloy_names
            .iter()
            .map(|tid| alloc_unique(&format!("{tid}_retired"), &mut used_top))
            .collect()
    } else {
        vec![String::new(); table_alloy_names.len()]
    };

    // Determine ordered groups (N7), shared enum sigs (B57), and shared domain sig names.
    let mut ordered_groups: Vec<OrderedGroup> = Vec::new();
    let mut col_ordered: BTreeMap<(usize, usize), usize> = BTreeMap::new();
    let mut shared_enum_root: BTreeMap<(usize, usize), (String, Vec<String>)> = BTreeMap::new();
    let mut shared_domain_root: BTreeMap<(usize, usize), (String, BTreeSet<String>)> =
        BTreeMap::new();
    let mut int_region_root: BTreeMap<(usize, usize), (String, Vec<i64>)> = BTreeMap::new();

    for (root, members) in &comps {
        let all_ord_eligible = members.iter().all(|&(ti, ci)| {
            let base = &raw_tables[ti].columns[ci].base;
            let num_or_date_text = matches!(base, BaseColKind::Int | BaseColKind::Timestamp)
                || (matches!(base, BaseColKind::Domain)
                    && !enum_vals.contains_key(&(ti, ci))
                    && str_lits.get(&(ti, ci)).is_none_or(BTreeSet::is_empty));
            num_or_date_text && !single_fks.contains_key(&(ti, ci))
        });
        let any_ord_cmp = members.iter().any(|k| ord_compared.contains(k));
        let any_int_lit = members.iter().any(|k| has_int_lit.contains(k));
        if all_ord_eligible && any_ord_cmp && !any_int_lit {
            let (rti, rci) = *root;
            // W24: name shared multi-column ordered groups plainly (`time_ord` / `date_ord`)
            // instead of whichever arbitrary column happened to be the union-find root.
            let base_name = if members.len() > 1 {
                if members.iter().any(|m| date_cols.contains(m)) {
                    "date_ord".to_string()
                } else {
                    "time_ord".to_string()
                }
            } else {
                format!(
                    "{}_{}_ord",
                    table_alloy_names[rti],
                    sanitize_ident(&raw_tables[rti].columns[rci].name)
                )
            };
            let sig_name = alloc_unique(&base_name, &mut used_top);
            let alias = alloc_unique(&format!("ord_{sig_name}"), &mut used_top);
            let gid = ordered_groups.len();
            ordered_groups.push(OrderedGroup { sig_name, alias });
            for &m in members {
                col_ordered.insert(m, gid);
            }
            continue;
        }
        // B63: abstract integer columns compared against large constants
        // (outside 6-bit Int `-32..=31`, e.g. `keep_idle_days BETWEEN 90 AND 3650`)
        // into a small ordered `enum` of the intervals cut by those constants so
        // one large literal never forces 13-bit Int (8,192 atoms) across the model.
        let all_int_region_eligible = members.iter().all(|&(ti, ci)| {
            matches!(raw_tables[ti].columns[ci].base, BaseColKind::Int)
                && !single_fks.contains_key(&(ti, ci))
                && !table_pks[ti].contains(&ci)
                && !int_arith_cols.contains(&(ti, ci))
        });
        if all_int_region_eligible {
            let mut cuts_set: BTreeSet<i64> = BTreeSet::new();
            for m in members {
                if let Some(ls) = int_lits_on_col.get(m) {
                    cuts_set.extend(ls.iter().copied());
                }
            }
            let has_large = cuts_set.iter().any(|&n| !(-32..=31).contains(&n));
            if has_large && !cuts_set.is_empty() && cuts_set.len() <= 32 {
                let (rti, rci) = *root;
                let sig_name = alloc_unique(
                    &format!(
                        "{}_{}_int_enum",
                        table_alloy_names[rti],
                        sanitize_ident(&raw_tables[rti].columns[rci].name)
                    ),
                    &mut used_top,
                );
                int_region_root.insert(*root, (sig_name, cuts_set.into_iter().collect()));
                continue;
            }
        }
        let all_text_or_ts = members.iter().all(|&(ti, ci)| {
            matches!(
                raw_tables[ti].columns[ci].base,
                BaseColKind::Domain | BaseColKind::Timestamp
            ) && !single_fks.contains_key(&(ti, ci))
        });
        if all_text_or_ts && members.len() > 1 {
            let all_enum = members.iter().all(|m| enum_vals.contains_key(m));
            if all_enum {
                // B57: text columns with closed `IN` lists joined by a composite FK
                // or equality share one enum (the union of their value lists), while
                // each column's own `CHECK (col IN (...))` stays a fact.
                let (rti, rci) = *root;
                let sig_name = alloc_unique(
                    &format!(
                        "{}_{}_enum",
                        table_alloy_names[rti],
                        sanitize_ident(&raw_tables[rti].columns[rci].name)
                    ),
                    &mut used_top,
                );
                let mut vals = Vec::new();
                for m in members {
                    if let Some(vs) = enum_vals.get(m) {
                        for v in vs {
                            if !vals.contains(v) {
                                vals.push(v.clone());
                            }
                        }
                    }
                }
                shared_enum_root.insert(*root, (sig_name, vals));
            } else {
                let (rti, rci) = *root;
                let sig_name = alloc_unique(
                    &format!(
                        "{}_{}_val",
                        table_alloy_names[rti],
                        sanitize_ident(&raw_tables[rti].columns[rci].name)
                    ),
                    &mut used_top,
                );
                let mut lits = BTreeSet::new();
                for m in members {
                    if let Some(vs) = enum_vals.get(m) {
                        lits.extend(vs.iter().cloned());
                    }
                    if let Some(s) = str_lits.get(m) {
                        lits.extend(s.iter().cloned());
                    }
                }
                shared_domain_root.insert(*root, (sig_name, lits));
            }
        }
    }

    // N30: shared ordered date/month group when `strftime(...)` is used.
    let date_ord_gid: Option<usize> = if uses_strftime {
        if let Some(&dc) = date_cols.iter().next()
            && let Some(&gid) = col_ordered.get(&dc)
        {
            Some(gid)
        } else {
            let sig_name = alloc_unique("SqlDate", &mut used_top);
            let alias = alloc_unique(&format!("ord_{sig_name}"), &mut used_top);
            let gid = ordered_groups.len();
            ordered_groups.push(OrderedGroup { sig_name, alias });
            Some(gid)
        }
    } else {
        None
    };
    let mut date_fn = DateFnSpec {
        date_ord_gid,
        format: None,
        maps: BTreeSet::new(),
        shifts: BTreeMap::new(),
        ord_shifts: BTreeMap::new(),
    };
    if uses_strftime {
        used_top.insert("SqlDateFn".to_string());
    }
    if !ordered_groups.is_empty() {
        used_top.insert("SqlOrdFn".to_string());
    }

    // Allocate per-table column names (never colliding with top-level sigs,
    // reserved words, or sibling columns in the same table) and column kinds.
    let mut enums_to_emit: Vec<(String, Vec<String>)> = Vec::new();
    let mut domains_to_emit: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut shared_enum_map: BTreeMap<(usize, usize), (String, BTreeMap<String, String>)> =
        BTreeMap::new();
    let mut shared_domain_lit_names: BTreeMap<(usize, usize), BTreeMap<String, String>> =
        BTreeMap::new();
    let mut int_region_map: BTreeMap<(usize, usize), SqlIntRegion> = BTreeMap::new();
    let mut int_regions: Vec<SqlIntRegion> = Vec::new();

    for (root, (sig_name, cuts)) in &int_region_root {
        let fmt_cut = |n: i64| -> String {
            if n < 0 {
                format!("m{}", n.unsigned_abs())
            } else {
                n.to_string()
            }
        };
        let mut intervals: Vec<(Option<i64>, Option<i64>, String)> = Vec::new();
        let mut evs: Vec<String> = Vec::new();
        let first_cut = cuts[0];
        let lt_name = alloc_unique(
            &format!("{sig_name}_lt_{}", fmt_cut(first_cut)),
            &mut used_top,
        );
        intervals.push((None, first_cut.checked_sub(1), lt_name.clone()));
        evs.push(lt_name);
        for (i, &c) in cuts.iter().enumerate() {
            let eq_name = alloc_unique(&format!("{sig_name}_eq_{}", fmt_cut(c)), &mut used_top);
            intervals.push((Some(c), Some(c), eq_name.clone()));
            evs.push(eq_name);
            if let Some(&next_c) = cuts.get(i + 1)
                && let Some(lo) = c.checked_add(1)
                && let Some(hi) = next_c.checked_sub(1)
                && lo <= hi
            {
                let btw_name = alloc_unique(
                    &format!("{sig_name}_btw_{}_{}", fmt_cut(c), fmt_cut(next_c)),
                    &mut used_top,
                );
                intervals.push((Some(lo), Some(hi), btw_name.clone()));
                evs.push(btw_name);
            }
        }
        let last_cut = *cuts.last().expect("non-empty cuts");
        let gt_name = alloc_unique(
            &format!("{sig_name}_gt_{}", fmt_cut(last_cut)),
            &mut used_top,
        );
        intervals.push((last_cut.checked_add(1), None, gt_name.clone()));
        evs.push(gt_name);
        enums_to_emit.push((sig_name.clone(), evs));
        let reg = SqlIntRegion {
            sig_name: sig_name.clone(),
            intervals,
        };
        int_regions.push(reg.clone());
        int_region_map.insert(*root, reg);
    }

    for (root, (sig_name, vals)) in &shared_enum_root {
        let mut map = BTreeMap::new();
        let mut evs = Vec::new();
        for v in vals {
            let ev = alloc_unique(&format!("{sig_name}_{}", sanitize_ident(v)), &mut used_top);
            map.insert(v.clone(), ev.clone());
            evs.push(ev);
        }
        enums_to_emit.push((sig_name.clone(), evs));
        shared_enum_map.insert(*root, (sig_name.clone(), map));
    }

    for (root, (sig_name, lits)) in &shared_domain_root {
        let mut lit_map = BTreeMap::new();
        let mut sub_names = Vec::new();
        for s in lits {
            let lname = alloc_unique(&format!("{sig_name}_{}", sanitize_ident(s)), &mut used_top);
            lit_map.insert(s.clone(), lname.clone());
            sub_names.push(lname);
        }
        domains_to_emit.insert(sig_name.clone(), sub_names);
        shared_domain_lit_names.insert(*root, lit_map);
    }

    let mut resolved_tables: Vec<ResolvedTable> = Vec::with_capacity(raw_tables.len());
    for (ti, t) in raw_tables.iter().enumerate() {
        let tid = table_alloy_names[ti].clone();
        // Reserve top-level table names so columns cannot collide with a table (B5/N8).
        let mut used_cols: BTreeSet<String> = RESERVED.iter().map(|s| (*s).to_string()).collect();
        for tname in &table_alloy_names {
            used_cols.insert(tname.clone());
        }
        let mut cols = Vec::with_capacity(t.columns.len());
        for (ci, c) in t.columns.iter().enumerate() {
            let base = unbound_ident(&c.name);
            let cid = if used_cols.contains(&base) {
                alloc_unique(&format!("{base}_sql"), &mut used_cols)
            } else {
                alloc_unique(&base, &mut used_cols)
            };
            let not_null = c.not_null || table_pks[ti].contains(&ci);
            let unique = c.unique || (table_pks[ti].len() == 1 && table_pks[ti][0] == ci);
            let kind = if let Some(&(target_table, target_col, _)) = single_fks.get(&(ti, ci)) {
                ResolvedKind::Ref {
                    target_table,
                    target_col,
                }
            } else if let Some(&gid) = col_ordered.get(&(ti, ci)) {
                ResolvedKind::Ordered(gid)
            } else if let Some(reg) = int_region_map.get(&uf.find((ti, ci))) {
                ResolvedKind::IntRegion {
                    sig_name: reg.sig_name.clone(),
                    intervals: reg.intervals.clone(),
                }
            } else if let Some((sig_name, map)) = shared_enum_map.get(&uf.find((ti, ci))) {
                ResolvedKind::Enum {
                    sig_name: sig_name.clone(),
                    values: map.clone(),
                }
            } else if let Some((sig_name, _)) = shared_domain_root.get(&uf.find((ti, ci))) {
                let root = uf.find((ti, ci));
                ResolvedKind::Domain {
                    sig_name: sig_name.clone(),
                    literals: shared_domain_lit_names
                        .get(&root)
                        .cloned()
                        .unwrap_or_default(),
                }
            } else if let Some(vals) = enum_vals.get(&(ti, ci)) {
                let sig_name = alloc_unique(&format!("{tid}_{cid}_enum"), &mut used_top);
                let mut map = BTreeMap::new();
                let mut evs = Vec::new();
                for v in vals {
                    let ev =
                        alloc_unique(&format!("{tid}_{cid}_{}", sanitize_ident(v)), &mut used_top);
                    map.insert(v.clone(), ev.clone());
                    evs.push(ev);
                }
                enums_to_emit.push((sig_name.clone(), evs));
                ResolvedKind::Enum {
                    sig_name,
                    values: map,
                }
            } else {
                match c.base {
                    BaseColKind::Int => ResolvedKind::Int,
                    BaseColKind::Bool => ResolvedKind::Bool,
                    BaseColKind::Domain | BaseColKind::Timestamp => {
                        let root = uf.find((ti, ci));
                        if let Some((sig_name, _)) = shared_domain_root.get(&root) {
                            ResolvedKind::Domain {
                                sig_name: sig_name.clone(),
                                literals: shared_domain_lit_names
                                    .get(&root)
                                    .cloned()
                                    .unwrap_or_default(),
                            }
                        } else {
                            let sig_name = alloc_unique(&format!("{tid}_{cid}_val"), &mut used_top);
                            let mut lit_map = BTreeMap::new();
                            let mut sub_names = Vec::new();
                            if let Some(lits) = str_lits.get(&(ti, ci)) {
                                for s in lits {
                                    let lname = alloc_unique(
                                        &format!("{tid}_{cid}_{}", sanitize_ident(s)),
                                        &mut used_top,
                                    );
                                    lit_map.insert(s.clone(), lname.clone());
                                    sub_names.push(lname);
                                }
                            }
                            domains_to_emit.insert(sig_name.clone(), sub_names);
                            ResolvedKind::Domain {
                                sig_name,
                                literals: lit_map,
                            }
                        }
                    }
                }
            };
            cols.push(ResolvedCol {
                sql_name: c.name.clone(),
                alloy_name: cid,
                not_null,
                unique,
                kind,
            });
        }
        let uniques: Vec<Vec<usize>> = t
            .uniques
            .iter()
            .filter_map(|ucols| {
                let idxs: Option<Vec<usize>> = ucols
                    .iter()
                    .map(|u| col_maps[ti].get(&u.to_ascii_lowercase()).copied())
                    .collect();
                idxs.filter(|v| !v.is_empty())
            })
            .collect();
        let mut single_fk_actions = BTreeMap::new();
        for ci in 0..t.columns.len() {
            if let Some((_, _, act)) = single_fks.get(&(ti, ci)) {
                single_fk_actions.insert(ci, act.clone());
            }
        }
        resolved_tables.push(ResolvedTable {
            sql_name: t.name.clone(),
            alloy_name: tid,
            row_sig_name: table_row_sig_names[ti].clone(),
            retired_sig_name: table_retired_sig_names[ti].clone(),
            columns: cols,
            col_by_lower: col_maps[ti].clone(),
            pks: table_pks[ti].clone(),
            uniques,
            single_fk_actions,
            composite_fks: composite_fks[ti].clone(),
        });
    }

    // W26: allocate deterministic subset signatures for simple text-shape checks
    // (`GLOB`, `length`, `lower`, `upper`, `trim`) on text domain/ordered columns.
    let mut text_check_sigs: BTreeMap<(String, SqlTextCheckKind), String> = BTreeMap::new();
    let mut text_checks: Vec<SqlTextCheck> = Vec::new();
    let mut text_check_lit_facts: Vec<(String, Vec<(String, bool)>)> = Vec::new();
    let mut per_parent_chk_count: BTreeMap<String, usize> = BTreeMap::new();
    // B70: precompute shape samples from parsed CHECKs so `_chk_` subset sigs can
    // carry replayable sample hints for `render --format sql` (single-schema imports;
    // `diff` pairs already share `sample_values` and must keep matching sig names).
    let mut pre_shape_samples: BTreeMap<String, Vec<String>> = BTreeMap::new();
    if peer.is_none() {
        for (ti, t) in resolved_tables.iter().enumerate() {
            let col_names: Vec<&str> = t.columns.iter().map(|c| c.sql_name.as_str()).collect();
            let snippets: Vec<&str> = raw_tables[ti]
                .checks
                .iter()
                .map(|c| c.sql.as_str())
                .collect();
            extract_table_shape_samples(&t.sql_name, &col_names, &snippets, &mut pre_shape_samples);
        }
    }
    for (&(ti, ci), kinds) in &text_checks_on_col {
        if !matches!(raw_tables[ti].columns[ci].base, BaseColKind::Domain) {
            continue;
        }
        let col = &resolved_tables[ti].columns[ci];
        let (parent_sig, lits_opt): (String, Option<&BTreeMap<String, String>>) = match &col.kind {
            ResolvedKind::Domain { sig_name, literals } => (sig_name.clone(), Some(literals)),
            ResolvedKind::Ordered(gid) => (ordered_groups[*gid].sig_name.clone(), None),
            _ => continue,
        };
        let col_sample_key =
            format!("{}.{}", resolved_tables[ti].sql_name, col.sql_name).to_ascii_lowercase();
        let col_samples = pre_shape_samples.get(&col_sample_key);
        for kind in kinds {
            let key = (parent_sig.clone(), kind.clone());
            if text_check_sigs.contains_key(&key) {
                continue;
            }
            let idx = per_parent_chk_count.entry(parent_sig.clone()).or_insert(0);
            let sample_suffix = col_samples
                .map(|vs| {
                    let good: Vec<String> = vs
                        .iter()
                        .filter(|s| s.len() <= 32 && eval_sql_text_check(s, kind))
                        .take(3)
                        .map(|s| {
                            let mut h = String::with_capacity(s.len() * 2);
                            for b in s.as_bytes() {
                                use std::fmt::Write;
                                let _ = write!(h, "{b:02x}");
                            }
                            h
                        })
                        .collect();
                    if good.is_empty() {
                        String::new()
                    } else {
                        format!("_s_{}", good.join("_"))
                    }
                })
                .unwrap_or_default();
            let chk_sig = alloc_unique(
                &format!("{parent_sig}_chk_{idx}{sample_suffix}"),
                &mut used_top,
            );
            *idx += 1;
            text_check_sigs.insert(key, chk_sig.clone());
            let mut lit_matches = Vec::new();
            let mut lit_checks = Vec::new();
            if let Some(lits) = lits_opt {
                for (raw, lsig) in lits {
                    let ok = eval_sql_text_check(raw, kind);
                    if ok {
                        lit_matches.push(lsig.clone());
                    }
                    lit_checks.push((lsig.clone(), ok));
                }
            }
            if !lit_checks.is_empty() {
                text_check_lit_facts.push((chk_sig.clone(), lit_checks));
            }
            text_checks.push(SqlTextCheck {
                sig_name: chk_sig,
                domain_sig: parent_sig.clone(),
                kind: kind.clone(),
                literal_sigs: lit_matches,
            });
        }
    }

    // Emit CHECK constraints (3-valued SQL logic: fact is `not F(expr)`),
    // unique indexes, and collect integer literals for N7 bitwidth.
    let mut table_checks_alloy: Vec<Vec<String>> = vec![Vec::new(); resolved_tables.len()];
    let mut all_int_lits: Vec<i64> = Vec::new();
    let check_row_var = if opts.temporal { Some("this") } else { None };

    for (ti, t) in raw_tables.iter().enumerate() {
        for chk in &t.checks {
            let mut ctx = EmitCtx::for_table(
                &resolved_tables,
                &table_by_lower,
                &ordered_groups,
                &text_check_sigs,
                ti,
                check_row_var,
            );
            ctx.date_ord_gid = date_fn.date_ord_gid;
            match ctx.emit_tv(&chk.expr) {
                Ok(tv) => {
                    let rule = tv.f.not();
                    all_int_lits.extend(ctx.int_lits.iter().copied());
                    date_fn.merge_from_ctx(&ctx);
                    if rule != AlloyF::True {
                        table_checks_alloy[ti].push(rule.render());
                    }
                }
                Err(reason) => {
                    table_skipped[ti].push(SqlSkipped {
                        place: chk.place.clone(),
                        sql: chk.sql.clone(),
                        reason,
                    });
                }
            }
        }
    }

    let wrap_fact = |name: &str, body: &str| -> String {
        if opts.temporal {
            format!("fact {name} {{\n  always {{\n    {body}\n  }}\n}}")
        } else {
            format!("fact {name} {{\n  {body}\n}}")
        }
    };

    // Emit facts (single-col UNIQUE, multi-col UNIQUE, composite FKs, unique indexes).
    let mut used_facts: BTreeSet<String> = used_top.clone();
    let mut facts: Vec<String> = Vec::new();
    for (ti, t) in resolved_tables.iter().enumerate() {
        let tid = &t.alloy_name;
        if opts.temporal {
            if !t.columns.is_empty() {
                let dname = alloc_unique(&format!("{tid}_domain"), &mut used_facts);
                let empties: Vec<String> = t
                    .columns
                    .iter()
                    .map(|c| format!("no x.{}", c.alloy_name))
                    .collect();
                facts.push(wrap_fact(
                    &dname,
                    &format!(
                        "all x: {} - {tid} | {}",
                        t.row_sig_name,
                        empties.join(" and ")
                    ),
                ));
            }
            if !table_checks_alloy[ti].is_empty() {
                let cname = alloc_unique(&format!("{tid}_checks"), &mut used_facts);
                facts.push(wrap_fact(
                    &cname,
                    &format!(
                        "all this: {tid} | {}",
                        table_checks_alloy[ti]
                            .iter()
                            .map(|c| format!("({c})"))
                            .collect::<Vec<_>>()
                            .join(" and ")
                    ),
                ));
            }
        }
        for c in &t.columns {
            if c.unique {
                let cid = &c.alloy_name;
                let fname = alloc_unique(&format!("{tid}_unique_{cid}"), &mut used_facts);
                let guard = if c.not_null {
                    format!("a.{cid} != b.{cid}")
                } else {
                    format!("some a.{cid} implies a.{cid} != b.{cid}")
                };
                facts.push(wrap_fact(
                    &fname,
                    &format!("all disj a, b: {tid} | {guard}"),
                ));
            }
        }
        for (idx, ucols) in t.uniques.iter().enumerate() {
            let fname = alloc_unique(&format!("{tid}_unique_{}", idx + 1), &mut used_facts);
            let eqs: Vec<String> = ucols
                .iter()
                .map(|&ci| {
                    let c = &t.columns[ci];
                    if c.not_null {
                        format!("a.{} = b.{}", c.alloy_name, c.alloy_name)
                    } else {
                        format!(
                            "some a.{} and a.{} = b.{}",
                            c.alloy_name, c.alloy_name, c.alloy_name
                        )
                    }
                })
                .collect();
            facts.push(wrap_fact(
                &fname,
                &format!("no disj a, b: {tid} | {}", eqs.join(" and ")),
            ));
        }
        for (idx, cfk) in t.composite_fks.iter().enumerate() {
            let target = &resolved_tables[cfk.target_table];
            let fname = alloc_unique(
                &format!("{tid}_fk_{}_{}", target.alloy_name, idx + 1),
                &mut used_facts,
            );
            let mut nonnulls = Vec::new();
            let mut matches = Vec::new();
            let mut compatible = true;
            for (&sc, &tc) in cfk.cols.iter().zip(&cfk.target_cols) {
                let scol = &t.columns[sc];
                let tcol = &target.columns[tc];
                if !scol.not_null {
                    nonnulls.push(format!("some x.{}", scol.alloy_name));
                }
                let lhs = match &scol.kind {
                    ResolvedKind::Ref {
                        target_table: st,
                        target_col: stc,
                    } if !matches!(tcol.kind, ResolvedKind::Ref { .. }) => {
                        format!(
                            "x.{}.{}",
                            scol.alloy_name, resolved_tables[*st].columns[*stc].alloy_name
                        )
                    }
                    _ => format!("x.{}", scol.alloy_name),
                };
                let rhs = match &tcol.kind {
                    ResolvedKind::Ref {
                        target_table: tt,
                        target_col: ttc,
                    } if !matches!(scol.kind, ResolvedKind::Ref { .. }) => {
                        format!(
                            "r.{}.{}",
                            tcol.alloy_name, resolved_tables[*tt].columns[*ttc].alloy_name
                        )
                    }
                    _ => format!("r.{}", tcol.alloy_name),
                };
                // Verify both sides have compatible Alloy types.
                let sk = effective_kind(&resolved_tables, &scol.kind);
                let tk = effective_kind(&resolved_tables, &tcol.kind);
                if !same_alloy_domain(&sk, &tk) {
                    compatible = false;
                }
                matches.push(format!("{rhs} = {lhs}"));
            }
            if !compatible {
                table_skipped[ti].push(SqlSkipped {
                    place: cfk.place.clone(),
                    sql: cfk.sql.clone(),
                    reason: "composite FOREIGN KEY links columns of incompatible types".to_string(),
                });
                continue;
            }
            let rhs = format!("some r: {} | {}", target.alloy_name, matches.join(" and "));
            let body = if nonnulls.is_empty() {
                rhs
            } else {
                format!("({}) implies ({rhs})", nonnulls.join(" and "))
            };
            facts.push(wrap_fact(&fname, &format!("all x: {tid} | {body}")));
        }
    }

    // N5: Unique indexes (`CREATE UNIQUE INDEX ... [WHERE cond]`).
    for idx in &raw_indexes {
        let Some(&ti) = table_by_lower.get(&idx.table.to_ascii_lowercase()) else {
            top_skipped.push(SqlSkipped {
                place: idx.place.clone(),
                sql: idx.sql.clone(),
                reason: format!("unique index references unknown table `{}`", idx.table),
            });
            continue;
        };
        let t = &resolved_tables[ti];
        let col_idxs: Option<Vec<usize>> = idx
            .cols
            .iter()
            .map(|c| t.col_by_lower.get(&c.to_ascii_lowercase()).copied())
            .collect();
        let Some(col_idxs) = col_idxs else {
            table_skipped[ti].push(SqlSkipped {
                place: idx.place.clone(),
                sql: idx.sql.clone(),
                reason: "unique index references an unknown column".to_string(),
            });
            continue;
        };
        let mut conds = Vec::new();
        if let Some(filter) = &idx.filter {
            let mut ctx_a = EmitCtx::for_table(
                &resolved_tables,
                &table_by_lower,
                &ordered_groups,
                &text_check_sigs,
                ti,
                Some("a"),
            );
            let mut ctx_b = EmitCtx::for_table(
                &resolved_tables,
                &table_by_lower,
                &ordered_groups,
                &text_check_sigs,
                ti,
                Some("b"),
            );
            match (ctx_a.emit_tv(filter), ctx_b.emit_tv(filter)) {
                (Ok(tva), Ok(tvb)) => {
                    all_int_lits.extend(ctx_a.int_lits);
                    // In SQL, a row enters a partial index iff WHERE evaluates to TRUE.
                    if tva.t != AlloyF::True {
                        conds.push(format!("({})", tva.t.render()));
                    }
                    if tvb.t != AlloyF::True {
                        conds.push(format!("({})", tvb.t.render()));
                    }
                }
                (Err(reason), _) | (_, Err(reason)) => {
                    table_skipped[ti].push(SqlSkipped {
                        place: idx.place.clone(),
                        sql: idx.sql.clone(),
                        reason,
                    });
                    continue;
                }
            }
        }
        for ci in col_idxs {
            let c = &t.columns[ci];
            if c.not_null {
                conds.push(format!("a.{} = b.{}", c.alloy_name, c.alloy_name));
            } else if let Some(fb) = idx.ifnull_fallbacks.get(&c.sql_name.to_ascii_lowercase()) {
                // W28: `ifnull(col, lit)` / `coalesce(col, lit)` treats two NULLs
                // as equal (`a.c = b.c` holds when both are empty in Alloy), and
                // also matches NULL against the fallback literal when representable.
                let ca = &c.alloy_name;
                match (&c.kind, fb) {
                    (ResolvedKind::Int, SqlLit::Num(n)) => {
                        all_int_lits.push(*n);
                        conds.push(format!(
                            "(a.{ca} = b.{ca} or (no a.{ca} and some b.{ca} and int[b.{ca}] = {n}) or (some a.{ca} and int[a.{ca}] = {n} and no b.{ca}))"
                        ));
                    }
                    (ResolvedKind::Enum { values, .. }, SqlLit::Str(s))
                    | (
                        ResolvedKind::Domain {
                            literals: values, ..
                        },
                        SqlLit::Str(s),
                    ) if values.contains_key(s) => {
                        let ev = &values[s];
                        conds.push(format!(
                            "(a.{ca} = b.{ca} or (no a.{ca} and b.{ca} = {ev}) or (a.{ca} = {ev} and no b.{ca}))"
                        ));
                    }
                    _ => {
                        conds.push(format!("a.{ca} = b.{ca}"));
                    }
                }
            } else {
                conds.push(format!(
                    "some a.{} and a.{} = b.{}",
                    c.alloy_name, c.alloy_name, c.alloy_name
                ));
            }
        }
        let fname = alloc_unique(
            &format!("{}_uniq_{}", t.alloy_name, idx.name),
            &mut used_facts,
        );
        facts.push(wrap_fact(
            &fname,
            &format!("no disj a, b: {} | {}", t.alloy_name, conds.join(" and ")),
        ));
    }

    // N6: Temporal step predicates (`insert`, `update`, `delete`, `nothing`),
    // triggers, and `fact trace`.
    let temporal_preds = if opts.temporal {
        emit_temporal_steps(
            &resolved_tables,
            &table_by_lower,
            &ordered_groups,
            &text_check_sigs,
            &raw_triggers,
            &mut used_facts,
            &mut all_int_lits,
            &mut date_fn,
            &mut table_skipped,
            &mut top_skipped,
        )
    } else {
        Vec::new()
    };

    // N22 / B44: pre-emit each parsed `CREATE VIEW` or named `SELECT` query so
    // any `strftime` helpers it references are included in `SqlDateFn`.
    let mut imported_views: Vec<String> = Vec::new();
    let mut view_defs: Vec<String> = Vec::new();
    for v in &raw_views {
        let mut param_order: Vec<(String, ParamKind)> = Vec::new();
        let param_res = infer_view_params(
            &v.query,
            &resolved_tables,
            &table_by_lower,
            &table_pks,
            &mut param_order,
        );
        let param_map_res = param_res.map(|()| {
            let mut used_params: BTreeSet<String> =
                RESERVED.iter().map(|s| (*s).to_string()).collect();
            for t in &resolved_tables {
                used_params.insert(t.alloy_name.clone());
                used_params.insert(t.row_sig_name.clone());
                for c in &t.columns {
                    used_params.insert(c.alloy_name.clone());
                }
            }
            let mut decls = Vec::with_capacity(param_order.len());
            let mut map = BTreeMap::new();
            for (raw_name, kind) in param_order {
                let key = raw_name.to_ascii_lowercase();
                let pvar = alloc_unique(&raw_name, &mut used_params);
                let ty = kind.alloy_type(&resolved_tables, &ordered_groups);
                decls.push((pvar.clone(), ty));
                map.insert(key, (pvar, kind));
            }
            (decls, map)
        });

        match param_map_res.and_then(|(param_decls, param_map)| {
            emit_view_query(
                &v.query,
                &resolved_tables,
                &table_by_lower,
                &table_pks,
                &ordered_groups,
                &text_check_sigs,
                &param_map,
                &mut date_fn,
                &mut all_int_lits,
            )
            .map(|(col_types, body)| (param_decls, col_types, body))
        }) {
            Ok((param_decls, col_types, body)) => {
                let fname = alloc_unique(&v.name, &mut used_top);
                let ret_ty = if col_types.len() == 1 {
                    format!("set {}", col_types[0])
                } else {
                    format!("set ({})", col_types.join(" -> "))
                };
                let params_sig = if param_decls.is_empty() {
                    String::new()
                } else {
                    let parts: Vec<String> = param_decls
                        .iter()
                        .map(|(n, ty)| format!("{n}: {ty}"))
                        .collect();
                    format!("[{}]", parts.join(", "))
                };
                view_defs.push(format!(
                    "-- SQL view {} (returns {})\nfun {fname}{params_sig}: {ret_ty} {{\n  {body}\n}}\n",
                    v.name,
                    col_types.join(" -> ")
                ));
                imported_views.push(fname);
            }
            Err(reason) => {
                top_skipped.push(SqlSkipped {
                    place: v.place.clone(),
                    sql: v.sql.clone(),
                    reason,
                });
            }
        }
    }

    // Assemble the Alloy 6 output text.
    let mut out = String::from("-- Generated by Elinvar from SQL DDL\n");
    if !outside_referencing_tables.is_empty() {
        let _ = writeln!(
            out,
            "-- slice left out referencing table(s): {}",
            outside_referencing_tables.join(", ")
        );
    }
    if !dropped_triggers.is_empty() {
        let _ = writeln!(
            out,
            "-- slice dropped trigger(s): {}",
            dropped_triggers.join(", ")
        );
    }
    out.push('\n');
    for og in &ordered_groups {
        let _ = writeln!(out, "open util/ordering[{}] as {}", og.sig_name, og.alias);
    }
    if !ordered_groups.is_empty() {
        out.push('\n');
    }
    if uses_bool {
        out.push_str("enum SqlBool { SqlTrue, SqlFalse }\n\n");
    }
    for og in &ordered_groups {
        let _ = writeln!(out, "sig {} {{}}", og.sig_name);
    }
    if !ordered_groups.is_empty() {
        out.push('\n');
    }
    if let Some(date_block) = emit_date_fn_block(&date_fn, &ordered_groups) {
        out.push_str(&date_block);
        out.push('\n');
    }
    if let Some(ord_block) = emit_ord_fn_block(&date_fn, &ordered_groups) {
        out.push_str(&ord_block);
        out.push('\n');
    }
    for (ename, evs) in &enums_to_emit {
        let _ = writeln!(out, "enum {ename} {{ {} }}", evs.join(", "));
    }
    if !enums_to_emit.is_empty() {
        out.push('\n');
    }
    for (dname, subs) in &domains_to_emit {
        let _ = writeln!(out, "sig {dname} {{}}");
        for sub in subs {
            let _ = writeln!(out, "one sig {sub} extends {dname} {{}}");
        }
    }
    if !domains_to_emit.is_empty() {
        out.push('\n');
    }
    // W26: subset signatures for simple text-shape checks (`GLOB`, `length`,
    // `lower`, `upper`, `trim`), plus membership facts for any string literals.
    for tc in &text_checks {
        let _ = writeln!(out, "sig {} in {} {{}}", tc.sig_name, tc.domain_sig);
    }
    if !text_checks.is_empty() {
        out.push('\n');
    }
    for (chk_sig, lit_checks) in &text_check_lit_facts {
        let fname = alloc_unique(&format!("{chk_sig}_lits"), &mut used_facts);
        let lines: Vec<String> = lit_checks
            .iter()
            .map(|(lsig, ok)| {
                if *ok {
                    format!("  {lsig} in {chk_sig}")
                } else {
                    format!("  {lsig} not in {chk_sig}")
                }
            })
            .collect();
        facts.push(format!("fact {fname} {{\n{}\n}}", lines.join("\n")));
    }

    for (ti, t) in resolved_tables.iter().enumerate() {
        let var_kw = if opts.temporal { "var " } else { "" };
        if opts.temporal {
            let _ = writeln!(out, "sig {} {{}}", t.row_sig_name);
        }
        let fields: Vec<String> = t
            .columns
            .iter()
            .map(|c| {
                let mult = if c.not_null { "one" } else { "lone" };
                let target = match &c.kind {
                    ResolvedKind::Int => "Int".to_string(),
                    ResolvedKind::Bool => "SqlBool".to_string(),
                    ResolvedKind::Ordered(g) => ordered_groups[*g].sig_name.clone(),
                    ResolvedKind::Ref { target_table, .. } => {
                        resolved_tables[*target_table].alloy_name.clone()
                    }
                    ResolvedKind::Enum { sig_name, .. }
                    | ResolvedKind::Domain { sig_name, .. }
                    | ResolvedKind::IntRegion { sig_name, .. } => sig_name.clone(),
                };
                format!("  {var_kw}{}: {mult} {target}", c.alloy_name)
            })
            .collect();
        let header = if opts.temporal {
            format!("var sig {} in {}", t.alloy_name, t.row_sig_name)
        } else {
            format!("sig {}", t.alloy_name)
        };
        if fields.is_empty() {
            let _ = write!(out, "{header} {{}}");
        } else {
            let _ = write!(out, "{header} {{\n{}\n}}", fields.join(",\n"));
        }
        if opts.temporal || table_checks_alloy[ti].is_empty() {
            out.push('\n');
        } else {
            let _ = writeln!(out, " {{\n  {}\n}}", table_checks_alloy[ti].join("\n  "));
        }
        if opts.temporal {
            // N24: track deleted row atoms so a deleted atom is never reused
            // by a later INSERT (matching non-reused rowids).
            let _ = writeln!(
                out,
                "var sig {} in {} {{}}",
                t.retired_sig_name, t.row_sig_name
            );
            let disj_name = alloc_unique(&format!("{}_no_row_reuse", t.alloy_name), &mut used_top);
            let _ = writeln!(
                out,
                "fact {disj_name} {{\n  always (no ({} & {}))\n}}",
                t.alloy_name, t.retired_sig_name
            );
        }
        for sk in &table_skipped[ti] {
            let _ = writeln!(
                out,
                "-- not read: {}:{}: {} -- {}",
                sk.place.file, sk.place.line, sk.sql, sk.reason
            );
        }
        out.push('\n');
    }

    for f in &facts {
        let _ = writeln!(out, "{f}\n");
    }
    if opts.temporal && opts.from_empty && !resolved_tables.is_empty() {
        let empties: Vec<String> = resolved_tables
            .iter()
            .map(|t| format!("no {} and no {}", t.alloy_name, t.retired_sig_name))
            .collect();
        let start_name = alloc_unique("StartEmpty", &mut used_top);
        let _ = writeln!(
            out,
            "fact {start_name} {{\n  {}\n}}\n",
            empties.join(" and ")
        );
    }
    for p in &temporal_preds {
        let _ = writeln!(out, "{p}\n");
    }

    for vd in &view_defs {
        let _ = writeln!(out, "{vd}");
    }
    for sk in &top_skipped {
        let _ = writeln!(
            out,
            "-- not read: {}:{}: {} -- {}",
            sk.place.file, sk.place.line, sk.sql, sk.reason
        );
    }
    if !top_skipped.is_empty() {
        out.push('\n');
    }

    // N7: Compute scope with a bitwidth that fits every number in the schema,
    // plus room for any domain sigs with 3+ named literal sub-sigs.
    let uses_int = resolved_tables.iter().any(|t| {
        t.columns
            .iter()
            .any(|c| matches!(c.kind, ResolvedKind::Int))
    });
    let mut buts = Vec::new();
    if opts.temporal {
        buts.push("4 steps".to_string());
    }
    let bw = required_bitwidth(&all_int_lits);
    if uses_int && bw > 4 {
        buts.push(format!("{bw} Int"));
    }
    for (dname, subs) in &domains_to_emit {
        if subs.len() >= 3 {
            buts.push(format!("{} {dname}", subs.len() + 1));
        }
    }
    let min_v = -(1i64 << (bw - 1));
    let max_v = (1i64 << (bw - 1)) - 1;
    if uses_int {
        let _ = writeln!(
            out,
            "-- {bw} Int fits every number in the schema ({min_v}..{max_v})"
        );
    }
    if buts.is_empty() {
        out.push_str("run Show {} for 3\n");
    } else {
        let _ = writeln!(out, "run Show {{}} for 3 but {}", buts.join(", "));
    }

    // B16/W26: infer database-valid sample strings from simple string-shape CHECK
    // constraints (`GLOB`, `lower`, `upper`, `length`, `trim`) in both parsed
    // checks and any skipped rules so SQL replay and fuzz scripts satisfy them.
    let mut sample_values: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for (ti, t) in resolved_tables.iter().enumerate() {
        let col_names: Vec<&str> = t.columns.iter().map(|c| c.sql_name.as_str()).collect();
        let mut snippets: Vec<&str> = raw_tables[ti]
            .checks
            .iter()
            .map(|c| c.sql.as_str())
            .collect();
        snippets.extend(table_skipped[ti].iter().map(|s| s.sql.as_str()));
        extract_table_shape_samples(&t.sql_name, &col_names, &snippets, &mut sample_values);
    }

    // Collect every skipped entry in source line order.
    let mut all_skipped: Vec<SqlSkipped> = Vec::new();
    for bucket in table_skipped {
        all_skipped.extend(bucket);
    }
    all_skipped.extend(top_skipped);
    all_skipped.sort_by(|a, b| {
        a.place
            .line
            .cmp(&b.place.line)
            .then_with(|| a.place.column.cmp(&b.place.column))
    });

    // B18: record Alloy -> SQL table and column renames so `accepts` maps
    // renamed fields (such as `marks_sql` when a table `marks` exists) back to
    // the SQL columns written in DML scripts.
    let mut alloy_to_sql_table: BTreeMap<String, String> = BTreeMap::new();
    let mut alloy_retired_to_sql_table: BTreeMap<String, String> = BTreeMap::new();
    let mut alloy_to_sql_col: BTreeMap<(String, String), String> = BTreeMap::new();
    for t in &resolved_tables {
        let t_alloy = t.alloy_name.to_ascii_lowercase();
        let t_sql = t.sql_name.to_ascii_lowercase();
        alloy_to_sql_table.insert(t_alloy.clone(), t_sql.clone());
        if !t.retired_sig_name.is_empty() {
            alloy_retired_to_sql_table.insert(t.retired_sig_name.to_ascii_lowercase(), t_sql);
        }
        for c in &t.columns {
            alloy_to_sql_col.insert(
                (t_alloy.clone(), c.alloy_name.to_ascii_lowercase()),
                c.sql_name.to_ascii_lowercase(),
            );
        }
    }

    // B22: compute maximum FK chain depth across imported tables so `tests`
    // defaults `--steps` deep enough to populate the deepest table.
    let n_tables = resolved_tables.len();
    let mut fk_targets: Vec<BTreeSet<usize>> = vec![BTreeSet::new(); n_tables];
    let mut has_self_fk: Vec<bool> = vec![false; n_tables];
    for (&(ti, _), &(target_ti, _, _)) in &single_fks {
        if target_ti == ti {
            has_self_fk[ti] = true;
        } else {
            fk_targets[ti].insert(target_ti);
        }
    }
    for (ti, cfks) in composite_fks.iter().enumerate() {
        for cfk in cfks {
            if cfk.target_table == ti {
                has_self_fk[ti] = true;
            } else {
                fk_targets[ti].insert(cfk.target_table);
            }
        }
    }
    fn longest_fk_path(
        u: usize,
        adj: &[BTreeSet<usize>],
        self_fk: &[bool],
        visiting: &mut Vec<bool>,
    ) -> usize {
        visiting[u] = true;
        let mut best = 0usize;
        for &v in &adj[u] {
            if !visiting[v] {
                best = best.max(1 + longest_fk_path(v, adj, self_fk, visiting));
            }
        }
        visiting[u] = false;
        best + usize::from(self_fk[u])
    }
    let mut max_fk_depth = 0usize;
    let mut visiting = vec![false; n_tables];
    for ti in 0..n_tables {
        max_fk_depth = max_fk_depth.max(longest_fk_path(
            ti,
            &fk_targets,
            &has_self_fk,
            &mut visiting,
        ));
    }

    // B24: collect `AFTER` triggers that automatically insert a row into a
    // target table so `accepts` applies them and `tests --sql` omits duplicate
    // statements for trigger-written rows.
    let mut after_triggers: Vec<SqlAfterTrigger> = Vec::new();
    for tr in &raw_triggers {
        if let TriggerAction::Insert {
            target_table,
            cols,
            values,
        } = &tr.action
        {
            let src_low = tr.table.to_ascii_lowercase();
            let tgt_low = target_table.to_ascii_lowercase();
            let Some(&tgt_ti) = table_by_lower.get(&tgt_low) else {
                continue;
            };
            if !table_by_lower.contains_key(&src_low) {
                continue;
            }
            let target_col_names: Vec<String> = if cols.is_empty() {
                resolved_tables[tgt_ti]
                    .columns
                    .iter()
                    .map(|c| c.sql_name.to_ascii_lowercase())
                    .collect()
            } else {
                cols.iter().map(|c| c.to_ascii_lowercase()).collect()
            };
            if target_col_names.len() != values.len() {
                continue;
            }
            let mut assignments = Vec::with_capacity(values.len());
            let mut ok = true;
            for (cname, expr) in target_col_names.into_iter().zip(values.iter()) {
                match expr_to_trigger_value(expr) {
                    Some(v) => assignments.push((cname, v)),
                    None => {
                        ok = false;
                        break;
                    }
                }
            }
            if !ok {
                continue;
            }
            let (event, update_cols) = match &tr.event {
                TriggerEvent::Insert => (SqlTriggerEvent::Insert, Vec::new()),
                TriggerEvent::Delete => (SqlTriggerEvent::Delete, Vec::new()),
                TriggerEvent::Update { cols } => (
                    SqlTriggerEvent::Update,
                    cols.iter().map(|c| c.to_ascii_lowercase()).collect(),
                ),
            };
            let when = tr
                .when
                .as_ref()
                .map_or(SqlTriggerWhen::Always, |w| expr_to_trigger_when(w, true));
            after_triggers.push(SqlAfterTrigger {
                name: tr.name.clone(),
                source_table: src_low,
                event,
                target_table: tgt_low,
                assignments,
                update_cols,
                when,
            });
        }
    }

    // B29: expose single-column foreign-key targets and ON DELETE actions.
    let mut fk_targets_map: BTreeMap<(String, String), SqlFkTarget> = BTreeMap::new();
    for (&(ti, ci), &(target_ti, target_ci, ref on_del)) in &single_fks {
        let src_t = resolved_tables[ti].sql_name.to_ascii_lowercase();
        let src_c = resolved_tables[ti].columns[ci]
            .sql_name
            .to_ascii_lowercase();
        let tgt_t = resolved_tables[target_ti].sql_name.to_ascii_lowercase();
        let tgt_c = resolved_tables[target_ti].columns[target_ci]
            .sql_name
            .to_ascii_lowercase();
        let on_delete = match on_del {
            FkDeleteAction::Cascade => SqlOnDelete::Cascade,
            FkDeleteAction::SetNull => SqlOnDelete::SetNull,
            FkDeleteAction::Restrict => SqlOnDelete::Restrict,
        };
        fk_targets_map.insert(
            (src_t, src_c),
            SqlFkTarget {
                target_table: tgt_t,
                target_col: tgt_c,
                on_delete,
            },
        );
    }

    // B30: expose literal column DEFAULT values.
    let mut col_defaults: BTreeMap<(String, String), SqlDefault> = BTreeMap::new();
    for t in &raw_tables {
        let t_low = t.name.to_ascii_lowercase();
        for c in &t.columns {
            if let Some(d) = &c.default_val {
                col_defaults.insert((t_low.clone(), c.name.to_ascii_lowercase()), d.clone());
            }
        }
    }

    // B31, B57: expose each column's own closed enum value list (`CHECK (col IN (...))`),
    // even when multiple enum columns share a unified Alloy enum signature.
    let mut enum_values: BTreeMap<(String, String), Vec<String>> = BTreeMap::new();
    for (ti, t) in resolved_tables.iter().enumerate() {
        let t_low = t.sql_name.to_ascii_lowercase();
        for (ci, c) in t.columns.iter().enumerate() {
            if let Some(vals) = enum_vals.get(&(ti, ci)) {
                let mut sorted: Vec<String> = vals.clone();
                sorted.sort();
                sorted.dedup();
                enum_values.insert((t_low.clone(), c.sql_name.to_ascii_lowercase()), sorted);
            } else if let ResolvedKind::Enum { values, .. } = &c.kind {
                enum_values.insert(
                    (t_low.clone(), c.sql_name.to_ascii_lowercase()),
                    values.keys().cloned().collect(),
                );
            }
        }
    }

    // B33/B64: expose refusing `BEFORE UPDATE` and `BEFORE UPDATE OF col, ...`
    // triggers so `accepts` fires them even when `SET col = same_val` does not
    // change the row (SQLite fires `BEFORE UPDATE` on no-op updates too).
    let mut before_update_of_triggers: Vec<SqlBeforeUpdateOfTrigger> = Vec::new();
    for tr in &raw_triggers {
        if matches!(tr.action, TriggerAction::Raise)
            && let TriggerEvent::Update { cols } = &tr.event
        {
            let src_low = tr.table.to_ascii_lowercase();
            if table_by_lower.contains_key(&src_low) {
                let when = tr
                    .when
                    .as_ref()
                    .map_or(SqlTriggerWhen::Always, |w| expr_to_trigger_when(w, false));
                before_update_of_triggers.push(SqlBeforeUpdateOfTrigger {
                    name: tr.name.clone(),
                    table: src_low,
                    cols: cols.iter().map(|c| c.to_ascii_lowercase()).collect(),
                    when,
                });
            }
        }
    }

    // N25/N27: expose per-table column metadata and SQL->Alloy table names.
    let mut raw_base_kind: BTreeMap<(String, String), SqlColKind> = BTreeMap::new();
    for t in &raw_tables {
        let t_low = t.name.to_ascii_lowercase();
        for c in &t.columns {
            let k = match c.base {
                BaseColKind::Int | BaseColKind::Timestamp => SqlColKind::Int,
                BaseColKind::Bool => SqlColKind::Bool,
                BaseColKind::Domain => SqlColKind::Text,
            };
            raw_base_kind.insert((t_low.clone(), c.name.to_ascii_lowercase()), k);
        }
    }
    let mut table_columns: BTreeMap<String, Vec<SqlColInfo>> = BTreeMap::new();
    let mut sql_to_alloy_table: BTreeMap<String, String> = BTreeMap::new();
    for t in &resolved_tables {
        let t_low = t.sql_name.to_ascii_lowercase();
        sql_to_alloy_table.insert(t.sql_name.clone(), t.alloy_name.clone());
        let cols: Vec<SqlColInfo> = t
            .columns
            .iter()
            .enumerate()
            .map(|(ci, c)| {
                let c_low = c.sql_name.to_ascii_lowercase();
                let kind = raw_base_kind
                    .get(&(t_low.clone(), c_low))
                    .copied()
                    .unwrap_or(match &c.kind {
                        ResolvedKind::Int | ResolvedKind::IntRegion { .. } => SqlColKind::Int,
                        ResolvedKind::Bool => SqlColKind::Bool,
                        _ => SqlColKind::Text,
                    });
                SqlColInfo {
                    sql_name: c.sql_name.clone(),
                    alloy_name: c.alloy_name.clone(),
                    kind,
                    not_null: c.not_null,
                    primary_key: t.pks.contains(&ci),
                    unique: c.unique || t.uniques.iter().any(|u| u.len() == 1 && u[0] == ci),
                    is_alloy_int: matches!(c.kind, ResolvedKind::Int),
                }
            })
            .collect();
        table_columns.insert(t.sql_name.clone(), cols);
    }

    // B43: expose partial unique indexes (`WHERE col IS NULL`) for invariant discovery.
    let mut partial_unique_indexes: Vec<SqlPartialUnique> = Vec::new();
    for idx in &raw_indexes {
        let Some(SqlExpr::IsNull(inner, true)) = &idx.filter else {
            continue;
        };
        let SqlExpr::Col {
            name: null_col_raw, ..
        } = inner.as_ref()
        else {
            continue;
        };
        let Some(&ti) = table_by_lower.get(&idx.table.to_ascii_lowercase()) else {
            continue;
        };
        let rt = &resolved_tables[ti];
        let Some(&null_ci) = rt.col_by_lower.get(&null_col_raw.to_ascii_lowercase()) else {
            continue;
        };
        let mut resolved_cols = Vec::new();
        let mut all_found = true;
        for c in &idx.cols {
            if let Some(&ci) = rt.col_by_lower.get(&c.to_ascii_lowercase()) {
                resolved_cols.push(rt.columns[ci].sql_name.clone());
            } else {
                all_found = false;
                break;
            }
        }
        if all_found && !resolved_cols.is_empty() {
            partial_unique_indexes.push(SqlPartialUnique {
                name: idx.name.clone(),
                table: rt.sql_name.clone(),
                cols: resolved_cols,
                null_col: rt.columns[null_ci].sql_name.clone(),
            });
        }
    }

    // W30: expose multi-column table UNIQUE constraints and unfiltered UNIQUE indexes
    // so `audit` can verify them in O(N) instead of O(N^3) Alloy evaluation.
    let mut table_uniques: BTreeMap<String, Vec<Vec<String>>> = BTreeMap::new();
    for rt in &resolved_tables {
        if !rt.uniques.is_empty() {
            let list: Vec<Vec<String>> = rt
                .uniques
                .iter()
                .map(|ucols| {
                    ucols
                        .iter()
                        .map(|&ci| rt.columns[ci].sql_name.clone())
                        .collect()
                })
                .collect();
            table_uniques.insert(rt.sql_name.clone(), list);
        }
    }
    let mut unique_indexes: Vec<(String, String, Vec<String>)> = Vec::new();
    for idx in &raw_indexes {
        if idx.filter.is_some() || !idx.ifnull_fallbacks.is_empty() {
            continue;
        }
        let Some(&ti) = table_by_lower.get(&idx.table.to_ascii_lowercase()) else {
            continue;
        };
        let rt = &resolved_tables[ti];
        let mut resolved_cols = Vec::new();
        let mut all_found = true;
        for c in &idx.cols {
            if let Some(&ci) = rt.col_by_lower.get(&c.to_ascii_lowercase()) {
                resolved_cols.push(rt.columns[ci].sql_name.clone());
            } else {
                all_found = false;
                break;
            }
        }
        if all_found && !resolved_cols.is_empty() {
            unique_indexes.push((rt.sql_name.clone(), idx.name.clone(), resolved_cols));
        }
    }

    let date_shifts: Vec<SqlDateShift> = date_fn
        .shifts
        .iter()
        .map(|(k, (amount, unit))| SqlDateShift {
            field: format!("add_{k}"),
            amount: *amount,
            unit: unit.clone(),
        })
        .collect();
    let ord_shifts: Vec<SqlOrdShift> = date_fn
        .ord_shifts
        .iter()
        .map(|(field, &(gid, delta))| SqlOrdShift {
            field: field.clone(),
            ordered_sig: ordered_groups[gid].sig_name.clone(),
            delta,
        })
        .collect();

    // B52: extract CHECK bounds/order/distinctness and trigger column/table hints
    // so `elinvar fuzz` builds dependency-ordered rows that pass simple checks.
    let mut int_bounds: BTreeMap<(String, String), (Option<i64>, Option<i64>)> = BTreeMap::new();
    let mut int_allowed: BTreeMap<(String, String), Vec<i64>> = BTreeMap::new();
    let mut col_order_checks: BTreeMap<String, Vec<(String, String, bool)>> = BTreeMap::new();
    let mut col_neq_checks: BTreeMap<String, Vec<(String, String)>> = BTreeMap::new();
    for rt in &raw_tables {
        let t_low = rt.name.to_ascii_lowercase();
        if !table_by_lower.contains_key(&t_low) {
            continue;
        }
        for chk in &rt.checks {
            extract_check_fuzz_hints(
                &chk.expr,
                &t_low,
                &mut int_bounds,
                &mut int_allowed,
                &mut col_order_checks,
                &mut col_neq_checks,
            );
        }
    }
    let mut trigger_cols_set: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    let mut trigger_read_set: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for tr in &raw_triggers {
        let src_low = tr.table.to_ascii_lowercase();
        if !table_by_lower.contains_key(&src_low) {
            continue;
        }
        if let TriggerEvent::Update { cols } = &tr.event {
            let entry = trigger_cols_set.entry(src_low.clone()).or_default();
            for c in cols {
                entry.insert(c.to_ascii_lowercase());
            }
        }
        if let Some(w) = &tr.when {
            let mut qcols = BTreeSet::new();
            w.collect_qualified_new_old(&mut qcols);
            if !qcols.is_empty() {
                trigger_cols_set
                    .entry(src_low.clone())
                    .or_default()
                    .extend(qcols);
            }
            if matches!(tr.event, TriggerEvent::Insert) && matches!(tr.action, TriggerAction::Raise)
            {
                let mut refs = BTreeSet::new();
                w.collect_referenced_tables(&mut refs);
                refs.remove(&src_low);
                for r in refs {
                    if table_by_lower.contains_key(&r) {
                        trigger_read_set
                            .entry(src_low.clone())
                            .or_default()
                            .insert(r);
                    }
                }
            }
        }
    }
    let trigger_cols: BTreeMap<String, Vec<String>> = trigger_cols_set
        .into_iter()
        .map(|(k, v)| (k, v.into_iter().collect()))
        .collect();
    let trigger_read_tables: BTreeMap<String, Vec<String>> = trigger_read_set
        .into_iter()
        .map(|(k, v)| (k, v.into_iter().collect()))
        .collect();

    Ok(SqlImport {
        model: out,
        tables: resolved_tables.into_iter().map(|t| t.sql_name).collect(),
        skipped: all_skipped,
        ignored: top_ignored,
        outside_referencing_tables,
        dropped_triggers,
        sample_values,
        alloy_to_sql_table,
        alloy_to_sql_col,
        max_fk_depth,
        after_triggers,
        fk_targets: fk_targets_map,
        col_defaults,
        enum_values,
        before_update_of_triggers,
        views: imported_views,
        table_columns,
        sql_to_alloy_table,
        partial_unique_indexes,
        table_uniques,
        unique_indexes,
        alloy_retired_to_sql_table,
        date_format: date_fn.format,
        date_shifts,
        ord_shifts,
        int_regions,
        bitwidth: if uses_int {
            bw
        } else {
            elinvar_engine::logic::DEFAULT_BITWIDTH
        },
        int_bounds,
        int_allowed,
        col_order_checks,
        col_neq_checks,
        trigger_cols,
        trigger_read_tables,
        text_checks,
    })
}

type IntBoundsMap = BTreeMap<(String, String), (Option<i64>, Option<i64>)>;
type ColOrderMap = BTreeMap<String, Vec<(String, String, bool)>>;
type ColNeqMap = BTreeMap<String, Vec<(String, String)>>;

/// Extracts simple integer bounds, allowed integer lists, same-table column
/// orderings, and distinct-column checks from a table `CHECK` expression (B52).
fn extract_check_fuzz_hints(
    expr: &SqlExpr,
    table_lower: &str,
    int_bounds: &mut IntBoundsMap,
    int_allowed: &mut BTreeMap<(String, String), Vec<i64>>,
    col_order_checks: &mut ColOrderMap,
    col_neq_checks: &mut ColNeqMap,
) {
    let update_min = |bounds: &mut IntBoundsMap, col: &str, lo: i64| {
        let e = bounds
            .entry((table_lower.to_string(), col.to_ascii_lowercase()))
            .or_insert((None, None));
        e.0 = Some(e.0.map_or(lo, |cur| cur.max(lo)));
    };
    let update_max = |bounds: &mut IntBoundsMap, col: &str, hi: i64| {
        let e = bounds
            .entry((table_lower.to_string(), col.to_ascii_lowercase()))
            .or_insert((None, None));
        e.1 = Some(e.1.map_or(hi, |cur| cur.min(hi)));
    };

    match expr {
        SqlExpr::And(a, b) => {
            extract_check_fuzz_hints(
                a,
                table_lower,
                int_bounds,
                int_allowed,
                col_order_checks,
                col_neq_checks,
            );
            extract_check_fuzz_hints(
                b,
                table_lower,
                int_bounds,
                int_allowed,
                col_order_checks,
                col_neq_checks,
            );
        }
        // Nullable guard: `col IS NULL OR <constraint>` -> constraint applies when non-NULL.
        SqlExpr::Or(a, b) => {
            if matches!(a.as_ref(), SqlExpr::IsNull(_, true)) {
                extract_check_fuzz_hints(
                    b,
                    table_lower,
                    int_bounds,
                    int_allowed,
                    col_order_checks,
                    col_neq_checks,
                );
            } else if matches!(b.as_ref(), SqlExpr::IsNull(_, true)) {
                extract_check_fuzz_hints(
                    a,
                    table_lower,
                    int_bounds,
                    int_allowed,
                    col_order_checks,
                    col_neq_checks,
                );
            }
        }
        SqlExpr::Between {
            expr: inner,
            lo,
            hi,
            negated: false,
        } => {
            if let (
                SqlExpr::Col { name, .. },
                SqlExpr::Lit(SqlLit::Num(a)),
                SqlExpr::Lit(SqlLit::Num(b)),
            ) = (inner.as_ref(), lo.as_ref(), hi.as_ref())
            {
                update_min(int_bounds, name, *a);
                update_max(int_bounds, name, *b);
            }
        }
        SqlExpr::InList {
            expr: inner,
            list,
            negated: false,
        } => {
            if let SqlExpr::Col { name, .. } = inner.as_ref() {
                let mut nums = Vec::new();
                let mut all_nums = !list.is_empty();
                for lit in list {
                    if let SqlLit::Num(n) = lit {
                        nums.push(*n);
                    } else {
                        all_nums = false;
                        break;
                    }
                }
                if all_nums {
                    nums.sort_unstable();
                    nums.dedup();
                    int_allowed.insert((table_lower.to_string(), name.to_ascii_lowercase()), nums);
                }
            }
        }
        SqlExpr::Cmp(lhs, op, rhs) => match (lhs.as_ref(), rhs.as_ref()) {
            (SqlExpr::Col { name, .. }, SqlExpr::Lit(SqlLit::Num(k))) => match op.as_str() {
                ">=" => update_min(int_bounds, name, *k),
                ">" => update_min(int_bounds, name, k.saturating_add(1)),
                "<=" => update_max(int_bounds, name, *k),
                "<" => update_max(int_bounds, name, k.saturating_sub(1)),
                "=" => {
                    update_min(int_bounds, name, *k);
                    update_max(int_bounds, name, *k);
                }
                _ => {}
            },
            (SqlExpr::Lit(SqlLit::Num(k)), SqlExpr::Col { name, .. }) => match op.as_str() {
                "<=" => update_min(int_bounds, name, *k),
                "<" => update_min(int_bounds, name, k.saturating_add(1)),
                ">=" => update_max(int_bounds, name, *k),
                ">" => update_max(int_bounds, name, k.saturating_sub(1)),
                "=" => {
                    update_min(int_bounds, name, *k);
                    update_max(int_bounds, name, *k);
                }
                _ => {}
            },
            (SqlExpr::Col { name: a, .. }, SqlExpr::Col { name: b, .. }) => {
                let al = a.to_ascii_lowercase();
                let bl = b.to_ascii_lowercase();
                if al != bl {
                    match op.as_str() {
                        "<" => col_order_checks
                            .entry(table_lower.to_string())
                            .or_default()
                            .push((al, bl, true)),
                        "<=" => col_order_checks
                            .entry(table_lower.to_string())
                            .or_default()
                            .push((al, bl, false)),
                        ">" => col_order_checks
                            .entry(table_lower.to_string())
                            .or_default()
                            .push((bl, al, true)),
                        ">=" => col_order_checks
                            .entry(table_lower.to_string())
                            .or_default()
                            .push((bl, al, false)),
                        "!=" | "<>" => col_neq_checks
                            .entry(table_lower.to_string())
                            .or_default()
                            .push((al, bl)),
                        _ => {}
                    }
                }
            }
            _ => {}
        },
        SqlExpr::Not(inner) => {
            if let SqlExpr::Cmp(lhs, op, rhs) = inner.as_ref()
                && op == "="
                && let (SqlExpr::Col { name: a, .. }, SqlExpr::Col { name: b, .. }) =
                    (lhs.as_ref(), rhs.as_ref())
            {
                let al = a.to_ascii_lowercase();
                let bl = b.to_ascii_lowercase();
                if al != bl {
                    col_neq_checks
                        .entry(table_lower.to_string())
                        .or_default()
                        .push((al, bl));
                }
            }
        }
        _ => {}
    }
}

fn alloy_domain_of_col(
    tables: &[ResolvedTable],
    ordered: &[OrderedGroup],
    kind: &ResolvedKind,
) -> String {
    match kind {
        ResolvedKind::Int => "Int".to_string(),
        ResolvedKind::Bool => "SqlBool".to_string(),
        ResolvedKind::Ordered(oid) => ordered[*oid].sig_name.clone(),
        ResolvedKind::Domain { sig_name, .. }
        | ResolvedKind::Enum { sig_name, .. }
        | ResolvedKind::IntRegion { sig_name, .. } => sig_name.clone(),
        ResolvedKind::Ref { target_table, .. } => tables[*target_table].row_sig_name.clone(),
    }
}

/// Infers each query parameter's Alloy type from comparisons with resolved columns (B44).
fn infer_view_params(
    q: &SqlViewQuery,
    tables: &[ResolvedTable],
    table_by_lower: &BTreeMap<String, usize>,
    table_pks: &[Vec<usize>],
    out: &mut Vec<(String, ParamKind)>,
) -> Result<(), String> {
    fn col_param_kind(
        tables: &[ResolvedTable],
        table_pks: &[Vec<usize>],
        ti: usize,
        ci: usize,
    ) -> ParamKind {
        if table_pks[ti].len() == 1 && table_pks[ti][0] == ci {
            return ParamKind::Row(ti);
        }
        match &tables[ti].columns[ci].kind {
            ResolvedKind::Ref { target_table, .. } => ParamKind::Row(*target_table),
            ResolvedKind::Int => ParamKind::Int,
            ResolvedKind::Bool => ParamKind::Bool,
            ResolvedKind::Ordered(gid) => ParamKind::Ordered(*gid),
            ResolvedKind::Enum { sig_name, .. }
            | ResolvedKind::Domain { sig_name, .. }
            | ResolvedKind::IntRegion { sig_name, .. } => ParamKind::Atom(sig_name.clone()),
        }
    }

    #[derive(Clone, Default)]
    struct ParamScope {
        quals: BTreeMap<String, usize>,
        derived: BTreeMap<(String, String), (usize, usize)>,
        default_ti: Option<usize>,
        default_derived: Option<String>,
    }

    fn resolve_col_ti_ci(
        tables: &[ResolvedTable],
        scope: &ParamScope,
        qual: &Option<String>,
        name: &str,
    ) -> Option<(usize, usize)> {
        let low = name.to_ascii_lowercase();
        match qual {
            Some(q) => {
                if let Some(&tc) = scope.derived.get(&(q.to_ascii_lowercase(), low)) {
                    return Some(tc);
                }
            }
            None => {
                if let Some(da) = &scope.default_derived
                    && let Some(&tc) = scope.derived.get(&(da.clone(), low))
                {
                    return Some(tc);
                }
            }
        }
        let ti = match qual {
            Some(q) => *scope.quals.get(&q.to_ascii_lowercase())?,
            None => scope.default_ti?,
        };
        let ci = *tables[ti].col_by_lower.get(&name.to_ascii_lowercase())?;
        Some((ti, ci))
    }

    fn record_param(
        out: &mut Vec<(String, ParamKind)>,
        pname: &str,
        kind: ParamKind,
    ) -> Result<(), String> {
        let key = pname.to_ascii_lowercase();
        if let Some((_, existing)) = out.iter().find(|(n, _)| n.eq_ignore_ascii_case(&key)) {
            if existing != &kind {
                return Err(format!(
                    "query parameter `:{pname}` is compared with incompatible column types"
                ));
            }
            return Ok(());
        }
        out.push((pname.to_string(), kind));
        Ok(())
    }

    fn walk_expr(
        expr: &SqlExpr,
        tables: &[ResolvedTable],
        table_by_lower: &BTreeMap<String, usize>,
        table_pks: &[Vec<usize>],
        scope: &ParamScope,
        out: &mut Vec<(String, ParamKind)>,
    ) -> Result<(), String> {
        match expr {
            SqlExpr::And(a, b) | SqlExpr::Or(a, b) => {
                walk_expr(a, tables, table_by_lower, table_pks, scope, out)?;
                walk_expr(b, tables, table_by_lower, table_pks, scope, out)?;
            }
            SqlExpr::Not(a) | SqlExpr::IsNull(a, _) | SqlExpr::InList { expr: a, .. } => {
                walk_expr(a, tables, table_by_lower, table_pks, scope, out)?;
            }
            SqlExpr::Between { expr, lo, hi, .. } => {
                walk_pair(expr, lo, tables, table_pks, scope, out)?;
                walk_pair(expr, hi, tables, table_pks, scope, out)?;
                walk_expr(expr, tables, table_by_lower, table_pks, scope, out)?;
                walk_expr(lo, tables, table_by_lower, table_pks, scope, out)?;
                walk_expr(hi, tables, table_by_lower, table_pks, scope, out)?;
            }
            SqlExpr::Cmp(a, _, b) | SqlExpr::Is(a, b, _) => {
                walk_pair(a, b, tables, table_pks, scope, out)?;
                walk_expr(a, tables, table_by_lower, table_pks, scope, out)?;
                walk_expr(b, tables, table_by_lower, table_pks, scope, out)?;
            }
            SqlExpr::Exists(sel) | SqlExpr::ScalarSubquery(sel) => {
                let _ = walk_select(sel, tables, table_by_lower, table_pks, scope, out)?;
            }
            SqlExpr::InSubquery { expr, select, .. } => {
                walk_expr(expr, tables, table_by_lower, table_pks, scope, out)?;
                let _ = walk_select(select, tables, table_by_lower, table_pks, scope, out)?;
            }
            SqlExpr::Coalesce(args) | SqlExpr::Add(args) => {
                for a in args {
                    walk_expr(a, tables, table_by_lower, table_pks, scope, out)?;
                }
            }
            SqlExpr::Case { whens, else_expr } => {
                for (w, t) in whens {
                    walk_expr(w, tables, table_by_lower, table_pks, scope, out)?;
                    walk_expr(t, tables, table_by_lower, table_pks, scope, out)?;
                }
                if let Some(el) = else_expr {
                    walk_expr(el, tables, table_by_lower, table_pks, scope, out)?;
                }
            }
            SqlExpr::Strftime { base, shift, .. } => {
                walk_expr(base, tables, table_by_lower, table_pks, scope, out)?;
                if let Some(sh) = shift {
                    walk_expr(sh, tables, table_by_lower, table_pks, scope, out)?;
                }
            }
            SqlExpr::TextCheck { col, .. } | SqlExpr::TextFn { arg: col, .. } => {
                walk_expr(col, tables, table_by_lower, table_pks, scope, out)?;
            }
            SqlExpr::Col { .. } | SqlExpr::Param(_) | SqlExpr::Lit(_) => {}
        }
        Ok(())
    }

    fn walk_pair(
        a: &SqlExpr,
        b: &SqlExpr,
        tables: &[ResolvedTable],
        table_pks: &[Vec<usize>],
        scope: &ParamScope,
        out: &mut Vec<(String, ParamKind)>,
    ) -> Result<(), String> {
        if let (SqlExpr::Col { qual, name }, SqlExpr::Param(pname)) = (a, b)
            && let Some((ti, ci)) = resolve_col_ti_ci(tables, scope, qual, name)
        {
            record_param(out, pname, col_param_kind(tables, table_pks, ti, ci))?;
        } else if let (SqlExpr::Param(pname), SqlExpr::Col { qual, name }) = (a, b)
            && let Some((ti, ci)) = resolve_col_ti_ci(tables, scope, qual, name)
        {
            record_param(out, pname, col_param_kind(tables, table_pks, ti, ci))?;
        }
        Ok(())
    }

    fn walk_from(
        from: &[SqlFromItem],
        tables: &[ResolvedTable],
        table_by_lower: &BTreeMap<String, usize>,
        table_pks: &[Vec<usize>],
        outer: &ParamScope,
        out: &mut Vec<(String, ParamKind)>,
    ) -> Result<ParamScope, String> {
        let mut quals = outer.quals.clone();
        let mut derived = outer.derived.clone();
        let mut first_ti: Option<usize> = None;
        let mut first_derived: Option<String> = None;
        for item in from {
            match &item.source {
                SqlFromSource::Table(tname) => {
                    let low = tname.to_ascii_lowercase();
                    if let Some(&ti) = table_by_lower.get(&low) {
                        if first_ti.is_none() {
                            first_ti = Some(ti);
                        }
                        quals.insert(low, ti);
                        if let Some(a) = &item.alias {
                            quals.insert(a.to_ascii_lowercase(), ti);
                        }
                    }
                }
                SqlFromSource::Subquery { select, cols } => {
                    let outer_so_far = ParamScope {
                        quals: quals.clone(),
                        derived: derived.clone(),
                        default_ti: None,
                        default_derived: None,
                    };
                    let inner_scope = walk_select(
                        select,
                        tables,
                        table_by_lower,
                        table_pks,
                        &outer_so_far,
                        out,
                    )?;
                    let outer_alias = item
                        .alias
                        .as_deref()
                        .unwrap_or("__derived")
                        .to_ascii_lowercase();
                    if first_derived.is_none() {
                        first_derived = Some(outer_alias.clone());
                    }
                    for (e, alias) in cols {
                        if let SqlExpr::Col { qual, name } = e
                            && let Some(tc) = resolve_col_ti_ci(tables, &inner_scope, qual, name)
                        {
                            derived.insert((outer_alias.clone(), alias.to_ascii_lowercase()), tc);
                        }
                    }
                }
            }
        }
        let default_ti = if from.len() == 1 { first_ti } else { None };
        let default_derived = if from.len() == 1 && default_ti.is_none() {
            first_derived
        } else {
            None
        };
        let scope = ParamScope {
            quals,
            derived,
            default_ti,
            default_derived,
        };
        for item in from {
            if let Some(on) = &item.on {
                walk_expr(on, tables, table_by_lower, table_pks, &scope, out)?;
            }
        }
        Ok(scope)
    }

    fn walk_select(
        sel: &SqlSelect,
        tables: &[ResolvedTable],
        table_by_lower: &BTreeMap<String, usize>,
        table_pks: &[Vec<usize>],
        outer: &ParamScope,
        out: &mut Vec<(String, ParamKind)>,
    ) -> Result<ParamScope, String> {
        let scope = walk_from(&sel.from, tables, table_by_lower, table_pks, outer, out)?;
        if let Some(f) = &sel.filter {
            walk_expr(f, tables, table_by_lower, table_pks, &scope, out)?;
        }
        Ok(scope)
    }

    match q {
        SqlViewQuery::Select(vs) => {
            let empty = ParamScope::default();
            let scope = walk_from(&vs.from, tables, table_by_lower, table_pks, &empty, out)?;
            if let Some(f) = &vs.filter {
                walk_expr(f, tables, table_by_lower, table_pks, &scope, out)?;
            }
            if let SqlViewProj::Exprs(exprs) = &vs.proj {
                for (e, _) in exprs {
                    walk_expr(e, tables, table_by_lower, table_pks, &scope, out)?;
                }
            }
            Ok(())
        }
        SqlViewQuery::SetOp { lhs, rhs, .. } => {
            infer_view_params(lhs, tables, table_by_lower, table_pks, out)?;
            infer_view_params(rhs, tables, table_by_lower, table_pks, out)
        }
    }
}

/// Collected monotone date-map and date-shift helpers for `strftime` (N30, B48).
#[derive(Default)]
struct DateFnSpec {
    date_ord_gid: Option<usize>,
    format: Option<String>,
    maps: BTreeSet<String>,
    shifts: BTreeMap<String, (Option<i64>, String)>,
    ord_shifts: BTreeMap<String, (usize, i64)>,
}

impl DateFnSpec {
    fn merge_from_ctx(&mut self, ctx: &EmitCtx<'_>) {
        if self.format.is_none() {
            self.format = ctx.date_format.clone();
        }
        self.maps.extend(ctx.date_maps.iter().cloned());
        for (k, v) in &ctx.date_shifts {
            self.shifts.entry(k.clone()).or_insert_with(|| v.clone());
        }
        for (k, v) in &ctx.ord_shifts {
            self.ord_shifts.entry(k.clone()).or_insert(*v);
        }
    }
}

/// Extracts `(col_expr, signed_delta)` from `SqlExpr::Add` when it consists of
/// one column expression plus one or more integer literals (B61).
fn extract_col_plus_const(e: &SqlExpr) -> Option<(&SqlExpr, i64)> {
    let SqlExpr::Add(terms) = e else {
        return None;
    };
    let mut col: Option<&SqlExpr> = None;
    let mut delta: i64 = 0;
    let mut has_lit = false;
    for t in terms {
        match t {
            SqlExpr::Lit(SqlLit::Num(n)) => {
                delta = delta.checked_add(*n)?;
                has_lit = true;
            }
            SqlExpr::Col { .. } if col.is_none() => {
                col = Some(t);
            }
            _ => return None,
        }
    }
    if has_lit {
        col.map(|c| (c, delta))
    } else {
        None
    }
}

/// Emits `one sig SqlOrdFn` and its monotonicity fact when an ordered column is
/// shifted by a constant integer offset (`col + N` / `col - N`, B61).
fn emit_ord_fn_block(spec: &DateFnSpec, ordered: &[OrderedGroup]) -> Option<String> {
    if spec.ord_shifts.is_empty() {
        return None;
    }
    let mut fields = Vec::new();
    let mut rules = Vec::new();
    for (field, &(gid, delta)) in &spec.ord_shifts {
        let osig = &ordered[gid].sig_name;
        let oalias = &ordered[gid].alias;
        fields.push(format!("  {field}: {osig} -> one {osig}"));
        if delta > 0 {
            rules.push(format!(
                "  all d: {osig} | d in {oalias}/prevs[d.(SqlOrdFn.{field})] or d.(SqlOrdFn.{field}) = {oalias}/last"
            ));
        } else {
            rules.push(format!(
                "  all d: {osig} | d.(SqlOrdFn.{field}) in {oalias}/prevs[d] or d.(SqlOrdFn.{field}) = {oalias}/first"
            ));
        }
        rules.push(format!(
            "  all a, b: {osig} | a in {oalias}/prevs[b] implies \
             (a.(SqlOrdFn.{field}) = b.(SqlOrdFn.{field}) or \
              a.(SqlOrdFn.{field}) in {oalias}/prevs[b.(SqlOrdFn.{field})])"
        ));
    }
    Some(format!(
        "one sig SqlOrdFn {{\n{}\n}}\nfact SqlOrdFn_monotone {{\n{}\n}}\n",
        fields.join(",\n"),
        rules.join("\n")
    ))
}

/// Emits `one sig SqlDateFn` and its monotonicity fact when `strftime` is used (N30).
fn emit_date_fn_block(spec: &DateFnSpec, ordered: &[OrderedGroup]) -> Option<String> {
    let date_gid = spec.date_ord_gid?;
    if spec.maps.is_empty() && spec.shifts.is_empty() {
        return None;
    }
    let dsig = &ordered[date_gid].sig_name;
    let dalias = &ordered[date_gid].alias;
    let mut fields = Vec::new();
    let mut rules = Vec::new();

    for src in &spec.maps {
        fields.push(format!("  to_date_{src}: {src} -> one {dsig}"));
        if src == "Int" {
            // Adjacent-step monotonicity over Int is equivalent to pairwise
            // monotonicity by transitivity of `<=`, with O(|Int|) instead of
            // O(|Int|^2) clauses (W25).
            rules.push(format!(
                "  all a: Int | int[a] < int[plus[int[a], 1]] implies \
                 (a.(SqlDateFn.to_date_Int) = (plus[int[a], 1]).(SqlDateFn.to_date_Int) or \
                  a.(SqlDateFn.to_date_Int) in {dalias}/prevs[(plus[int[a], 1]).(SqlDateFn.to_date_Int)])"
            ));
        } else if let Some(src_og) = ordered.iter().find(|og| &og.sig_name == src) {
            let salias = &src_og.alias;
            rules.push(format!(
                "  all a, b: {src} | a in {salias}/prevs[b] implies \
                 (a.(SqlDateFn.to_date_{src}) = b.(SqlDateFn.to_date_{src}) or \
                  a.(SqlDateFn.to_date_{src}) in {dalias}/prevs[b.(SqlDateFn.to_date_{src})])"
            ));
        }
    }

    for sh in spec.shifts.keys() {
        if sh == "pos" || sh.starts_with("pos_") {
            fields.push(format!("  add_{sh}: {dsig} -> one {dsig}"));
            rules.push(format!(
                "  all d: {dsig} | d in {dalias}/prevs[d.(SqlDateFn.add_{sh})] or d.(SqlDateFn.add_{sh}) = {dalias}/last"
            ));
            rules.push(format!(
                "  all a, b: {dsig} | a in {dalias}/prevs[b] implies \
                 (a.(SqlDateFn.add_{sh}) = b.(SqlDateFn.add_{sh}) or \
                  a.(SqlDateFn.add_{sh}) in {dalias}/prevs[b.(SqlDateFn.add_{sh})])"
            ));
        } else if sh == "neg" || sh.starts_with("neg_") {
            fields.push(format!("  add_{sh}: {dsig} -> one {dsig}"));
            rules.push(format!(
                "  all d: {dsig} | d.(SqlDateFn.add_{sh}) in {dalias}/prevs[d] or d.(SqlDateFn.add_{sh}) = {dalias}/first"
            ));
            rules.push(format!(
                "  all a, b: {dsig} | a in {dalias}/prevs[b] implies \
                 (a.(SqlDateFn.add_{sh}) = b.(SqlDateFn.add_{sh}) or \
                  a.(SqlDateFn.add_{sh}) in {dalias}/prevs[b.(SqlDateFn.add_{sh})])"
            ));
        } else if sh == "Int" {
            fields.push(format!("  add_Int: {dsig} -> Int -> one {dsig}"));
            rules.push(format!(
                "  all d: {dsig}, n: Int | int[n] = 0 implies n.(d.(SqlDateFn.add_Int)) = d"
            ));
            rules.push(format!(
                "  all d: {dsig}, n: Int | int[n] > 0 implies \
                 (d in {dalias}/prevs[n.(d.(SqlDateFn.add_Int))] or n.(d.(SqlDateFn.add_Int)) = {dalias}/last)"
            ));
            rules.push(format!(
                "  all a, b: {dsig}, n: Int | a in {dalias}/prevs[b] implies \
                 (n.(a.(SqlDateFn.add_Int)) = n.(b.(SqlDateFn.add_Int)) or \
                  n.(a.(SqlDateFn.add_Int)) in {dalias}/prevs[n.(b.(SqlDateFn.add_Int))])"
            ));
            // Adjacent-step monotonicity in `n` is equivalent to pairwise
            // monotonicity by transitivity of `<=`, cutting O(|Int|^2) to O(|Int|) (W25).
            rules.push(format!(
                "  all d: {dsig}, n: Int | int[n] < int[plus[int[n], 1]] implies \
                 (n.(d.(SqlDateFn.add_Int)) = (plus[int[n], 1]).(d.(SqlDateFn.add_Int)) or \
                  n.(d.(SqlDateFn.add_Int)) in {dalias}/prevs[(plus[int[n], 1]).(d.(SqlDateFn.add_Int))])"
            ));
        } else if let Some(sh_og) = ordered.iter().find(|og| &og.sig_name == sh) {
            let salias = &sh_og.alias;
            fields.push(format!("  add_{sh}: {dsig} -> {sh} -> one {dsig}"));
            rules.push(format!(
                "  all d: {dsig}, n: {sh} | d in {dalias}/prevs[n.(d.(SqlDateFn.add_{sh}))] or n.(d.(SqlDateFn.add_{sh})) = {dalias}/last"
            ));
            rules.push(format!(
                "  all a, b: {dsig}, n: {sh} | a in {dalias}/prevs[b] implies \
                 (n.(a.(SqlDateFn.add_{sh})) = n.(b.(SqlDateFn.add_{sh})) or \
                  n.(a.(SqlDateFn.add_{sh})) in {dalias}/prevs[n.(b.(SqlDateFn.add_{sh}))])"
            ));
            rules.push(format!(
                "  all d: {dsig}, n1, n2: {sh} | n1 in {salias}/prevs[n2] implies \
                 (n1.(d.(SqlDateFn.add_{sh})) = n2.(d.(SqlDateFn.add_{sh})) or \
                  n1.(d.(SqlDateFn.add_{sh})) in {dalias}/prevs[n2.(d.(SqlDateFn.add_{sh}))])"
            ));
        }
    }

    let mut s = format!("one sig SqlDateFn {{\n{}\n}}\n", fields.join(",\n"));
    if !rules.is_empty() {
        s.push_str(&format!(
            "fact SqlDateFn_monotone {{\n{}\n}}\n",
            rules.join("\n")
        ));
    }
    Some(s)
}

/// Translates a `CREATE VIEW` / named `SELECT` query into `(col_types, alloy_expr)` (N22, B44).
#[allow(clippy::too_many_arguments)]
fn emit_view_query(
    q: &SqlViewQuery,
    tables: &[ResolvedTable],
    table_by_lower: &BTreeMap<String, usize>,
    table_pks: &[Vec<usize>],
    ordered: &[OrderedGroup],
    text_check_sigs: &BTreeMap<(String, SqlTextCheckKind), String>,
    params: &BTreeMap<String, (String, ParamKind)>,
    date_fn: &mut DateFnSpec,
    all_int_lits: &mut Vec<i64>,
) -> Result<(Vec<String>, String), String> {
    match q {
        SqlViewQuery::Select(vs) => {
            let dummy = SqlSelect {
                proj: SqlSelectProj::Any,
                from: vs.from.clone(),
                filter: vs.filter.clone(),
                order_by: None,
                limit: None,
            };
            let mut root_ctx = EmitCtx {
                tables,
                table_by_lower,
                ordered,
                date_ord_gid: date_fn.date_ord_gid,
                date_format: None,
                date_maps: BTreeSet::new(),
                date_shifts: BTreeMap::new(),
                ord_shifts: BTreeMap::new(),
                quals: BTreeMap::new(),
                default: None,
                default_derived_alias: None,
                derived_cols: BTreeMap::new(),
                params: params.clone(),
                allow_exists: true,
                subquery_primed: false,
                sub_counter: 0,
                int_lits: Vec::new(),
                text_check_sigs,
            };
            let (decls, mut cond, mut sub_ctx) = root_ctx.build_select_scope(&dummy)?;
            all_int_lits.extend(root_ctx.int_lits.iter().copied());
            all_int_lits.append(&mut sub_ctx.int_lits);
            date_fn.merge_from_ctx(&root_ctx);
            date_fn.merge_from_ctx(&sub_ctx);

            match &vs.proj {
                SqlViewProj::Star(qual) => {
                    let binding = match qual {
                        Some(qname) => sub_ctx
                            .quals
                            .get(&qname.to_ascii_lowercase())
                            .cloned()
                            .ok_or_else(|| format!("SELECT {qname}.* names unknown table alias"))?,
                        None => sub_ctx.default.clone().ok_or_else(|| {
                            "SELECT * in multi-table view must qualify alias.* or list columns"
                                .to_string()
                        })?,
                    };
                    let t = &tables[binding.table_idx];
                    let row_var = binding.row_var.as_deref().unwrap_or("q1");
                    let body = if decls.len() == 1 {
                        if cond == AlloyF::True {
                            t.alloy_name.clone()
                        } else {
                            format!("{{ {} | {} }}", decls[0], cond.render())
                        }
                    } else {
                        let eq = AlloyF::atom(format!("v0 = {row_var}"), None);
                        let full = cond.and(eq);
                        format!(
                            "{{ v0: {} | some {} | {} }}",
                            t.row_sig_name,
                            decls.join(", "),
                            full.render()
                        )
                    };
                    Ok((vec![t.row_sig_name.clone()], body))
                }
                SqlViewProj::Exprs(exprs) => {
                    let mut col_types = Vec::with_capacity(exprs.len());
                    let mut proj_vals: Vec<(String, AlloyF)> = Vec::with_capacity(exprs.len());
                    let mut single_pk_var: Option<String> = None;

                    for (raw_e, _) in exprs {
                        // B55: unwrap derived-table / expanded-view column aliases before projecting.
                        let mut resolved_e = raw_e.clone();
                        for _ in 0..16 {
                            if let SqlExpr::Col { qual, name } = &resolved_e
                                && let Some(d) = sub_ctx.lookup_derived(qual, name)
                            {
                                resolved_e = d;
                            } else {
                                break;
                            }
                        }
                        match &resolved_e {
                            SqlExpr::Col { qual, name } => {
                                let cr = sub_ctx.resolve_col(qual, name)?;
                                let ti = cr.binding.table_idx;
                                let ci = cr.col_idx;
                                let t = &tables[ti];
                                let col = &t.columns[ci];
                                // Single-column PK projects as the row atom (`T_row`) so it
                                // matches foreign keys (`Ref -> T_row`) cleanly across UNIONs
                                // and allows promises to inspect fields directly on view rows.
                                let is_single_pk =
                                    table_pks[ti].len() == 1 && table_pks[ti][0] == ci;
                                if is_single_pk {
                                    let rv = cr
                                        .binding
                                        .row_var
                                        .clone()
                                        .unwrap_or_else(|| "q1".to_string());
                                    if exprs.len() == 1 && decls.len() == 1 {
                                        single_pk_var = Some(rv.clone());
                                    }
                                    col_types.push(t.row_sig_name.clone());
                                    proj_vals.push((rv, AlloyF::True));
                                } else {
                                    let ty = alloy_domain_of_col(tables, ordered, &col.kind);
                                    let acc = cr.binding.col_access(tables, ci);
                                    let nn = cr.binding.col_nonnull(tables, ci);
                                    col_types.push(ty);
                                    proj_vals.push((acc, nn));
                                }
                            }
                            SqlExpr::Lit(SqlLit::Num(n)) => {
                                all_int_lits.push(*n);
                                col_types.push("Int".to_string());
                                proj_vals.push((format!("Int[{n}]"), AlloyF::True));
                            }
                            SqlExpr::Lit(SqlLit::Bool(b)) => {
                                col_types.push("SqlBool".to_string());
                                proj_vals.push((
                                    if *b { "SqlTrue" } else { "SqlFalse" }.to_string(),
                                    AlloyF::True,
                                ));
                            }
                            _ => {
                                return Err(
                                    "view projection supports columns, *, and integer/boolean literals"
                                        .to_string(),
                                );
                            }
                        }
                    }

                    if let Some(rv) = single_pk_var
                        && decls.len() == 1
                        && decls[0].starts_with(&format!("{rv}: "))
                    {
                        let tname = decls[0].split(": ").nth(1).unwrap_or("");
                        let body = if cond == AlloyF::True {
                            tname.to_string()
                        } else {
                            format!("{{ {} | {} }}", decls[0], cond.render())
                        };
                        return Ok((col_types, body));
                    }

                    let mut out_decls = Vec::with_capacity(col_types.len());
                    for (i, (ty, (val_expr, nn))) in col_types.iter().zip(proj_vals).enumerate() {
                        let vname = format!("v{i}");
                        out_decls.push(format!("{vname}: {ty}"));
                        cond = cond
                            .and(nn)
                            .and(AlloyF::atom(format!("{vname} = {val_expr}"), None));
                    }
                    let body = format!(
                        "{{ {} | some {} | {} }}",
                        out_decls.join(", "),
                        decls.join(", "),
                        cond.render()
                    );
                    Ok((col_types, body))
                }
            }
        }
        SqlViewQuery::SetOp { op, lhs, rhs } => {
            let (ltys, lbody) = emit_view_query(
                lhs,
                tables,
                table_by_lower,
                table_pks,
                ordered,
                text_check_sigs,
                params,
                date_fn,
                all_int_lits,
            )?;
            let (rtys, rbody) = emit_view_query(
                rhs,
                tables,
                table_by_lower,
                table_pks,
                ordered,
                text_check_sigs,
                params,
                date_fn,
                all_int_lits,
            )?;
            if ltys != rtys {
                return Err(format!(
                    "set operation branches return incompatible column types ({} vs {})",
                    ltys.join(" -> "),
                    rtys.join(" -> ")
                ));
            }
            let sym = match op {
                SqlSetOp::Union => "+",
                SqlSetOp::Intersect => "&",
                SqlSetOp::Except => "-",
            };
            Ok((ltys, format!("({lbody}) {sym} ({rbody})")))
        }
    }
}

fn expr_to_trigger_value(e: &SqlExpr) -> Option<SqlTriggerValue> {
    match e {
        SqlExpr::Col { qual, name } => {
            let low = name.to_ascii_lowercase();
            match qual.as_deref().map(str::to_ascii_lowercase).as_deref() {
                Some("old") => Some(SqlTriggerValue::OldCol(low)),
                _ => Some(SqlTriggerValue::NewCol(low)),
            }
        }
        SqlExpr::Lit(SqlLit::Num(n)) => Some(SqlTriggerValue::Int(*n)),
        SqlExpr::Lit(SqlLit::Str(s)) => Some(SqlTriggerValue::Str(s.clone())),
        SqlExpr::Lit(SqlLit::Bool(b)) => Some(SqlTriggerValue::Bool(*b)),
        SqlExpr::Lit(SqlLit::Null) => Some(SqlTriggerValue::Null),
        _ => None,
    }
}

fn expr_to_trigger_when(e: &SqlExpr, default_always: bool) -> SqlTriggerWhen {
    let fallback = if default_always {
        SqlTriggerWhen::Always
    } else {
        SqlTriggerWhen::Unknown
    };
    match e {
        SqlExpr::And(a, b) => {
            let mut parts = Vec::new();
            for sub in [a.as_ref(), b.as_ref()] {
                match expr_to_trigger_when(sub, default_always) {
                    SqlTriggerWhen::Always => {}
                    SqlTriggerWhen::Unknown => return fallback,
                    SqlTriggerWhen::And(more) => parts.extend(more),
                    other => parts.push(other),
                }
            }
            if parts.is_empty() {
                SqlTriggerWhen::Always
            } else {
                SqlTriggerWhen::And(parts)
            }
        }
        SqlExpr::Or(a, b) => {
            let mut parts = Vec::new();
            for sub in [a.as_ref(), b.as_ref()] {
                match expr_to_trigger_when(sub, default_always) {
                    SqlTriggerWhen::Unknown => return fallback,
                    SqlTriggerWhen::Or(more) => parts.extend(more),
                    other => parts.push(other),
                }
            }
            if parts.is_empty() {
                fallback
            } else {
                SqlTriggerWhen::Or(parts)
            }
        }
        SqlExpr::Not(inner) => match expr_to_trigger_when(inner, default_always) {
            SqlTriggerWhen::Unknown => fallback,
            other => SqlTriggerWhen::Not(Box::new(other)),
        },
        SqlExpr::Cmp(a, op, b) => {
            if (op == "!=" || op == "<>")
                && let (SqlExpr::Col { qual: qa, name: na }, SqlExpr::Col { qual: qb, name: nb }) =
                    (a.as_ref(), b.as_ref())
                && na.eq_ignore_ascii_case(nb)
            {
                let qal = qa.as_deref().map(str::to_ascii_lowercase);
                let qbl = qb.as_deref().map(str::to_ascii_lowercase);
                if (qal.as_deref() == Some("new") && qbl.as_deref() == Some("old"))
                    || (qal.as_deref() == Some("old") && qbl.as_deref() == Some("new"))
                {
                    return SqlTriggerWhen::NewNeqOld(na.to_ascii_lowercase());
                }
            }
            if let (Some(lhs), Some(rhs)) = (expr_to_trigger_value(a), expr_to_trigger_value(b)) {
                return SqlTriggerWhen::Cmp {
                    lhs,
                    op: op.clone(),
                    rhs,
                };
            }
            fallback
        }
        SqlExpr::Is(a, b, is_pos) => {
            // B58: `SqlExpr::Is(_, _, is_pos)` has `is_pos = true` for `IS` and
            // `false` for `IS NOT`.
            let negated = !*is_pos;
            if negated
                && let (SqlExpr::Col { qual: qa, name: na }, SqlExpr::Col { qual: qb, name: nb }) =
                    (a.as_ref(), b.as_ref())
                && na.eq_ignore_ascii_case(nb)
            {
                let qal = qa.as_deref().map(str::to_ascii_lowercase);
                let qbl = qb.as_deref().map(str::to_ascii_lowercase);
                if (qal.as_deref() == Some("new") && qbl.as_deref() == Some("old"))
                    || (qal.as_deref() == Some("old") && qbl.as_deref() == Some("new"))
                {
                    return SqlTriggerWhen::NewNeqOld(na.to_ascii_lowercase());
                }
            }
            if let (Some(lhs), Some(rhs)) = (expr_to_trigger_value(a), expr_to_trigger_value(b)) {
                return SqlTriggerWhen::Cmp {
                    lhs,
                    op: if negated {
                        "IS NOT".to_string()
                    } else {
                        "IS".to_string()
                    },
                    rhs,
                };
            }
            fallback
        }
        SqlExpr::IsNull(a, is_null) => {
            // B58: `SqlExpr::IsNull(_, is_null)` has `is_null = true` for
            // `IS NULL` and `false` for `IS NOT NULL`.
            if let SqlExpr::Col { qual, name } = a.as_ref() {
                let qlow = qual.as_deref().map(str::to_ascii_lowercase);
                let cname = name.to_ascii_lowercase();
                if qlow.as_deref() == Some("old") {
                    return if *is_null {
                        SqlTriggerWhen::OldIsNull(cname)
                    } else {
                        SqlTriggerWhen::OldIsNotNull(cname)
                    };
                }
                return if *is_null {
                    SqlTriggerWhen::NewIsNull(cname)
                } else {
                    SqlTriggerWhen::NewIsNotNull(cname)
                };
            }
            fallback
        }
        SqlExpr::Lit(SqlLit::Bool(true)) => SqlTriggerWhen::Always,
        _ => fallback,
    }
}

/// Summary of table and trigger differences between two SQL schemas sharing
/// the same table set (B25, B49).
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct SqlDiffPlan {
    /// Tables whose DDL, unique indexes, triggers, or referenced views differ.
    pub changed_tables: Vec<String>,
    /// True if any changed rule involves `DELETE` triggers or `ON DELETE` FKs.
    pub needs_referencing: bool,
    /// `(trigger_name, step_pred_name)` for every trigger that changed, was
    /// added, or was removed (for example `("note_fit", "insert_note")`).
    pub changed_trigger_steps: Vec<(String, String)>,
}

/// Identifies tables whose DDL, unique indexes, or triggers differ between two
/// SQL schemas sharing the same table set (B25).
///
/// Returns `Ok(None)` when the two schemas declare different sets of tables
/// (so `diff` falls through and reports `model.diff_mismatch`), or
/// `Ok(Some((changed_tables, needs_referencing)))` where `needs_referencing`
/// is true if any changed rule involves `DELETE` triggers or `ON DELETE`
/// foreign-key actions.
pub fn changed_sql_tables(
    old_file: &str,
    old_sql: &str,
    new_file: &str,
    new_sql: &str,
) -> Result<Option<(Vec<String>, bool)>, Vec<Error>> {
    Ok(diff_sql_plan(old_file, old_sql, new_file, new_sql)?
        .map(|p| (p.changed_tables, p.needs_referencing)))
}

/// Like [`changed_sql_tables`], also returning the names and step predicates
/// of every trigger that changed, was added, or was removed so `diff` can
/// verify reachability instead of claiming `equivalent` on an unreached rule (B49).
pub fn diff_sql_plan(
    old_file: &str,
    old_sql: &str,
    new_file: &str,
    new_sql: &str,
) -> Result<Option<SqlDiffPlan>, Vec<Error>> {
    fn parse_schema(file: &str, sql: &str) -> Result<(ParsedSchema, Vec<SqlSkipped>), Vec<Error>> {
        let toks = lex(file, sql).map_err(|e| vec![e])?;
        let mut parser = Parser {
            file,
            src: sql,
            toks,
            pos: 0,
            furthest_pos: 0,
            temporal: true,
            anon_param_counter: 0,
            enum_types: BTreeMap::new(),
            domain_types: BTreeMap::new(),
            top_skipped: Vec::new(),
            top_ignored: Vec::new(),
            static_triggers: Vec::new(),
            height: 0,
            too_tall: false,
        };
        let schema = parser.parse_all().map_err(|e| vec![e])?;
        Ok((schema, parser.top_skipped))
    }
    fn norm(s: &str) -> String {
        s.split_whitespace().collect::<Vec<_>>().join(" ")
    }
    fn table_sig(
        t: &ParsedTable,
        indexes: &[ParsedUniqueIndex],
        triggers: &[ParsedTrigger],
    ) -> (String, String) {
        let mut s = String::new();
        let mut del = String::new();
        for c in &t.columns {
            let fk = c
                .inline_fk
                .as_ref()
                .map(|f| format!("{:?}:{}:{}", f.on_delete, f.target_table, norm(&f.sql)))
                .unwrap_or_default();
            let _ = writeln!(
                s,
                "col:{}:{:?}:{}:{}:{}:{}",
                c.name.to_ascii_lowercase(),
                c.base,
                c.not_null,
                c.unique,
                c.primary_key,
                fk
            );
            if let Some(f) = &c.inline_fk {
                let _ = writeln!(del, "fk:{}:{:?}", c.name.to_ascii_lowercase(), f.on_delete);
            }
        }
        let _ = writeln!(s, "pks:{:?}", t.pks);
        let _ = writeln!(s, "uniques:{:?}", t.uniques);
        for f in &t.fks {
            let _ = writeln!(s, "fk:{:?}:{}", f.on_delete, norm(&f.sql));
            let _ = writeln!(del, "tfk:{:?}:{:?}", f.cols, f.on_delete);
        }
        let mut chks: Vec<String> = t.checks.iter().map(|c| norm(&c.sql)).collect();
        chks.sort();
        for c in chks {
            let _ = writeln!(s, "chk:{c}");
        }
        let mut sk: Vec<String> = t.skipped.iter().map(|x| norm(&x.sql)).collect();
        sk.sort();
        for x in sk {
            let _ = writeln!(s, "sk:{x}");
        }
        let tlow = t.name.to_ascii_lowercase();
        let mut idxs: Vec<String> = indexes
            .iter()
            .filter(|i| i.table.to_ascii_lowercase() == tlow)
            .map(|i| norm(&i.sql))
            .collect();
        idxs.sort();
        for i in idxs {
            let _ = writeln!(s, "idx:{i}");
        }
        let mut trs: Vec<String> = triggers
            .iter()
            .filter(|tr| tr.table.to_ascii_lowercase() == tlow)
            .map(|tr| norm(&tr.sql))
            .collect();
        trs.sort();
        for tr in trs {
            let _ = writeln!(s, "tr:{tr}");
        }
        let mut del_trs: Vec<String> = triggers
            .iter()
            .filter(|tr| {
                tr.table.to_ascii_lowercase() == tlow && matches!(tr.event, TriggerEvent::Delete)
            })
            .map(|tr| norm(&tr.sql))
            .collect();
        del_trs.sort();
        for tr in del_trs {
            let _ = writeln!(del, "dtr:{tr}");
        }
        (s, del)
    }

    let (mut old_s, old_top_skipped) = parse_schema(old_file, old_sql)?;
    let (mut new_s, new_top_skipped) = parse_schema(new_file, new_sql)?;
    // B55: record unexpanded trigger references before view expansion so
    // editing a view also flags every trigger that selects from that view.
    let trigger_raw_refs = |tr: &ParsedTrigger| {
        let mut refs = BTreeSet::new();
        if let Some(w) = &tr.when {
            w.collect_referenced_tables(&mut refs);
        }
        refs
    };
    let old_tr_raw_refs: BTreeMap<(String, String), BTreeSet<String>> = old_s
        .triggers
        .iter()
        .map(|tr| {
            (
                (tr.name.to_ascii_lowercase(), tr.table.to_ascii_lowercase()),
                trigger_raw_refs(tr),
            )
        })
        .collect();
    let new_tr_raw_refs: BTreeMap<(String, String), BTreeSet<String>> = new_s
        .triggers
        .iter()
        .map(|tr| {
            (
                (tr.name.to_ascii_lowercase(), tr.table.to_ascii_lowercase()),
                trigger_raw_refs(tr),
            )
        })
        .collect();
    let old_view_raw_refs: BTreeMap<String, BTreeSet<String>> = old_s
        .views
        .iter()
        .map(|v| {
            let mut refs = BTreeSet::new();
            v.query.collect_referenced_tables(&mut refs);
            (v.name.to_ascii_lowercase(), refs)
        })
        .collect();
    let new_view_raw_refs: BTreeMap<String, BTreeSet<String>> = new_s
        .views
        .iter()
        .map(|v| {
            let mut refs = BTreeSet::new();
            v.query.collect_referenced_tables(&mut refs);
            (v.name.to_ascii_lowercase(), refs)
        })
        .collect();
    expand_views_in_schema(&old_s.tables, &mut old_s.triggers, &mut old_s.views);
    expand_views_in_schema(&new_s.tables, &mut new_s.triggers, &mut new_s.views);
    let old_names: BTreeSet<String> = old_s
        .tables
        .iter()
        .map(|t| t.name.to_ascii_lowercase())
        .collect();
    let new_names: BTreeSet<String> = new_s
        .tables
        .iter()
        .map(|t| t.name.to_ascii_lowercase())
        .collect();
    if old_names != new_names || old_names.is_empty() {
        return Ok(None);
    }
    let mut old_top: Vec<String> = old_top_skipped.iter().map(|x| norm(&x.sql)).collect();
    let mut new_top: Vec<String> = new_top_skipped.iter().map(|x| norm(&x.sql)).collect();
    old_top.sort();
    new_top.sort();
    if old_top != new_top {
        return Ok(None);
    }
    let old_map: BTreeMap<String, (String, String)> = old_s
        .tables
        .iter()
        .map(|t| {
            (
                t.name.to_ascii_lowercase(),
                table_sig(t, &old_s.unique_indexes, &old_s.triggers),
            )
        })
        .collect();
    let mut changed = Vec::new();
    let mut needs_referencing = false;
    for t in &new_s.tables {
        let low = t.name.to_ascii_lowercase();
        let new_sig = table_sig(t, &new_s.unique_indexes, &new_s.triggers);
        if let Some(old_sig) = old_map.get(&low)
            && old_sig.0 != new_sig.0
        {
            changed.push(t.name.clone());
            if old_sig.1 != new_sig.1 {
                needs_referencing = true;
            }
        }
    }
    // N22: if any CREATE VIEW changed, was added, or was removed, include all
    // tables referenced by that view in the diff slice.
    let old_views: BTreeMap<String, (&ParsedView, String)> = old_s
        .views
        .iter()
        .map(|v| (v.name.to_ascii_lowercase(), (v, norm(&v.sql))))
        .collect();
    let new_views: BTreeMap<String, (&ParsedView, String)> = new_s
        .views
        .iter()
        .map(|v| (v.name.to_ascii_lowercase(), (v, norm(&v.sql))))
        .collect();
    let mut view_ref_tables = BTreeSet::new();
    let mut changed_view_names = BTreeSet::new();
    for (k, (ov, osql)) in &old_views {
        if new_views.get(k).is_none_or(|(_, nsql)| nsql != osql) {
            changed_view_names.insert(k.clone());
            ov.query.collect_referenced_tables(&mut view_ref_tables);
        }
    }
    for (k, (nv, nsql)) in &new_views {
        if old_views.get(k).is_none_or(|(_, osql)| osql != nsql) {
            changed_view_names.insert(k.clone());
            nv.query.collect_referenced_tables(&mut view_ref_tables);
        }
    }
    // B55: close `changed_view_names` transitively over view-over-view chains,
    // then include every trigger's table if that trigger selects from a changed view.
    if !changed_view_names.is_empty() {
        loop {
            let before = changed_view_names.len();
            for (vname, refs) in old_view_raw_refs.iter().chain(new_view_raw_refs.iter()) {
                if refs.iter().any(|x| changed_view_names.contains(x)) {
                    changed_view_names.insert(vname.clone());
                }
            }
            if changed_view_names.len() == before {
                break;
            }
        }
        for tr in old_s.triggers.iter().chain(new_s.triggers.iter()) {
            let key = (tr.name.to_ascii_lowercase(), tr.table.to_ascii_lowercase());
            let refs_changed = old_tr_raw_refs
                .get(&key)
                .is_some_and(|r| r.iter().any(|x| changed_view_names.contains(x)))
                || new_tr_raw_refs
                    .get(&key)
                    .is_some_and(|r| r.iter().any(|x| changed_view_names.contains(x)));
            if refs_changed {
                view_ref_tables.insert(tr.table.to_ascii_lowercase());
            }
        }
    }
    for vt in view_ref_tables {
        if let Some(t) = new_s
            .tables
            .iter()
            .find(|t| t.name.eq_ignore_ascii_case(&vt))
            && !changed.iter().any(|c| c.eq_ignore_ascii_case(&t.name))
        {
            changed.push(t.name.clone());
        }
    }
    // B49: record every trigger that changed, was added, or was removed along
    // with the Alloy step predicate name (`insert_T` / `update_T` / `delete_T`)
    // so `diff` can verify the changed rule was actually reached.
    let step_for_trigger = |tr: &ParsedTrigger| {
        let ev = match tr.event {
            TriggerEvent::Insert => "insert",
            TriggerEvent::Update { .. } => "update",
            TriggerEvent::Delete => "delete",
        };
        format!("{ev}_{}", sanitize_ident(&tr.table))
    };
    let old_tr_map: BTreeMap<(String, String), String> = old_s
        .triggers
        .iter()
        .map(|tr| {
            (
                (tr.name.to_ascii_lowercase(), tr.table.to_ascii_lowercase()),
                norm(&tr.sql),
            )
        })
        .collect();
    let new_tr_map: BTreeMap<(String, String), String> = new_s
        .triggers
        .iter()
        .map(|tr| {
            (
                (tr.name.to_ascii_lowercase(), tr.table.to_ascii_lowercase()),
                norm(&tr.sql),
            )
        })
        .collect();
    let mut changed_trigger_steps: Vec<(String, String)> = Vec::new();
    for tr in &new_s.triggers {
        let key = (tr.name.to_ascii_lowercase(), tr.table.to_ascii_lowercase());
        let via_view = !changed_view_names.is_empty()
            && new_tr_raw_refs
                .get(&key)
                .is_some_and(|r| r.iter().any(|x| changed_view_names.contains(x)));
        if via_view || old_tr_map.get(&key).is_none_or(|os| *os != norm(&tr.sql)) {
            let entry = (tr.name.clone(), step_for_trigger(tr));
            if !changed_trigger_steps.contains(&entry) {
                changed_trigger_steps.push(entry);
            }
        }
    }
    for tr in &old_s.triggers {
        let key = (tr.name.to_ascii_lowercase(), tr.table.to_ascii_lowercase());
        if !new_tr_map.contains_key(&key) {
            let entry = (tr.name.clone(), step_for_trigger(tr));
            if !changed_trigger_steps.contains(&entry) {
                changed_trigger_steps.push(entry);
            }
        }
    }
    Ok(Some(SqlDiffPlan {
        changed_tables: changed,
        needs_referencing,
        changed_trigger_steps,
    }))
}

/// B16: extracts simple string-shape constraints (`GLOB '...'`, `x = lower(x)`,
/// `x = upper(x)`, `length(x) = N` / `>= N` / `<= N` / `> N`, `trim(x) = x`)
/// from a table's skipped CHECK clauses and synthesizes valid sample values.
fn extract_table_shape_samples(
    table_name: &str,
    col_names: &[&str],
    snippets: &[&str],
    out: &mut BTreeMap<String, Vec<String>>,
) {
    #[derive(Default)]
    struct ColShape {
        glob: Option<String>,
        like: Option<String>,
        lower: bool,
        upper: bool,
        min_len: Option<usize>,
        max_len: Option<usize>,
    }
    let mut shapes: BTreeMap<String, ColShape> = BTreeMap::new();
    for &s in snippets {
        let s_low = s.to_ascii_lowercase();
        for &col in col_names {
            let clow = col.to_ascii_lowercase();
            // 1. `col GLOB 'pattern'` and `col LIKE 'pattern'`
            let glob_needle = format!("{clow} glob '");
            if let Some(pos) = s_low.find(&glob_needle) {
                let start = pos + glob_needle.len();
                if let Some(end_rel) = s[start..].find('\'') {
                    let pat = s[start..start + end_rel].to_string();
                    shapes.entry(clow.clone()).or_default().glob = Some(pat);
                }
            }
            let like_needle = format!("{clow} like '");
            if let Some(pos) = s_low.find(&like_needle) {
                let start = pos + like_needle.len();
                if let Some(end_rel) = s[start..].find('\'') {
                    let pat = s[start..start + end_rel].to_string();
                    shapes.entry(clow.clone()).or_default().like = Some(pat);
                }
            }
            // 2. `col = lower(col)` or `lower(col) = col`
            let low_call = format!("lower({clow})");
            if s_low.contains(&low_call) {
                shapes.entry(clow.clone()).or_default().lower = true;
            }
            let up_call = format!("upper({clow})");
            if s_low.contains(&up_call) {
                shapes.entry(clow.clone()).or_default().upper = true;
            }
            // 3. `length(col) OP N` or `length(trim(col)) OP N`
            for fn_pat in [format!("length({clow})"), format!("length(trim({clow}))")] {
                if let Some(pos) = s_low.find(&fn_pat) {
                    let rest = s_low[pos + fn_pat.len()..].trim_start();
                    let sh = shapes.entry(clow.clone()).or_default();
                    if let Some(after) = rest.strip_prefix(">=") {
                        if let Some(n) = parse_leading_usize(after) {
                            sh.min_len = Some(sh.min_len.map_or(n, |m| m.max(n)));
                        }
                    } else if let Some(after) = rest.strip_prefix("<=") {
                        if let Some(n) = parse_leading_usize(after) {
                            sh.max_len = Some(sh.max_len.map_or(n, |m| m.min(n)));
                        }
                    } else if let Some(after) = rest.strip_prefix('>') {
                        if let Some(n) = parse_leading_usize(after) {
                            sh.min_len = Some(sh.min_len.map_or(n + 1, |m| m.max(n + 1)));
                        }
                    } else if let Some(after) = rest.strip_prefix('<') {
                        if let Some(n) = parse_leading_usize(after) {
                            let cap = n.saturating_sub(1);
                            sh.max_len = Some(sh.max_len.map_or(cap, |m| m.min(cap)));
                        }
                    } else if let Some(after) = rest.strip_prefix('=') {
                        if let Some(n) = parse_leading_usize(after) {
                            sh.min_len = Some(sh.min_len.map_or(n, |m| m.max(n)));
                            sh.max_len = Some(sh.max_len.map_or(n, |m| m.min(n)));
                        }
                    } else if let Some(after) = rest.strip_prefix("between")
                        && let Some((a, b)) = after.split_once("and")
                        && let (Some(lo), Some(hi)) =
                            (parse_leading_usize(a), parse_leading_usize(b))
                    {
                        sh.min_len = Some(sh.min_len.map_or(lo, |m| m.max(lo)));
                        sh.max_len = Some(sh.max_len.map_or(hi, |m| m.min(hi)));
                    }
                }
            }
        }
    }
    let tlow = table_name.to_ascii_lowercase();
    for (col, sh) in shapes {
        let mut samples = Vec::new();
        if let Some(pat) = &sh.glob {
            samples = synthesize_glob_samples(pat, 8);
        } else if let Some(pat) = &sh.like {
            for i in 0..8usize {
                let ch = if sh.upper && !sh.lower {
                    (b'A' + (i as u8 % 26)) as char
                } else {
                    (b'a' + (i as u8 % 26)) as char
                };
                let mut v = String::new();
                for pc in pat.chars() {
                    match pc {
                        '%' => {}
                        '_' => v.push(ch),
                        other => v.push(other),
                    }
                }
                if v.is_empty() {
                    v.push(ch);
                }
                if sh.lower {
                    v = v.to_ascii_lowercase();
                } else if sh.upper {
                    v = v.to_ascii_uppercase();
                }
                if !samples.contains(&v) {
                    samples.push(v);
                }
            }
        }
        if samples.is_empty() {
            let target_len = match (sh.min_len, sh.max_len) {
                (Some(lo), Some(hi)) => lo.min(hi).max(1),
                (Some(lo), None) => lo.max(1),
                (None, Some(hi)) => hi.clamp(1, 6),
                (None, None) => 4,
            };
            let pad_ch = if sh.upper && !sh.lower { 'A' } else { 'a' };
            for i in 0..8usize {
                let mut v = String::with_capacity(target_len);
                let suffix = if target_len == 1 {
                    let c = if sh.upper && !sh.lower {
                        (b'A' + (i as u8 % 26)) as char
                    } else {
                        (b'a' + (i as u8 % 26)) as char
                    };
                    c.to_string()
                } else {
                    format!("{i}")
                };
                for _ in 0..target_len.saturating_sub(suffix.len()) {
                    v.push(pad_ch);
                }
                v.push_str(&suffix[..suffix.len().min(target_len)]);
                if sh.lower {
                    v = v.to_ascii_lowercase();
                } else if sh.upper {
                    v = v.to_ascii_uppercase();
                }
                samples.push(v);
            }
        }
        out.insert(format!("{tlow}.{col}"), samples);
    }
}

/// `x.c = r` when the deleted rows are the row `r` itself, and `x.c in D`
/// for a set `D` of rows a CASCADE deletes.
fn refers_to_deleted(col: &str, is_r: bool, deleted: &str) -> String {
    if is_r {
        format!("x.{col} = r")
    } else {
        format!("x.{col} in {deleted}")
    }
}

/// A composite foreign key of `s` matching the deleted rows of `target`:
/// `x.a = r.c and x.b = r.d` for `r` itself, `(some y: D | ...)` for a set.
fn composite_refers(
    s: &ResolvedTable,
    target: &ResolvedTable,
    cfk: &ResolvedCompositeFk,
    is_r: bool,
    deleted: &str,
) -> String {
    let row = if is_r { "r" } else { "y" };
    let parts: Vec<String> = cfk
        .cols
        .iter()
        .zip(&cfk.target_cols)
        .map(|(&sc, &tc)| {
            format!(
                "x.{} = {row}.{}",
                s.columns[sc].alloy_name, target.columns[tc].alloy_name
            )
        })
        .collect();
    if is_r {
        parts.join(" and ")
    } else {
        format!("(some y: {deleted} | {})", parts.join(" and "))
    }
}

/// The rows a delete of the row `r` of table `ti` removes, per table, as
/// Alloy set expressions, parents before children: `r` for `ti`, then
/// `{ x: T | ... }` for each table `T` a CASCADE foreign key ties to a table
/// already listed. Only `ti` when the CASCADE edges reached from it form a
/// cycle (SQL.md section 4.6).
fn cascade_deleted_sets(tables: &[ResolvedTable], ti: usize) -> Vec<(usize, String)> {
    // CASCADE edges, from child to parent, self-references left out.
    let parents: Vec<BTreeSet<usize>> = tables
        .iter()
        .enumerate()
        .map(|(si, s)| {
            let mut out = BTreeSet::new();
            for (sci, scol) in s.columns.iter().enumerate() {
                if let ResolvedKind::Ref { target_table, .. } = scol.kind
                    && target_table != si
                    && matches!(s.single_fk_actions.get(&sci), Some(FkDeleteAction::Cascade))
                {
                    out.insert(target_table);
                }
            }
            for cfk in &s.composite_fks {
                if cfk.target_table != si && matches!(cfk.on_delete, FkDeleteAction::Cascade) {
                    out.insert(cfk.target_table);
                }
            }
            out
        })
        .collect();
    let mut reached = BTreeSet::from([ti]);
    loop {
        let more: Vec<usize> = (0..tables.len())
            .filter(|si| !reached.contains(si) && parents[*si].iter().any(|p| reached.contains(p)))
            .collect();
        if more.is_empty() {
            break;
        }
        reached.extend(more);
    }
    // Parents first: a table waits until every reached parent is listed. A
    // cycle leaves some table waiting forever, and so does one through `ti`.
    let mut order = vec![ti];
    loop {
        let next = reached.iter().copied().find(|si| {
            !order.contains(si)
                && parents[*si]
                    .iter()
                    .filter(|p| reached.contains(p))
                    .all(|p| order.contains(p))
        });
        let Some(si) = next else { break };
        order.push(si);
    }
    let through_ti = parents[ti].iter().any(|p| reached.contains(p));
    if order.len() < reached.len() || through_ti {
        return vec![(ti, "r".to_string())];
    }
    let mut sets: Vec<(usize, String)> = vec![(ti, "r".to_string())];
    for &si in &order[1..] {
        let s = &tables[si];
        let mut preds = Vec::new();
        for (pi, d) in &sets {
            for (sci, scol) in s.columns.iter().enumerate() {
                if let ResolvedKind::Ref { target_table, .. } = scol.kind
                    && target_table == *pi
                    && matches!(s.single_fk_actions.get(&sci), Some(FkDeleteAction::Cascade))
                {
                    preds.push(refers_to_deleted(&scol.alloy_name, *pi == ti, d));
                }
            }
            for cfk in &s.composite_fks {
                if cfk.target_table == *pi && matches!(cfk.on_delete, FkDeleteAction::Cascade) {
                    preds.push(composite_refers(s, &tables[*pi], cfk, *pi == ti, d));
                }
            }
        }
        sets.push((
            si,
            format!("{{ x: {} | {} }}", s.alloy_name, preds.join(" or ")),
        ));
    }
    sets
}

fn parse_leading_usize(s: &str) -> Option<usize> {
    let digits: String = s
        .trim_start()
        .chars()
        .take_while(char::is_ascii_digit)
        .collect();
    if digits.is_empty() {
        None
    } else {
        digits.parse().ok()
    }
}

/// Generates distinct strings matching a simple SQLite GLOB pattern such as
/// `[A-Z][A-Z]`, `[0-9][0-9][0-9][0-9]`, `[a-z]*`, or `[a-f0-9]...`.
fn synthesize_glob_samples(pat: &str, count: usize) -> Vec<String> {
    let mut slots: Vec<Vec<char>> = Vec::new();
    let chars: Vec<char> = pat.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        match chars[i] {
            '[' => {
                let mut end = i + 1;
                while end < chars.len() && chars[end] != ']' {
                    end += 1;
                }
                if end >= chars.len() {
                    return Vec::new();
                }
                let inside = &chars[i + 1..end];
                if inside.first() == Some(&'^') {
                    return Vec::new();
                }
                let mut choices = Vec::new();
                let mut j = 0;
                while j < inside.len() {
                    if j + 2 < inside.len() && inside[j + 1] == '-' {
                        let lo = inside[j];
                        let hi = inside[j + 2];
                        for c in lo..=hi {
                            if choices.len() < 16 {
                                choices.push(c);
                            }
                        }
                        j += 3;
                    } else {
                        choices.push(inside[j]);
                        j += 1;
                    }
                }
                if choices.is_empty() {
                    return Vec::new();
                }
                slots.push(choices);
                i = end + 1;
            }
            '?' => {
                slots.push(vec!['a', 'b', 'c', 'd']);
                i += 1;
            }
            '*' => {
                // `*` matches 0+ chars; emit one lowercase letter slot if nothing else varies.
                i += 1;
            }
            c => {
                slots.push(vec![c]);
                i += 1;
            }
        }
    }
    if slots.is_empty() {
        return Vec::new();
    }
    let mut out = Vec::new();
    for k in 0..count {
        let mut rem = k;
        let mut s_chars = vec!['a'; slots.len()];
        for idx in (0..slots.len()).rev() {
            let cs = &slots[idx];
            s_chars[idx] = cs[rem % cs.len()];
            rem /= cs.len();
        }
        let s: String = s_chars.into_iter().collect();
        if !out.contains(&s) {
            out.push(s);
        }
    }
    out
}

fn frame_table(t: &ResolvedTable) -> String {
    let base = format!(
        "{}' = {} and {}' = {}",
        t.alloy_name, t.alloy_name, t.retired_sig_name, t.retired_sig_name
    );
    if t.columns.is_empty() {
        base
    } else {
        let eqs: Vec<String> = t
            .columns
            .iter()
            .map(|c| format!("(x.{})' = x.{}", c.alloy_name, c.alloy_name))
            .collect();
        format!(
            "{base} and (all x: {} | {})",
            t.row_sig_name,
            eqs.join(" and ")
        )
    }
}

fn frame_other_rows(t: &ResolvedTable, excluded: &str) -> Option<String> {
    if t.columns.is_empty() {
        return None;
    }
    let eqs: Vec<String> = t
        .columns
        .iter()
        .map(|c| format!("(x.{})' = x.{}", c.alloy_name, c.alloy_name))
        .collect();
    Some(format!(
        "(all x: {} - ({excluded}) | {})",
        t.row_sig_name,
        eqs.join(" and ")
    ))
}

#[allow(clippy::too_many_arguments)]
fn trigger_ctx<'a>(
    tables: &'a [ResolvedTable],
    table_by_lower: &'a BTreeMap<String, usize>,
    ordered: &'a [OrderedGroup],
    text_check_sigs: &'a BTreeMap<(String, SqlTextCheckKind), String>,
    ti: usize,
    has_old: bool,
    has_new: bool,
    subquery_primed: bool,
) -> EmitCtx<'a> {
    let mut quals = BTreeMap::new();
    if has_old {
        quals.insert(
            "old".to_string(),
            RowBinding {
                table_idx: ti,
                row_var: Some("r".to_string()),
                primed: false,
            },
        );
    }
    if has_new {
        quals.insert(
            "new".to_string(),
            RowBinding {
                table_idx: ti,
                row_var: Some("r".to_string()),
                primed: true,
            },
        );
    }
    EmitCtx {
        tables,
        table_by_lower,
        ordered,
        date_ord_gid: None,
        date_format: None,
        date_maps: BTreeSet::new(),
        date_shifts: BTreeMap::new(),
        ord_shifts: BTreeMap::new(),
        default: None,
        default_derived_alias: None,
        quals,
        derived_cols: BTreeMap::new(),
        params: BTreeMap::new(),
        allow_exists: true,
        subquery_primed,
        sub_counter: 0,
        int_lits: Vec::new(),
        text_check_sigs,
    }
}

#[allow(clippy::too_many_arguments)]
fn emit_trigger_fire_cond(
    tr: &ParsedTrigger,
    ti: usize,
    tables: &[ResolvedTable],
    table_by_lower: &BTreeMap<String, usize>,
    ordered: &[OrderedGroup],
    text_check_sigs: &BTreeMap<(String, SqlTextCheckKind), String>,
    has_old: bool,
    has_new: bool,
    int_lits: &mut Vec<i64>,
    date_fn: &mut DateFnSpec,
) -> Result<AlloyF, String> {
    let mut cond = AlloyF::True;
    if let TriggerEvent::Update { cols } = &tr.event
        && !cols.is_empty()
    {
        let t = &tables[ti];
        let mut changed = AlloyF::False;
        for c in cols {
            let Some(&ci) = t.col_by_lower.get(&c.to_ascii_lowercase()) else {
                return Err(format!("trigger UPDATE OF names unknown column `{c}`"));
            };
            let cname = &t.columns[ci].alloy_name;
            changed = changed.or(AlloyF::atom(
                format!("(r.{cname})' != r.{cname}"),
                Some(format!("(r.{cname})' = r.{cname}")),
            ));
        }
        cond = cond.and(changed);
    }
    if let Some(when) = &tr.when {
        let mut ctx = trigger_ctx(
            tables,
            table_by_lower,
            ordered,
            text_check_sigs,
            ti,
            has_old,
            has_new,
            tr.timing == TriggerTiming::After,
        );
        ctx.date_ord_gid = date_fn.date_ord_gid;
        let tv = ctx.emit_tv(when)?;
        int_lits.extend(ctx.int_lits.iter().copied());
        date_fn.merge_from_ctx(&ctx);
        cond = cond.and(tv.t);
    }
    Ok(cond)
}

#[allow(clippy::too_many_arguments)]
fn emit_trigger_insert_assignment(
    ctx: &mut EmitCtx<'_>,
    target_ti: usize,
    target_ci: usize,
    val: &SqlExpr,
    wvar: &str,
) -> Result<String, String> {
    let target_col = &ctx.tables[target_ti].columns[target_ci];
    let lhs = format!("({wvar}.{})'", target_col.alloy_name);
    match val {
        SqlExpr::Lit(SqlLit::Null) => Ok(format!("no {lhs}")),
        SqlExpr::Lit(SqlLit::Num(n)) => {
            if matches!(target_col.kind, ResolvedKind::Int) {
                ctx.note_int(*n)?;
                Ok(format!("int[{lhs}] = {n}"))
            } else if let ResolvedKind::IntRegion { intervals, .. } = &target_col.kind {
                intervals
                    .iter()
                    .find(|(lo, hi, _)| lo.is_none_or(|l| *n >= l) && hi.is_none_or(|h| *n <= h))
                    .map(|(_, _, atom)| format!("{lhs} = {atom}"))
                    .ok_or_else(|| {
                        format!(
                            "integer literal `{n}` has no region in target column `{}`",
                            target_col.sql_name
                        )
                    })
            } else if matches!(target_col.kind, ResolvedKind::Bool) && (*n == 0 || *n == 1) {
                let b = if *n == 1 { "SqlTrue" } else { "SqlFalse" };
                Ok(format!("{lhs} = {b}"))
            } else {
                Err(format!(
                    "integer literal `{n}` incompatible with target column `{}`",
                    target_col.sql_name
                ))
            }
        }
        SqlExpr::Lit(SqlLit::Bool(b)) => {
            if matches!(target_col.kind, ResolvedKind::Bool) {
                let bname = if *b { "SqlTrue" } else { "SqlFalse" };
                Ok(format!("{lhs} = {bname}"))
            } else {
                Err(format!(
                    "boolean literal incompatible with target column `{}`",
                    target_col.sql_name
                ))
            }
        }
        SqlExpr::Lit(SqlLit::Str(s)) => match &target_col.kind {
            ResolvedKind::Enum { values, .. } => values
                .get(s)
                .map(|ev| format!("{lhs} = {ev}"))
                .ok_or_else(|| {
                    format!(
                        "string `{s}` is not in target column `{}`'s values",
                        target_col.sql_name
                    )
                }),
            ResolvedKind::Domain { literals, .. } => literals
                .get(s)
                .map(|ev| format!("{lhs} = {ev}"))
                .ok_or_else(|| {
                    format!(
                        "string `{s}` is not registered on target column `{}`",
                        target_col.sql_name
                    )
                }),
            _ => Err(format!(
                "string literal incompatible with target column `{}`",
                target_col.sql_name
            )),
        },
        SqlExpr::Col { qual, name } => {
            let cr = ctx.resolve_col(qual, name)?;
            let src_col = &ctx.tables[cr.binding.table_idx].columns[cr.col_idx];
            // B3-style row-ref match: `VALUES (NEW.id)` into an FK referencing this table's `id`.
            if let ResolvedKind::Ref {
                target_table: fk_t,
                target_col: fk_c,
            } = &target_col.kind
                && *fk_t == cr.binding.table_idx
                && *fk_c == cr.col_idx
            {
                return Ok(format!("{lhs} = {}", cr.binding.self_expr()));
            }
            let src_acc = cr.binding.col_access(ctx.tables, cr.col_idx);
            if same_alloy_domain(&src_col.kind, &target_col.kind) {
                return Ok(format!("{lhs} = {src_acc}"));
            }
            let (eff_src, eff_k) = ctx.effective_col_expr(&cr, &src_acc);
            if same_alloy_domain(&eff_k, &target_col.kind) {
                return Ok(format!("{lhs} = {eff_src}"));
            }
            if let (ResolvedKind::Enum { values: sv, .. }, ResolvedKind::Enum { values: tv, .. }) =
                (&eff_k, &target_col.kind)
            {
                let mut parts = Vec::new();
                for (s_lit, s_ev) in sv {
                    let Some(t_ev) = tv.get(s_lit) else {
                        return Err(format!(
                            "enum value `{s_lit}` on `{}` is not allowed on `{}`",
                            src_col.sql_name, target_col.sql_name
                        ));
                    };
                    parts.push(format!("({eff_src} = {s_ev} implies {lhs} = {t_ev})"));
                }
                if !src_col.not_null {
                    parts.push(format!("(no {eff_src} implies no {lhs})"));
                }
                return Ok(format!("({})", parts.join(" and ")));
            }
            Err(format!(
                "source column `{}` is incompatible with target column `{}` in trigger INSERT",
                src_col.sql_name, target_col.sql_name
            ))
        }
        _ => Err("unsupported expression in trigger INSERT VALUES".to_string()),
    }
}

fn flatten_sql_or<'a>(expr: &'a SqlExpr, out: &mut Vec<&'a SqlExpr>) {
    match expr {
        SqlExpr::Or(a, b) => {
            flatten_sql_or(a, out);
            flatten_sql_or(b, out);
        }
        other => out.push(other),
    }
}

#[allow(clippy::too_many_arguments)]
fn emit_temporal_steps(
    tables: &[ResolvedTable],
    table_by_lower: &BTreeMap<String, usize>,
    ordered: &[OrderedGroup],
    text_check_sigs: &BTreeMap<(String, SqlTextCheckKind), String>,
    triggers: &[ParsedTrigger],
    used_names: &mut BTreeSet<String>,
    all_int_lits: &mut Vec<i64>,
    date_fn: &mut DateFnSpec,
    table_skipped: &mut [Vec<SqlSkipped>],
    top_skipped: &mut Vec<SqlSkipped>,
) -> Vec<String> {
    // Index triggers by `(table_idx, event_kind)`.
    #[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
    enum EvKind {
        Insert,
        Update,
        Delete,
    }
    let mut by_table: BTreeMap<(usize, EvKind), Vec<&ParsedTrigger>> = BTreeMap::new();
    for tr in triggers {
        let Some(&ti) = table_by_lower.get(&tr.table.to_ascii_lowercase()) else {
            top_skipped.push(SqlSkipped {
                place: tr.place.clone(),
                sql: tr.sql.clone(),
                reason: format!("trigger references unknown table `{}`", tr.table),
            });
            continue;
        };
        let ek = match tr.event {
            TriggerEvent::Insert => EvKind::Insert,
            TriggerEvent::Update { .. } => EvKind::Update,
            TriggerEvent::Delete => EvKind::Delete,
        };
        by_table.entry((ti, ek)).or_default().push(tr);
    }

    let mut preds = Vec::new();
    // N15: one `same_T` frame predicate per table so steps do not repeat every
    // untouched table's column frame inline.
    let same_names: Vec<String> = tables
        .iter()
        .map(|t| alloc_unique(&format!("same_{}", t.alloy_name), used_names))
        .collect();
    for (t, sname) in tables.iter().zip(&same_names) {
        preds.push(format!("pred {sname} {{\n  {}\n}}", frame_table(t)));
    }
    let nothing_name = alloc_unique("nothing", used_names);
    preds.push(format!(
        "pred {nothing_name} {{\n  {}\n}}",
        same_names.join(" and ")
    ));

    let mut trace_arms = vec![nothing_name];

    for (ti, t) in tables.iter().enumerate() {
        let tid = &t.alloy_name;
        let rsig = &t.row_sig_name;

        for ek in [EvKind::Insert, EvKind::Update, EvKind::Delete] {
            let (prefix, has_old, has_new) = match ek {
                EvKind::Insert => ("insert", false, true),
                EvKind::Update => ("update", true, true),
                EvKind::Delete => ("delete", true, false),
            };
            let pname = alloc_unique(&format!("{prefix}_{tid}"), used_names);
            let mut lines: Vec<String> = Vec::new();
            let mut modified_tables: BTreeSet<usize> = BTreeSet::new();
            modified_tables.insert(ti);

            match ek {
                EvKind::Insert => {
                    lines.push(format!("r not in {tid}"));
                    lines.push(format!("r not in {}", t.retired_sig_name));
                    lines.push(format!("{tid}' = {tid} + r"));
                    lines.push(format!("{}' = {}", t.retired_sig_name, t.retired_sig_name));
                    if let Some(f) = frame_other_rows(t, "r") {
                        lines.push(f);
                    }
                }
                EvKind::Update => {
                    lines.push(format!("r in {tid}"));
                    lines.push(format!("{tid}' = {tid}"));
                    lines.push(format!("{}' = {}", t.retired_sig_name, t.retired_sig_name));
                    if let Some(f) = frame_other_rows(t, "r") {
                        lines.push(f);
                    }
                }
                EvKind::Delete => {
                    lines.push(format!("r in {tid}"));
                    lines.push(format!("{tid}' = {tid} - r"));
                    lines.push(format!(
                        "{}' = {} + r",
                        t.retired_sig_name, t.retired_sig_name
                    ));
                    if let Some(f) = frame_other_rows(t, "r") {
                        lines.push(f);
                    }
                    // Foreign-key delete effects. SQL.md section 4.6: a CASCADE
                    // reaches every row that depends on a deleted one, through
                    // any number of tables, so each table's deleted rows are a
                    // set computed from its parents' (`deleted`), parents
                    // first. When the CASCADE edges reached from `ti` form a
                    // cycle, only rows referencing `r` itself are reached.
                    let deleted = cascade_deleted_sets(tables, ti);
                    for (si, s) in tables.iter().enumerate() {
                        let mut cascade_preds: Vec<String> = Vec::new();
                        let mut set_null_preds: BTreeMap<usize, Vec<String>> = BTreeMap::new();
                        for (pi, d) in &deleted {
                            let pi = *pi;
                            for (sci, scol) in s.columns.iter().enumerate() {
                                if let ResolvedKind::Ref { target_table, .. } = scol.kind
                                    && target_table == pi
                                {
                                    let act = s
                                        .single_fk_actions
                                        .get(&sci)
                                        .cloned()
                                        .unwrap_or(FkDeleteAction::Restrict);
                                    let refers = refers_to_deleted(&scol.alloy_name, pi == ti, d);
                                    match act {
                                        FkDeleteAction::Restrict => {
                                            let dom = if si == pi {
                                                format!("{} - {d}", s.alloy_name)
                                            } else {
                                                s.alloy_name.clone()
                                            };
                                            lines.push(format!("no x: {dom} | {refers}"));
                                        }
                                        FkDeleteAction::Cascade if si != pi => {
                                            cascade_preds.push(refers);
                                        }
                                        FkDeleteAction::SetNull if si != pi => {
                                            set_null_preds.entry(sci).or_default().push(refers);
                                        }
                                        _ => {
                                            // Self-referencing CASCADE/SET NULL falls back to table invariant.
                                        }
                                    }
                                }
                            }
                            for cfk in &s.composite_fks {
                                if cfk.target_table != pi {
                                    continue;
                                }
                                let mexpr = composite_refers(s, &tables[pi], cfk, pi == ti, d);
                                match cfk.on_delete {
                                    FkDeleteAction::Restrict => {
                                        let dom = if si == pi {
                                            format!("{} - {d}", s.alloy_name)
                                        } else {
                                            s.alloy_name.clone()
                                        };
                                        lines.push(format!("no x: {dom} | {mexpr}"));
                                    }
                                    FkDeleteAction::Cascade if si != pi => {
                                        cascade_preds.push(mexpr);
                                    }
                                    FkDeleteAction::SetNull if si != pi => {
                                        for &sc in &cfk.cols {
                                            set_null_preds
                                                .entry(sc)
                                                .or_default()
                                                .push(format!("({mexpr})"));
                                        }
                                    }
                                    _ => {}
                                }
                            }
                        }
                        if !cascade_preds.is_empty() && !set_null_preds.is_empty() {
                            modified_tables.insert(si);
                            let del_set = format!(
                                "{{ x: {} | {} }}",
                                s.alloy_name,
                                cascade_preds.join(" or ")
                            );
                            lines.push(format!("{}' = {} - {del_set}", s.alloy_name, s.alloy_name));
                            lines.push(format!(
                                "{}' = {} + {del_set}",
                                s.retired_sig_name, s.retired_sig_name
                            ));
                            let live_dom = format!("({} - {del_set})", s.alloy_name);
                            let keep_dom = format!("({} - {del_set})", s.row_sig_name);
                            for (sci, scol) in s.columns.iter().enumerate() {
                                let cname = &scol.alloy_name;
                                if let Some(preds) = set_null_preds.get(&sci) {
                                    let m = preds.join(" or ");
                                    lines.push(format!(
                                        "all x: {keep_dom} | ((x in {live_dom} and ({m})) implies no (x.{cname})') and ((x not in {live_dom} or not ({m})) implies (x.{cname})' = x.{cname})"
                                    ));
                                } else {
                                    lines.push(format!(
                                        "all x: {keep_dom} | (x.{cname})' = x.{cname}"
                                    ));
                                }
                            }
                        } else if !cascade_preds.is_empty() {
                            modified_tables.insert(si);
                            let del_set = format!(
                                "{{ x: {} | {} }}",
                                s.alloy_name,
                                cascade_preds.join(" or ")
                            );
                            lines.push(format!("{}' = {} - {del_set}", s.alloy_name, s.alloy_name));
                            lines.push(format!(
                                "{}' = {} + {del_set}",
                                s.retired_sig_name, s.retired_sig_name
                            ));
                            if let Some(f) = frame_other_rows(s, &del_set) {
                                lines.push(f);
                            }
                        } else if !set_null_preds.is_empty() {
                            modified_tables.insert(si);
                            lines.push(format!("{}' = {}", s.alloy_name, s.alloy_name));
                            lines.push(format!("{}' = {}", s.retired_sig_name, s.retired_sig_name));
                            for (sci, scol) in s.columns.iter().enumerate() {
                                let cname = &scol.alloy_name;
                                if let Some(preds) = set_null_preds.get(&sci) {
                                    let m = preds.join(" or ");
                                    lines.push(format!(
                                        "all x: {} | ((x in {} and ({m})) implies no (x.{cname})') and ((x not in {} or not ({m})) implies (x.{cname})' = x.{cname})",
                                        s.row_sig_name, s.alloy_name, s.alloy_name
                                    ));
                                } else {
                                    lines.push(format!(
                                        "all x: {} | (x.{cname})' = x.{cname}",
                                        s.row_sig_name
                                    ));
                                }
                            }
                        }
                    }
                }
            }

            // Triggers on `(ti, ek)`.
            if let Some(trs) = by_table.get(&(ti, ek)) {
                for &tr in trs {
                    // B16: for refusing triggers whose WHEN is a top-level OR of
                    // multiple conditions (`C1 OR C2 ...`), split into one named
                    // guard predicate per OR branch so `tests` tests every refusal
                    // reason and `--explain` isolates each branch.
                    if matches!(tr.action, TriggerAction::Raise)
                        && let Some(when_expr) = &tr.when
                    {
                        let mut branches = Vec::new();
                        flatten_sql_or(when_expr, &mut branches);
                        if branches.len() >= 2 {
                            let mut branch_guards = Vec::with_capacity(branches.len());
                            let mut err_reason = None;
                            for b in branches {
                                let mut sub_tr = tr.clone();
                                sub_tr.when = Some(b.clone());
                                match emit_trigger_fire_cond(
                                    &sub_tr,
                                    ti,
                                    tables,
                                    table_by_lower,
                                    ordered,
                                    text_check_sigs,
                                    has_old,
                                    has_new,
                                    all_int_lits,
                                    date_fn,
                                ) {
                                    Ok(f) => branch_guards.push(f.not()),
                                    Err(reason) => {
                                        err_reason = Some(reason);
                                        break;
                                    }
                                }
                            }
                            if let Some(reason) = err_reason {
                                table_skipped[ti].push(SqlSkipped {
                                    place: tr.place.clone(),
                                    sql: tr.sql.clone(),
                                    reason,
                                });
                                continue;
                            }
                            for (bi, guard) in branch_guards.into_iter().enumerate() {
                                let gname = alloc_unique(
                                    &format!("{}_branch_{}", tr.name, bi + 1),
                                    used_names,
                                );
                                preds.push(format!(
                                    "pred {gname}[r: {rsig}] {{\n  {}\n}}",
                                    guard.render()
                                ));
                                lines.push(format!("{gname}[r]"));
                            }
                            continue;
                        }
                    }
                    let fire = match emit_trigger_fire_cond(
                        tr,
                        ti,
                        tables,
                        table_by_lower,
                        ordered,
                        text_check_sigs,
                        has_old,
                        has_new,
                        all_int_lits,
                        date_fn,
                    ) {
                        Ok(f) => f,
                        Err(reason) => {
                            table_skipped[ti].push(SqlSkipped {
                                place: tr.place.clone(),
                                sql: tr.sql.clone(),
                                reason,
                            });
                            continue;
                        }
                    };
                    match &tr.action {
                        TriggerAction::Raise => {
                            let guard = fire.not();
                            // N14/N11: emit each refusing trigger as its own named
                            // predicate so cores and generated tests report the
                            // trigger's name.
                            let gname = alloc_unique(&tr.name, used_names);
                            preds.push(format!(
                                "pred {gname}[r: {rsig}] {{\n  {}\n}}",
                                guard.render()
                            ));
                            lines.push(format!("{gname}[r]"));
                        }
                        TriggerAction::Insert {
                            target_table,
                            cols,
                            values,
                        } => {
                            let Some(&target_ti) =
                                table_by_lower.get(&target_table.to_ascii_lowercase())
                            else {
                                table_skipped[ti].push(SqlSkipped {
                                    place: tr.place.clone(),
                                    sql: tr.sql.clone(),
                                    reason: format!(
                                        "trigger INSERT targets unknown table `{target_table}`"
                                    ),
                                });
                                continue;
                            };
                            if modified_tables.contains(&target_ti) {
                                table_skipped[ti].push(SqlSkipped {
                                    place: tr.place.clone(),
                                    sql: tr.sql.clone(),
                                    reason: format!(
                                        "table `{target_table}` is already modified in this step"
                                    ),
                                });
                                continue;
                            }
                            let target = &tables[target_ti];
                            let target_col_idxs: Result<Vec<usize>, String> = if cols.is_empty() {
                                Ok((0..target.columns.len()).collect())
                            } else {
                                cols.iter()
                                    .map(|c| {
                                        target
                                            .col_by_lower
                                            .get(&c.to_ascii_lowercase())
                                            .copied()
                                            .ok_or_else(|| {
                                                format!(
                                                    "trigger INSERT names unknown column `{c}` on `{}`",
                                                    target.sql_name
                                                )
                                            })
                                    })
                                    .collect()
                            };
                            let target_col_idxs = match target_col_idxs {
                                Ok(v) if v.len() == values.len() => v,
                                Ok(_) => {
                                    table_skipped[ti].push(SqlSkipped {
                                        place: tr.place.clone(),
                                        sql: tr.sql.clone(),
                                        reason: "trigger INSERT column count does not match VALUES"
                                            .to_string(),
                                    });
                                    continue;
                                }
                                Err(reason) => {
                                    table_skipped[ti].push(SqlSkipped {
                                        place: tr.place.clone(),
                                        sql: tr.sql.clone(),
                                        reason,
                                    });
                                    continue;
                                }
                            };
                            let mut ctx = trigger_ctx(
                                tables,
                                table_by_lower,
                                ordered,
                                text_check_sigs,
                                ti,
                                has_old,
                                has_new,
                                tr.timing == TriggerTiming::After,
                            );
                            let mut assigns = Vec::new();
                            let mut assigned_set = BTreeSet::new();
                            let mut fail: Option<String> = None;
                            for (&tci, val_expr) in target_col_idxs.iter().zip(values) {
                                match emit_trigger_insert_assignment(
                                    &mut ctx, target_ti, tci, val_expr, "w",
                                ) {
                                    Ok(a) => {
                                        assigns.push(a);
                                        assigned_set.insert(tci);
                                    }
                                    Err(reason) => {
                                        fail = Some(reason);
                                        break;
                                    }
                                }
                            }
                            if let Some(reason) = fail {
                                table_skipped[ti].push(SqlSkipped {
                                    place: tr.place.clone(),
                                    sql: tr.sql.clone(),
                                    reason,
                                });
                                continue;
                            }
                            all_int_lits.extend(ctx.int_lits);
                            for (tci, tc) in target.columns.iter().enumerate() {
                                if !assigned_set.contains(&tci) && !tc.not_null {
                                    assigns.push(format!("no (w.{})'", tc.alloy_name));
                                }
                            }
                            modified_tables.insert(target_ti);
                            let mut insert_parts = vec![
                                format!("{}' = {} + w", target.alloy_name, target.alloy_name),
                                format!(
                                    "{}' = {}",
                                    target.retired_sig_name, target.retired_sig_name
                                ),
                            ];
                            if let Some(f) = frame_other_rows(target, "w") {
                                insert_parts.push(f);
                            }
                            insert_parts.extend(assigns);
                            let do_insert = format!(
                                "(some w: {} - {} - {} | {})",
                                target.row_sig_name,
                                target.alloy_name,
                                target.retired_sig_name,
                                insert_parts.join(" and ")
                            );
                            if fire == AlloyF::True {
                                lines.push(do_insert);
                            } else {
                                let no_change = &same_names[target_ti];
                                lines.push(format!(
                                    "(({}) implies {do_insert}) and (({}) implies {no_change})",
                                    fire.render(),
                                    fire.not().render()
                                ));
                            }
                        }
                    }
                }
            }

            // Frame every table untouched by this step and its triggers via `same_T` (N15).
            let untouched: Vec<&str> = tables
                .iter()
                .enumerate()
                .filter(|(ui, _)| !modified_tables.contains(ui))
                .map(|(ui, _)| same_names[ui].as_str())
                .collect();
            if !untouched.is_empty() {
                lines.push(untouched.join(" and "));
            }

            preds.push(format!(
                "pred {pname}[r: {rsig}] {{\n  {}\n}}",
                lines.join("\n  ")
            ));
            trace_arms.push(format!("(some r: {rsig} | {pname}[r])"));
        }
    }

    let trace_name = alloc_unique("trace", used_names);
    preds.push(format!(
        "fact {trace_name} {{\n  always (\n    {}\n  )\n}}",
        trace_arms.join("\n    or ")
    ));
    preds
}

fn effective_kind(tables: &[ResolvedTable], kind: &ResolvedKind) -> ResolvedKind {
    match kind {
        ResolvedKind::Ref {
            target_table,
            target_col,
        } => tables[*target_table].columns[*target_col].kind.clone(),
        other => other.clone(),
    }
}

fn same_alloy_domain(a: &ResolvedKind, b: &ResolvedKind) -> bool {
    match (a, b) {
        (ResolvedKind::Int, ResolvedKind::Int) | (ResolvedKind::Bool, ResolvedKind::Bool) => true,
        (ResolvedKind::Ordered(x), ResolvedKind::Ordered(y)) => x == y,
        (ResolvedKind::Domain { sig_name: x, .. }, ResolvedKind::Domain { sig_name: y, .. }) => {
            x == y
        }
        (ResolvedKind::Enum { sig_name: x, .. }, ResolvedKind::Enum { sig_name: y, .. }) => x == y,
        (
            ResolvedKind::IntRegion { sig_name: x, .. },
            ResolvedKind::IntRegion { sig_name: y, .. },
        ) => x == y,
        (
            ResolvedKind::Ref {
                target_table: ta,
                target_col: ca,
            },
            ResolvedKind::Ref {
                target_table: tb,
                target_col: cb,
            },
        ) => ta == tb && ca == cb,
        _ => false,
    }
}

/// Folds `length(col) OP N`, `N OP length(col)`, `col = lower(col)`,
/// `col = upper(col)`, and `col = trim(col)` into `SqlExpr::TextCheck` (W26).
fn fold_text_check_cmp(lhs: &SqlExpr, op: &str, rhs: &SqlExpr) -> Option<SqlExpr> {
    let flip = |op: &str| -> &'static str {
        match op {
            "<" => ">",
            "<=" => ">=",
            ">" => "<",
            ">=" => "<=",
            "=" => "=",
            "!=" | "<>" => "!=",
            _ => "=",
        }
    };
    let same_col = |a: &SqlExpr, b: &SqlExpr| -> bool {
        match (a, b) {
            (SqlExpr::Col { qual: qa, name: na }, SqlExpr::Col { qual: qb, name: nb }) => {
                na.eq_ignore_ascii_case(nb)
                    && match (qa, qb) {
                        (None, None) => true,
                        (Some(x), Some(y)) => x.eq_ignore_ascii_case(y),
                        _ => false,
                    }
            }
            _ => false,
        }
    };
    let norm_op = |op: &str| -> String {
        if op == "<>" {
            "!=".to_string()
        } else {
            op.to_string()
        }
    };
    match (lhs, rhs) {
        (
            SqlExpr::TextFn {
                func: f @ (TextFnKind::Length | TextFnKind::LengthTrim),
                arg,
            },
            SqlExpr::Lit(SqlLit::Num(n)),
        ) => Some(SqlExpr::TextCheck {
            col: arg.clone(),
            kind: SqlTextCheckKind::LengthCmp {
                trimmed: *f == TextFnKind::LengthTrim,
                op: norm_op(op),
                value: *n,
            },
            negated: false,
        }),
        (
            SqlExpr::Lit(SqlLit::Num(n)),
            SqlExpr::TextFn {
                func: f @ (TextFnKind::Length | TextFnKind::LengthTrim),
                arg,
            },
        ) => Some(SqlExpr::TextCheck {
            col: arg.clone(),
            kind: SqlTextCheckKind::LengthCmp {
                trimmed: *f == TextFnKind::LengthTrim,
                op: flip(op).to_string(),
                value: *n,
            },
            negated: false,
        }),
        (
            col,
            SqlExpr::TextFn {
                func: f @ (TextFnKind::Lower | TextFnKind::Upper | TextFnKind::Trim),
                arg,
            },
        )
        | (
            SqlExpr::TextFn {
                func: f @ (TextFnKind::Lower | TextFnKind::Upper | TextFnKind::Trim),
                arg,
            },
            col,
        ) if matches!(op, "=" | "!=" | "<>") && same_col(col, arg) => {
            let kind = match f {
                TextFnKind::Lower => SqlTextCheckKind::Lower,
                TextFnKind::Upper => SqlTextCheckKind::Upper,
                TextFnKind::Trim => SqlTextCheckKind::Trim,
                _ => unreachable!(),
            };
            Some(SqlExpr::TextCheck {
                col: arg.clone(),
                kind,
                negated: op != "=",
            })
        }
        (
            SqlExpr::TextFn {
                func: TextFnKind::Substr { start, len },
                arg,
            },
            SqlExpr::Lit(SqlLit::Str(s)),
        ) => Some(SqlExpr::TextCheck {
            col: arg.clone(),
            kind: SqlTextCheckKind::SubstrCmp {
                start: *start,
                len: *len,
                op: norm_op(op),
                value: s.clone(),
            },
            negated: false,
        }),
        (
            SqlExpr::Lit(SqlLit::Str(s)),
            SqlExpr::TextFn {
                func: TextFnKind::Substr { start, len },
                arg,
            },
        ) => Some(SqlExpr::TextCheck {
            col: arg.clone(),
            kind: SqlTextCheckKind::SubstrCmp {
                start: *start,
                len: *len,
                op: flip(op).to_string(),
                value: s.clone(),
            },
            negated: false,
        }),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn alter_table_actions_update_schema_and_record_ignored_or_skipped() {
        let sql = r#"
CREATE TABLE users (
    id INT,
    email TEXT,
    age INT
);
CREATE TABLE posts (
    id INT PRIMARY KEY,
    author_id INT,
    title TEXT
);
ALTER TABLE users ADD CONSTRAINT pk_users PRIMARY KEY (id);
ALTER TABLE users ADD CONSTRAINT uq_email UNIQUE (email);
ALTER TABLE users ADD CONSTRAINT chk_age CHECK (age >= 0);
ALTER TABLE users ADD COLUMN bio TEXT;
ALTER TABLE posts ADD CONSTRAINT fk_author FOREIGN KEY (author_id) REFERENCES users (id) ON DELETE CASCADE;
ALTER TABLE users ALTER COLUMN email SET NOT NULL;
ALTER TABLE users ALTER COLUMN age SET DEFAULT 18;
ALTER TABLE users ALTER COLUMN age SET DEFAULT nextval('seq');
ALTER TABLE users ALTER COLUMN age DROP DEFAULT;
ALTER TABLE users ALTER COLUMN email DROP NOT NULL;
ALTER TABLE users RENAME COLUMN bio TO summary;
ALTER TABLE users RENAME TO accounts;
ALTER TABLE accounts OWNER TO postgres;
ALTER TABLE accounts VALIDATE CONSTRAINT chk_age;
ALTER TABLE accounts DROP CONSTRAINT chk_age;
ALTER TABLE accounts DROP CONSTRAINT uq_email;
ALTER TABLE accounts DROP COLUMN summary;
ALTER TABLE missing_tbl OWNER TO postgres;
ALTER TABLE missing_tbl ADD COLUMN x INT;
ALTER TABLE accounts ADD PRIMARY KEY;
ALTER TABLE accounts ADD UNIQUE;
ALTER TABLE accounts ADD FOREIGN KEY;
ALTER TABLE accounts ALTER COLUMN age TYPE BIGINT;
ALTER TABLE accounts SET LOGGED;
"#;
        let res = import_sql("alter_test.sql", sql).expect("import");
        assert!(res.tables.iter().any(|t| t == "accounts"));
        assert!(!res.tables.iter().any(|t| t == "users"));
        assert!(!res.ignored.is_empty());
        assert!(
            res.skipped
                .iter()
                .any(|s| s.reason.contains("unknown table"))
        );
        assert!(
            res.skipped
                .iter()
                .any(|s| s.reason.contains("malformed ALTER TABLE ADD PRIMARY KEY"))
        );
        assert!(
            res.skipped
                .iter()
                .any(|s| s.reason.contains("unsupported ALTER COLUMN clause"))
        );
        assert!(
            res.skipped
                .iter()
                .any(|s| s.reason.contains("unsupported ALTER TABLE clause"))
        );
    }

    #[test]
    fn create_domain_and_generated_columns_are_modeled() {
        // docs/SQL.md sections 2.1 and 2.2: CREATE DOMAIN and GENERATED columns.
        let sql = r#"
CREATE DOMAIN positive_int AS INT NOT NULL DEFAULT 1 CHECK (VALUE > 0);
CREATE DOMAIN non_empty AS TEXT CHECK (length(VALUE) > 0);
CREATE TABLE invoices (
    id INT GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    label non_empty NOT NULL,
    price positive_int,
    tax INT NOT NULL CHECK (tax >= 0),
    total INT GENERATED ALWAYS AS (price + tax) STORED
);
"#;
        let res = import_sql("domain_gen.sql", sql).expect("import");
        assert!(
            res.skipped.is_empty(),
            "unexpected skipped: {:?}",
            res.skipped
        );
        // The generated Alloy model must parse cleanly and enforce both
        // `price > 0` (from CREATE DOMAIN) and `total = price + tax` (from GENERATED).
        let with_assert = format!(
            "{}\nassert domain_and_gen {{\n  all r: invoices | int[r.price] > 0 and int[r.total] = plus[int[r.price], int[r.tax]]\n}}\ncheck domain_and_gen for 3\n",
            res.model
        );
        let read = crate::read("domain_gen.als", &with_assert).expect("read model");
        let cmd = read
            .commands
            .iter()
            .find(|c| c.name == "domain_and_gen")
            .expect("command");
        let solved = read.command(cmd).solve().expect("solve");
        assert!(
            matches!(solved.verdict, elinvar_engine::Verdict::Holds),
            "expected Holds, got {:?}",
            solved.verdict
        );

        // Unsupported GENERATED expression still reports in `skipped` (AGENTS.md law 20).
        let bad =
            "CREATE TABLE t (id INT PRIMARY KEY, r INT GENERATED ALWAYS AS (random()) STORED);";
        let bad_res = import_sql("bad_gen.sql", bad).expect("import");
        assert!(
            bad_res
                .skipped
                .iter()
                .any(|s| s.reason == "GENERATED column expression is not read"),
            "{:?}",
            bad_res.skipped
        );
    }
}
