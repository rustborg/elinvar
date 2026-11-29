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
