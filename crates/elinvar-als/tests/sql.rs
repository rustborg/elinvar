//! Tests for SQL DDL schema import (`elinvar_als::import_sql`, REQUIREMENTS.md
//! section 8), covering table-level constraints, composite keys, CHECK
//! expressions, multi-word SQL types, comments, and error handling.

#![allow(clippy::unwrap_used)] // test helpers, as clippy.toml allows in tests

use elinvar::Verdict;

#[test]
fn imports_table_level_pk_unique_fk_check_and_multiword_types() {
    let sql = r#"
-- Line comment
/* Multi-line
   block comment */
DROP TABLE IF EXISTS old_items;
CREATE INDEX idx_users_email ON users (email);

CREATE TABLE IF NOT EXISTS "users" (
    id BIGSERIAL,
    email CHARACTER VARYING(120) NOT NULL,
    active BOOLEAN DEFAULT TRUE,
    score DOUBLE PRECISION NULL DEFAULT (0),
    created_at TIMESTAMP WITH TIME ZONE DEFAULT CURRENT_TIMESTAMP,
    CONSTRAINT pk_users PRIMARY KEY (id),
    CONSTRAINT uq_users_email UNIQUE (email)
);

CREATE TABLE memberships (
    org_id INTEGER NOT NULL,
    user_id INTEGER NOT NULL,
    role VARCHAR(32) NOT NULL DEFAULT 'member',
    level SMALLINT NOT NULL,
    CONSTRAINT pk_memberships PRIMARY KEY (org_id, user_id),
    CONSTRAINT uq_org_role UNIQUE (org_id, role),
    CONSTRAINT fk_user FOREIGN KEY (user_id) REFERENCES users (id) ON DELETE CASCADE,
    CONSTRAINT chk_role CHECK (role IN ('owner', 'admin', 'member')),
    CONSTRAINT chk_level CHECK (level >= 0 AND level <= 5)
);
"#;

    let imp = elinvar_als::import_sql("schema.sql", sql).unwrap();
    assert_eq!(imp.tables, vec!["users", "memberships"]);
    assert_eq!(format!("{imp}"), imp.model);
    assert!(imp.model.contains("sig users"));
    assert!(imp.model.contains("sig memberships"));
    assert!(imp.model.contains("user_id: one users"));
    assert!(imp.model.contains("enum memberships_role_enum"));
    assert!(imp.model.contains("fact memberships_unique_1"));
    assert!(imp.model.contains("fact memberships_unique_2"));

    // The generated Alloy model parses cleanly and finds a valid instance.
    let als = elinvar_als::read("schema.als", &imp.model).unwrap();
    let show = als.find("Show").expect("Show command");
    let rep = als.command(show).report();
    assert_eq!(rep.verdict, Some(Verdict::Found), "{}", rep.story);
}

#[test]
fn rejects_empty_or_malformed_sql_with_error_codes() {
    let empty_err = elinvar_als::import_sql("empty.sql", "CREATE INDEX i ON t (a);").unwrap_err();
    assert_eq!(empty_err[0].code, "als.syntax");

    let bad_table = elinvar_als::import_sql("bad.sql", "CREATE TABLE broken;").unwrap_err();
    assert_eq!(bad_table[0].code, "als.syntax");
    assert!(bad_table[0].place.is_some());

    let unclosed_str =
        elinvar_als::import_sql("str.sql", "CREATE TABLE t (x TEXT DEFAULT 'unterminated);")
            .unwrap_err();
    assert_eq!(unclosed_str[0].code, "als.syntax");
}

fn run_extra(sql: &str, extra_als: &str) -> (elinvar_als::SqlImport, elinvar::Report) {
    let imp = elinvar_als::import_sql("schema.sql", sql).unwrap();
    let full = format!("{}\n{extra_als}\n", imp.model);
    let als = elinvar_als::read("schema.als", &full)
        .unwrap_or_else(|e| panic!("failed to read generated model:\n{full}\nerrors: {e:#?}"));
    let cmd = als.commands.last().expect("extra command");
    let rep = als.command(cmd).report();
    assert!(
        rep.errors.is_empty(),
        "errors: {:#?}\nmodel:\n{full}",
        rep.errors
    );
    (imp, rep)
}

#[test]
fn b1_and_n2_three_valued_sql_check_semantics() {
    // B1: nullable column in `CHECK (seats > 0)` allows NULL, refuses 0 and negatives.
    let sql = r#"
CREATE TABLE owner (id INTEGER PRIMARY KEY);
CREATE TABLE sub (
  id INTEGER PRIMARY KEY,
  owner_id INTEGER NOT NULL REFERENCES owner(id),
  seats INTEGER CHECK (seats > 0)
);
"#;
    let (_, rep) = run_extra(sql, "run NullSeats { some s: sub | no s.seats } for 3");
    assert_eq!(rep.verdict, Some(Verdict::Found), "{}", rep.story);
    let (_, rep) = run_extra(
        sql,
        "run ZeroSeats { some s: sub | some s.seats and int[s.seats] =< 0 } for 3",
    );
    assert_eq!(rep.verdict, Some(Verdict::None), "{}", rep.story);

    // N2: `NOT` of an UNKNOWN comparison is still UNKNOWN, so NULL is STILL allowed.
    let sql_not = r#"
CREATE TABLE t (id INTEGER PRIMARY KEY, x INTEGER CHECK (NOT (x > 0)));
"#;
    let (_, rep) = run_extra(sql_not, "run NullAllowed { some r: t | no r.x } for 3");
    assert_eq!(rep.verdict, Some(Verdict::Found), "{}", rep.story);
    let (_, rep) = run_extra(
        sql_not,
        "run PosRefused { some r: t | some r.x and int[r.x] > 0 } for 3",
    );
    assert_eq!(rep.verdict, Some(Verdict::None), "{}", rep.story);
    let (_, rep) = run_extra(
        sql_not,
        "run ZeroAllowed { some r: t | some r.x and int[r.x] = 0 } for 3",
    );
    assert_eq!(rep.verdict, Some(Verdict::Found), "{}", rep.story);

    // N2: `AND` / `OR` truth tables with NULLs.
    let sql_and_or = r#"
CREATE TABLE p (
  id INTEGER PRIMARY KEY,
  a INTEGER,
  b INTEGER,
  CHECK (a > 0 OR b > 0)
);
"#;
    // (NULL, 0) -> UNKNOWN OR FALSE = UNKNOWN -> allowed!
    let (_, rep) = run_extra(
        sql_and_or,
        "run NullAndZero { some r: p | no r.a and some r.b and int[r.b] = 0 } for 3",
    );
    assert_eq!(rep.verdict, Some(Verdict::Found), "{}", rep.story);
    // (0, 0) -> FALSE OR FALSE = FALSE -> refused!
    let (_, rep) = run_extra(
        sql_and_or,
        "run BothZero { some r: p | some r.a and int[r.a] = 0 and some r.b and int[r.b] = 0 } for 3",
    );
    assert_eq!(rep.verdict, Some(Verdict::None), "{}", rep.story);

    // N3.4: SQLite `IS` / `IS NOT` between two nullable columns (2-valued, NULL IS NULL is true).
    let sql_is = r#"
CREATE TABLE eq_test (
  id INTEGER PRIMARY KEY,
  a INTEGER,
  b INTEGER,
  CHECK (a IS b)
);
"#;
    let (_, rep) = run_extra(
        sql_is,
        "run BothNull { some r: eq_test | no r.a and no r.b } for 3",
    );
    assert_eq!(rep.verdict, Some(Verdict::Found), "{}", rep.story);
    let (_, rep) = run_extra(
        sql_is,
        "run OneNull { some r: eq_test | some r.a and no r.b } for 3",
    );
    assert_eq!(rep.verdict, Some(Verdict::None), "{}", rep.story);
}

#[test]
fn b2_string_resolved_by_paired_column_and_unknown_enum_skipped() {
    let sql = r#"
CREATE TABLE doors (
  id    INTEGER PRIMARY KEY,
  lock  TEXT NOT NULL CHECK (lock IN ('open', 'shut')),
  state TEXT NOT NULL CHECK (state IN ('new', 'open')),
  CHECK (state <> 'open' OR lock = 'shut')
);
"#;
    let (_, rep) = run_extra(
        sql,
        "run OpenOpen { some d: doors | d.state = doors_state_open_sql and d.lock = doors_lock_open_sql } for 3",
    );
    assert_eq!(rep.verdict, Some(Verdict::None), "{}", rep.story);
    let (_, rep) = run_extra(
        sql,
        "run OpenShut { some d: doors | d.state = doors_state_open_sql and d.lock = doors_lock_shut } for 3",
    );
    assert_eq!(rep.verdict, Some(Verdict::Found), "{}", rep.story);

    // A string not in the paired column's closed enum is skipped whole via N1.
    let bad = r#"
CREATE TABLE doors (
  id    INTEGER PRIMARY KEY,
  lock  TEXT NOT NULL CHECK (lock IN ('open', 'shut')),
  state TEXT NOT NULL CHECK (state IN ('new', 'closed')),
  CHECK (state = 'open')
);
"#;
    let imp = elinvar_als::import_sql("doors.sql", bad).unwrap();
    assert_eq!(imp.skipped.len(), 1, "{:?}", imp.skipped);
    assert!(
        imp.model
            .contains("-- not read (line 6): CHECK (state = 'open')")
    );
}

#[test]
fn b3_foreign_key_compared_with_primary_key() {
    let sql = r#"
CREATE TABLE owner (
  id   INTEGER PRIMARY KEY,
  boss INTEGER REFERENCES owner(id) CHECK (boss <> id)
);
"#;
    let (_, rep) = run_extra(sql, "run OwnBoss { some o: owner | o.boss = o } for 3");
    assert_eq!(rep.verdict, Some(Verdict::None), "{}", rep.story);
    let (_, rep) = run_extra(sql, "run NullBoss { some o: owner | no o.boss } for 3");
    assert_eq!(rep.verdict, Some(Verdict::Found), "{}", rep.story);
    let (_, rep) = run_extra(
        sql,
        "run OtherBoss { some o: owner | some o.boss and o.boss != o } for 3",
    );
    assert_eq!(rep.verdict, Some(Verdict::Found), "{}", rep.story);
}

#[test]
fn b4_and_n7_bitwidth_fits_numbers_and_ordered_columns() {
    let sql =
        "CREATE TABLE people (id INTEGER PRIMARY KEY, age INTEGER NOT NULL CHECK (age >= 18));";
    let imp = elinvar_als::import_sql("people.sql", sql).unwrap();
    assert!(imp.model.contains("for 3 but 6 Int"), "{}", imp.model);
    let (_, rep) = run_extra(
        sql,
        "run Minor { some p: people | int[p.age] < 18 } for 3 but 6 Int",
    );
    assert_eq!(rep.verdict, Some(Verdict::None), "{}", rep.story);
    let als = elinvar_als::read("people.als", &imp.model).unwrap();
    let show = als.command(als.find("Show").unwrap()).report();
    assert_eq!(show.verdict, Some(Verdict::Found), "{}", show.story);

    // N7: comparison-only columns without integer literals share a `util/ordering` sig.
    let ts_sql = r#"
CREATE TABLE events (
  id INTEGER PRIMARY KEY,
  created_at INTEGER NOT NULL,
  ended_at INTEGER,
  CHECK (ended_at IS NULL OR ended_at >= created_at)
);
"#;
    let imp_ts = elinvar_als::import_sql("events.sql", ts_sql).unwrap();
    assert!(
        imp_ts.model.contains("open util/ordering["),
        "{}",
        imp_ts.model
    );
    let als = elinvar_als::read("events.als", &imp_ts.model).unwrap();
    let show = als.command(als.find("Show").unwrap()).report();
    assert_eq!(show.verdict, Some(Verdict::Found), "{}", show.story);
}

#[test]
fn b5_and_n8_colliding_names_produce_runnable_model() {
    let sql = r#"
CREATE TABLE tags (id INTEGER PRIMARY KEY);
CREATE TABLE posts (
  id INTEGER PRIMARY KEY,
  tags INTEGER NOT NULL CHECK (tags >= 0),
  "a-b" TEXT NOT NULL CHECK ("a-b" IN ('x-y', 'x_y')),
  "a_b" TEXT NOT NULL
);
"#;
    let imp = elinvar_als::import_sql("collide.sql", sql).unwrap();
    assert!(imp.skipped.is_empty(), "{:?}", imp.skipped);
    let als = elinvar_als::read("collide.als", &imp.model).unwrap();
    let show = als.command(als.find("Show").unwrap()).report();
    assert_eq!(show.verdict, Some(Verdict::Found), "{}", show.story);
}

#[test]
fn b7_n1_n3_n4_n5_full_jobs_schema() {
    let sql = r#"
CREATE TABLE owners (id INTEGER PRIMARY KEY, team INTEGER NOT NULL, UNIQUE (id, team));
CREATE TABLE jobs (
  id       INTEGER PRIMARY KEY,
  owner_id INTEGER NOT NULL,
  team     INTEGER NOT NULL,
  state    TEXT NOT NULL CHECK (state IN ('open', 'done')),
  kind     TEXT NOT NULL CHECK (kind NOT IN ('x', 'y')),
  flag     INTEGER NOT NULL CHECK (flag IN (0, 1)),
  ended_at INTEGER,
  why      TEXT,
  code     TEXT CHECK (length(code) = 4),
  CHECK ((ended_at IS NULL) = (why IS NULL)),
  CHECK ((state = 'done') = (ended_at IS NOT NULL)),
  CHECK (ended_at IS NULL OR ended_at BETWEEN 1 AND 5),
  FOREIGN KEY (owner_id, team) REFERENCES owners(id, team)
);
CREATE UNIQUE INDEX jobs_open ON jobs(owner_id) WHERE ended_at IS NULL;
CREATE TRIGGER jobs_kept BEFORE DELETE ON jobs BEGIN SELECT RAISE(ABORT, 'kept'); END;
"#;
    let imp = elinvar_als::import_sql("jobs.sql", sql).unwrap();
    // Exactly two items skipped: `CHECK (length(code) = 4)` and `CREATE TRIGGER jobs_kept`.
    assert_eq!(imp.skipped.len(), 2, "{:#?}", imp.skipped);
    assert!(imp.skipped[0].sql.contains("length(code)"));
    assert!(imp.skipped[1].sql.contains("CREATE TRIGGER"));
    assert!(imp.model.contains("-- not read (line "));

    // Verify every supported rule actually holds!
    // 1. `kind NOT IN ('x', 'y')`
    let (_, rep) = run_extra(
        sql,
        "run BadKind { some j: jobs | j.kind = jobs_kind_x } for 3",
    );
    assert_eq!(rep.verdict, Some(Verdict::None), "{}", rep.story);
    // 2. `flag IN (0, 1)`
    let (_, rep) = run_extra(sql, "run BadFlag { some j: jobs | int[j.flag] = 2 } for 3");
    assert_eq!(rep.verdict, Some(Verdict::None), "{}", rep.story);
    // 3. `(ended_at IS NULL) = (why IS NULL)`
    let (_, rep) = run_extra(
        sql,
        "run MismatchedWhy { some j: jobs | no j.ended_at and some j.why } for 3",
    );
    assert_eq!(rep.verdict, Some(Verdict::None), "{}", rep.story);
    // 4. `(state = 'done') = (ended_at IS NOT NULL)`
    let (_, rep) = run_extra(
        sql,
        "run DoneWithoutEnd { some j: jobs | j.state = jobs_state_done and no j.ended_at } for 3",
    );
    assert_eq!(rep.verdict, Some(Verdict::None), "{}", rep.story);
    // 5. `ended_at BETWEEN 1 AND 5`
    let (_, rep) = run_extra(
        sql,
        "run BadEndedAt { some j: jobs | some j.ended_at and int[j.ended_at] = 6 } for 3",
    );
    assert_eq!(rep.verdict, Some(Verdict::None), "{}", rep.story);
    // 6. Composite FK `(owner_id, team) REFERENCES owners(id, team)`
    let (_, rep) = run_extra(
        sql,
        "run OrphanJob { some j: jobs | no o: owners | o.id = j.owner_id and o.team = j.team } for 3",
    );
    assert_eq!(rep.verdict, Some(Verdict::None), "{}", rep.story);
    // 7. Partial unique index `jobs_open` allows two closed jobs for one owner, forbids two open jobs.
    let (_, rep) = run_extra(
        sql,
        "run TwoOpen { some disj a, b: jobs | a.owner_id = b.owner_id and no a.ended_at and no b.ended_at } for 3",
    );
    assert_eq!(rep.verdict, Some(Verdict::None), "{}", rep.story);
    let (_, rep) = run_extra(
        sql,
        "run TwoClosed { some disj a, b: jobs | a.owner_id = b.owner_id and some a.ended_at and some b.ended_at } for 3",
    );
    assert_eq!(rep.verdict, Some(Verdict::Found), "{}", rep.story);
}

#[test]
fn w3_tables_closure_and_only_ruled_filters() {
    let sql = r#"
CREATE TABLE a (id INTEGER PRIMARY KEY, note TEXT);
CREATE TABLE b (id INTEGER PRIMARY KEY, a_id INTEGER NOT NULL REFERENCES a(id), bio TEXT, score INTEGER CHECK (score > 0));
CREATE TABLE c (id INTEGER PRIMARY KEY, label TEXT);
"#;
    let opts = elinvar_als::SqlImportOptions::new()
        .tables(vec!["b".to_string()])
        .only_ruled(true);
    let imp = elinvar_als::import_sql_with("filter.sql", sql, &opts).unwrap();
    assert_eq!(imp.tables, vec!["a", "b"]);
    assert!(!imp.model.contains("note"));
    assert!(!imp.model.contains("bio"));
    assert!(!imp.model.contains("sig c"));
    assert!(imp.model.contains("score"));
    let als = elinvar_als::read("filter.als", &imp.model).unwrap();
    let show = als.command(als.find("Show").unwrap()).report();
    assert_eq!(show.verdict, Some(Verdict::Found), "{}", show.story);
}

fn run_temporal_extra(sql: &str, extra_als: &str) -> (elinvar_als::SqlImport, elinvar::Report) {
    let opts = elinvar_als::SqlImportOptions::new().temporal(true);
    let imp = elinvar_als::import_sql_with("schema.sql", sql, &opts).unwrap();
    let full = format!("{}\n{extra_als}\n", imp.model);
    let als = elinvar_als::read("schema.als", &full)
        .unwrap_or_else(|e| panic!("failed to read temporal model:\n{full}\nerrors: {e:#?}"));
    let cmd = als.commands.last().expect("extra command");
    let rep = als.command(cmd).report();
    assert!(
        rep.errors.is_empty(),
        "errors: {:#?}\nmodel:\n{full}",
        rep.errors
    );
    (imp, rep)
}

#[test]
fn n6_temporal_tables_fk_actions_and_refusing_and_writing_triggers() {
    // 1. BEFORE DELETE refusing trigger prevents deleting any row.
    let kept_sql = r#"
CREATE TABLE jobs (id INTEGER PRIMARY KEY, state TEXT NOT NULL CHECK (state IN ('open', 'done')));
CREATE TRIGGER jobs_kept BEFORE DELETE ON jobs BEGIN SELECT RAISE(ABORT, 'kept'); END;
"#;
    let (imp, rep) = run_temporal_extra(
        kept_sql,
        "assert NeverDeleted { always (jobs in jobs') }\ncheck NeverDeleted for 2 but 3 steps",
    );
    assert!(imp.skipped.is_empty(), "{:?}", imp.skipped);
    assert_eq!(rep.verdict, Some(Verdict::Holds), "{}", rep.story);

    // 2. ON DELETE CASCADE removes child rows when parent is deleted.
    let cascade_sql = r#"
CREATE TABLE parent (id INTEGER PRIMARY KEY);
CREATE TABLE child (id INTEGER PRIMARY KEY, parent_id INTEGER NOT NULL REFERENCES parent(id) ON DELETE CASCADE);
"#;
    let (imp, rep) = run_temporal_extra(
        cascade_sql,
        "run CascadeDel { some child and eventually (no parent and no child) } for 2 but 3 steps",
    );
    assert!(imp.skipped.is_empty(), "{:?}", imp.skipped);
    assert_eq!(rep.verdict, Some(Verdict::Found), "{}", rep.story);

    // 3. ON DELETE SET NULL clears child FK when parent is deleted.
    let set_null_sql = r#"
CREATE TABLE parent (id INTEGER PRIMARY KEY);
CREATE TABLE child (id INTEGER PRIMARY KEY, parent_id INTEGER REFERENCES parent(id) ON DELETE SET NULL);
"#;
    let (imp, rep) = run_temporal_extra(
        set_null_sql,
        "run SetNullDel { some c: child | some c.parent_id and after (c in child and no (c.parent_id)) } for 2 but 3 steps",
    );
    assert!(imp.skipped.is_empty(), "{:?}", imp.skipped);
    assert_eq!(rep.verdict, Some(Verdict::Found), "{}", rep.story);

    // 4. BEFORE INSERT trigger with NOT EXISTS guard + AFTER UPDATE writing trigger.
    let trig_sql = r#"
CREATE TABLE payer (
  id INTEGER PRIMARY KEY,
  active BOOLEAN NOT NULL,
  policy TEXT NOT NULL CHECK (policy IN ('a', 'b'))
);
CREATE TABLE hist (
  payer_id INTEGER NOT NULL REFERENCES payer(id),
  policy TEXT NOT NULL CHECK (policy IN ('a', 'b'))
);
CREATE TRIGGER only_active_hist BEFORE INSERT ON hist
WHEN NOT EXISTS (SELECT 1 FROM payer p WHERE p.id = NEW.payer_id AND p.active = TRUE)
BEGIN
  SELECT RAISE(ABORT, 'inactive');
END;
CREATE TRIGGER log_policy AFTER UPDATE OF policy ON payer
BEGIN
  INSERT INTO hist (payer_id, policy) VALUES (NEW.id, NEW.policy);
END;
"#;
    let (imp, rep) = run_temporal_extra(
        trig_sql,
        "assert PolicyChangeLogsHist {\n  always (all p: payer & payer' | (p.policy)' != p.policy implies some h: hist' - hist | (h.payer_id)' = p)\n}\ncheck PolicyChangeLogsHist for 2 but 3 steps",
    );
    assert!(imp.skipped.is_empty(), "{:?}", imp.skipped);
    assert_eq!(rep.verdict, Some(Verdict::Holds), "{}", rep.story);

    // BEFORE INSERT trigger with NOT EXISTS refuses direct insert_hist for an inactive payer.
    let (_, rep) = run_temporal_extra(
        trig_sql,
        "run InactiveHistInsert { some h: hist_row | insert_hist[h] and (h.payer_id)'.active = SqlFalse } for 2 but 2 steps",
    );
    assert_eq!(rep.verdict, Some(Verdict::None), "{}", rep.story);
}

#[test]
fn b9_non_rule_statements_are_ignored_not_skipped() {
    let sql = r#"
PRAGMA foreign_keys = ON;
DROP TABLE IF EXISTS old_t;
CREATE TABLE users (id INTEGER PRIMARY KEY, email TEXT NOT NULL);
CREATE INDEX idx_users_email ON users (email);
"#;
    let imp = elinvar_als::import_sql("b9.sql", sql).unwrap();
    assert!(imp.skipped.is_empty(), "skipped: {:?}", imp.skipped);
    assert_eq!(imp.ignored.len(), 3, "ignored: {:?}", imp.ignored);
}
