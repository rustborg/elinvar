//! Tests for SQL DDL schema import (`elinvar_als::import_sql`, REQUIREMENTS.md
//! section 8), covering table-level constraints, composite keys, CHECK
//! expressions, multi-word SQL types, comments, and error handling.

#![allow(clippy::unwrap_used)] // test helpers, as clippy.toml allows in tests

use elinvar_engine::Verdict;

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

fn run_extra(sql: &str, extra_als: &str) -> (elinvar_als::SqlImport, elinvar_engine::Report) {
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
    let (_, rep) = run_extra(sql_not, "run NullAllowed { some r: t | no r.x_sql } for 3");
    assert_eq!(rep.verdict, Some(Verdict::Found), "{}", rep.story);
    let (_, rep) = run_extra(
        sql_not,
        "run PosRefused { some r: t | some r.x_sql and int[r.x_sql] > 0 } for 3",
    );
    assert_eq!(rep.verdict, Some(Verdict::None), "{}", rep.story);
    let (_, rep) = run_extra(
        sql_not,
        "run ZeroAllowed { some r: t | some r.x_sql and int[r.x_sql] = 0 } for 3",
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
        "run NullAndZero { some r: p | no r.a_sql and some r.b_sql and int[r.b_sql] = 0 } for 3",
    );
    assert_eq!(rep.verdict, Some(Verdict::Found), "{}", rep.story);
    // (0, 0) -> FALSE OR FALSE = FALSE -> refused!
    let (_, rep) = run_extra(
        sql_and_or,
        "run BothZero { some r: p | some r.a_sql and int[r.a_sql] = 0 and some r.b_sql and int[r.b_sql] = 0 } for 3",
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
        "run BothNull { some r: eq_test | no r.a_sql and no r.b_sql } for 3",
    );
    assert_eq!(rep.verdict, Some(Verdict::Found), "{}", rep.story);
    let (_, rep) = run_extra(
        sql_is,
        "run OneNull { some r: eq_test | some r.a_sql and no r.b_sql } for 3",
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
            .contains("-- not read: doors.sql:6: CHECK (state = 'open')")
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
  code     TEXT CHECK (hex(code) = '41'),
  CHECK ((ended_at IS NULL) = (why IS NULL)),
  CHECK ((state = 'done') = (ended_at IS NOT NULL)),
  CHECK (ended_at IS NULL OR ended_at BETWEEN 1 AND 5),
  FOREIGN KEY (owner_id, team) REFERENCES owners(id, team)
);
CREATE UNIQUE INDEX jobs_open ON jobs(owner_id) WHERE ended_at IS NULL;
CREATE TRIGGER jobs_kept BEFORE DELETE ON jobs BEGIN SELECT RAISE(ABORT, 'kept'); END;
"#;
    let imp = elinvar_als::import_sql("jobs.sql", sql).unwrap();
    // Exactly two items skipped: `CHECK (hex(code) = '41')` and `CREATE TRIGGER jobs_kept`.
    assert_eq!(imp.skipped.len(), 2, "{:#?}", imp.skipped);
    assert!(imp.skipped[0].sql.contains("hex(code"));
    assert!(imp.skipped[1].sql.contains("CREATE TRIGGER"));
    assert!(imp.model.contains("-- not read: jobs.sql:"));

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

fn run_temporal_extra(
    sql: &str,
    extra_als: &str,
) -> (elinvar_als::SqlImport, elinvar_engine::Report) {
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

#[test]
fn n10_extended_trigger_forms_and_stop_position() {
    // 1. Multi-table JOIN, self-join, comma join, scalar subquery, IN (SELECT),
    //    ORDER BY DESC LIMIT 1, max(col), ifnull, CASE WHEN, summed conditions.
    let sql = r#"
CREATE TABLE accounts (
    id TEXT PRIMARY KEY,
    role TEXT NOT NULL CHECK (role IN ('school', 'family', 'pupil')),
    sponsor_id TEXT REFERENCES accounts(id)
);

CREATE TABLE groups (
    id TEXT PRIMARY KEY,
    owner_id TEXT NOT NULL REFERENCES accounts(id)
);

CREATE TABLE memberships (
    id TEXT PRIMARY KEY,
    group_id TEXT NOT NULL REFERENCES groups(id),
    member_id TEXT NOT NULL REFERENCES accounts(id)
);

CREATE TABLE history (
    id TEXT PRIMARY KEY,
    account_id TEXT NOT NULL REFERENCES accounts(id),
    at INTEGER NOT NULL,
    policy TEXT NOT NULL CHECK (policy IN ('open', 'closed'))
);

CREATE TABLE events (
    id TEXT PRIMARY KEY,
    account_id TEXT NOT NULL REFERENCES accounts(id),
    at INTEGER NOT NULL,
    a TEXT,
    b TEXT,
    c TEXT,
    tag TEXT
);

-- Form 1: JOIN + self-join + comma join in EXISTS
CREATE TRIGGER tr_join_guard BEFORE INSERT ON events
WHEN EXISTS (
    SELECT 1 FROM memberships m1
    JOIN groups g ON g.id = m1.group_id
    WHERE m1.member_id = NEW.account_id AND g.owner_id = NEW.account_id
)
BEGIN
    SELECT RAISE(ABORT, 'owner cannot be member');
END;

CREATE TRIGGER tr_self_and_comma BEFORE INSERT ON memberships
WHEN EXISTS (
    SELECT 1 FROM memberships m1, memberships m2
    WHERE m1.group_id = m2.group_id AND m1.member_id = NEW.member_id AND m2.member_id = NEW.member_id
)
BEGIN
    SELECT RAISE(ABORT, 'duplicate');
END;

-- Form 2: scalar subquery in comparison
CREATE TRIGGER tr_scalar BEFORE UPDATE OF sponsor_id ON accounts
WHEN OLD.sponsor_id IS NOT NULL
 AND (SELECT role FROM accounts WHERE id = OLD.sponsor_id) <> 'school'
BEGIN
    SELECT RAISE(ABORT, 'non-school sponsor cannot change');
END;

-- Form 3: IN (SELECT ...)
CREATE TRIGGER tr_in_subquery BEFORE INSERT ON events
WHEN NEW.account_id NOT IN (SELECT id FROM accounts WHERE role = 'pupil')
BEGIN
    SELECT RAISE(ABORT, 'must be pupil');
END;

-- Form 4: ORDER BY ... DESC LIMIT 1 and max(at)
CREATE TRIGGER tr_latest_policy BEFORE INSERT ON events
WHEN (SELECT h.policy FROM history h WHERE h.account_id = NEW.account_id AND h.at <= NEW.at ORDER BY h.at DESC LIMIT 1) = 'closed'
BEGIN
    SELECT RAISE(ABORT, 'policy closed');
END;

CREATE TRIGGER tr_monotonic_history BEFORE INSERT ON history
WHEN NEW.at < (SELECT max(h.at) FROM history h WHERE h.account_id = NEW.account_id)
BEGIN
    SELECT RAISE(ABORT, 'backdated');
END;

-- Form 5: ifnull and CASE WHEN
CREATE TRIGGER tr_ifnull_case BEFORE INSERT ON events
WHEN CASE WHEN ifnull(NEW.tag, 'none') = 'bad' THEN 1 ELSE 0 END = 1
BEGIN
    SELECT RAISE(ABORT, 'bad tag');
END;

-- Form 6: summed boolean conditions (exactly one of a, b, c is set)
CREATE TRIGGER tr_exactly_one BEFORE INSERT ON events
WHEN (NEW.a IS NOT NULL) + (NEW.b IS NOT NULL) + (NEW.c IS NOT NULL) <> 1
BEGIN
    SELECT RAISE(ABORT, 'exactly one');
END;
"#;
    let opts = elinvar_als::SqlImportOptions::new().temporal(true);
    let imp = elinvar_als::import_sql_with("n10.sql", sql, &opts).unwrap();
    assert!(
        imp.skipped.is_empty(),
        "expected all N10 trigger forms to be read, skipped: {:?}",
        imp.skipped
    );

    let run_cmd = |src: &str, name: &str| {
        let m = elinvar_als::read("t.als", src).unwrap();
        let spec = m.commands.iter().find(|c| c.name == name).unwrap();
        m.command(spec).report()
    };

    // The generated model must parse and solve cleanly, and enforce Form 6
    // (after inserting an event, at least one of a, b, c is set).
    let mut full = imp.model.clone();
    full.push_str(
        "\nfact StartEmpty { no accounts and no groups and no memberships and no history and no events }\n\
         assert EventsHaveOne { always (all e: events | some e.a_sql or some e.b_sql or some e.c) }\n\
         check EventsHaveOne for 2 but 3 steps\n",
    );
    let r = run_cmd(&full, "EventsHaveOne");
    assert_eq!(r.verdict, Some(Verdict::Holds), "story:\n{}", r.story);

    // Exact stop position when an unsupported function appears in WHEN.
    let bad = r#"
CREATE TABLE t (id INT PRIMARY KEY, name TEXT);
CREATE TRIGGER tr_bad BEFORE INSERT ON t
WHEN hex(NEW.name) = '78'
BEGIN
    SELECT RAISE(ABORT, 'no x');
END;
"#;
    let imp_bad = elinvar_als::import_sql_with("bad.sql", bad, &opts).unwrap();
    assert_eq!(imp_bad.skipped.len(), 1);
    let reason = &imp_bad.skipped[0].reason;
    assert!(
        reason.contains("bad.sql:4:") && reason.contains("hex"),
        "expected exact line and token in skipped reason, got: {reason}"
    );
}

#[test]
fn n15_same_table_helpers_and_cone_of_influence() {
    let sql = r#"
CREATE TABLE a (id INT PRIMARY KEY, val INT NOT NULL CHECK (val >= 0));
CREATE TABLE b (id INT PRIMARY KEY, note TEXT);
CREATE TABLE c (id INT PRIMARY KEY, note TEXT);
CREATE TABLE d (id INT PRIMARY KEY, note TEXT);
"#;
    let opts = elinvar_als::SqlImportOptions::new().temporal(true);
    let imp = elinvar_als::import_sql_with("n15.sql", sql, &opts).unwrap();
    assert!(
        imp.model.contains("pred same_a_sql"),
        "model:\n{}",
        imp.model
    );
    assert!(
        imp.model.contains("pred same_b_sql"),
        "model:\n{}",
        imp.model
    );
    assert!(imp.model.contains("pred same_c"), "model:\n{}", imp.model);
    assert!(
        imp.model.contains("pred same_d_sql"),
        "model:\n{}",
        imp.model
    );

    let run_cmd = |src: &str, name: &str| {
        let m = elinvar_als::read("t.als", src).unwrap();
        let spec = m.commands.iter().find(|c| c.name == name).unwrap();
        m.command(spec).report()
    };

    // Check a promise touching only table `a` (triggers COI to drop b, c, d).
    let mut holds_model = imp.model.clone();
    holds_model.push_str(
        "\nassert ANonNeg { always (all x: a_sql | int[x.val] >= 0) }\n\
         check ANonNeg for 2 but 3 steps\n\
         assert AAlwaysEmpty { always no a_sql }\n\
         check AAlwaysEmpty for 2 but 3 steps\n",
    );
    let r1 = run_cmd(&holds_model, "ANonNeg");
    assert_eq!(r1.verdict, Some(Verdict::Holds), "story:\n{}", r1.story);
    let r2 = run_cmd(&holds_model, "AAlwaysEmpty");
    assert_eq!(
        r2.verdict,
        Some(Verdict::Counterexample),
        "story:\n{}",
        r2.story
    );

    // Soundness: if an unrelated table `d` has a contradictory fact, COI must
    // NOT mask `Vacuous` as `Holds`!
    let mut vac_model = imp.model.clone();
    vac_model.push_str(
        "\nfact BrokenD { some d_sql and no d_sql }\n\
         assert ANonNeg { always (all x: a_sql | int[x.val] >= 0) }\n\
         check ANonNeg for 2 but 3 steps\n",
    );
    let r3 = run_cmd(&vac_model, "ANonNeg");
    assert_eq!(r3.verdict, Some(Verdict::Vacuous), "story:\n{}", r3.story);
}

#[test]
fn n17_n18_n19_and_shape_or_split() {
    // N18 part 1 & 2: derived table in FROM with CASE WHEN ... END AS id,
    // plus cross-table enum equality `a.role = p.for_role` (different enum sets
    // sharing values), plus N17 `--from-empty`, plus B16.4 OR-split trigger,
    // plus B16.3 simple shape CHECK sample synthesis.
    let sql = r#"
CREATE TABLE accounts (
    id INTEGER PRIMARY KEY,
    sponsor_id INTEGER REFERENCES accounts(id),
    role TEXT NOT NULL CHECK (role IN ('admin', 'member', 'guest')),
    country TEXT NOT NULL CHECK (country GLOB '[A-Z][A-Z]'),
    code TEXT NOT NULL CHECK (code = lower(code) AND length(code) = 32)
);
CREATE TABLE policies (
    id INTEGER PRIMARY KEY,
    account_id INTEGER NOT NULL REFERENCES accounts(id),
    for_role TEXT NOT NULL CHECK (for_role IN ('member', 'guest')),
    blocked INTEGER NOT NULL CHECK (blocked IN (0, 1))
);
CREATE TABLE reads (
    id INTEGER PRIMARY KEY,
    account_id INTEGER NOT NULL REFERENCES accounts(id),
    kind TEXT NOT NULL CHECK (kind IN ('free', 'paid'))
);
CREATE TRIGGER tr_late_read BEFORE INSERT ON reads
WHEN EXISTS (
    SELECT 1
    FROM (
        SELECT CASE WHEN a.sponsor_id IS NOT NULL THEN a.sponsor_id ELSE a.id END AS payer_id
        FROM accounts a
        WHERE a.id = NEW.account_id
    ) p
    JOIN accounts reader ON reader.id = NEW.account_id
    JOIN policies pol ON pol.account_id = p.payer_id AND reader.role = pol.for_role
    WHERE pol.blocked = 1
)
BEGIN
    SELECT RAISE(ABORT, 'blocked by payer policy');
END;
CREATE TRIGGER tr_or_guard BEFORE INSERT ON policies
WHEN NEW.for_role = 'guest' OR NEW.blocked = 1
BEGIN
    SELECT RAISE(ABORT, 'disallowed policy');
END;
"#;

    let imp = elinvar_als::import_sql_with(
        "n18.sql",
        sql,
        &elinvar_als::SqlImportOptions::new()
            .temporal(true)
            .from_empty(true),
    )
    .unwrap();

    // N18: both triggers (derived FROM table + cross-table enum comparison + OR trigger)
    // must be read with ZERO skipped triggers!
    let skipped_triggers: Vec<_> = imp
        .skipped
        .iter()
        .filter(|s| s.sql.to_ascii_uppercase().contains("TRIGGER"))
        .collect();
    assert!(
        skipped_triggers.is_empty(),
        "expected 0 skipped triggers, got: {skipped_triggers:?}\nmodel:\n{}",
        imp.model
    );
    // N17: `--from-empty` emits `fact StartEmpty`.
    assert!(imp.model.contains("fact StartEmpty"), "{}", imp.model);
    // B16.4: `tr_or_guard` is split into two named branch predicates.
    assert!(imp.model.contains("tr_or_guard_branch_1"), "{}", imp.model);
    assert!(imp.model.contains("tr_or_guard_branch_2"), "{}", imp.model);
    // B16.3: sample values inferred for `accounts.country` (`GLOB '[A-Z][A-Z]'`)
    // and `accounts.code` (`lower` + `length = 32`).
    let countries = imp
        .sample_values
        .get("accounts.country")
        .expect("country samples");
    assert!(
        countries
            .iter()
            .all(|s| s.len() == 2 && s.chars().all(|c| c.is_ascii_uppercase())),
        "bad country samples: {countries:?}"
    );
    let codes = imp
        .sample_values
        .get("accounts.code")
        .expect("code samples");
    assert!(
        codes
            .iter()
            .all(|s| s.len() == 32 && s == &s.to_ascii_lowercase()),
        "bad code samples: {codes:?}"
    );
    // Generated Alloy model must parse and run cleanly!
    let parsed = elinvar_als::read("n18.als", &imp.model).expect("valid Alloy");
    let r = parsed.command(parsed.find("Show").unwrap()).report();
    assert_eq!(r.verdict, Some(Verdict::Found), "{}", r.story);

    // N19: `--tables accounts` reports `policies` and `reads` as outside referencing
    // tables and drops triggers on them; `--with-referencing` pulls them in.
    let sliced = elinvar_als::import_sql_with(
        "n19.sql",
        sql,
        &elinvar_als::SqlImportOptions::new()
            .temporal(true)
            .tables(vec!["accounts".to_string()]),
    )
    .unwrap();
    assert_eq!(sliced.tables, vec!["accounts"]);
    assert!(
        sliced
            .outside_referencing_tables
            .contains(&"policies".to_string())
            && sliced
                .outside_referencing_tables
                .contains(&"reads".to_string()),
        "outside_referencing_tables: {:?}",
        sliced.outside_referencing_tables
    );
    assert!(
        !sliced.dropped_triggers.is_empty(),
        "expected dropped triggers reported: {:?}",
        sliced.dropped_triggers
    );
    assert!(
        sliced
            .model
            .contains("-- slice left out referencing table(s):"),
        "{}",
        sliced.model
    );

    let full_ref = elinvar_als::import_sql_with(
        "n19_ref.sql",
        sql,
        &elinvar_als::SqlImportOptions::new()
            .temporal(true)
            .tables(vec!["accounts".to_string()])
            .with_referencing(true),
    )
    .unwrap();
    assert_eq!(full_ref.tables.len(), 3, "tables: {:?}", full_ref.tables);
    assert!(full_ref.outside_referencing_tables.is_empty());
}

/// A long integer `IN` list is one disjunction built in one pass: with a
/// fold of binary `or`, each step rescanned every earlier value, and 20,000
/// values took minutes.
#[test]
fn long_integer_in_list_imports_in_one_pass() {
    let values: Vec<String> = (0..20_000).map(|i| i.to_string()).collect();
    let sql = format!(
        "CREATE TABLE t (x INTEGER CHECK (x IN ({}, 0, 7)));",
        values.join(", ")
    );
    let started = std::time::Instant::now();
    let imp = elinvar_als::import_sql("in.sql", &sql).unwrap();
    assert!(
        started.elapsed() < std::time::Duration::from_secs(30),
        "took {:?}",
        started.elapsed()
    );
    // Every value once, the repeated 0 and 7 dropped, in the order written.
    assert!(
        imp.model.contains("int[x_sql] = 0 or int[x_sql] = 1 or"),
        "{}",
        &imp.model[..400]
    );
    assert!(imp.model.contains("or int[x_sql] = 19999)"));
    assert_eq!(imp.model.matches("int[x_sql] = 7 ").count(), 1);
}

/// SQL.md section 3 and AGENTS.md law 20: what the importer does not read is
/// listed as skipped, never dropped in silence, and `DROP VIEW` removes the
/// view (SQL.md section 2.1).
#[test]
fn unread_clauses_are_skipped_and_dropped_views_are_gone() {
    let reasons = |sql: &str| -> Vec<(String, String)> {
        let imp = elinvar_als::import_sql("schema.sql", sql).unwrap();
        imp.skipped.into_iter().map(|s| (s.sql, s.reason)).collect()
    };
    let r = reasons(
        "CREATE TABLE p (id INTEGER PRIMARY KEY);
         CREATE TABLE c (id INTEGER PRIMARY KEY,
           p INTEGER DEFAULT 1 REFERENCES p(id) ON DELETE SET DEFAULT);",
    );
    assert!(
        r.iter()
            .any(|(_, why)| why.starts_with("ON DELETE SET DEFAULT is not read")),
        "{r:?}"
    );

    let r = reasons(
        "CREATE TABLE r (id INTEGER PRIMARY KEY, room INTEGER, exclude INTEGER,
           EXCLUDE USING gist (room WITH =));",
    );
    assert_eq!(
        r,
        [(
            "EXCLUDE USING gist (room WITH =)".to_string(),
            "EXCLUDE constraint is not read".to_string()
        )]
    );

    let r = reasons(
        "CREATE TABLE e (id INTEGER PRIMARY KEY DEFAULT nextval('s'),
           at TIMESTAMP DEFAULT now() NOT NULL, a TEXT STORAGE PLAIN,
           b INTEGER ON CONFLICT REPLACE, c INTEGER NOT NULL DEFERRABLE INITIALLY DEFERRED);",
    );
    let sqls: Vec<&str> = r.iter().map(|(s, _)| s.as_str()).collect();
    assert_eq!(sqls, ["DEFAULT now()", "ON CONFLICT REPLACE"], "{r:?}");

    let imp = elinvar_als::import_sql(
        "schema.sql",
        "CREATE TABLE t (id INTEGER PRIMARY KEY);
         CREATE VIEW v AS SELECT id FROM t;
         CREATE VIEW w AS SELECT id FROM t;
         DROP VIEW IF EXISTS v;",
    )
    .unwrap();
    assert_eq!(imp.views, ["w"]);
}

/// SQL.md section 3: a trigger the importer does not read is skipped whole,
/// so the statements of its body are not read as statements of the schema.
#[test]
fn an_unread_trigger_is_skipped_whole() {
    let imp = elinvar_als::import_sql_with(
        "schema.sql",
        "CREATE TABLE t (id INTEGER PRIMARY KEY, v INTEGER NOT NULL);
         CREATE TRIGGER t_odd AFTER INSERT ON t FOR EACH ROW WHEN NEW.v > 0 BEGIN
           UPDATE t SET v = (SELECT max(v) FROM t GROUP BY id) WHERE id = NEW.id;
           DELETE FROM t WHERE v < 0;
         END;
         CREATE TABLE u (id INTEGER PRIMARY KEY);",
        &elinvar_als::SqlImportOptions::new().temporal(true),
    )
    .unwrap();
    assert_eq!(imp.tables, ["t", "u"]);
    assert_eq!(imp.skipped.len(), 1, "{:?}", imp.skipped);
    assert!(imp.skipped[0].sql.starts_with("CREATE TRIGGER t_odd"));
    assert!(imp.skipped[0].sql.contains("END"), "{}", imp.skipped[0].sql);
    assert!(imp.ignored.is_empty(), "{:?}", imp.ignored);
}

/// SQL.md section 3: in static mode a trigger is skipped, and a later
/// `DROP TRIGGER` takes the skip back, since the schema no longer has it.
#[test]
fn a_dropped_trigger_is_not_skipped_in_static_mode() {
    let imp = elinvar_als::import_sql_with(
        "schema.sql",
        "CREATE TABLE t (id INTEGER PRIMARY KEY, v INTEGER NOT NULL);
         CREATE TRIGGER IF NOT EXISTS t_pos BEFORE INSERT ON t
           WHEN NEW.v < 0 BEGIN SELECT RAISE(ABORT, 'neg'); END;
         CREATE TRIGGER t_keep BEFORE UPDATE OF v ON t
           WHEN NEW.v < 0 BEGIN SELECT RAISE(ABORT, 'neg'); END;
         DROP TRIGGER t_pos;",
        &elinvar_als::SqlImportOptions::new(),
    )
    .unwrap();
    assert_eq!(imp.skipped.len(), 1, "{:?}", imp.skipped);
    assert!(imp.skipped[0].sql.contains("t_keep"), "{:?}", imp.skipped);
    assert!(imp.ignored.is_empty(), "{:?}", imp.ignored);
}
