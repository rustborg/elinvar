//! DESIGN.md sections 9.3 and 9.7: the command line and the MCP server, run
//! as a user or an agent runs them.

#![allow(clippy::unwrap_used)] // test helpers, as clippy.toml allows in tests

use serde_json::Value;
use std::io::Write;
use std::process::{Command, Stdio};

const BIN: &str = env!("CARGO_BIN_EXE_elinvar");

fn hole(name: &str) -> Option<String> {
    let path = format!("{}/../../corpus/holes/{name}", env!("CARGO_MANIFEST_DIR"));
    if std::path::Path::new(&path).exists() {
        Some(path)
    } else if !std::path::Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../../Cargo.toml"))
        .exists()
    {
        // Unpacked crate tarball without the workspace's corpus/ directory.
        None
    } else {
        panic!("missing workspace hole file `{path}`");
    }
}

fn elinvar(args: &[&str]) -> (i32, String) {
    let out = Command::new(BIN).args(args).output().unwrap();
    (
        out.status.code().unwrap(),
        String::from_utf8(out.stdout).unwrap(),
    )
}

fn elinvar_stdin(args: &[&str], input: &str) -> (i32, String) {
    let mut child = Command::new(BIN)
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(input.as_bytes())
        .unwrap();
    let out = child.wait_with_output().unwrap();
    (
        out.status.code().unwrap(),
        String::from_utf8(out.stdout).unwrap(),
    )
}

#[test]
fn check_exit_statuses_and_json() {
    let Some(file) = hole("hierarchy.als") else {
        return;
    };
    // W16: `EveryoneHasATop` has `expect 1` and finds a counterexample, so `expect` is met -> exit 0.
    let (code, text) = elinvar(&["check", &file, "EveryoneHasATop"]);
    assert_eq!(code, 0, "{text}");
    assert!(text.contains("COUNTEREXAMPLE"));
    assert!(text.contains("[expect 1: met]"), "{text}");
    let (code, json) = elinvar(&["check", &file, "EveryoneHasATop", "--json"]);
    assert_eq!(code, 0);
    let v: Value = serde_json::from_str(&json).unwrap();
    assert_eq!(v["verdict"], "counterexample");
    assert_eq!(v["expect"], 1);
    assert_eq!(v["expect_met"], true);
    assert_eq!(v["elinvar"], 1);
    let (code, _) = elinvar(&["check", &file, "check$2"]);
    assert_eq!(code, 0);

    // Without `expect`, a counterexample exits 1; with an unmet `expect`, exit 1.
    let (code, text) = elinvar_stdin(
        &["check", "-"],
        "sig A { r: lone A }\ncheck NoSelf { no a: A | a in a.r } for 2\n",
    );
    assert_eq!(code, 1, "{text}");
    let (code, text) = elinvar_stdin(
        &["check", "-"],
        "sig A { r: lone A }\ncheck NoSelf { no a: A | a in a.r } for 2 expect 0\n",
    );
    assert_eq!(code, 1, "{text}");
    assert!(text.contains("[expect 0: NOT MET]"), "{text}");
}

#[test]
fn errors_exit_3_with_codes() {
    let dir = std::env::temp_dir().join(format!("elinvar-cli-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let bad = dir.join("bad.als");
    std::fs::write(&bad, "sig A {}\nfact { some B }\ncheck { no A }").unwrap();
    let (code, json) = elinvar(&["check", bad.to_str().unwrap(), "--json"]);
    assert_eq!(code, 3);
    let v: Value = serde_json::from_str(&json).unwrap();
    assert_eq!(v["errors"][0]["code"], "als.unknown_name");
    assert_eq!(v["errors"][0]["place"]["line"], 2);
    if let Some(h) = hole("hierarchy.als") {
        let (code, _) = elinvar(&["check", &h, "NoSuch"]);
        assert_eq!(code, 3);
    }
}

#[test]
fn vacuous_exits_2() {
    let dir = std::env::temp_dir().join(format!("elinvar-cli-v-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let f = dir.join("v.als");
    std::fs::write(
        &f,
        "sig A {}\nfact { some A and no A }\ncheck { no A } for 2",
    )
    .unwrap();
    let (code, text) = elinvar(&["check", f.to_str().unwrap()]);
    assert_eq!(code, 2, "{text}");
    assert!(text.contains("VACUOUS"));
}

#[test]
fn eval_on_a_result() {
    let Some(file) = hole("sharing.als") else {
        return;
    };
    let (_, json) = elinvar(&["check", &file, "NotesNeedAccess", "--json"]);
    let dir = std::env::temp_dir().join(format!("elinvar-cli-e-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let result = dir.join("result.json");
    std::fs::write(&result, json).unwrap();
    let r = result.to_str().unwrap();
    let (code, text) = elinvar(&["eval", &file, r, "Item.canOpen", "--state", "2"]);
    assert_eq!(code, 0, "{text}");
    assert_eq!(text.trim(), "{Person1}");
    let (code, text) = elinvar(&["eval", &file, r, "some notes", "--state", "3"]);
    assert_eq!((code, text.trim()), (0, "true"));
}

/// DESIGN.md 9.3: `eval` leaves out a relation of the result that the model
/// does not have, such as a witness, whatever it holds; and a result it
/// cannot read is an `eval.result` error, never quietly read in part
/// (AGENTS.md law 20).
#[test]
fn eval_reads_results_strictly_but_leaves_out_unknown_relations() {
    let Some(file) = hole("sharing.als") else {
        return;
    };
    let (_, json) = elinvar(&["check", &file, "NotesNeedAccess", "--json"]);
    let mut v: Value = serde_json::from_str(&json).unwrap();
    v["trace"]["fixed"]["relations"]
        .as_array_mut()
        .unwrap()
        .push(serde_json::json!({ "name": "$w", "arity": 1 }));
    let dir = std::env::temp_dir().join(format!("elinvar-cli-w-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let result = dir.join("witness.json");
    std::fs::write(&result, v.to_string()).unwrap();
    let (code, text) = elinvar(&["eval", &file, result.to_str().unwrap(), "some notes"]);
    assert_eq!(code, 0, "{text}");

    let mut bad: Value = serde_json::from_str(&json).unwrap();
    bad["trace"]["fixed"]["atoms"]
        .as_array_mut()
        .unwrap()
        .push(serde_json::json!(7));
    let result = dir.join("bad_atom.json");
    std::fs::write(&result, bad.to_string()).unwrap();
    let (code, out) = elinvar(&["eval", &file, result.to_str().unwrap(), "univ", "--json"]);
    assert_eq!(code, 3, "{out}");
    let out: Value = serde_json::from_str(&out).unwrap();
    assert_eq!(out["errors"][0]["code"], "eval.result");
}

#[test]
fn explain_and_help() {
    let (code, text) = elinvar(&["explain", "arity.mismatch"]);
    assert_eq!(code, 0);
    assert!(text.contains("fix:"));
    let (code, text) = elinvar(&["explain", "schema:result"]);
    assert_eq!(code, 0);
    let _: Value = serde_json::from_str(&text).unwrap();
    let (_, text) = elinvar(&["explain"]);
    for code in [
        "universe.empty",
        "model.no_scope",
        "als.syntax",
        "eval.result",
    ] {
        assert!(text.contains(code), "{code}");
    }
    for verb in [
        "check", "run", "tests", "accepts", "diff", "import", "render", "eval", "explain", "serve",
    ] {
        let (code, text) = elinvar(&[verb, "--help"]);
        assert_eq!(code, 0, "{verb}");
        // Each verb's own help, not the general usage.
        assert!(
            text.starts_with(&format!("elinvar {verb} ")),
            "{verb}: {text}"
        );
    }
}

/// DESIGN.md section 9.3: arguments a verb cannot use exit 3 with a message
/// that names them, and `serve` without a mode is an error, not a server.
#[test]
fn unusable_arguments_exit_3() {
    let result = elinvar_stdin(
        &["check", "-", "--json"],
        "sig A { r: set A }\nassert NoLoop { all a: A | a not in a.r }\ncheck NoLoop for 2",
    )
    .1;
    for (args, message) in [
        (&["serve"][..], "`serve` needs a mode: `--mcp`"),
        (
            &["render", "-", "--format", "svg"][..],
            "unknown format `svg`",
        ),
        (&["render", "-", "--format"][..], "--format needs"),
    ] {
        let mut child = Command::new(BIN)
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        // The binary refuses the arguments without reading stdin, and may
        // exit before the write ends: a broken pipe is that refusal, not a
        // failure. The exit code and message below decide the test.
        let written = child.stdin.take().unwrap().write_all(result.as_bytes());
        if let Err(e) = written {
            assert_eq!(e.kind(), std::io::ErrorKind::BrokenPipe, "{args:?}: {e}");
        }
        let out = child.wait_with_output().unwrap();
        let err = String::from_utf8(out.stderr).unwrap();
        assert_eq!(out.status.code(), Some(3), "{args:?}: {err}");
        assert!(err.contains(message), "{args:?}: {err}");
    }
}

#[test]
fn mcp_session() {
    let Some(access) = hole("access.als") else {
        return;
    };
    let mut child = Command::new(BIN)
        .args(["serve", "--mcp"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let model = std::fs::read_to_string(access).unwrap();
    let call = serde_json::json!({
        "jsonrpc": "2.0", "id": 3, "method": "tools/call",
        "params": { "name": "check", "arguments": { "model": model, "command": "check$1" } }
    });
    let input = format!(
        "{}\n{}\n{}\n{}\n{}\n{}\n{}\n{}\n",
        r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{}}"#,
        r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#,
        r#"{"jsonrpc":"2.0","id":2,"method":"tools/list"}"#,
        call,
        r#"{"jsonrpc":"2.0","id":4,"method":"resources/list"}"#,
        r#"{"jsonrpc":"2.0","id":5,"method":"resources/read","params":{"uri":"skill://elinvar/SKILL.md"}}"#,
        r#"{"jsonrpc":"2.0","id":6,"method":"resources/read","params":{"uri":"elinvar://schema/result-v1.json"}}"#,
        r#"{"jsonrpc":"2.0","id":7,"method":"resources/read","params":{"uri":"skill://elinvar/missing"}}"#,
    );
    child
        .stdin
        .take()
        .unwrap()
        .write_all(input.as_bytes())
        .unwrap();
    let out = child.wait_with_output().unwrap();
    let lines: Vec<Value> = String::from_utf8(out.stdout)
        .unwrap()
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    assert_eq!(lines.len(), 7, "a notification gets no reply");
    assert_eq!(lines[0]["result"]["serverInfo"]["name"], "elinvar");
    assert!(lines[0]["result"]["capabilities"]["resources"].is_object());
    assert!(
        lines[0]["result"]["instructions"]
            .as_str()
            .unwrap()
            .contains("skill://elinvar/SKILL.md")
    );
    let names: Vec<&str> = lines[1]["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["name"].as_str().unwrap())
        .collect();
    assert_eq!(
        names,
        [
            "check",
            "run",
            "diff",
            "import_sql",
            "render",
            "eval",
            "tests",
            "accepts",
            "discover",
            "audit",
            "explain"
        ]
    );
    let text = lines[2]["result"]["content"][0]["text"].as_str().unwrap();
    let result: Value = serde_json::from_str(text).unwrap();
    assert_eq!(result["verdict"], "counterexample");

    let uris: Vec<&str> = lines[3]["result"]["resources"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["uri"].as_str().unwrap())
        .collect();
    assert_eq!(
        uris,
        [
            "skill://elinvar/SKILL.md",
            "elinvar://schema/result-v1.json",
            "elinvar://schema/results-v1.json",
            "elinvar://schema/diff-v1.json",
            "elinvar://schema/import-v1.json",
            "elinvar://schema/render-v1.json",
            "elinvar://schema/eval-v1.json",
            "elinvar://schema/tests-v1.json",
            "elinvar://schema/accepts-v1.json",
            "elinvar://schema/fuzz-v1.json",
            "elinvar://schema/discover-v1.json",
            "elinvar://schema/ci-v1.json",
            "elinvar://schema/audit-v1.json",
            "elinvar://schema/usage-v1.json"
        ]
    );
    let skill_text = lines[4]["result"]["contents"][0]["text"].as_str().unwrap();
    assert!(skill_text.contains("# Elinvar"));
    let schema_text = lines[5]["result"]["contents"][0]["text"].as_str().unwrap();
    let _: Value = serde_json::from_str(schema_text).unwrap();
    assert_eq!(lines[6]["error"]["code"], -32002);
}

#[test]
fn diff_finds_tightened_loosened_diverged_and_equivalent() {
    let dir = std::env::temp_dir().join(format!("elinvar-cli-diff-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let v1 = dir.join("v1.als");
    let v2 = dir.join("v2.als");
    let v3 = dir.join("v3.als");
    let v4 = dir.join("v4.als");
    std::fs::write(&v1, "sig P { knows: set P }\nfact { no knows & iden }").unwrap();
    std::fs::write(
        &v2,
        "sig P { knows: set P }\nfact { no knows & iden }\nfact { knows = ~knows }",
    )
    .unwrap();
    std::fs::write(&v3, "sig P { knows: set P }\nfact { knows = ~knows }").unwrap();
    std::fs::write(&v4, "sig P { knows: set P }\nfact { no (iden & knows) }").unwrap();

    // v1 -> v2: tightened (new adds symmetry).
    let (code, json) = elinvar(&["diff", v1.to_str().unwrap(), v2.to_str().unwrap(), "--json"]);
    assert_eq!(code, 1);
    let val: Value = serde_json::from_str(&json).unwrap();
    assert_eq!(val["verdict"], "tightened");
    assert_eq!(val["only_in_old"]["verdict"], "counterexample");
    assert_eq!(val["only_in_new"]["verdict"], "holds");

    // v2 -> v1: loosened.
    let (code, json) = elinvar(&["diff", v2.to_str().unwrap(), v1.to_str().unwrap(), "--json"]);
    assert_eq!(code, 1);
    let val: Value = serde_json::from_str(&json).unwrap();
    assert_eq!(val["verdict"], "loosened");

    // v1 -> v3: diverged.
    let (code, json) = elinvar(&["diff", v1.to_str().unwrap(), v3.to_str().unwrap(), "--json"]);
    assert_eq!(code, 1);
    let val: Value = serde_json::from_str(&json).unwrap();
    assert_eq!(val["verdict"], "diverged");

    // v1 -> v4: equivalent.
    let (code, json) = elinvar(&["diff", v1.to_str().unwrap(), v4.to_str().unwrap(), "--json"]);
    assert_eq!(code, 0);
    let val: Value = serde_json::from_str(&json).unwrap();
    assert_eq!(val["verdict"], "equivalent");
}

#[test]
fn import_sql_produces_runnable_alloy_model() {
    let dir = std::env::temp_dir().join(format!("elinvar-cli-sql-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let sql = dir.join("schema.sql");
    std::fs::write(
        &sql,
        "CREATE TABLE users (
            id INTEGER PRIMARY KEY,
            email TEXT NOT NULL UNIQUE
        );
        CREATE TABLE orders (
            id INTEGER PRIMARY KEY,
            user_id INTEGER NOT NULL REFERENCES users(id),
            status TEXT NOT NULL CHECK (status IN ('open', 'closed')),
            amount INTEGER NOT NULL CHECK (amount >= 0)
        );",
    )
    .unwrap();
    let (code, als) = elinvar(&["import", sql.to_str().unwrap()]);
    assert_eq!(code, 0, "{als}");
    assert!(als.contains("sig users"));
    assert!(als.contains("sig orders"));
    assert!(als.contains("user_id: one users"));

    // The generated model runs cleanly and finds an instance, and enforces its
    // CHECK and UNIQUE constraints.
    let als_path = dir.join("schema.als");
    let with_checks = format!(
        "{als}\n\
         assert NonNegativeAmount {{ all o: orders | int[o.amount] >= 0 }}\n\
         check NonNegativeAmount for 3\n\
         assert UniqueEmail {{ all disj u1, u2: users | u1.email != u2.email }}\n\
         check UniqueEmail for 3\n"
    );
    std::fs::write(&als_path, with_checks).unwrap();
    let (code, out) = elinvar(&["run", als_path.to_str().unwrap(), "Show"]);
    assert_eq!(code, 0, "{out}");
    let (code, out) = elinvar(&["check", als_path.to_str().unwrap()]);
    assert_eq!(code, 0, "{out}");

    // N1: skipped rules reported in JSON, stderr, and rejected by `--strict`.
    let skipped_sql = dir.join("skipped.sql");
    std::fs::write(
        &skipped_sql,
        "CREATE TABLE t (id INTEGER PRIMARY KEY, code TEXT CHECK (hex(code) = '41'), note TEXT);\n",
    )
    .unwrap();
    let (code, json_out) = elinvar(&["import", skipped_sql.to_str().unwrap(), "--json"]);
    assert_eq!(code, 0, "{json_out}");
    let v: serde_json::Value = serde_json::from_str(&json_out).unwrap();
    assert_eq!(v["skipped"].as_array().unwrap().len(), 1);
    let (code, strict_out) = elinvar(&["import", skipped_sql.to_str().unwrap(), "--strict"]);
    assert_eq!(code, 3, "{strict_out}");
    assert!(strict_out.contains("sql.skipped"), "{strict_out}");

    // W3: `--only-ruled` omits unreferenced columns.
    let (code, filtered) = elinvar(&["import", skipped_sql.to_str().unwrap(), "--only-ruled"]);
    assert_eq!(code, 0, "{filtered}");
    assert!(!filtered.contains("note"), "{filtered}");

    // N6: `--temporal` emits `var` tables, insert/update/delete steps, and triggers.
    let trig_sql = dir.join("trig.sql");
    std::fs::write(
        &trig_sql,
        "CREATE TABLE items (id INTEGER PRIMARY KEY);\n\
         CREATE TRIGGER keep_items BEFORE DELETE ON items BEGIN SELECT RAISE(ABORT, 'kept'); END;\n",
    )
    .unwrap();
    let (code, temporal_als) = elinvar(&[
        "import",
        trig_sql.to_str().unwrap(),
        "--temporal",
        "--strict",
    ]);
    assert_eq!(code, 0, "{temporal_als}");
    assert!(temporal_als.contains("var sig items"), "{temporal_als}");
    assert!(temporal_als.contains("pred delete_items"), "{temporal_als}");
    let temporal_path = dir.join("trig.als");
    std::fs::write(&temporal_path, temporal_als).unwrap();
    let (code, run_out) = elinvar(&["run", temporal_path.to_str().unwrap(), "Show"]);
    assert_eq!(code, 0, "{run_out}");

    // W2: `elinvar render result.json --sql` turns a trace into SQL statements.
    let (code, run_json) = elinvar(&["run", temporal_path.to_str().unwrap(), "Show", "--json"]);
    assert_eq!(code, 0, "{run_json}");
    let res_path = dir.join("trig_result.json");
    std::fs::write(&res_path, run_json).unwrap();
    let (code, replay_sql) = elinvar(&["render", res_path.to_str().unwrap(), "--sql"]);
    assert_eq!(code, 0, "{replay_sql}");
    assert!(
        replay_sql.starts_with("PRAGMA foreign_keys = ON;"),
        "{replay_sql}"
    );
    assert!(replay_sql.contains("-- state 0 (start)"), "{replay_sql}");

    // W2 on static imported model (users + orders with FK and enum).
    let (code, static_json) = elinvar(&["run", als_path.to_str().unwrap(), "Show", "--json"]);
    assert_eq!(code, 0, "{static_json}");
    let static_res = dir.join("static_result.json");
    std::fs::write(&static_res, static_json).unwrap();
    let (code, static_sql) = elinvar(&["render", static_res.to_str().unwrap(), "--sql"]);
    assert_eq!(code, 0, "{static_sql}");
    assert!(
        static_sql.starts_with("PRAGMA foreign_keys = ON;"),
        "{static_sql}"
    );

    // W8: `elinvar diff old.sql new.sql` compares two schemas strictly and
    // reports newly refused/allowed rows as SQL.
    let old_sql = dir.join("old.sql");
    let new_sql = dir.join("new.sql");
    std::fs::write(
        &old_sql,
        "CREATE TABLE people (id INTEGER PRIMARY KEY, age INTEGER NOT NULL CHECK (age >= 18));\n",
    )
    .unwrap();
    std::fs::write(
        &new_sql,
        "CREATE TABLE people (id INTEGER PRIMARY KEY, age INTEGER NOT NULL CHECK (age >= 21));\n",
    )
    .unwrap();
    let (code, diff_out) = elinvar(&["diff", old_sql.to_str().unwrap(), new_sql.to_str().unwrap()]);
    assert_eq!(code, 1, "{diff_out}");
    assert!(diff_out.contains("diff: tightened"), "{diff_out}");
    assert!(diff_out.contains("INSERT INTO people"), "{diff_out}");

    // W8 + N1: diff refuses SQL schemas with skipped rules so an unread rule
    // is never mistaken for a migration difference.
    let bad_sql = dir.join("bad.sql");
    std::fs::write(
        &bad_sql,
        "CREATE TABLE people (id INTEGER PRIMARY KEY, age INTEGER NOT NULL CHECK (length(age) > 0));\n",
    )
    .unwrap();
    let (code, diff_err) = elinvar(&["diff", old_sql.to_str().unwrap(), bad_sql.to_str().unwrap()]);
    assert_eq!(code, 3, "{diff_err}");
    assert!(diff_err.contains("sql.skipped"), "{diff_err}");
}

#[test]
fn render_dot_and_mermaid_for_instance_and_trace() {
    let dir = std::env::temp_dir().join(format!("elinvar-cli-render-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();

    // Static instance (hierarchy counterexample).
    let Some(hierarchy) = hole("hierarchy.als") else {
        return;
    };
    let (_, json) = elinvar(&["check", &hierarchy, "EveryoneHasATop", "--json"]);
    let inst_res = dir.join("hierarchy.json");
    std::fs::write(&inst_res, json).unwrap();
    let (code, dot) = elinvar(&["render", inst_res.to_str().unwrap(), "--dot"]);
    assert_eq!(code, 0, "{dot}");
    assert!(dot.starts_with("digraph elinvar {"));
    assert!(dot.contains("manager"));
    let (code, mmd) = elinvar(&["render", inst_res.to_str().unwrap(), "--mermaid"]);
    assert_eq!(code, 0, "{mmd}");
    assert!(mmd.starts_with("flowchart LR"));
    assert!(mmd.contains("manager"));

    // Temporal trace (sharing counterexample), full and single state.
    let Some(sharing) = hole("sharing.als") else {
        return;
    };
    let (_, json) = elinvar(&["check", &sharing, "NotesNeedAccess", "--json"]);
    let trace_res = dir.join("sharing.json");
    std::fs::write(&trace_res, json).unwrap();
    let (code, dot) = elinvar(&["render", trace_res.to_str().unwrap(), "--dot"]);
    assert_eq!(code, 0, "{dot}");
    assert!(dot.contains("subgraph cluster_state_0"));
    assert!(dot.contains("subgraph cluster_state_3"));
    // The changing relation is drawn in the states that hold it.
    assert!(
        dot.contains(r#""s3_Item0" -> "s3_Person0" [label="shared"]"#),
        "{dot}"
    );
    let (code, mmd) = elinvar(&["render", trace_res.to_str().unwrap(), "--mermaid"]);
    assert_eq!(code, 0, "{mmd}");
    assert!(mmd.contains(r#"subgraph state_3["state 3"]"#), "{mmd}");
    assert!(
        mmd.contains(r#"s3_Item0 -->|"shared"| s3_Person0"#),
        "{mmd}"
    );
    let (code, dot) = elinvar(&[
        "render",
        trace_res.to_str().unwrap(),
        "--dot",
        "--state",
        "2",
    ]);
    assert_eq!(code, 0, "{dot}");
    assert!(dot.contains(r#"label="state 2";"#), "{dot}");
    assert!(
        dot.contains(r#""Item0" -> "Person0" [label="shared"]"#),
        "{dot}"
    );
    let (code, json) = elinvar(&[
        "render",
        trace_res.to_str().unwrap(),
        "--state",
        "2",
        "--json",
    ]);
    assert_eq!(code, 0, "{json}");
    let v: Value = serde_json::from_str(&json).unwrap();
    assert_eq!(v["format"], "dot");
    assert_eq!(v["state"], 2);
    assert!(
        v["diagram"]
            .as_str()
            .unwrap()
            .starts_with("digraph elinvar {")
    );
    let (code, mmd) = elinvar(&[
        "render",
        trace_res.to_str().unwrap(),
        "--format",
        "mermaid",
        "--state",
        "2",
    ]);
    assert_eq!(code, 0, "{mmd}");
    assert!(mmd.starts_with("flowchart LR"));
    assert!(mmd.contains("shared"));
}

#[test]
fn stdin_version_explain_skill_and_json_cli_errors() {
    // 1. Stdin (`-`) on check, import, and piped check -> render.
    let model = "sig A { r: set A }\nassert NoLoop { all a: A | a not in a.r }\ncheck NoLoop for 2";
    let (code, json) = elinvar_stdin(&["check", "-", "--json"], model);
    assert_eq!(code, 1, "{json}");
    let v: Value = serde_json::from_str(&json).unwrap();
    assert_eq!(v["verdict"], "counterexample");

    let (code, mmd) = elinvar_stdin(&["render", "-", "--mermaid"], &json);
    assert_eq!(code, 0, "{mmd}");
    assert!(mmd.starts_with("flowchart LR"));

    let (code, als) = elinvar_stdin(
        &["import", "-"],
        "CREATE TABLE t (id INTEGER PRIMARY KEY, name TEXT NOT NULL);",
    );
    assert_eq!(code, 0, "{als}");
    assert!(als.contains("sig t"));

    // Rejecting `-` for both inputs in a two-file verb, as JSON when requested.
    let (code, err) = elinvar_stdin(&["diff", "-", "-", "--json"], "");
    assert_eq!(code, 3, "{err}");
    let v: Value = serde_json::from_str(&err).unwrap();
    assert!(v["error"].as_str().unwrap().contains("stdin"));

    // 2. Embedded SKILL.md via `explain skill`.
    let (code, skill) = elinvar(&["explain", "skill"]);
    assert_eq!(code, 0);
    assert!(skill.contains("# Elinvar"));
    assert!(skill.contains("elinvar explain skill"));
    let (code, skill_json) = elinvar(&["explain", "skill", "--json"]);
    assert_eq!(code, 0);
    let v: Value = serde_json::from_str(&skill_json).unwrap();
    assert_eq!(v["subject"], "skill");
    assert_eq!(v["content"].as_str().unwrap(), skill);

    // 3. `--version` and `-V`, plain and JSON.
    let (code, ver) = elinvar(&["--version"]);
    assert_eq!(code, 0);
    assert!(ver.starts_with("elinvar "));
    let (code, ver_short) = elinvar(&["-V"]);
    assert_eq!(code, 0);
    assert_eq!(ver_short, ver);
    let (code, ver_json) = elinvar(&["--version", "--json"]);
    assert_eq!(code, 0);
    let v: Value = serde_json::from_str(&ver_json).unwrap();
    assert_eq!(v["elinvar"], 1);
    assert!(v["version"].as_str().is_some());

    // 4. Structured JSON errors on bad flags, unknown verbs, and missing
    // files, each with a stable code that `explain` knows (schema:usage).
    for (args, want) in [
        (&["check", "--json", "--bogus"][..], "cli.usage"),
        (&["nosuchverb", "--json"][..], "cli.usage"),
        (
            &["check", "/nonexistent-elinvar-model.als", "--json"][..],
            "cli.input",
        ),
        (
            &["import", "/nonexistent-elinvar-dir/", "--json"][..],
            "cli.input",
        ),
        (
            &[
                "eval",
                "/nonexistent-elinvar-model.als",
                "/x.json",
                "A",
                "--json",
            ][..],
            "cli.input",
        ),
    ] {
        let (code, out) = elinvar(args);
        assert_eq!(code, 3, "{args:?}: {out}");
        let v: Value = serde_json::from_str(&out).unwrap();
        assert_eq!(v["elinvar"], 1);
        assert_eq!(v["code"], want, "{args:?}: {out}");
        assert!(v["error"].as_str().is_some());
        let keys: Vec<&String> = v.as_object().unwrap().keys().collect();
        assert_eq!(keys, ["code", "elinvar", "error", "help"], "{out}");
        let (c, explained) = elinvar(&["explain", want]);
        assert_eq!(c, 0, "{explained}");
    }
    // The same refusal in text, on stderr, names its code.
    let text = Command::new(BIN)
        .args(["check", "/nonexistent-elinvar-model.als"])
        .output()
        .unwrap();
    assert_eq!(text.status.code(), Some(3));
    let text = String::from_utf8(text.stderr).unwrap();
    assert!(text.contains("error[cli.input]: cannot read"), "{text}");
    // A result that is not JSON is an input refusal too.
    let not_json =
        std::env::temp_dir().join(format!("elinvar_notjson_{}.json", std::process::id()));
    std::fs::write(&not_json, "not json").unwrap();
    let (code, out) = elinvar_stdin(
        &["eval", "-", not_json.to_str().unwrap(), "A", "--json"],
        "sig A {}\nrun {}\n",
    );
    let _ = std::fs::remove_file(&not_json);
    assert_eq!(code, 3, "{out}");
    let v: Value = serde_json::from_str(&out).unwrap();
    assert_eq!(v["code"], "cli.input", "{out}");
    assert!(out.contains("is not JSON"), "{out}");
}

#[test]
fn render_trace_preserves_n_underscore_names_and_mcp_blocks_local_open() {
    // Trace with `n_` in both sig/atom and field names renders without corruption.
    let model = "sig Person_n { var in_stock: set Person_n }
fact { no in_stock and always (in_stock' = Person_n -> Person_n) }
assert NeverStocked { always no in_stock }
check NeverStocked for 1 but 2 steps";
    let (code, json) = elinvar_stdin(&["check", "-", "--json"], model);
    assert_eq!(code, 1, "{json}");
    let (code, mmd) = elinvar_stdin(&["render", "-", "--mermaid"], &json);
    assert_eq!(code, 0, "{mmd}");
    assert!(mmd.contains("in_stock"), "{mmd}");
    assert!(mmd.contains("Person_n0"), "{mmd}");
    assert!(!mmd.contains("is0_stock"), "{mmd}");

    // Local module loading works for file-based `check` and `eval`, but NOT for
    // inline MCP calls (sandboxing).
    let dir = std::env::temp_dir().join(format!("elinvar-cli-mod-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let helper = dir.join("local_helper.als");
    let main_als = dir.join("main.als");
    std::fs::write(&helper, "sig Helper {}").unwrap();
    std::fs::write(
        &main_als,
        "open local_helper\nsig Box { h: one Helper }\nrun Show { some Box } for 2\n",
    )
    .unwrap();
    let (code, run_json) = elinvar(&["run", main_als.to_str().unwrap(), "Show", "--json"]);
    assert_eq!(code, 0, "{run_json}");
    let res_path = dir.join("run.json");
    std::fs::write(&res_path, &run_json).unwrap();
    let (code, eval_out) = elinvar(&[
        "eval",
        main_als.to_str().unwrap(),
        res_path.to_str().unwrap(),
        "some Box.h",
    ]);
    assert_eq!((code, eval_out.trim()), (0, "true"));

    // Running MCP from `dir` with `open local_helper` must NOT read `local_helper.als`.
    let mut child = Command::new(BIN)
        .current_dir(&dir)
        .args(["serve", "--mcp"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let req = serde_json::json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "tools/call",
        "params": {
            "name": "run",
            "arguments": {
                "model": "open local_helper\nsig Box { h: one Helper }\nrun Show { some Box } for 2\n"
            }
        }
    });
    child
        .stdin
        .take()
        .unwrap()
        .write_all(format!("{req}\n").as_bytes())
        .unwrap();
    let out = child.wait_with_output().unwrap();
    let line = String::from_utf8(out.stdout).unwrap();
    let reply: Value = serde_json::from_str(line.trim()).unwrap();
    let content = reply["result"]["content"][0]["text"].as_str().unwrap();
    let body: Value = serde_json::from_str(content).unwrap();
    assert!(
        !body["errors"].as_array().unwrap().is_empty(),
        "MCP must not load local_helper.als from disk: {body}"
    );
    assert_eq!(reply["result"]["isError"], true);
}

#[test]
fn cli_and_mcp_reject_unknown_or_inapplicable_flags_and_bad_types() {
    // Unknown single-dash flag, inapplicable flags, and extra explain arg exit 3.
    for args in [
        &["check", "-x", "--json"][..],
        &["run", "-", "--explain", "--all", "--json"][..],
        &["import", "-", "--scope", "3", "--json"][..],
        &["check", "-", "--mermaid", "--json"][..],
        &["explain", "a", "b", "--json"][..],
    ] {
        let (code, out) = elinvar_stdin(args, "");
        assert_eq!(code, 3, "{args:?}: {out}");
        let v: Value = serde_json::from_str(&out).unwrap();
        assert_eq!(v["elinvar"], 1);
        assert!(v["error"].as_str().is_some());
    }

    // Wrong-typed MCP argument returns a tool error instead of being silently ignored.
    let bad_req = serde_json::json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "tools/call",
        "params": {
            "name": "check",
            "arguments": {
                "model": "sig A {} check { no A } for 2",
                "scope": "three"
            }
        }
    });
    let reply = elinvar::cli::mcp::handle(&bad_req).unwrap();
    assert_eq!(reply["result"]["isError"], true);
    assert!(
        reply["result"]["content"][0]["text"]
            .as_str()
            .unwrap()
            .contains("scope")
    );
}

#[test]
fn mcp_all_tools_ping_unknown_method_and_replay() {
    // 1. ping and unknown method.
    let ping = elinvar::cli::mcp::handle(&serde_json::json!({
        "jsonrpc": "2.0", "id": 1, "method": "ping"
    }))
    .unwrap();
    assert!(ping["result"].is_object());

    let bad_method = elinvar::cli::mcp::handle(&serde_json::json!({
        "jsonrpc": "2.0", "id": 2, "method": "no/such"
    }))
    .unwrap();
    assert_eq!(bad_method["error"]["code"], -32601);

    // 2. Notification returns None.
    assert!(
        elinvar::cli::mcp::handle(&serde_json::json!({
            "jsonrpc": "2.0", "method": "notifications/initialized"
        }))
        .is_none()
    );

    // 3. `run`, `eval`, `render`, `diff`, `import_sql`, `explain`, and unknown tool.
    let model = "sig A { r: set A }\nrun Show { some r } for 2";
    let run_reply = elinvar::cli::mcp::handle(&serde_json::json!({
        "jsonrpc": "2.0", "id": 3, "method": "tools/call",
        "params": { "name": "run", "arguments": { "model": model, "command": "Show", "scope": 2 } }
    }))
    .unwrap();
    assert_eq!(run_reply["result"]["isError"], false);
    let result_obj = run_reply["result"]["structuredContent"].clone();
    assert_eq!(result_obj["verdict"], "found");

    let eval_reply = elinvar::cli::mcp::handle(&serde_json::json!({
        "jsonrpc": "2.0", "id": 4, "method": "tools/call",
        "params": {
            "name": "eval",
            "arguments": { "model": model, "result": result_obj, "expression": "some r", "state": 0 }
        }
    }))
    .unwrap();
    assert_eq!(eval_reply["result"]["isError"], false);
    assert_eq!(eval_reply["result"]["structuredContent"]["value"], true);

    let render_reply = elinvar::cli::mcp::handle(&serde_json::json!({
        "jsonrpc": "2.0", "id": 5, "method": "tools/call",
        "params": { "name": "render", "arguments": { "result": result_obj, "format": "mermaid" } }
    }))
    .unwrap();
    assert_eq!(render_reply["result"]["isError"], false);
    assert!(
        render_reply["result"]["structuredContent"]["diagram"]
            .as_str()
            .unwrap()
            .starts_with("flowchart LR")
    );

    let diff_reply = elinvar::cli::mcp::handle(&serde_json::json!({
        "jsonrpc": "2.0", "id": 6, "method": "tools/call",
        "params": {
            "name": "diff",
            "arguments": {
                "old_model": "sig A { r: set A }",
                "new_model": "sig A { r: set A }\nfact { no r & iden }",
                "scope": 2
            }
        }
    }))
    .unwrap();
    assert_eq!(diff_reply["result"]["isError"], false);
    assert_eq!(
        diff_reply["result"]["structuredContent"]["verdict"],
        "tightened"
    );

    let sql_reply = elinvar::cli::mcp::handle(&serde_json::json!({
        "jsonrpc": "2.0", "id": 7, "method": "tools/call",
        "params": {
            "name": "import_sql",
            "arguments": { "sql": "CREATE TABLE t (id INTEGER PRIMARY KEY);" }
        }
    }))
    .unwrap();
    assert_eq!(sql_reply["result"]["isError"], false);
    assert_eq!(sql_reply["result"]["structuredContent"]["tables"][0], "t");

    let explain_reply = elinvar::cli::mcp::handle(&serde_json::json!({
        "jsonrpc": "2.0", "id": 8, "method": "tools/call",
        "params": { "name": "explain", "arguments": { "code": "arity.mismatch" } }
    }))
    .unwrap();
    assert_eq!(explain_reply["result"]["isError"], false);
    assert_eq!(
        explain_reply["result"]["structuredContent"]["code"],
        "arity.mismatch"
    );

    // MCP 2025-06-18, server/tools, "Error Handling": an unknown tool is a
    // protocol error, -32602.
    let unknown_tool = elinvar::cli::mcp::handle(&serde_json::json!({
        "jsonrpc": "2.0", "id": 9, "method": "tools/call",
        "params": { "name": "nope", "arguments": {} }
    }))
    .unwrap();
    assert_eq!(unknown_tool["error"]["code"], -32602, "{unknown_tool}");

    // AGENTS.md law 20: an argument the tool's inputSchema does not list is
    // refused as a tool error the agent can correct, naming what it takes.
    let unknown_arg = elinvar::cli::mcp::handle(&serde_json::json!({
        "jsonrpc": "2.0", "id": 10, "method": "tools/call",
        "params": { "name": "check", "arguments": { "model": model, "scopee": 3 } }
    }))
    .unwrap();
    assert_eq!(unknown_arg["result"]["isError"], true, "{unknown_arg}");
    let text = unknown_arg["result"]["content"][0]["text"]
        .as_str()
        .unwrap();
    assert!(
        text.contains("`scopee`") && text.contains("scope"),
        "{text}"
    );

    // JSON-RPC 2.0 section 5 and MCP 2025-06-18: malformed requests and
    // batches are answered with -32600, never dropped.
    for (msg, code) in [
        (
            serde_json::json!([{ "jsonrpc": "2.0", "id": 1, "method": "ping" }]),
            -32600,
        ),
        (serde_json::json!([]), -32600),
        (serde_json::json!("ping"), -32600),
        (serde_json::json!({ "jsonrpc": "2.0", "id": 11 }), -32600),
        (serde_json::json!({ "id": 12, "method": "ping" }), -32600),
        (
            serde_json::json!({ "jsonrpc": "2.0", "id": 13, "method": "tools/call", "params": 7 }),
            -32602,
        ),
        (
            serde_json::json!({ "jsonrpc": "2.0", "id": 14, "method": "resources/read", "params": {} }),
            -32602,
        ),
    ] {
        let reply = elinvar::cli::mcp::handle(&msg).unwrap();
        assert_eq!(reply["error"]["code"], code, "{msg}: {reply}");
    }
    // A notification, with no id, still gets no reply.
    assert!(
        elinvar::cli::mcp::handle(
            &serde_json::json!({ "jsonrpc": "2.0", "method": "notifications/initialized" })
        )
        .is_none()
    );

    // SQL on check, eval, and accepts, as the command line takes a `.sql`
    // file and `--with` sidecars.
    let ddl = "CREATE TABLE t (id INTEGER PRIMARY KEY, n INTEGER NOT NULL CHECK (n > 0));";
    let call = |id: u64, name: &str, args: serde_json::Value| -> Value {
        elinvar::cli::mcp::handle(&serde_json::json!({
            "jsonrpc": "2.0", "id": id, "method": "tools/call",
            "params": { "name": name, "arguments": args }
        }))
        .unwrap()
    };
    let r = call(
        20,
        "check",
        serde_json::json!({
            "model": ddl, "is_sql": true,
            "promises": "assert Pos { always all r: t | int[r.n] > 0 }\ncheck Pos for 3 but 3 steps"
        }),
    );
    assert_eq!(r["result"]["structuredContent"]["verdict"], "holds", "{r}");
    let r = call(
        21,
        "check",
        serde_json::json!({
            "model": ddl, "is_sql": true,
            "promises": "assert Small { always all r: t | int[r.n] < 3 }\ncheck Small for 3 but 3 steps"
        }),
    );
    assert_eq!(
        r["result"]["structuredContent"]["verdict"], "counterexample",
        "{r}"
    );
    let result = r["result"]["structuredContent"].clone();
    let r = call(
        22,
        "eval",
        serde_json::json!({
            "model": ddl, "is_sql": true, "result": result, "expression": "some t", "state": 1
        }),
    );
    assert_eq!(r["result"]["isError"], false, "{r}");
    let r = call(
        23,
        "accepts",
        serde_json::json!({
            "model": ddl, "is_sql": true, "trace": "INSERT INTO t (id, n) VALUES (1, 0);"
        }),
    );
    assert_eq!(r["result"]["structuredContent"]["allowed"], false, "{r}");
    assert_eq!(
        r["result"]["structuredContent"]["failed_rules"][0], "fact t_checks",
        "{r}"
    );
    let r = call(
        24,
        "check",
        serde_json::json!({ "model": model, "views": "CREATE VIEW v AS SELECT 1;" }),
    );
    assert_eq!(r["result"]["isError"], true, "{r}");

    // 4. `verbs::replay` verifies a matching counterexample and rejects non-witnesses.
    assert_eq!(
        elinvar::cli::verbs::replay("m.als", model, "Show", &result_obj),
        Ok(true)
    );
    let holds_json = serde_json::json!({ "verdict": "holds" });
    assert_eq!(
        elinvar::cli::verbs::replay("m.als", model, "Show", &holds_json),
        Ok(false)
    );
}

#[test]
fn n11_tests_n12_accepts_and_n16_run_all() {
    // N11: `elinvar tests` generates allowed step traces + per-guard refusal tests
    // and flags dead steps.
    let model = r#"
enum Role { School, Family }
sig Account { role: one Role }
var sig Released in Account {}

pred release[a: Account] {
    a.role != School
    a not in Released
    Released' = Released + a
}
pred dead_step[a: Account] {
    a in Released
    a not in Released
    Released' = Released
}
pred noop { Released' = Released }

fact Init { no Released }
fact Steps { always (noop or (some a: Account | release[a]) or (some a: Account | dead_step[a])) }

assert NoSchoolReleased { always (all a: Released | a.role != School) }
check NoSchoolReleased for 2 but 3 steps
"#;
    let (code, out) = elinvar_stdin(
        &["tests", "-", "--json", "--scope", "2", "--steps", "3"],
        model,
    );
    // Exit 1 because `dead_step` is a dead step.
    assert_eq!(code, 1, "{out}");
    let v: Value = serde_json::from_str(&out).unwrap();
    let cases = v["cases"].as_array().unwrap();
    assert!(
        cases
            .iter()
            .any(|c| c["kind"] == "allowed" && c["step"] == "release"),
        "{cases:?}"
    );
    assert!(
        cases
            .iter()
            .any(|c| c["kind"] == "refused" && c["step"] == "release"),
        "{cases:?}"
    );
    assert!(
        v["dead_steps"]
            .as_array()
            .unwrap()
            .iter()
            .any(|s| s == "dead_step"),
        "{v}"
    );

    // N12 (JSON trace): extract the allowed trace from N11 and verify `accepts` accepts it!
    let allowed_trace = cases
        .iter()
        .find(|c| c["kind"] == "allowed" && c["step"] == "release")
        .unwrap()["trace"]
        .clone();
    let dir = std::env::temp_dir().join(format!("elinvar-n11-n12-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let model_path = dir.join("access.als");
    let trace_path = dir.join("trace.json");
    std::fs::write(&model_path, model).unwrap();
    std::fs::write(
        &trace_path,
        serde_json::to_string_pretty(&allowed_trace).unwrap(),
    )
    .unwrap();
    let (code, acc_out) = elinvar(&[
        "accepts",
        model_path.to_str().unwrap(),
        trace_path.to_str().unwrap(),
        "--json",
    ]);
    assert_eq!(code, 0, "{acc_out}");
    let av: Value = serde_json::from_str(&acc_out).unwrap();
    assert_eq!(av["allowed"], true);
    assert_eq!(av["all_checks_hold"], true);

    // N12 (SQL DML script against a SQL schema with a trigger):
    let schema = r#"
CREATE TABLE items (
    id INT PRIMARY KEY,
    kind TEXT NOT NULL CHECK (kind IN ('free', 'paid')),
    closed INT NOT NULL CHECK (closed IN (0, 1))
);
CREATE TRIGGER tr_no_close_paid BEFORE UPDATE OF closed ON items
WHEN OLD.kind = 'paid' AND NEW.closed = 1
BEGIN
    SELECT RAISE(ABORT, 'paid cannot close');
END;
"#;
    let schema_path = dir.join("schema.sql");
    let ok_sql_path = dir.join("ok.sql");
    let bad_sql_path = dir.join("bad.sql");
    std::fs::write(&schema_path, schema).unwrap();
    std::fs::write(
        &ok_sql_path,
        "INSERT INTO items (id, kind, closed) VALUES (1, 'free', 0);\n\
         UPDATE items SET closed = 1 WHERE id = 1;\n",
    )
    .unwrap();
    std::fs::write(
        &bad_sql_path,
        "INSERT INTO items (id, kind, closed) VALUES (1, 'paid', 0);\n\
         UPDATE items SET closed = 1 WHERE id = 1;\n",
    )
    .unwrap();

    let (code_ok, out_ok) = elinvar(&[
        "accepts",
        schema_path.to_str().unwrap(),
        ok_sql_path.to_str().unwrap(),
        "--json",
    ]);
    assert_eq!(code_ok, 0, "{out_ok}");
    let vok: Value = serde_json::from_str(&out_ok).unwrap();
    assert_eq!(vok["allowed"], true);

    let (code_bad, out_bad) = elinvar(&[
        "accepts",
        schema_path.to_str().unwrap(),
        bad_sql_path.to_str().unwrap(),
        "--json",
    ]);
    assert_eq!(code_bad, 1, "{out_bad}");
    let vbad: Value = serde_json::from_str(&out_bad).unwrap();
    assert_eq!(vbad["allowed"], false);

    // N16: `elinvar run --all --json --sql` enumerates all instances up to scope.
    let small = "sig Node {}\nrun All { some Node } for 3\n";
    let (code, all_out) = elinvar_stdin(&["run", "-", "All", "--all", "--json", "--sql"], small);
    assert_eq!(code, 0, "{all_out}");
    let av: Value = serde_json::from_str(&all_out).unwrap();
    assert_eq!(av["complete"], true);
    // Up to symmetry breaking, a unary set of 1..=3 atoms has 3 distinct sizes (1, 2, 3).
    assert_eq!(av["count"], 3, "{av}");
    assert_eq!(av["sql"].as_array().unwrap().len(), 3);

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn wishes_w10_through_w14_cli_and_mcp() {
    let dir = std::env::temp_dir().join(format!("elinvar-cli-w10-w14-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();

    // W10: `elinvar diff OLD NEW --of FUN` compares one function/query.
    let old_q = "
sig User { active: lone Flag, admin: lone Flag }
sig Flag {}
fun visible[u: User]: set User { { x: User | some x.active } }
";
    let new_q_tight = "
sig User { active: lone Flag, admin: lone Flag }
sig Flag {}
fun visible[u: User]: set User { { x: User | some x.active and some x.admin } }
";
    let new_q_equiv = "
sig User { active: lone Flag, admin: lone Flag }
sig Flag {}
fun visible[u: User]: set User { { x: User | x.active != none } }
";
    let old_p = dir.join("old_q.als");
    let tight_p = dir.join("tight_q.als");
    let equiv_p = dir.join("equiv_q.als");
    std::fs::write(&old_p, old_q).unwrap();
    std::fs::write(&tight_p, new_q_tight).unwrap();
    std::fs::write(&equiv_p, new_q_equiv).unwrap();

    let (c_tight, out_tight) = elinvar(&[
        "diff",
        old_p.to_str().unwrap(),
        tight_p.to_str().unwrap(),
        "--of",
        "visible",
        "--scope",
        "2",
    ]);
    assert_eq!(c_tight, 1, "{out_tight}");
    assert!(out_tight.contains("diff: tightened"), "{out_tight}");
    assert!(out_tight.contains("tuples lost by new:"), "{out_tight}");

    let (c_eq, out_eq) = elinvar(&[
        "diff",
        old_p.to_str().unwrap(),
        equiv_p.to_str().unwrap(),
        "--of",
        "visible",
        "--scope",
        "2",
    ]);
    assert_eq!(c_eq, 0, "{out_eq}");
    assert!(out_eq.contains("diff: equivalent"), "{out_eq}");

    // MCP `diff` with `of`:
    let mcp_diff = elinvar::cli::mcp::handle(&serde_json::json!({
        "jsonrpc": "2.0", "id": 10, "method": "tools/call",
        "params": {
            "name": "diff",
            "arguments": {
                "old_model": old_q,
                "new_model": new_q_tight,
                "of": "visible",
                "scope": 2
            }
        }
    }))
    .unwrap();
    assert_eq!(
        mcp_diff["result"]["structuredContent"]["verdict"],
        "tightened"
    );

    // W11: `elinvar check --climb --budget N` climbs past scope 2 to find a hole at scope 4.
    let climb_model = "
sig Node {}
assert AtMostThree { #Node <= 3 }
check AtMostThree for 2
";
    let (c_climb, out_climb) =
        elinvar_stdin(&["check", "-", "--climb", "--budget", "50000"], climb_model);
    assert_eq!(c_climb, 1, "{out_climb}");
    assert!(out_climb.contains("COUNTEREXAMPLE"), "{out_climb}");

    let climb_holds = "
sig Node { next: lone Node }
assert NextInNode { Node.next in Node }
check NextInNode for 2
";
    let (c_ch, out_ch) = elinvar_stdin(&["check", "-", "--climb", "--budget", "5000"], climb_holds);
    assert_eq!(c_ch, 0, "{out_ch}");
    assert!(out_ch.contains("holds up to scope"), "{out_ch}");

    // W12: `elinvar check --summary --explain` outputs a Markdown table and unused summary.
    let sum_model = "
sig A {}
sig B {}
fact NeedA { some A }
fact UnusedB { some B }
assert HasA { some A }
assert StillA { some A }
check HasA for 2 expect 0
check StillA for 2 expect 0
";
    let (c_sum, out_sum) = elinvar_stdin(&["check", "-", "--summary", "--explain"], sum_model);
    assert_eq!(c_sum, 0, "{out_sum}");
    assert!(
        out_sum.contains("| Check | Verdict | Scope | Expect | Warnings | Needed rules |"),
        "{out_sum}"
    );
    assert!(out_sum.contains("| HasA | holds |"), "{out_sum}");
    assert!(out_sum.contains("unused by any check:"), "{out_sum}");

    let (c_sum_j, out_sum_j) = elinvar_stdin(
        &["check", "-", "--summary", "--explain", "--json"],
        sum_model,
    );
    assert_eq!(c_sum_j, 0, "{out_sum_j}");
    let sv: Value = serde_json::from_str(&out_sum_j).unwrap();
    assert_eq!(sv["summary"].as_array().unwrap().len(), 2);

    // W13: `elinvar run --shrink` shrinks a found instance to minimal atoms.
    let run_model = "
sig Item { link: set Item }
run SomeItem { some Item } for 4
";
    let (c_run, out_run) = elinvar_stdin(&["run", "-", "--shrink", "--json"], run_model);
    assert_eq!(c_run, 0, "{out_run}");
    let rv: Value = serde_json::from_str(&out_run).unwrap();
    assert_eq!(rv["verdict"], "found");
    let item_rel = rv["instance"]["relations"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["name"] == "Item")
        .unwrap();
    assert_eq!(
        item_rel["tuples"].as_array().unwrap().len(),
        1,
        "expected shrunk instance to have 1 Item atom: {rv}"
    );

    // W14: `elinvar render model.als --mermaid` and `--dot` render model structure.
    let diagram_model = "
sig Account {}
sig ActiveAccount extends Account {}
var sig Session { owner: one Account }
pred open_session[a: Account] { some s: Session' - Session | s.owner = a }
fact { always (some a: Account | open_session[a]) }
";
    let diag_p = dir.join("diagram.als");
    std::fs::write(&diag_p, diagram_model).unwrap();

    let (c_mmd, out_mmd) = elinvar(&["render", diag_p.to_str().unwrap(), "--mermaid"]);
    assert_eq!(c_mmd, 0, "{out_mmd}");
    assert!(out_mmd.contains("flowchart LR"), "{out_mmd}");
    assert!(out_mmd.contains("ActiveAccount"), "{out_mmd}");
    assert!(out_mmd.contains("extends"), "{out_mmd}");
    assert!(out_mmd.contains("owner"), "{out_mmd}");
    assert!(out_mmd.contains("open_session"), "{out_mmd}");

    let (c_dot, out_dot) = elinvar(&["render", diag_p.to_str().unwrap(), "--dot"]);
    assert_eq!(c_dot, 0, "{out_dot}");
    assert!(out_dot.contains("digraph model"), "{out_dot}");
    assert!(out_dot.contains("open_session"), "{out_dot}");

    // MCP `render` with `model`:
    let mcp_render = elinvar::cli::mcp::handle(&serde_json::json!({
        "jsonrpc": "2.0", "id": 11, "method": "tools/call",
        "params": {
            "name": "render",
            "arguments": { "model": diagram_model, "format": "mermaid" }
        }
    }))
    .unwrap();
    assert_eq!(mcp_render["result"]["isError"], false);
    assert!(
        mcp_render["result"]["structuredContent"]["diagram"]
            .as_str()
            .unwrap()
            .contains("flowchart LR")
    );

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn b15_accepts_overloaded_columns_and_reports_refused_line() {
    let dir = std::env::temp_dir().join(format!("elinvar-cli-b15-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();

    let schema = "\
CREATE TABLE owner (id INTEGER PRIMARY KEY, name TEXT NOT NULL);
CREATE TABLE job (id INTEGER PRIMARY KEY, owner_id INTEGER NOT NULL REFERENCES owner(id), ended_at INTEGER);
CREATE TRIGGER job_kept BEFORE DELETE ON job BEGIN SELECT RAISE(ABORT, 'kept'); END;
";
    let ok_flow = "\
-- valid flow
INSERT INTO owner (id, name) VALUES (1, 'Ann');
INSERT INTO job (id, owner_id) VALUES (2, 1);
UPDATE job SET ended_at = 5 WHERE id = 2;
";
    let bad_flow = "\
-- invalid flow: line 5 deletes job
INSERT INTO owner (id, name) VALUES (1, 'Ann');
INSERT INTO job (id, owner_id) VALUES (2, 1);
UPDATE job SET ended_at = 5 WHERE id = 2;
DELETE FROM job WHERE id = 2;
";
    let schema_p = dir.join("t.sql");
    let ok_p = dir.join("ok.sql");
    let bad_p = dir.join("bad.sql");
    std::fs::write(&schema_p, schema).unwrap();
    std::fs::write(&ok_p, ok_flow).unwrap();
    std::fs::write(&bad_p, bad_flow).unwrap();

    let (c_ok, out_ok) = elinvar(&[
        "accepts",
        schema_p.to_str().unwrap(),
        ok_p.to_str().unwrap(),
    ]);
    assert_eq!(c_ok, 0, "{out_ok}");
    assert!(out_ok.contains("accepts: ALLOWED"), "{out_ok}");

    let (c_bad, out_bad) = elinvar(&[
        "accepts",
        schema_p.to_str().unwrap(),
        bad_p.to_str().unwrap(),
    ]);
    assert_eq!(c_bad, 1, "{out_bad}");
    assert!(out_bad.contains("accepts: REFUSED"), "{out_bad}");
    assert!(out_bad.contains("line 5:"), "{out_bad}");
    assert!(
        out_bad.contains("DELETE FROM job WHERE id = 2"),
        "{out_bad}"
    );
    assert!(out_bad.contains("job_kept"), "{out_bad}");

    let (c_bad_j, out_bad_j) = elinvar(&[
        "accepts",
        schema_p.to_str().unwrap(),
        bad_p.to_str().unwrap(),
        "--json",
    ]);
    assert_eq!(c_bad_j, 1, "{out_bad_j}");
    let v: Value = serde_json::from_str(&out_bad_j).unwrap();
    let rs = v["refused_statements"].as_array().unwrap();
    assert_eq!(rs.len(), 1, "{v}");
    assert_eq!(rs[0]["line"], 5);

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn b16_and_n21_tests_sql_values_frozen_update_or_split_allow_dead_and_tables() {
    let dir = std::env::temp_dir().join(format!("elinvar-cli-b16-n21-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();

    // Schema with:
    // - GLOB shape on `country` (auto-inferred `'AA'`, `'AB'`, ...) + `--values` override
    // - frozen `BEFORE UPDATE` trigger (`policies_frozen`) -> dead step `update_policies`
    //   marked via `-- expect-dead: update_policies`, AND its refusal test MUST emit an `UPDATE`!
    // - top-level `OR` trigger (`tr_policy_or`) -> split into 2 refusal tests!
    // - extra unrelated table `logs` excluded by `--tables policies`.
    let schema = "\
-- expect-dead: update_policies
CREATE TABLE people (
    id INTEGER PRIMARY KEY,
    country TEXT NOT NULL CHECK (country GLOB '[A-Z][A-Z]')
);
CREATE TABLE policies (
    id INTEGER PRIMARY KEY,
    person_id INTEGER NOT NULL REFERENCES people(id),
    kind TEXT NOT NULL CHECK (kind IN ('free', 'paid', 'banned')),
    blocked INTEGER NOT NULL CHECK (blocked IN (0, 1))
);
CREATE TABLE logs (
    id INTEGER PRIMARY KEY,
    msg TEXT NOT NULL
);
CREATE TRIGGER policies_frozen BEFORE UPDATE ON policies
BEGIN
    SELECT RAISE(ABORT, 'frozen');
END;
CREATE TRIGGER tr_policy_or BEFORE INSERT ON policies
WHEN NEW.kind = 'banned' OR NEW.blocked = 1
BEGIN
    SELECT RAISE(ABORT, 'disallowed policy');
END;
";
    let schema_p = dir.join("s.sql");
    std::fs::write(&schema_p, schema).unwrap();

    let (code, out_json) = elinvar(&[
        "tests",
        schema_p.to_str().unwrap(),
        "--sql",
        "--tables",
        "policies",
        "--values",
        "people.country=US,CA",
        "--scope",
        "2",
        "--json",
    ]);
    // `update_policies` is marked `-- expect-dead: update_policies`, so exit status is 0!
    assert_eq!(code, 0, "{out_json}");
    let v: Value = serde_json::from_str(&out_json).unwrap();
    assert_eq!(v["dead_steps"].as_array().unwrap().len(), 0, "{v}");
    assert!(
        v["expected_dead_steps"]
            .as_array()
            .unwrap()
            .iter()
            .any(|s| s == "update_policies"),
        "{v}"
    );
    let cases = v["cases"].as_array().unwrap();
    // `logs` was sliced out by `--tables policies`.
    assert!(
        !cases
            .iter()
            .any(|c| c["step"].as_str().unwrap_or("").contains("logs")),
        "logs should be excluded by --tables policies: {v}"
    );
    // `tr_policy_or` was split into two separate REFUSED tests (`_branch_1` and `_branch_2`).
    let refused_or: Vec<_> = cases
        .iter()
        .filter(|c| {
            c["kind"] == "refused"
                && c["rule"]
                    .as_str()
                    .is_some_and(|r| r.starts_with("tr_policy_or_branch_"))
        })
        .collect();
    assert_eq!(refused_or.len(), 2, "expected 2 OR-branch tests: {v}");
    // B16.1: `policies_frozen` refusal test MUST include an actual `UPDATE policies` statement!
    let frozen_refused = cases
        .iter()
        .find(|c| c["kind"] == "refused" && c["rule"] == "policies_frozen")
        .expect("expected policies_frozen refusal test");
    let frozen_sql = frozen_refused["sql"].as_str().unwrap();
    assert!(
        frozen_sql.contains("INSERT INTO policies"),
        "expected setup INSERT from empty DB:\n{frozen_sql}"
    );
    assert!(
        frozen_sql.contains("UPDATE policies "),
        "B16.1: refused UPDATE statement must be present:\n{frozen_sql}"
    );
    // B16.3: `--values people.country=US,CA` replaces made-up atom names with `'US'`/`'CA'`.
    assert!(
        frozen_sql.contains("'US'") || frozen_sql.contains("'CA'"),
        "B16.3: expected sample value US/CA:\n{frozen_sql}"
    );
    assert!(
        !frozen_sql.contains("people_country_val"),
        "B16.3: raw domain atom name should be replaced:\n{frozen_sql}"
    );
    // Start state is empty (`--from-empty`), so state 0 has no INSERTs before `-- step 1`.
    let before_step1 = frozen_sql.split("-- step 1").next().unwrap();
    assert!(
        !before_step1.contains("INSERT INTO"),
        "N17/B16.2: start state must be empty:\n{frozen_sql}"
    );

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn n20_diff_real_sql_schemas_with_unchanged_skipped_and_triggers() {
    let dir = std::env::temp_dir().join(format!("elinvar-cli-n20-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();

    // Both schemas have identical unread CHECKs (`hex`, `instr`), and
    // `new.sql` adds a BEFORE DELETE trigger tightening what is allowed.
    let old_sql = "\
CREATE TABLE items (
    id INTEGER PRIMARY KEY,
    country TEXT NOT NULL CHECK (hex(country) = '55'),
    code TEXT NOT NULL CHECK (instr(code, '-') = 0)
);
";
    let new_sql = "\
CREATE TABLE items (
    id INTEGER PRIMARY KEY,
    country TEXT NOT NULL CHECK (hex(country) = '55'),
    code TEXT NOT NULL CHECK (instr(code, '-') = 0)
);
CREATE TRIGGER items_kept BEFORE DELETE ON items
BEGIN
    SELECT RAISE(ABORT, 'kept');
END;
";
    let changed_unread_sql = "\
CREATE TABLE items (
    id INTEGER PRIMARY KEY,
    country TEXT NOT NULL CHECK (hex(country) = '55'),
    code TEXT NOT NULL CHECK (instr(code, '_') = 0)
);
";
    let old_p = dir.join("old.sql");
    let new_p = dir.join("new.sql");
    let bad_p = dir.join("changed_unread.sql");
    std::fs::write(&old_p, old_sql).unwrap();
    std::fs::write(&new_p, new_sql).unwrap();
    std::fs::write(&bad_p, changed_unread_sql).unwrap();

    // 1. Identical unread rules do not abort; trigger tightening IS detected!
    let (code, out) = elinvar(&[
        "diff",
        old_p.to_str().unwrap(),
        new_p.to_str().unwrap(),
        "--scope",
        "2",
        "--steps",
        "3",
    ]);
    assert_eq!(code, 1, "{out}");
    assert!(out.contains("diff: tightened"), "{out}");
    assert!(out.contains("unchanged unread rules"), "{out}");
    assert!(out.contains("DELETE FROM items"), "{out}");

    // JSON reports `unchanged_skipped`.
    let (cj, out_j) = elinvar(&[
        "diff",
        old_p.to_str().unwrap(),
        new_p.to_str().unwrap(),
        "--scope",
        "2",
        "--steps",
        "3",
        "--json",
    ]);
    assert_eq!(cj, 1, "{out_j}");
    let vj: Value = serde_json::from_str(&out_j).unwrap();
    assert_eq!(vj["verdict"], "tightened");
    assert_eq!(vj["unchanged_skipped"].as_array().unwrap().len(), 2, "{vj}");

    // 2. When an unread rule actually differs (`length(code) = 32` vs `16`), diff stops with exit 3.
    let (c_bad, out_bad) = elinvar(&["diff", old_p.to_str().unwrap(), bad_p.to_str().unwrap()]);
    assert_eq!(c_bad, 3, "{out_bad}");
    assert!(out_bad.contains("sql.skipped"), "{out_bad}");

    let _ = std::fs::remove_dir_all(&dir);
}

/// LOGIC.md section 15.1: `diff` reads each model's own modules from beside
/// it, wherever it is run from.
#[test]
fn diff_reads_modules_beside_the_models() {
    let dir = std::env::temp_dir().join(format!("elinvar-cli-diff-open-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("lib.als"),
        "module lib\nsig Node { next: lone Node }\n",
    )
    .unwrap();
    let old = dir.join("old.als");
    let new = dir.join("new.als");
    std::fs::write(&old, "open lib\nfact { no n: Node | n in n.^next }\n").unwrap();
    std::fs::write(&new, "open lib\n").unwrap();
    let (code, json) = elinvar(&[
        "diff",
        old.to_str().unwrap(),
        new.to_str().unwrap(),
        "--json",
    ]);
    assert_eq!(code, 1, "{json}");
    let v: Value = serde_json::from_str(&json).unwrap();
    assert_eq!(v["errors"], serde_json::json!([]));
    assert_eq!(v["verdict"], "loosened", "{json}");
    assert_eq!(v["only_in_new"]["verdict"], "counterexample", "{json}");
    assert_eq!(v["only_in_old"]["verdict"], "holds", "{json}");
}

/// DESIGN.md section 9.3 / B18: `accepts` maps columns renamed by SQL import
/// (such as `marks` -> `marks_sql` when a table `marks` exists) back to the
/// SQL names in DML scripts.
#[test]
fn accepts_maps_sql_renamed_columns_b18() {
    let dir = std::env::temp_dir().join(format!("elinvar-cli-b18-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let schema = dir.join("r.sql");
    let flow = dir.join("flow.sql");
    std::fs::write(
        &schema,
        "CREATE TABLE marks (id INTEGER PRIMARY KEY);\n\
         CREATE TABLE owner (id INTEGER PRIMARY KEY, marks INTEGER NOT NULL CHECK (marks IN (0, 1)));\n",
    )
    .unwrap();
    std::fs::write(&flow, "INSERT INTO owner (id, marks) VALUES (1, 1);\n").unwrap();

    let (code, out) = elinvar(&["accepts", schema.to_str().unwrap(), flow.to_str().unwrap()]);
    assert_eq!(code, 0, "{out}");
    assert!(out.contains("accepts: ALLOWED"), "{out}");

    // Bad value on the renamed column is still refused by the CHECK constraint.
    let bad_flow = dir.join("bad.sql");
    std::fs::write(&bad_flow, "INSERT INTO owner (id, marks) VALUES (1, 2);\n").unwrap();
    let (code_bad, out_bad) = elinvar(&[
        "accepts",
        schema.to_str().unwrap(),
        bad_flow.to_str().unwrap(),
    ]);
    assert_eq!(code_bad, 1, "{out_bad}");
    assert!(out_bad.contains("accepts: REFUSED"), "{out_bad}");
    assert!(out_bad.contains("owner_checks"), "{out_bad}");

    let _ = std::fs::remove_dir_all(&dir);
}

/// A column or table named as one of the generated model's own bound
/// variables (`x` in `all x: T_row | ...`, `a`, `b`, `r`, ...) is renamed with
/// `_sql`, so the binding does not capture it, and DML still uses its SQL name.
#[test]
fn columns_named_like_bound_variables_are_renamed() {
    let dir = std::env::temp_dir().join(format!("elinvar-cli-bound-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    for col in ["a", "b", "d", "r", "w", "x", "q1", "v2", "p3"] {
        let schema = dir.join(format!("{col}.sql"));
        let flow = dir.join(format!("{col}.dml"));
        std::fs::write(
            &schema,
            format!(
                "CREATE TABLE t (id INTEGER PRIMARY KEY, {col} INTEGER NOT NULL CHECK ({col} > 0));\n\
                 CREATE TABLE u (id INTEGER PRIMARY KEY, t_id INTEGER REFERENCES t(id), {col} TEXT);\n\
                 CREATE UNIQUE INDEX ux ON u({col});\n"
            ),
        )
        .unwrap();
        std::fs::write(
            &flow,
            format!(
                "INSERT INTO t (id, {col}) VALUES (1, 2);\n\
                 INSERT INTO u (id, t_id, {col}) VALUES (1, 1, 'k');\n\
                 INSERT INTO t (id, {col}) VALUES (2, 0);\n"
            ),
        )
        .unwrap();
        let (code, out) = elinvar(&["accepts", schema.to_str().unwrap(), flow.to_str().unwrap()]);
        assert_eq!(code, 1, "{col}: {out}");
        assert!(out.contains("line 3"), "{col}: {out}");
        assert!(out.contains("t_checks"), "{col}: {out}");
        let (code, out) = elinvar(&["import", schema.to_str().unwrap()]);
        assert_eq!(code, 0, "{col}: {out}");
        assert!(out.contains(&format!("{col}_sql: one Int")), "{col}: {out}");
    }
    // A table so named: `delete_r[r: r_row]` once read `r' = r - r`, and
    // refused deleting the only row, which SQLite allows.
    let schema = dir.join("tables.sql");
    let flow = dir.join("tables.dml");
    std::fs::write(
        &schema,
        "CREATE TABLE r (id INTEGER PRIMARY KEY, n INTEGER NOT NULL);\n\
         CREATE TABLE w (id INTEGER PRIMARY KEY, r_id INTEGER NOT NULL REFERENCES r(id) ON DELETE CASCADE);\n",
    )
    .unwrap();
    std::fs::write(
        &flow,
        "INSERT INTO r (id, n) VALUES (1, 7);\n\
         INSERT INTO w (id, r_id) VALUES (1, 1);\n\
         DELETE FROM r WHERE id = 1;\n",
    )
    .unwrap();
    let (code, out) = elinvar(&["accepts", schema.to_str().unwrap(), flow.to_str().unwrap()]);
    assert_eq!(code, 0, "{out}");
    assert!(out.contains("accepts: ALLOWED"), "{out}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// DESIGN.md section 9.3 / B19: `accepts` rolls back a refused SQL statement
/// before judging later statements, so one refusal does not cascade onto every
/// following line.
#[test]
fn accepts_rolls_back_refused_statement_b19() {
    let dir = std::env::temp_dir().join(format!("elinvar-cli-b19-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let schema = dir.join("s.sql");
    let flow = dir.join("flow.sql");
    std::fs::write(
        &schema,
        "CREATE TABLE people (id INTEGER PRIMARY KEY, age INTEGER NOT NULL CHECK (age >= 18));\n",
    )
    .unwrap();
    std::fs::write(
        &flow,
        "INSERT INTO people (id, age) VALUES (1, 5);\n\
         INSERT INTO people (id, age) VALUES (2, 20);\n\
         INSERT INTO people (id, age) VALUES (3, 30);\n\
         INSERT INTO people (id, age) VALUES (4, 10);\n",
    )
    .unwrap();

    let (code, out) = elinvar(&[
        "accepts",
        schema.to_str().unwrap(),
        flow.to_str().unwrap(),
        "--json",
    ]);
    assert_eq!(code, 1, "{out}");
    let v: Value = serde_json::from_str(&out).unwrap();
    assert_eq!(v["allowed"], false);
    let refused = v["refused_statements"].as_array().unwrap();
    let lines: Vec<u64> = refused
        .iter()
        .map(|r| r["line"].as_u64().unwrap())
        .collect();
    assert_eq!(
        lines,
        vec![1, 4],
        "only lines 1 and 4 should be refused: {v}"
    );

    let _ = std::fs::remove_dir_all(&dir);
}

/// DESIGN.md section 9.3 / B20: `tests --sql` stops right after the statement
/// under test and never emits a trailing lasso loop-back statement.
#[test]
fn tests_sql_stops_at_statement_under_test_b20() {
    let dir = std::env::temp_dir().join(format!("elinvar-cli-b20-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let schema = dir.join("accounts.sql");
    std::fs::write(
        &schema,
        "CREATE TABLE accounts (id INTEGER PRIMARY KEY, role TEXT NOT NULL CHECK (role IN ('parent', 'therapist')));\n\
         CREATE TRIGGER accounts_fixed BEFORE UPDATE ON accounts\n\
           WHEN NEW.role != OLD.role\n\
         BEGIN SELECT RAISE(ABORT, 'role is fixed'); END;\n",
    )
    .unwrap();

    let (code, out) = elinvar(&[
        "tests",
        schema.to_str().unwrap(),
        "--sql",
        "--scope",
        "2",
        "--json",
    ]);
    assert_eq!(code, 0, "{out}");
    let v: Value = serde_json::from_str(&out).unwrap();
    let cases = v["cases"].as_array().unwrap();
    let refused = cases
        .iter()
        .find(|c| {
            c["kind"] == "refused"
                && c["step"] == "update_accounts"
                && c["rule"]
                    .as_str()
                    .is_some_and(|r| r.contains("accounts_fixed"))
        })
        .expect("expected update_accounts accounts_fixed refusal test");
    let sql = refused["sql"].as_str().unwrap();
    assert!(
        !sql.contains("(back to state"),
        "must not emit trailing lasso loop-back statement:\n{sql}"
    );
    let update_count = sql
        .lines()
        .filter(|l| l.trim_start().starts_with("UPDATE accounts "))
        .count();
    assert_eq!(
        update_count, 1,
        "expected exactly one UPDATE accounts (no loop-back undo):\n{sql}"
    );
    // Last non-comment statement before `-- expect:` must be the UPDATE.
    let stmts: Vec<&str> = sql
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with("--") && !l.starts_with("PRAGMA"))
        .collect();
    assert!(
        stmts
            .last()
            .is_some_and(|s| s.starts_with("UPDATE accounts ")),
        "last statement must be UPDATE accounts:\n{sql}"
    );

    let _ = std::fs::remove_dir_all(&dir);
}

/// DESIGN.md section 9.3 / B21: `tests --sql` targets the exact witness row on
/// `delete_T` RESTRICT FK refusals and emits the refused second `UPDATE` on
/// frozen-after-edit triggers instead of being fooled by an earlier setup `UPDATE`.
#[test]
fn tests_sql_witness_row_and_second_update_b21() {
    let dir = std::env::temp_dir().join(format!("elinvar-cli-b21-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();

    // 1. Self-FK `people(id, guardian_id)`: `delete_people` must delete the guardian row.
    let people_sql = dir.join("people.sql");
    std::fs::write(
        &people_sql,
        "CREATE TABLE people (\n\
           id INTEGER PRIMARY KEY,\n\
           guardian_id INTEGER REFERENCES people(id) ON DELETE RESTRICT\n\
         );\n",
    )
    .unwrap();
    let (c1, out1) = elinvar(&[
        "tests",
        people_sql.to_str().unwrap(),
        "--sql",
        "--scope",
        "2",
        "--json",
    ]);
    assert_eq!(c1, 0, "{out1}");
    let v1: Value = serde_json::from_str(&out1).unwrap();
    let del_case = v1["cases"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["kind"] == "refused" && c["step"] == "delete_people")
        .expect("expected delete_people RESTRICT FK refusal test");
    let del_sql = del_case["sql"].as_str().unwrap();
    // Find which id is referenced as a non-NULL guardian_id by an INSERT.
    let mut referenced_guardian: Option<String> = None;
    for line in del_sql.lines() {
        let trimmed = line.trim();
        if let Some(after) = trimmed.strip_prefix("INSERT INTO people (")
            && let Some((cols_s, vals_s)) = after.split_once(") VALUES (")
        {
            let cols: Vec<&str> = cols_s.split(',').map(str::trim).collect();
            let vals: Vec<&str> = vals_s
                .trim_end_matches(");")
                .split(',')
                .map(str::trim)
                .collect();
            for (c, val) in cols.iter().zip(vals.iter()) {
                if *c == "guardian_id" && *val != "NULL" {
                    referenced_guardian = Some((*val).to_string());
                }
            }
        }
    }
    let guardian_id = referenced_guardian
        .unwrap_or_else(|| panic!("expected a ward row referencing a guardian:\n{del_sql}"));
    let delete_line = del_sql
        .lines()
        .find(|l| l.trim_start().starts_with("DELETE FROM people "))
        .unwrap_or_else(|| panic!("expected DELETE FROM people:\n{del_sql}"));
    assert!(
        delete_line.contains(&format!("id = {guardian_id}")),
        "DELETE must target guardian id={guardian_id}, got `{delete_line}`:\n{del_sql}"
    );

    // 2. `group_members_frozen`: INSERT (ended_at NULL), setup UPDATE (sets ended_at),
    //    then refused second UPDATE on the now-frozen row.
    let gm_sql = dir.join("gm.sql");
    std::fs::write(
        &gm_sql,
        "CREATE TABLE group_members (id INTEGER PRIMARY KEY, ended_at INTEGER);\n\
         CREATE TRIGGER gm_insert_open BEFORE INSERT ON group_members\n\
           WHEN NEW.ended_at IS NOT NULL\n\
         BEGIN SELECT RAISE(ABORT, 'must start open'); END;\n\
         CREATE TRIGGER group_members_frozen BEFORE UPDATE ON group_members\n\
           WHEN OLD.ended_at IS NOT NULL\n\
         BEGIN SELECT RAISE(ABORT, 'frozen'); END;\n",
    )
    .unwrap();
    let (c2, out2) = elinvar(&[
        "tests",
        gm_sql.to_str().unwrap(),
        "--sql",
        "--scope",
        "2",
        "--json",
    ]);
    assert_eq!(c2, 0, "{out2}");
    let v2: Value = serde_json::from_str(&out2).unwrap();
    let frozen_case = v2["cases"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| {
            c["kind"] == "refused"
                && c["step"] == "update_group_members"
                && c["rule"]
                    .as_str()
                    .is_some_and(|r| r.contains("group_members_frozen"))
        })
        .expect("expected update_group_members group_members_frozen refusal test");
    let frozen_sql = frozen_case["sql"].as_str().unwrap();
    let update_lines: Vec<&str> = frozen_sql
        .lines()
        .filter(|l| l.trim_start().starts_with("UPDATE group_members "))
        .collect();
    assert_eq!(
        update_lines.len(),
        2,
        "expected setup UPDATE plus refused second UPDATE:\n{frozen_sql}"
    );

    let _ = std::fs::remove_dir_all(&dir);
}

/// DESIGN.md section 9.3 / B22: `tests` scales default `--steps` with SQL FK
/// chain depth, and reports bounded non-reach as `not_reached` (exit 2) rather
/// than `dead_step` / `unreachable_guard` (exit 1).
#[test]
fn tests_fk_depth_default_steps_and_not_reached_b22() {
    let dir = std::env::temp_dir().join(format!("elinvar-cli-b22-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let chain = dir.join("chain.sql");
    std::fs::write(
        &chain,
        "CREATE TABLE t1 (id INTEGER PRIMARY KEY);\n\
         CREATE TABLE t2 (id INTEGER PRIMARY KEY, p INTEGER NOT NULL REFERENCES t1(id));\n\
         CREATE TABLE t3 (id INTEGER PRIMARY KEY, p INTEGER NOT NULL REFERENCES t2(id));\n\
         CREATE TABLE t4 (id INTEGER PRIMARY KEY, p INTEGER NOT NULL REFERENCES t3(id));\n\
         CREATE TABLE t5 (id INTEGER PRIMARY KEY, p INTEGER NOT NULL REFERENCES t4(id));\n",
    )
    .unwrap();

    // 1. Without `--steps`, default scales with FK depth (4 + 3 = 7) and reaches t5.
    let (c_auto, out_auto) = elinvar(&["tests", chain.to_str().unwrap(), "--scope", "1", "--json"]);
    assert_eq!(c_auto, 0, "{out_auto}");
    let v_auto: Value = serde_json::from_str(&out_auto).unwrap();
    assert!(
        v_auto["steps"].as_u64().unwrap() >= 7,
        "expected FK-depth default steps >= 7: {v_auto}"
    );
    assert!(
        v_auto["dead_steps"].as_array().unwrap().is_empty(),
        "{v_auto}"
    );
    assert!(
        v_auto["not_reached"].as_array().unwrap().is_empty(),
        "{v_auto}"
    );
    assert!(
        v_auto["cases"]
            .as_array()
            .unwrap()
            .iter()
            .any(|c| c["step"] == "insert_t5" && c["kind"] == "allowed"),
        "insert_t5 must be reached automatically: {v_auto}"
    );

    // 2. With an explicit `--steps 2`, deeper tables are reported as `not_reached` (exit 2),
    //    NOT `dead_steps` / `unreachable_guards`.
    let (c_short, out_short) = elinvar(&[
        "tests",
        chain.to_str().unwrap(),
        "--scope",
        "1",
        "--steps",
        "2",
        "--json",
    ]);
    assert_eq!(c_short, 2, "{out_short}");
    let v_short: Value = serde_json::from_str(&out_short).unwrap();
    assert!(
        v_short["dead_steps"].as_array().unwrap().is_empty(),
        "bounded non-reach must not be flagged as dead_steps: {v_short}"
    );
    assert!(
        v_short["unreachable_guards"].as_array().unwrap().is_empty(),
        "bounded non-reach must not be flagged as unreachable_guards: {v_short}"
    );
    assert!(
        v_short["not_reached"]
            .as_array()
            .unwrap()
            .iter()
            .any(|x| x == "insert_t5"),
        "expected insert_t5 in not_reached: {v_short}"
    );

    let _ = std::fs::remove_dir_all(&dir);
}

/// DESIGN.md section 9.3 / B23: `diff --help` documents `--tables`, `--tables`
/// pulls in tables referenced by kept tables' trigger subqueries, and diff COI
/// slices away untouched tables so diffing large schemas with a localized
/// trigger change finishes quickly.
#[test]
fn diff_sql_coi_and_tables_trigger_closure_b23() {
    // 1. `--tables` and `--with-referencing` are documented in `diff --help`.
    let (ch, help_out) = elinvar(&["diff", "--help"]);
    assert_eq!(ch, 0, "{help_out}");
    assert!(help_out.contains("--tables"), "{help_out}");
    assert!(help_out.contains("--with-referencing"), "{help_out}");

    let dir = std::env::temp_dir().join(format!("elinvar-cli-b23-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();

    // 2. `--tables orders` pulls in `blacklists` referenced in `orders`'s trigger
    //    subquery even though `orders` has no FK to `blacklists`.
    let mut base = String::from(
        "CREATE TABLE blacklists (id INTEGER PRIMARY KEY, acct INTEGER NOT NULL);\n\
         CREATE TABLE orders (id INTEGER PRIMARY KEY, acct INTEGER NOT NULL, status TEXT NOT NULL CHECK (status IN ('open', 'closed')));\n",
    );
    // Add 14 untouched background tables to exercise diff COI on a multi-table schema.
    for i in 0..14 {
        base.push_str(&format!(
            "CREATE TABLE bg_{i} (id INTEGER PRIMARY KEY, val INTEGER NOT NULL CHECK (val >= 0));\n"
        ));
    }
    let old_sql = format!(
        "{base}\
         CREATE TRIGGER block_closed BEFORE UPDATE ON orders\n\
           WHEN OLD.status = 'closed'\n\
         BEGIN SELECT RAISE(ABORT, 'closed'); END;\n"
    );
    let new_sql = format!(
        "{old_sql}\
         CREATE TRIGGER block_blacklisted BEFORE INSERT ON orders\n\
           WHEN EXISTS (SELECT 1 FROM blacklists b WHERE b.acct = NEW.acct)\n\
         BEGIN SELECT RAISE(ABORT, 'blacklisted'); END;\n"
    );
    let old_p = dir.join("old.sql");
    let new_p = dir.join("new.sql");
    std::fs::write(&old_p, &old_sql).unwrap();
    std::fs::write(&new_p, &new_sql).unwrap();

    // Sliced with `--tables orders`: trigger referencing `blacklists` is read (no sql.skipped!).
    let (c_slice, out_slice) = elinvar(&[
        "diff",
        old_p.to_str().unwrap(),
        new_p.to_str().unwrap(),
        "--tables",
        "orders",
        "--scope",
        "2",
        "--steps",
        "4",
        "--json",
    ]);
    assert_eq!(c_slice, 1, "{out_slice}");
    let v_slice: Value = serde_json::from_str(&out_slice).unwrap();
    assert_eq!(v_slice["verdict"], "tightened", "{v_slice}");

    // Full 16-table schema diff (NO `--tables`!): diff COI slices away all 14 untouched tables!
    let (c_full, out_full) = elinvar(&[
        "diff",
        old_p.to_str().unwrap(),
        new_p.to_str().unwrap(),
        "--scope",
        "2",
        "--steps",
        "4",
        "--json",
    ]);
    assert_eq!(c_full, 1, "{out_full}");
    let v_full: Value = serde_json::from_str(&out_full).unwrap();
    assert_eq!(v_full["verdict"], "tightened", "{v_full}");

    let _ = std::fs::remove_dir_all(&dir);
}

/// Validates `v` against the JSON Schema (draft 2020-12) subset used by
/// `docs/schema/*-v1.json`.
const RESULT_ID: &str = "https://github.com/rustborg/elinvar/docs/schema/result-v1.json";

fn validate_json_schema(schema: &Value, root: &Value, v: &Value, path: &str) -> Result<(), String> {
    if let Some(r) = schema.get("$ref").and_then(Value::as_str) {
        // A reference to schema:result by its `$id`, as schema:results makes.
        if let Some(rest) = r.strip_prefix(RESULT_ID) {
            let result: Value = serde_json::from_str(elinvar::RESULT_SCHEMA).unwrap();
            let target = match rest.strip_prefix("#/$defs/") {
                Some(name) => result["$defs"][name].clone(),
                None => result.clone(),
            };
            return validate_json_schema(&target, &result, v, path);
        }
        let name = r.trim_start_matches("#/$defs/");
        return validate_json_schema(&root["$defs"][name], root, v, path);
    }
    if let Some(options) = schema.get("oneOf").and_then(Value::as_array) {
        let ok = options
            .iter()
            .filter(|s| validate_json_schema(s, root, v, path).is_ok())
            .count();
        return if ok == 1 {
            Ok(())
        } else {
            Err(format!("{path}: matches {ok} of oneOf on {v}"))
        };
    }
    if let Some(c) = schema.get("const")
        && c != v
    {
        return Err(format!("{path}: {v} is not {c}"));
    }
    if let Some(options) = schema.get("enum").and_then(Value::as_array)
        && !options.contains(v)
    {
        return Err(format!("{path}: {v} not in enum"));
    }
    if let Some(t) = schema.get("type") {
        let types: Vec<&str> = match t {
            Value::String(s) => vec![s.as_str()],
            Value::Array(a) => a.iter().filter_map(Value::as_str).collect(),
            _ => vec![],
        };
        let actual = match v {
            Value::Null => "null",
            Value::Bool(_) => "boolean",
            Value::Number(n) if n.is_u64() || n.is_i64() => "integer",
            Value::Number(_) => "number",
            Value::String(_) => "string",
            Value::Array(_) => "array",
            Value::Object(_) => "object",
        };
        if !types.contains(&actual) {
            return Err(format!("{path}: {actual} is not {types:?}"));
        }
    }
    if let (Some(min), Some(n)) = (schema.get("minimum").and_then(Value::as_u64), v.as_u64())
        && n < min
    {
        return Err(format!("{path}: {n} below minimum {min}"));
    }
    if let (Some(max), Some(n)) = (schema.get("maximum").and_then(Value::as_u64), v.as_u64())
        && n > max
    {
        return Err(format!("{path}: {n} above maximum {max}"));
    }
    if let Value::Object(map) = v {
        for k in schema
            .get("required")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
        {
            if !map.contains_key(k) {
                return Err(format!("{path}: missing required key `{k}`"));
            }
        }
        let props = schema.get("properties").and_then(Value::as_object);
        for (k, x) in map {
            match props.and_then(|p| p.get(k)) {
                Some(s) => validate_json_schema(s, root, x, &format!("{path}.{k}"))?,
                None => match schema.get("additionalProperties") {
                    Some(Value::Bool(false)) => {
                        return Err(format!("{path}: unexpected property `{k}`"));
                    }
                    Some(s @ Value::Object(_)) => {
                        validate_json_schema(s, root, x, &format!("{path}.{k}"))?;
                    }
                    _ => {}
                },
            }
        }
    }
    if let Value::Array(items) = v {
        if let Some(min) = schema.get("minItems").and_then(Value::as_u64)
            && (items.len() as u64) < min
        {
            return Err(format!("{path}: fewer than {min} items"));
        }
        if let Some(max) = schema.get("maxItems").and_then(Value::as_u64)
            && (items.len() as u64) > max
        {
            return Err(format!("{path}: more than {max} items"));
        }
        if let Some(prefix) = schema.get("prefixItems").and_then(Value::as_array) {
            for (i, (s, x)) in prefix.iter().zip(items.iter()).enumerate() {
                validate_json_schema(s, root, x, &format!("{path}[{i}]"))?;
            }
        } else if let Some(s) = schema.get("items") {
            for (i, x) in items.iter().enumerate() {
                validate_json_schema(s, root, x, &format!("{path}[{i}]"))?;
            }
        }
    }
    Ok(())
}

/// AGENTS.md laws 18 and 19: every verb exposes a versioned JSON Schema via
/// `elinvar explain schema:<verb>` and MCP `resources/list`, and real `--json`
/// responses (success and error) validate against their schemas.
#[test]
fn all_verb_schemas_validate_real_outputs() {
    // 1. `explain schema` lists all 13 schemas, each `schema:<name>` is valid JSON,
    //    and unknown `schema:nope` returns exit 3.
    let (c_list, out_list) = elinvar(&["explain", "schema", "--json"]);
    assert_eq!(c_list, 0, "{out_list}");
    let v_list: Value = serde_json::from_str(&out_list).unwrap();
    assert_eq!(v_list["schemas"].as_array().unwrap().len(), 13);

    let (c_bad, _) = elinvar(&["explain", "schema:nope"]);
    assert_eq!(c_bad, 3);

    let load_schema = |subject: &str| -> Value {
        let (c, out) = elinvar(&["explain", subject]);
        assert_eq!(c, 0, "{subject}: {out}");
        serde_json::from_str(&out).unwrap()
    };
    let s_diff = load_schema("schema:diff");
    let s_import = load_schema("schema:import");
    let s_render = load_schema("schema:render");
    let s_eval = load_schema("schema:eval");
    let s_tests = load_schema("schema:tests");
    let s_accepts = load_schema("schema:accepts");
    let s_fuzz = load_schema("schema:fuzz");
    let s_discover = load_schema("schema:discover");
    let s_ci = load_schema("schema:ci");
    let s_audit = load_schema("schema:audit");
    let s_usage = load_schema("schema:usage");
    let s_results = load_schema("schema:results");
    let _ = load_schema("schema:result");

    let check = |name: &str, schema: &Value, raw: &str| {
        let v: Value = serde_json::from_str(raw)
            .unwrap_or_else(|e| panic!("{name}: invalid json ({e}):\n{raw}"));
        validate_json_schema(schema, schema, &v, "$")
            .unwrap_or_else(|e| panic!("{name}: schema validation failed: {e}\n{v}"));
    };

    let dir = std::env::temp_dir().join(format!("elinvar-cli-schemas-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();

    // 2. `diff` (model diff tightened + SQL diff with unchanged_skipped + mismatch error + parse error).
    let old_als = dir.join("old.als");
    let new_als = dir.join("new.als");
    let bad_als = dir.join("bad.als");
    std::fs::write(&old_als, "sig A { r: lone A }\n").unwrap();
    std::fs::write(
        &new_als,
        "sig A { r: lone A }\nfact { no a: A | a in a.r }\n",
    )
    .unwrap();
    std::fs::write(&bad_als, "sig B {}\n").unwrap();
    let (_, d_ok) = elinvar(&[
        "diff",
        old_als.to_str().unwrap(),
        new_als.to_str().unwrap(),
        "--json",
    ]);
    check("diff ok", &s_diff, &d_ok);
    let (_, d_mis) = elinvar(&[
        "diff",
        old_als.to_str().unwrap(),
        bad_als.to_str().unwrap(),
        "--json",
    ]);
    check("diff mismatch", &s_diff, &d_mis);

    let sql_a = dir.join("a.sql");
    let sql_b = dir.join("b.sql");
    std::fs::write(
        &sql_a,
        "CREATE TABLE items (id INTEGER PRIMARY KEY, code TEXT CHECK (length(code) = 4));\n\
         CREATE INDEX idx_items ON items(code);\n",
    )
    .unwrap();
    std::fs::write(
        &sql_b,
        "CREATE TABLE items (id INTEGER PRIMARY KEY, code TEXT NOT NULL CHECK (length(code) = 4));\n\
         CREATE INDEX idx_items ON items(code);\n",
    )
    .unwrap();
    let (_, d_sql) = elinvar(&[
        "diff",
        sql_a.to_str().unwrap(),
        sql_b.to_str().unwrap(),
        "--scope",
        "2",
        "--json",
    ]);
    check("diff sql", &s_diff, &d_sql);

    // 3. `import` (success with skipped + ignored + sample_values, and `--strict` error).
    let (_, imp_ok) = elinvar(&["import", sql_a.to_str().unwrap(), "--json"]);
    check("import ok", &s_import, &imp_ok);
    let (_, imp_err) = elinvar(&["import", sql_a.to_str().unwrap(), "--strict", "--json"]);
    check("import strict err", &s_import, &imp_err);

    // 4. `render` (result -> mermaid/sql, model -> mermaid, error).
    let model_als = dir.join("m.als");
    std::fs::write(
        &model_als,
        "sig Node { next: lone Node }\nrun Show { some next } for 2\n",
    )
    .unwrap();
    let (_, run_json) = elinvar(&["run", model_als.to_str().unwrap(), "--json"]);
    let res_path = dir.join("res.json");
    std::fs::write(&res_path, &run_json).unwrap();
    let (_, r_mmd) = elinvar(&["render", res_path.to_str().unwrap(), "--mermaid", "--json"]);
    check("render mermaid", &s_render, &r_mmd);
    let (_, r_model) = elinvar(&["render", model_als.to_str().unwrap(), "--mermaid", "--json"]);
    check("render model", &s_render, &r_model);
    let (_, r_err) = elinvar(&["render", model_als.to_str().unwrap(), "--sql", "--json"]);
    check("render err", &s_render, &r_err);

    // 5. `eval` (tuples, bool, int, error).
    let (_, e_tup) = elinvar(&[
        "eval",
        model_als.to_str().unwrap(),
        res_path.to_str().unwrap(),
        "Node",
        "--json",
    ]);
    check("eval tuples", &s_eval, &e_tup);
    let (_, e_bool) = elinvar(&[
        "eval",
        model_als.to_str().unwrap(),
        res_path.to_str().unwrap(),
        "some next",
        "--json",
    ]);
    check("eval bool", &s_eval, &e_bool);
    let (_, e_int) = elinvar(&[
        "eval",
        model_als.to_str().unwrap(),
        res_path.to_str().unwrap(),
        "#Node",
        "--json",
    ]);
    check("eval int", &s_eval, &e_int);
    let (_, e_err) = elinvar(&[
        "eval",
        model_als.to_str().unwrap(),
        res_path.to_str().unwrap(),
        "NoSuch",
        "--json",
    ]);
    check("eval err", &s_eval, &e_err);

    // 6. `tests` (SQL success + error).
    let (_, t_ok) = elinvar(&[
        "tests",
        sql_a.to_str().unwrap(),
        "--sql",
        "--scope",
        "2",
        "--json",
    ]);
    check("tests ok", &s_tests, &t_ok);
    let empty_sql = dir.join("empty.sql");
    std::fs::write(&empty_sql, "-- nothing here\n").unwrap();
    let (_, t_err) = elinvar(&["tests", empty_sql.to_str().unwrap(), "--json"]);
    check("tests err", &s_tests, &t_err);

    // 7. `accepts` (allowed, refused with refused_statements, error).
    let sql_chk = dir.join("chk.sql");
    let flow_ok = dir.join("ok.sql");
    let flow_bad = dir.join("bad.sql");
    std::fs::write(
        &sql_chk,
        "CREATE TABLE people (id INTEGER PRIMARY KEY, age INTEGER NOT NULL CHECK (age >= 18));\n",
    )
    .unwrap();
    std::fs::write(&flow_ok, "INSERT INTO people (id, age) VALUES (1, 20);\n").unwrap();
    std::fs::write(&flow_bad, "INSERT INTO people (id, age) VALUES (1, 5);\n").unwrap();
    let (_, a_ok) = elinvar(&[
        "accepts",
        sql_chk.to_str().unwrap(),
        flow_ok.to_str().unwrap(),
        "--json",
    ]);
    check("accepts ok", &s_accepts, &a_ok);
    let (_, a_ref) = elinvar(&[
        "accepts",
        sql_chk.to_str().unwrap(),
        flow_bad.to_str().unwrap(),
        "--json",
    ]);
    check("accepts refused", &s_accepts, &a_ref);
    let (_, a_err) = elinvar(&[
        "accepts",
        sql_chk.to_str().unwrap(),
        empty_sql.to_str().unwrap(),
        "--json",
    ]);
    check("accepts err", &s_accepts, &a_err);

    // 7b. `fuzz` and `discover` (error variants validate against their schemas).
    let (_, f_err) = elinvar(&[
        "fuzz",
        empty_sql.to_str().unwrap(),
        "--against",
        "sqlite3",
        "--json",
    ]);
    check("fuzz err", &s_fuzz, &f_err);
    let (_, d_err) = elinvar(&["discover", empty_sql.to_str().unwrap(), "--json"]);
    check("discover err", &s_discover, &d_err);
    let (_, ci_err) = elinvar(&["ci", empty_sql.to_str().unwrap(), "--json"]);
    check("ci err", &s_ci, &ci_err);
    let (_, audit_err) = elinvar(&[
        "audit",
        empty_sql.to_str().unwrap(),
        "--data",
        empty_sql.to_str().unwrap(),
        "--json",
    ]);
    check("audit err", &s_audit, &audit_err);
    // Every shape check and run print: one result, several, a summary, and
    // run --all, static and temporal.
    let two = "sig A {}\nassert X { no A }\nassert Y { lone A }\ncheck X\ncheck Y\n";
    for (args, text) in [
        (&["check", "-", "--json"][..], two),
        (&["check", "-", "Y", "--json"][..], two),
        (&["check", "-", "--summary", "--json"][..], two),
        (&["check", "-", "--summary", "--explain", "--json"][..], two),
        (
            &["run", "-", "--all", "--json"][..],
            "sig A {}\nrun { some A } for 2\n",
        ),
        (
            &["run", "-", "--all", "--limit", "3", "--json"][..],
            "var sig A {}\nrun { eventually some A } for 2 but 2 steps\n",
        ),
    ] {
        let (_, out) = elinvar_stdin(args, text);
        check(&format!("results {args:?}"), &s_results, &out);
    }
    let ddl = dir.join("results.sql");
    std::fs::write(&ddl, "CREATE TABLE t (id INTEGER PRIMARY KEY);\n").unwrap();
    let (_, out) = elinvar(&[
        "run",
        ddl.to_str().unwrap(),
        "--all",
        "--limit",
        "2",
        "--format",
        "sql",
        "--json",
    ]);
    assert!(out.contains("\"sql\""), "{out}");
    check("results sql", &s_results, &out);
    let (_, usage_err) = elinvar(&["check", "--bogus", "--json"]);
    check("usage err", &s_usage, &usage_err);
    let (_, input_err) = elinvar(&["run", "/nonexistent-elinvar-model.als", "--json"]);
    check("input err", &s_usage, &input_err);

    // 8. MCP `resources/list` exposes skill + all 13 schemas, and `resources/read` serves them.
    let mcp_req = concat!(
        "{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"resources/list\"}\n",
        "{\"jsonrpc\":\"2.0\",\"id\":2,\"method\":\"resources/read\",\"params\":{\"uri\":\"elinvar://schema/diff-v1.json\"}}\n",
    );
    let (mc, mcp_out) = elinvar_stdin(&["serve", "--mcp"], mcp_req);
    assert_eq!(mc, 0, "{mcp_out}");
    let mcp_resps: Vec<Value> = mcp_out
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    let res_arr = mcp_resps[0]["result"]["resources"].as_array().unwrap();
    assert_eq!(
        res_arr.len(),
        14,
        "expected skill + 13 schemas: {res_arr:?}"
    );
    let diff_text = mcp_resps[1]["result"]["contents"][0]["text"]
        .as_str()
        .unwrap();
    assert!(diff_text.contains("diff-v1.json"), "{diff_text}");

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn sql_after_trigger_auto_slice_table_filter_and_refusal_args_b24_b25_b40() {
    let dir = std::env::temp_dir().join(format!(
        "elinvar_b24_b25_b40_{}_{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&dir).unwrap();

    // B24: AFTER INSERT writing trigger works in both `accepts` and `tests --sql`.
    let trig_schema = dir.join("after_trig.sql");
    let trig_flow = dir.join("after_flow.sql");
    std::fs::write(
        &trig_schema,
        "CREATE TABLE owner (id INTEGER PRIMARY KEY);\n\
         CREATE TABLE log (id INTEGER PRIMARY KEY, owner_id INTEGER NOT NULL REFERENCES owner(id));\n\
         CREATE TRIGGER log_owner AFTER INSERT ON owner BEGIN\n\
           INSERT INTO log (owner_id) VALUES (NEW.id);\n\
         END;\n",
    )
    .unwrap();
    std::fs::write(&trig_flow, "INSERT INTO owner (id) VALUES (1);\n").unwrap();

    let (ac, a_out) = elinvar(&[
        "accepts",
        trig_schema.to_str().unwrap(),
        trig_flow.to_str().unwrap(),
        "--json",
    ]);
    assert_eq!(ac, 0, "B24 accepts should allow AFTER trigger row: {a_out}");
    let av: Value = serde_json::from_str(&a_out).unwrap();
    assert_eq!(av["allowed"], true, "{a_out}");

    // B24 + B25: `tests --sql --tables owner` only tests `owner` steps and does
    // not emit a duplicate `INSERT INTO log` for the AFTER trigger row.
    let (tc, t_out) = elinvar(&[
        "tests",
        trig_schema.to_str().unwrap(),
        "--tables",
        "owner",
        "--sql",
        "--scope",
        "2",
        "--json",
    ]);
    assert_eq!(tc, 0, "B24/B25 tests failed: {t_out}");
    let tv: Value = serde_json::from_str(&t_out).unwrap();
    let cases = tv["cases"].as_array().unwrap();
    assert!(!cases.is_empty());
    for c in cases {
        let step = c["step"].as_str().unwrap();
        assert!(
            step.ends_with("_owner"),
            "B25 --tables owner should only test owner steps, got {step}"
        );
    }
    let allow_owner = cases
        .iter()
        .find(|c| c["kind"] == "allowed" && c["step"] == "insert_owner")
        .expect("insert_owner allowed case");
    let sql_script = allow_owner["sql"].as_str().unwrap();
    assert!(
        sql_script.contains("INSERT INTO owner"),
        "expected INSERT INTO owner: {sql_script}"
    );
    assert!(
        !sql_script.contains("INSERT INTO log"),
        "B24 should suppress duplicate INSERT INTO log written by AFTER trigger: {sql_script}"
    );
    // B40: witness args are exposed in JSON.
    let args = allow_owner["args"].as_array().unwrap();
    assert!(!args.is_empty(), "B40 expected witness args: {allow_owner}");

    // B40: refused case also exposes concrete witness `args`.
    let guard_schema = dir.join("guard.sql");
    std::fs::write(
        &guard_schema,
        "CREATE TABLE items (id INTEGER PRIMARY KEY, locked INTEGER NOT NULL DEFAULT 0);\n\
         CREATE TRIGGER no_del BEFORE DELETE ON items WHEN OLD.locked = 1 BEGIN\n\
           SELECT RAISE(ABORT, 'locked');\n\
         END;\n",
    )
    .unwrap();
    let (gc, g_out) = elinvar(&[
        "tests",
        guard_schema.to_str().unwrap(),
        "--scope",
        "2",
        "--json",
    ]);
    assert_eq!(gc, 0, "{g_out}");
    let gv: Value = serde_json::from_str(&g_out).unwrap();
    let refused_del = gv["cases"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["kind"] == "refused" && c["step"] == "delete_items")
        .expect("refused delete_items case");
    assert!(
        !refused_del["args"].as_array().unwrap().is_empty(),
        "B40 refused case must include witness args: {refused_del}"
    );

    // B25: full-schema diff auto-slices to changed tables and finishes quickly.
    let mut old_big = String::new();
    let mut new_big = String::new();
    for i in 1..=12 {
        let ddl = format!(
            "CREATE TABLE t{i} (id INTEGER PRIMARY KEY, v INTEGER NOT NULL CHECK (v >= 0));\n"
        );
        old_big.push_str(&ddl);
        if i == 12 {
            new_big.push_str(
                "CREATE TABLE t12 (id INTEGER PRIMARY KEY, v INTEGER NOT NULL CHECK (v >= 5));\n",
            );
        } else {
            new_big.push_str(&ddl);
        }
    }
    let old_big_p = dir.join("old_big.sql");
    let new_big_p = dir.join("new_big.sql");
    std::fs::write(&old_big_p, &old_big).unwrap();
    std::fs::write(&new_big_p, &new_big).unwrap();
    let (dc, d_out) = elinvar(&[
        "diff",
        old_big_p.to_str().unwrap(),
        new_big_p.to_str().unwrap(),
        "--json",
    ]);
    assert_eq!(dc, 1, "B25 diff should find tightening: {d_out}");
    let dv: Value = serde_json::from_str(&d_out).unwrap();
    assert_eq!(dv["verdict"], "tightened", "{d_out}");
    let sliced = dv["sliced_tables"].as_array().unwrap();
    assert_eq!(
        sliced,
        &[serde_json::json!("t12")],
        "B25 diff should auto-slice to only t12: {d_out}"
    );

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn accepts_sql_fidelity_b29_b30_b31_b32_b33() {
    let dir = std::env::temp_dir().join(format!(
        "elinvar_b29_b33_{}_{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&dir).unwrap();

    // B29: missing FK target on INSERT, UPDATE, and self-reference must be refused.
    let fk_schema = dir.join("fk.sql");
    std::fs::write(
        &fk_schema,
        "CREATE TABLE owner (id INTEGER PRIMARY KEY);\n\
         CREATE TABLE job (id INTEGER PRIMARY KEY, owner_id INTEGER NOT NULL REFERENCES owner(id));\n\
         CREATE TABLE emp (id INTEGER PRIMARY KEY, boss INTEGER REFERENCES emp(id));\n",
    )
    .unwrap();
    let fk_bad_insert = dir.join("fk_bad_insert.sql");
    std::fs::write(
        &fk_bad_insert,
        "INSERT INTO owner (id) VALUES (1);\n\
         INSERT INTO job (id, owner_id) VALUES (1, 3);\n",
    )
    .unwrap();
    let (c, out) = elinvar(&[
        "accepts",
        fk_schema.to_str().unwrap(),
        fk_bad_insert.to_str().unwrap(),
        "--json",
    ]);
    assert_eq!(c, 1, "B29 missing FK on INSERT must be refused: {out}");
    let v: Value = serde_json::from_str(&out).unwrap();
    assert_eq!(v["allowed"], false, "{out}");
    assert_eq!(v["refused_statements"][0]["line"], 2, "{out}");

    let fk_bad_self = dir.join("fk_bad_self.sql");
    std::fs::write(&fk_bad_self, "INSERT INTO emp (id, boss) VALUES (1, 2);\n").unwrap();
    let (c, out) = elinvar(&[
        "accepts",
        fk_schema.to_str().unwrap(),
        fk_bad_self.to_str().unwrap(),
        "--json",
    ]);
    assert_eq!(c, 1, "B29 missing self-FK must be refused: {out}");

    let fk_bad_upd = dir.join("fk_bad_upd.sql");
    std::fs::write(
        &fk_bad_upd,
        "INSERT INTO owner (id) VALUES (1);\n\
         INSERT INTO job (id, owner_id) VALUES (1, 1);\n\
         UPDATE job SET owner_id = 3 WHERE id = 1;\n",
    )
    .unwrap();
    let (c, out) = elinvar(&[
        "accepts",
        fk_schema.to_str().unwrap(),
        fk_bad_upd.to_str().unwrap(),
        "--json",
    ]);
    assert_eq!(c, 1, "B29 missing FK on UPDATE must be refused: {out}");

    // B30 + B31 + B32 + B33: DEFAULT, closed enum CHECK IN, SET arithmetic,
    // unsupported SET/INSERT forms, BEFORE UPDATE OF no-op, and unread-rule warning.
    let rich_schema = dir.join("rich.sql");
    std::fs::write(
        &rich_schema,
        "CREATE TABLE owner (\n\
           id INTEGER PRIMARY KEY,\n\
           name TEXT NOT NULL,\n\
           level INTEGER NOT NULL DEFAULT 1 CHECK (level >= 0 AND level <= 2),\n\
           kind TEXT NOT NULL DEFAULT 'plain' CHECK (kind IN ('plain', 'gold'))\n\
         );\n",
    )
    .unwrap();

    // B30: omitted columns with DEFAULTs succeed.
    let def_flow = dir.join("def_flow.sql");
    std::fs::write(
        &def_flow,
        "INSERT INTO owner (id, name) VALUES (1, 'Ann');\n",
    )
    .unwrap();
    let (c, out) = elinvar(&[
        "accepts",
        rich_schema.to_str().unwrap(),
        def_flow.to_str().unwrap(),
        "--json",
    ]);
    assert_eq!(c, 0, "B30 DEFAULT columns must be applied: {out}");

    // B31: text outside CHECK (kind IN ('plain', 'gold')) must be refused.
    let enum_bad = dir.join("enum_bad.sql");
    std::fs::write(
        &enum_bad,
        "INSERT INTO owner (id, name, kind) VALUES (1, 'Ann', 'silver');\n",
    )
    .unwrap();
    let (c, out) = elinvar(&[
        "accepts",
        rich_schema.to_str().unwrap(),
        enum_bad.to_str().unwrap(),
        "--json",
    ]);
    assert_eq!(c, 1, "B31 out-of-enum string must be refused: {out}");

    // B32: arithmetic `SET level = level + 1` works when valid and refuses when > 2.
    let arith_ok = dir.join("arith_ok.sql");
    std::fs::write(
        &arith_ok,
        "INSERT INTO owner (id, name) VALUES (1, 'Ann');\n\
         UPDATE owner SET level = level + 1 WHERE id = 1;\n",
    )
    .unwrap();
    let (c, out) = elinvar(&[
        "accepts",
        rich_schema.to_str().unwrap(),
        arith_ok.to_str().unwrap(),
        "--json",
    ]);
    assert_eq!(
        c, 0,
        "B32 SET level = level + 1 (1 -> 2) should be allowed: {out}"
    );

    let arith_bad = dir.join("arith_bad.sql");
    std::fs::write(
        &arith_bad,
        "INSERT INTO owner (id, name) VALUES (1, 'Ann');\n\
         UPDATE owner SET level = level + 1 WHERE id = 1;\n\
         UPDATE owner SET level = level + 1 WHERE id = 1;\n",
    )
    .unwrap();
    let (c, out) = elinvar(&[
        "accepts",
        rich_schema.to_str().unwrap(),
        arith_bad.to_str().unwrap(),
        "--json",
    ]);
    assert_eq!(
        c, 1,
        "B32 SET level = level + 1 (2 -> 3) should be refused: {out}"
    );

    let arith_unsup = dir.join("arith_unsup.sql");
    std::fs::write(
        &arith_unsup,
        "INSERT INTO owner (id, name) VALUES (1, 'Ann');\n\
         UPDATE owner SET level = coalesce(level, 0) WHERE id = 1;\n",
    )
    .unwrap();
    let (c, out) = elinvar(&[
        "accepts",
        rich_schema.to_str().unwrap(),
        arith_unsup.to_str().unwrap(),
        "--json",
    ]);
    assert_eq!(c, 3, "B32 unsupported SET expr must exit 3: {out}");
    let uv: Value = serde_json::from_str(&out).unwrap();
    assert_eq!(uv["errors"][0]["code"], "sql.script", "{out}");

    // B33(a): multi-row INSERT and INSERT ... SELECT return clear sql.script errors.
    let multi_ins = dir.join("multi_ins.sql");
    std::fs::write(
        &multi_ins,
        "INSERT INTO owner (id, name) VALUES (1, 'Ann'), (2, 'Bob');\n",
    )
    .unwrap();
    let (c, out) = elinvar(&[
        "accepts",
        rich_schema.to_str().unwrap(),
        multi_ins.to_str().unwrap(),
        "--json",
    ]);
    assert_eq!(c, 3, "B33 multi-row INSERT must exit 3: {out}");
    let mv: Value = serde_json::from_str(&out).unwrap();
    assert_eq!(mv["errors"][0]["code"], "sql.script", "{out}");
    assert!(
        mv["errors"][0]["message"]
            .as_str()
            .unwrap()
            .contains("multi-row"),
        "{out}"
    );

    let sel_ins = dir.join("sel_ins.sql");
    std::fs::write(
        &sel_ins,
        "INSERT INTO owner (id, name) SELECT id, name FROM owner;\n",
    )
    .unwrap();
    let (c, out) = elinvar(&[
        "accepts",
        rich_schema.to_str().unwrap(),
        sel_ins.to_str().unwrap(),
        "--json",
    ]);
    assert_eq!(c, 3, "B33 INSERT ... SELECT must exit 3: {out}");
    let sv: Value = serde_json::from_str(&out).unwrap();
    assert_eq!(sv["errors"][0]["code"], "sql.script", "{out}");
    assert!(
        sv["errors"][0]["message"]
            .as_str()
            .unwrap()
            .contains("INSERT ... SELECT"),
        "{out}"
    );

    // B33(b): BEFORE UPDATE OF level fires even on no-op `SET level = 1` when level is 1.
    let upd_of_schema = dir.join("upd_of.sql");
    std::fs::write(
        &upd_of_schema,
        "CREATE TABLE owner (id INTEGER PRIMARY KEY, level INTEGER NOT NULL DEFAULT 1);\n\
         CREATE TRIGGER no_touch_level BEFORE UPDATE OF level ON owner BEGIN\n\
           SELECT RAISE(ABORT, 'level is immutable');\n\
         END;\n",
    )
    .unwrap();
    let noop_upd = dir.join("noop_upd.sql");
    std::fs::write(
        &noop_upd,
        "INSERT INTO owner (id, level) VALUES (1, 1);\n\
         UPDATE owner SET level = 1 WHERE id = 1;\n",
    )
    .unwrap();
    let (c, out) = elinvar(&[
        "accepts",
        upd_of_schema.to_str().unwrap(),
        noop_upd.to_str().unwrap(),
        "--json",
    ]);
    assert_eq!(c, 1, "B33 BEFORE UPDATE OF must fire on no-op SET: {out}");

    // B33(c): unread rules in schema emit a warning and `unread_rules` count.
    let glob_schema = dir.join("unread.sql");
    std::fs::write(
        &glob_schema,
        "CREATE TABLE owner (id INTEGER PRIMARY KEY, name TEXT NOT NULL CHECK (hex(name) = '41'));\n",
    )
    .unwrap();
    let (c, text_out) = elinvar(&[
        "accepts",
        glob_schema.to_str().unwrap(),
        def_flow.to_str().unwrap(),
    ]);
    assert_eq!(c, 0, "{text_out}");
    assert!(
        text_out.contains("rule of the schema is not read"),
        "B33 expected unread-rule warning: {text_out}"
    );
    let (c, json_out) = elinvar(&[
        "accepts",
        glob_schema.to_str().unwrap(),
        def_flow.to_str().unwrap(),
        "--json",
    ]);
    assert_eq!(c, 0, "{json_out}");
    let jv: Value = serde_json::from_str(&json_out).unwrap();
    assert_eq!(jv["unread_rules"], 1, "{json_out}");

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn parser_limits_scope_cap_run_all_dedup_eval_int_and_guide_examples_b34_b35_b37_b38_b39() {
    let dir = std::env::temp_dir().join(format!(
        "elinvar_b34_b39_{}_{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&dir).unwrap();

    // B34(a): 1,000 nested parens gives a clean als.syntax error (exit 3), never stack overflow.
    let deep = format!(
        "sig A {{}}\ncheck {{ {}some A{} }} for 2\n",
        "(".repeat(1000),
        ")".repeat(1000)
    );
    let deep_p = dir.join("deep.als");
    std::fs::write(&deep_p, &deep).unwrap();
    let (c, out) = elinvar(&["check", deep_p.to_str().unwrap(), "--json"]);
    assert_eq!(c, 3, "B34 deep parens must exit 3 cleanly: {out}");
    let dv: Value = serde_json::from_str(&out).unwrap();
    assert_eq!(dv["errors"][0]["code"], "als.syntax", "{out}");

    // B34(b): 20,000 chained `and`s runs cleanly without overflowing the stack.
    let mut long_and = String::from("sig A {}\ncheck { some A");
    for _ in 0..20_000 {
        long_and.push_str(" and some A");
    }
    long_and.push_str(" } for 1\n");
    let long_p = dir.join("long_and.als");
    std::fs::write(&long_p, &long_and).unwrap();
    let (c, out) = elinvar(&["check", long_p.to_str().unwrap(), "--json"]);
    assert_eq!(
        c, 1,
        "B34 20,000 chained `and`s should find counterexample: {out}"
    );
    let lv: Value = serde_json::from_str(&out).unwrap();
    assert_eq!(lv["verdict"], "counterexample", "{out}");

    // B35: huge scope (100,000) fails immediately with `model.scope_too_large`.
    let huge_p = dir.join("huge.als");
    std::fs::write(&huge_p, "sig A {}\nrun {} for 100000\n").unwrap();
    let (c, out) = elinvar(&["run", huge_p.to_str().unwrap(), "--json"]);
    assert_eq!(c, 3, "B35 scope 100000 must exit 3 immediately: {out}");
    let hv: Value = serde_json::from_str(&out).unwrap();
    assert_eq!(hv["errors"][0]["code"], "model.scope_too_large", "{out}");

    // A modest scope with a relation of high arity: 30^6 possible tuples,
    // each a solver variable, once exhausted memory before any budget was
    // consulted. It is refused before a bound is built, naming the relation.
    let wide_p = dir.join("wide.als");
    std::fs::write(
        &wide_p,
        "sig A { f: A -> A -> A -> A -> A }
run {} for 30
",
    )
    .unwrap();
    let (c, out) = elinvar(&["run", wide_p.to_str().unwrap(), "--json", "--timeout", "1s"]);
    assert_eq!(c, 3, "{out}");
    let wv: Value = serde_json::from_str(&out).unwrap();
    assert_eq!(wv["errors"][0]["code"], "model.scope_too_large", "{out}");
    assert!(out.contains("729000000 possible tuples"), "{out}");
    assert!(out.contains("`f`"), "{out}");

    // B37: `run --all` counts exact non-isomorphic structures without duplicates.
    let tot_p = dir.join("total_order.als");
    std::fs::write(
        &tot_p,
        "sig A { r: set A }\n\
         fact {\n\
           all x: A | x in x.r\n\
           all x, y: A | (y in x.r and x in y.r) implies x = y\n\
           all x, y, z: A | (y in x.r and z in y.r) implies z in x.r\n\
           all x, y: A | y in x.r or x in y.r\n\
         }\n\
         run {} for exactly 3 A\n",
    )
    .unwrap();
    let (c, out) = elinvar(&["run", tot_p.to_str().unwrap(), "--all", "--json"]);
    assert_eq!(c, 0, "{out}");
    let v: Value = serde_json::from_str(&out).unwrap();
    assert_eq!(v["count"], 1, "B37 total orders on 3 must be 1: {out}");
    assert_eq!(v["complete"], true, "{out}");

    let fun_p = dir.join("functions.als");
    std::fs::write(&fun_p, "sig A { f: one A }\nrun {} for exactly 3 A\n").unwrap();
    let (c, out) = elinvar(&["run", fun_p.to_str().unwrap(), "--all", "--json"]);
    assert_eq!(c, 0, "{out}");
    let v: Value = serde_json::from_str(&out).unwrap();
    assert_eq!(v["count"], 7, "B37 functions on 3 must be 7: {out}");

    let po_p = dir.join("poset4.als");
    std::fs::write(
        &po_p,
        "sig A { r: set A }\n\
         fact {\n\
           all x: A | x in x.r\n\
           all x, y: A | (y in x.r and x in y.r) implies x = y\n\
           all x, y, z: A | (y in x.r and z in y.r) implies z in x.r\n\
         }\n\
         run {} for exactly 4 A\n",
    )
    .unwrap();
    let (c, out) = elinvar(&["run", po_p.to_str().unwrap(), "--all", "--json"]);
    assert_eq!(c, 0, "{out}");
    let v: Value = serde_json::from_str(&out).unwrap();
    assert_eq!(v["count"], 16, "B37 partial orders on 4 must be 16: {out}");

    // B38: `eval` `#iden` on a result from an integer-free model succeeds cleanly.
    let noint_p = dir.join("noint.als");
    std::fs::write(&noint_p, "sig A {}\nrun { some A } for 2\n").unwrap();
    let (rc, run_json) = elinvar(&["run", noint_p.to_str().unwrap(), "--json"]);
    assert_eq!(rc, 0, "{run_json}");
    let res_p = dir.join("noint_res.json");
    std::fs::write(&res_p, &run_json).unwrap();
    let (ec, eval_json) = elinvar(&[
        "eval",
        noint_p.to_str().unwrap(),
        res_p.to_str().unwrap(),
        "#iden",
        "--json",
    ]);
    assert_eq!(
        ec, 0,
        "B38 eval #iden on int-free result failed: {eval_json}"
    );
    let ev: Value = serde_json::from_str(&eval_json).unwrap();
    assert!(
        ev["value"].as_i64().is_some_and(|n| n >= 1),
        "B38 expected positive #iden integer: {eval_json}"
    );

    // B39: every Alloy example in `docs/guide/*.md` parses and runs cleanly.
    fn extract_alloy_blocks(md: &str) -> Vec<String> {
        let mut out = Vec::new();
        let mut in_block = false;
        let mut cur = String::new();
        for line in md.lines() {
            if !in_block && line.trim() == "```alloy" {
                in_block = true;
                cur.clear();
            } else if in_block && line.trim() == "```" {
                in_block = false;
                out.push(cur.clone());
            } else if in_block {
                cur.push_str(line);
                cur.push('\n');
            }
        }
        out
    }
    let guide_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/guide");

    // `docs/guide/history.md`: joining its two blocks must produce a counterexample (exit 1).
    let hist_md = std::fs::read_to_string(guide_dir.join("history.md")).unwrap();
    let hist_blocks = extract_alloy_blocks(&hist_md);
    assert!(hist_blocks.len() >= 2);
    let hist_model = hist_blocks.join("\n");
    let hist_p = dir.join("guide_history.als");
    std::fs::write(&hist_p, &hist_model).unwrap();
    let (hc, hist_out) = elinvar(&["check", hist_p.to_str().unwrap(), "--json"]);
    assert_eq!(
        hc, 1,
        "B39 history guide check should produce counterexample: {hist_out}"
    );
    let hv: Value = serde_json::from_str(&hist_out).unwrap();
    assert_eq!(hv["verdict"], "counterexample", "{hist_out}");

    // `docs/guide/quickstart.md`: first complete model runs cleanly.
    let qs_md = std::fs::read_to_string(guide_dir.join("quickstart.md")).unwrap();
    let qs_blocks = extract_alloy_blocks(&qs_md);
    assert!(!qs_blocks.is_empty());
    let qs_p = dir.join("guide_quickstart.als");
    std::fs::write(&qs_p, &qs_blocks[0]).unwrap();
    let (qc, qs_out) = elinvar(&["check", qs_p.to_str().unwrap(), "--json"]);
    assert!(qc == 0 || qc == 1, "B39 quickstart guide failed: {qs_out}");

    // `docs/guide/examples.md`: every block with a `check` or `run` command runs with zero errors.
    let ex_md = std::fs::read_to_string(guide_dir.join("examples.md")).unwrap();
    for (i, block) in extract_alloy_blocks(&ex_md).into_iter().enumerate() {
        if !block.contains("sig ") && !block.contains("enum ") {
            continue;
        }
        let ex_p = dir.join(format!("guide_example_{i}.als"));
        std::fs::write(&ex_p, &block).unwrap();
        let verb = if block.contains("check ") {
            "check"
        } else if block.contains("run ") {
            "run"
        } else {
            continue;
        };
        let (ec, ex_out) = elinvar(&[verb, ex_p.to_str().unwrap(), "--json"]);
        assert!(
            ec == 0 || ec == 1,
            "B39 examples.md block {i} failed (exit {ec}): {ex_out}"
        );
    }

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn sql_views_and_named_queries_as_functions_and_diff_of_n22() {
    let dir = std::env::temp_dir().join(format!(
        "elinvar_n22_{}_{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&dir).unwrap();

    // Old schema: closed account still heard through an active share!
    let old_sql = dir.join("old.sql");
    std::fs::write(
        &old_sql,
        "CREATE TABLE accounts (id INTEGER PRIMARY KEY, closed INTEGER NOT NULL CHECK (closed IN (0, 1)));\n\
         CREATE TABLE shares (id INTEGER PRIMARY KEY, account_id INTEGER NOT NULL REFERENCES accounts(id), active INTEGER NOT NULL CHECK (active IN (0, 1)));\n\
         CREATE VIEW who_can_open AS\n\
           SELECT id FROM accounts WHERE closed = 0\n\
           UNION\n\
           SELECT account_id FROM shares WHERE active = 1;\n\
         -- name: active_pairs\n\
         SELECT a.id, s.id FROM accounts a JOIN shares s ON s.account_id = a.id WHERE s.active = 1;\n",
    )
    .unwrap();

    // New schema: fixes the bug by filtering out closed accounts in the share branch too!
    let new_sql = dir.join("new.sql");
    std::fs::write(
        &new_sql,
        "CREATE TABLE accounts (id INTEGER PRIMARY KEY, closed INTEGER NOT NULL CHECK (closed IN (0, 1)));\n\
         CREATE TABLE shares (id INTEGER PRIMARY KEY, account_id INTEGER NOT NULL REFERENCES accounts(id), active INTEGER NOT NULL CHECK (active IN (0, 1)));\n\
         CREATE VIEW who_can_open AS\n\
           SELECT id FROM accounts WHERE closed = 0\n\
           UNION\n\
           SELECT s.account_id FROM shares s JOIN accounts a ON a.id = s.account_id WHERE s.active = 1 AND a.closed = 0;\n\
         -- name: active_pairs\n\
         SELECT a.id, s.id FROM accounts a JOIN shares s ON s.account_id = a.id WHERE s.active = 1;\n",
    )
    .unwrap();

    // 1. `import --json` lists both `who_can_open` and `active_pairs` in `views` and generates valid Alloy.
    let (ic, imp_out) = elinvar(&["import", old_sql.to_str().unwrap(), "--json"]);
    assert_eq!(ic, 0, "N22 import failed: {imp_out}");
    let iv: Value = serde_json::from_str(&imp_out).unwrap();
    let views = iv["views"].as_array().unwrap();
    assert_eq!(
        views,
        &[
            serde_json::json!("who_can_open"),
            serde_json::json!("active_pairs")
        ],
        "{imp_out}"
    );
    let model_text = iv["model"].as_str().unwrap();
    assert!(model_text.contains("fun who_can_open:"), "{model_text}");
    assert!(model_text.contains("fun active_pairs:"), "{model_text}");

    // 2. Checking a promise against the imported view finds the closed-account bug on old,
    //    and holds on new!
    let old_als = dir.join("old_check.als");
    std::fs::write(
        &old_als,
        format!(
            "{model_text}\nassert NoClosedCanOpen {{ all a: who_can_open | int[a.closed] = 0 }}\ncheck NoClosedCanOpen for 3\n"
        ),
    )
    .unwrap();
    let (cc, chk_out) = elinvar(&[
        "check",
        old_als.to_str().unwrap(),
        "NoClosedCanOpen",
        "--json",
    ]);
    assert_eq!(cc, 1, "N22 old view should have counterexample: {chk_out}");
    let cv: Value = serde_json::from_str(&chk_out).unwrap();
    assert_eq!(cv["verdict"], "counterexample", "{chk_out}");

    let (ic2, imp_new) = elinvar(&["import", new_sql.to_str().unwrap(), "--json"]);
    assert_eq!(ic2, 0, "{imp_new}");
    let iv2: Value = serde_json::from_str(&imp_new).unwrap();
    let new_als = dir.join("new_check.als");
    std::fs::write(
        &new_als,
        format!(
            "{}\nassert NoClosedCanOpen {{ all a: who_can_open | int[a.closed] = 0 }}\ncheck NoClosedCanOpen for 3\n",
            iv2["model"].as_str().unwrap()
        ),
    )
    .unwrap();
    let (cc2, chk_out2) = elinvar(&[
        "check",
        new_als.to_str().unwrap(),
        "NoClosedCanOpen",
        "--json",
    ]);
    assert_eq!(cc2, 0, "N22 new view should hold: {chk_out2}");

    // 3. `diff --of who_can_open old.sql new.sql` reports `tightened`!
    let (dc, diff_out) = elinvar(&[
        "diff",
        old_sql.to_str().unwrap(),
        new_sql.to_str().unwrap(),
        "--of",
        "who_can_open",
        "--json",
    ]);
    assert_eq!(
        dc, 1,
        "N22 diff --of who_can_open should detect tightening: {diff_out}"
    );
    let dv: Value = serde_json::from_str(&diff_out).unwrap();
    assert_eq!(dv["verdict"], "tightened", "{diff_out}");

    // 4. `diff --of active_pairs old.sql new.sql` reports `equivalent`!
    let (dc2, diff_eq) = elinvar(&[
        "diff",
        old_sql.to_str().unwrap(),
        new_sql.to_str().unwrap(),
        "--of",
        "active_pairs",
        "--json",
    ]);
    assert_eq!(
        dc2, 0,
        "N22 unchanged named query should be equivalent: {diff_eq}"
    );
    let dv2: Value = serde_json::from_str(&diff_eq).unwrap();
    assert_eq!(dv2["verdict"], "equivalent", "{diff_eq}");

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn sidecar_promises_and_queries_with_flag_n23() {
    let dir = std::env::temp_dir().join(format!(
        "elinvar_n23_{}_{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&dir).unwrap();

    let schema = dir.join("schema.sql");
    std::fs::write(
        &schema,
        "CREATE TABLE accounts (id INTEGER PRIMARY KEY, closed INTEGER NOT NULL DEFAULT 0 CHECK (closed IN (0, 1)));\n\
         CREATE TRIGGER no_reopen BEFORE UPDATE ON accounts WHEN OLD.closed = 1 AND NEW.closed = 0 BEGIN\n\
           SELECT RAISE(ABORT, 'cannot reopen');\n\
         END;\n\
         CREATE TRIGGER no_del BEFORE DELETE ON accounts BEGIN\n\
           SELECT RAISE(ABORT, 'append only');\n\
         END;\n",
    )
    .unwrap();

    let queries = dir.join("queries.sql");
    std::fs::write(
        &queries,
        "-- name: open_accounts\n\
         SELECT id FROM accounts WHERE closed = 0;\n",
    )
    .unwrap();

    let promises = dir.join("promises.als");
    std::fs::write(
        &promises,
        "-- expect-dead: delete_accounts\n\
         assert ClosedStaysClosed {\n\
           always (all a: accounts | int[a.closed] = 1 implies (a in accounts' and int[a.closed'] = 1))\n\
         }\n\
         assert OpenViewConsistent {\n\
           always (all a: open_accounts | int[a.closed] = 0)\n\
         }\n\
         check ClosedStaysClosed for 2 but 4 steps\n\
         check OpenViewConsistent for 2 but 4 steps\n",
    )
    .unwrap();

    // 1. `check schema.sql --with queries.sql --with promises.als` holds without saving any .als!
    let (cc, chk_out) = elinvar(&[
        "check",
        schema.to_str().unwrap(),
        "--with",
        queries.to_str().unwrap(),
        "--with",
        promises.to_str().unwrap(),
        "--json",
    ]);
    assert_eq!(cc, 0, "N23 check --with failed: {chk_out}");
    let cv: Value = serde_json::from_str(&chk_out).unwrap();
    let arr = cv.as_array().unwrap();
    assert_eq!(arr.len(), 2, "{chk_out}");
    assert_eq!(arr[0]["verdict"], "holds");
    assert_eq!(arr[1]["verdict"], "holds");

    // 2. `tests schema.sql --with queries.sql --with promises.als` reads `-- expect-dead: delete_accounts` from sidecar!
    let (tc, t_out) = elinvar(&[
        "tests",
        schema.to_str().unwrap(),
        "--with",
        queries.to_str().unwrap(),
        "--with",
        promises.to_str().unwrap(),
        "--scope",
        "2",
        "--json",
    ]);
    assert_eq!(tc, 0, "N23 tests --with failed: {t_out}");
    let tv: Value = serde_json::from_str(&t_out).unwrap();
    assert_eq!(
        tv["expected_dead_steps"],
        serde_json::json!(["delete_accounts"]),
        "{t_out}"
    );

    // 3. `accepts schema.sql flow.sql --with queries.sql --with promises.als` checks the sidecar promises!
    let flow = dir.join("flow.sql");
    std::fs::write(
        &flow,
        "INSERT INTO accounts (id, closed) VALUES (1, 0);\n\
         UPDATE accounts SET closed = 1 WHERE id = 1;\n",
    )
    .unwrap();
    let (ac, a_out) = elinvar(&[
        "accepts",
        schema.to_str().unwrap(),
        flow.to_str().unwrap(),
        "--with",
        queries.to_str().unwrap(),
        "--with",
        promises.to_str().unwrap(),
        "--json",
    ]);
    assert_eq!(ac, 0, "N23 accepts --with failed: {a_out}");
    let av: Value = serde_json::from_str(&a_out).unwrap();
    assert_eq!(av["allowed"], true);
    assert_eq!(av["all_checks_hold"], true);
    assert_eq!(av["checks"].as_array().unwrap().len(), 2, "{a_out}");

    // 4. `run schema.sql --with queries.sql --all --sql --limit 3` enumerates small SQL DBs!
    let (rc, r_out) = elinvar(&[
        "run",
        schema.to_str().unwrap(),
        "--with",
        queries.to_str().unwrap(),
        "--all",
        "--sql",
        "--scope",
        "1",
        "--steps",
        "2",
        "--limit",
        "3",
        "--json",
    ]);
    assert_eq!(rc, 0, "N23 run --all --sql on schema.sql failed: {r_out}");
    let rv: Value = serde_json::from_str(&r_out).unwrap();
    assert!(rv["count"].as_u64().unwrap() >= 1, "{r_out}");

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn timeout_and_budget_distinction_n26() {
    let dir = std::env::temp_dir().join(format!(
        "elinvar_n26_{}_{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&dir).unwrap();

    // Pigeonhole-style model where checking at scope 6 needs many conflicts.
    let model = dir.join("hard.als");
    std::fs::write(
        &model,
        "sig Pigeon { hole: one Hole }\n\
         sig Hole {}\n\
         assert Collide { not (all disj p1, p2: Pigeon | p1.hole != p2.hole) }\n\
         check Collide for 6 but exactly 6 Pigeon, exactly 5 Hole\n",
    )
    .unwrap();

    // 1. `--timeout 0ms` with a large `--budget` reports the time limit ended the search.
    let (c_time, out_time) = elinvar(&[
        "check",
        model.to_str().unwrap(),
        "--budget",
        "10000000",
        "--timeout",
        "0ms",
        "--json",
    ]);
    assert_eq!(c_time, 2, "expected unknown (exit 2): {out_time}");
    let v_time: Value = serde_json::from_str(&out_time).unwrap();
    assert_eq!(v_time["verdict"], "unknown", "{out_time}");
    let note_time = v_time["note"].as_str().unwrap_or("");
    assert!(
        note_time.contains("time limit"),
        "expected note to name time limit, got: {note_time}"
    );

    // 2. Tiny `--budget 2` with a long `--timeout 60s` reports the conflict budget ended it.
    let (c_confl, out_confl) = elinvar(&[
        "check",
        model.to_str().unwrap(),
        "--budget",
        "2",
        "--timeout",
        "60s",
        "--json",
    ]);
    assert_eq!(c_confl, 2, "expected unknown (exit 2): {out_confl}");
    let v_confl: Value = serde_json::from_str(&out_confl).unwrap();
    assert_eq!(v_confl["verdict"], "unknown", "{out_confl}");
    let note_confl = v_confl["note"].as_str().unwrap_or("");
    assert!(
        note_confl.contains("conflict budget"),
        "expected note to name conflict budget, got: {note_confl}"
    );

    // 3. Invalid duration is rejected cleanly with exit 3.
    let (c_bad, _) = elinvar(&["check", model.to_str().unwrap(), "--timeout", "soon"]);
    assert_eq!(c_bad, 3);

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn fuzz_against_sqlite_agrees_and_shrinks_disagreement_n25() {
    // Skip only if sqlite3 is not installed in the test environment.
    if std::process::Command::new("sqlite3")
        .arg("--version")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_err()
    {
        return;
    }

    let dir = std::env::temp_dir().join(format!(
        "elinvar_n25_{}_{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&dir).unwrap();

    // Load schema:fuzz to validate real fuzz outputs.
    let (_, schema_out) = elinvar(&["explain", "schema:fuzz"]);
    let fuzz_schema: Value = serde_json::from_str(&schema_out).unwrap();

    // 1. Rich schema with FK, DEFAULT, CHECK IN enum, CHECK arithmetic, BEFORE DELETE trigger.
    let good_schema = dir.join("good.sql");
    std::fs::write(
        &good_schema,
        "CREATE TABLE owners (\n\
           id INTEGER PRIMARY KEY,\n\
           role TEXT NOT NULL DEFAULT 'user' CHECK (role IN ('user', 'admin'))\n\
         );\n\
         CREATE TABLE items (\n\
           id INTEGER PRIMARY KEY,\n\
           owner_id INTEGER NOT NULL REFERENCES owners(id),\n\
           qty INTEGER NOT NULL DEFAULT 1 CHECK (qty >= 0)\n\
         );\n\
         CREATE TRIGGER no_delete_items BEFORE DELETE ON items BEGIN\n\
           SELECT RAISE(ABORT, 'items cannot be deleted');\n\
         END;\n",
    )
    .unwrap();

    let (c1, out1) = elinvar(&[
        "fuzz",
        good_schema.to_str().unwrap(),
        "--against",
        "sqlite3",
        "--scripts",
        "12",
        "--length",
        "6",
        "--seed",
        "7",
        "--json",
    ]);
    assert_eq!(c1, 0, "expected sqlite3 and model to agree: {out1}");
    let v1: Value = serde_json::from_str(&out1).unwrap();
    validate_json_schema(&fuzz_schema, &fuzz_schema, &v1, "$").unwrap();
    assert_eq!(v1["verdict"], "agreed");
    assert_eq!(v1["scripts_run"], 12);
    let stmts = v1["statements_run"].as_u64().unwrap();
    assert!(stmts >= 12);
    // W22: fuzz reports per-side allowed/refused counts, per-table inserts,
    // per-rule refusal counts, and any rules that never fired.
    assert_eq!(
        v1["database_allowed"].as_u64().unwrap() + v1["database_refused"].as_u64().unwrap(),
        stmts
    );
    assert_eq!(
        v1["model_allowed"].as_u64().unwrap() + v1["model_refused"].as_u64().unwrap(),
        stmts
    );
    assert!(v1["rows_inserted"]["owners"].as_u64().unwrap() > 0, "{v1}");
    assert!(v1["rows_inserted"]["items"].as_u64().unwrap() > 0, "{v1}");
    assert!(v1["rule_refusals"].is_object(), "{v1}");
    assert!(v1["rules_never_fired"].is_array(), "{v1}");
    let story1 = v1["story"].as_str().unwrap();
    assert!(
        story1.contains("statements: database allowed") && story1.contains("rows inserted:"),
        "W22 text output missing coverage summary:\n{story1}"
    );

    // Determinism: same seed gives identical JSON output.
    let (c1b, out1b) = elinvar(&[
        "fuzz",
        good_schema.to_str().unwrap(),
        "--against",
        "sqlite3",
        "--scripts",
        "12",
        "--length",
        "6",
        "--seed",
        "7",
        "--json",
    ]);
    assert_eq!(c1b, 0);
    assert_eq!(out1, out1b);

    // 2. B41: schema with unread rules (`GLOB` satisfied by synthesized samples, plus an
    //    unread `hex` CHECK that SQLite refuses) -> fuzz counts explained refusals and
    //    finishes with exit 0 instead of stopping on the unread rule!
    let unread_schema = dir.join("unread.sql");
    std::fs::write(
        &unread_schema,
        "CREATE TABLE tags (\n\
           id INTEGER PRIMARY KEY,\n\
           code TEXT NOT NULL CHECK (code GLOB '[A-Z][A-Z]'),\n\
           label TEXT NOT NULL CHECK (hex(label) = '7A')\n\
         );\n",
    )
    .unwrap();

    let (c2, out2) = elinvar(&[
        "fuzz",
        unread_schema.to_str().unwrap(),
        "--against",
        "sqlite3",
        "--scripts",
        "10",
        "--length",
        "4",
        "--seed",
        "1",
        "--json",
    ]);
    assert_eq!(c2, 0, "B41: unread-rule refusals should not exit 1: {out2}");
    let v2: Value = serde_json::from_str(&out2).unwrap();
    validate_json_schema(&fuzz_schema, &fuzz_schema, &v2, "$").unwrap();
    assert_eq!(v2["verdict"], "agreed");
    // W26 reads `GLOB '[A-Z][A-Z]'`, leaving only `substr(...)` unread.
    assert_eq!(v2["unread_rules"], 1);
    let explained = v2["explained_by_unread"].as_object().unwrap();
    assert!(
        !explained.is_empty(),
        "expected unread substr refusal to be counted under explained_by_unread: {out2}"
    );
    assert!(
        !explained.keys().any(|k| k.contains("GLOB")),
        "expected GLOB sample synthesis to satisfy country-style GLOB check: {out2}"
    );

    // 2b. Unexplained disagreement (a sidecar Alloy fact forbids qty = 5 while SQLite allows it)
    //     -> fuzz catches it, shrinks to a minimal script, and exits 1!
    let extra_fact = dir.join("forbid_five.als");
    std::fs::write(
        &extra_fact,
        "fact { always (all i: items | int[i.qty] != 5) }\n",
    )
    .unwrap();
    let (c2b, out2b) = elinvar(&[
        "fuzz",
        good_schema.to_str().unwrap(),
        "--with",
        extra_fact.to_str().unwrap(),
        "--against",
        "sqlite3",
        "--scripts",
        "30",
        "--length",
        "8",
        "--seed",
        "1",
        "--json",
    ]);
    assert_eq!(
        c2b, 1,
        "expected unexplained shrunk disagreement (exit 1): {out2b}"
    );
    let v2b: Value = serde_json::from_str(&out2b).unwrap();
    validate_json_schema(&fuzz_schema, &fuzz_schema, &v2b, "$").unwrap();
    assert_eq!(v2b["verdict"], "disagreed");
    assert_eq!(v2b["disagreement"]["database_allowed"], true);
    assert_eq!(v2b["disagreement"]["model_allowed"], false);
    assert_eq!(v2b["disagreement"]["shrunk"], true);
    assert!(
        v2b["disagreement"]["line"].as_u64().unwrap() <= 3,
        "expected shrunk minimal script (<= 3 statements): {out2b}"
    );

    // 3. `--timeout 0ms` returns unknown (exit 2) cleanly.
    let (c3, out3) = elinvar(&[
        "fuzz",
        good_schema.to_str().unwrap(),
        "--against",
        "sqlite3",
        "--timeout",
        "0ms",
        "--json",
    ]);
    assert_eq!(c3, 2, "expected unknown (exit 2): {out3}");
    let v3: Value = serde_json::from_str(&out3).unwrap();
    validate_json_schema(&fuzz_schema, &fuzz_schema, &v3, "$").unwrap();
    assert_eq!(v3["verdict"], "unknown");

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn discover_proves_schema_invariants_and_names_rules_n27() {
    let dir = std::env::temp_dir().join(format!(
        "elinvar_n27_{}_{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&dir).unwrap();

    let (_, schema_out) = elinvar(&["explain", "schema:discover"]);
    let discover_schema: Value = serde_json::from_str(&schema_out).unwrap();

    let schema = dir.join("ledger.sql");
    let sql_body = "\
CREATE TABLE owners (
  id INTEGER PRIMARY KEY
);
CREATE TABLE jobs (
  id INTEGER PRIMARY KEY,
  owner_id INTEGER NOT NULL REFERENCES owners(id),
  code TEXT NOT NULL,
  closed_at INTEGER,
  note TEXT
);
CREATE UNIQUE INDEX one_open_job ON jobs(owner_id) WHERE closed_at IS NULL;
CREATE TRIGGER jobs_no_delete BEFORE DELETE ON jobs BEGIN
  SELECT RAISE(ABORT, 'jobs are append-only');
END;
CREATE TRIGGER jobs_code_immutable BEFORE UPDATE OF code ON jobs WHEN NEW.code != OLD.code BEGIN
  SELECT RAISE(ABORT, 'code cannot change');
END;
CREATE TRIGGER jobs_closed_once BEFORE UPDATE OF closed_at ON jobs WHEN OLD.closed_at IS NOT NULL AND NEW.closed_at IS NOT OLD.closed_at BEGIN
  SELECT RAISE(ABORT, 'closed_at is set once');
END;
";
    std::fs::write(&schema, sql_body).unwrap();

    // 1. CLI `elinvar discover ledger.sql --scope 2 --json`
    let (c, out) = elinvar(&[
        "discover",
        schema.to_str().unwrap(),
        "--scope",
        "2",
        "--json",
    ]);
    assert_eq!(c, 0, "discover failed: {out}");
    let v: Value = serde_json::from_str(&out).unwrap();
    validate_json_schema(&discover_schema, &discover_schema, &v, "$").unwrap();
    assert_eq!(v["candidates_unfinished"], 0);

    let invs = v["invariants"].as_array().unwrap();
    let has = |table: &str, col: Option<&str>, kind: &str| {
        invs.iter().any(|i| {
            i["table"].as_str() == Some(table)
                && i["column"].as_str() == col
                && i["kind"].as_str() == Some(kind)
        })
    };

    // Proved real invariants:
    assert!(
        has("owners", None, "protected_by_reference"),
        "expected owners FK delete protection: {out}"
    );
    assert!(
        has("jobs", None, "never_deleted"),
        "expected jobs never_deleted: {out}"
    );
    assert!(
        has("jobs", Some("code"), "immutable"),
        "expected jobs.code immutable: {out}"
    );
    assert!(
        has("jobs", Some("closed_at"), "immutable_once_set"),
        "expected jobs.closed_at immutable_once_set: {out}"
    );
    assert!(
        has("jobs", Some("closed_at"), "at_most_one_open"),
        "expected jobs at_most_one_open: {out}"
    );

    // Must NOT claim false invariants:
    assert!(
        !has("owners", None, "never_deleted"),
        "owners CAN be deleted when unreferenced: {out}"
    );
    assert!(
        !has("jobs", Some("closed_at"), "immutable"),
        "closed_at CAN change from NULL to non-NULL: {out}"
    );
    assert!(
        !has("jobs", Some("note"), "immutable"),
        "jobs.note is mutable: {out}"
    );

    // Every proved invariant carries non-empty supporting rules (N14).
    for inv in invs {
        let rules = inv["rules"].as_array().unwrap();
        assert!(!rules.is_empty(), "expected supporting rules on {inv}");
    }

    // 2. MCP `discover` tool returns valid JSON matching discover-v1.json.
    let mcp_req = format!(
        "{{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"tools/call\",\"params\":{{\"name\":\"discover\",\"arguments\":{{\"sql\":{},\"tables\":[\"jobs\"],\"scope\":2}}}}}}\n",
        serde_json::to_string(sql_body).unwrap()
    );
    let (mc, mcp_out) = elinvar_stdin(&["serve", "--mcp"], &mcp_req);
    assert_eq!(mc, 0, "{mcp_out}");
    let resp: Value = serde_json::from_str(mcp_out.trim()).unwrap();
    assert_eq!(resp["result"]["isError"], false, "{mcp_out}");
    let body_text = resp["result"]["content"][0]["text"].as_str().unwrap();
    let body_val: Value = serde_json::from_str(body_text).unwrap();
    validate_json_schema(&discover_schema, &discover_schema, &body_val, "$").unwrap();
    assert_eq!(body_val["tables"], serde_json::json!(["jobs"]));

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn discover_cores_partial_unique_and_show_rejected_b42_b43_w21() {
    let dir = std::env::temp_dir().join(format!(
        "elinvar_b42_b43_w21_{}_{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&dir).unwrap();

    let (_, schema_out) = elinvar(&["explain", "schema:discover"]);
    let discover_schema: Value = serde_json::from_str(&schema_out).unwrap();

    // Exact B42 / B43 repro from ISSUES.md.
    let seat_sql = dir.join("seat.sql");
    std::fs::write(
        &seat_sql,
        "CREATE TABLE seat (\n\
           room INTEGER NOT NULL, who INTEGER NOT NULL, began INTEGER NOT NULL, ended INTEGER,\n\
           PRIMARY KEY (room, who, began)\n\
         );\n\
         CREATE UNIQUE INDEX seat_open ON seat(room, who) WHERE ended IS NULL;\n\
         CREATE TRIGGER seat_frozen BEFORE UPDATE ON seat\n\
         WHEN NEW.room IS NOT OLD.room OR NEW.who IS NOT OLD.who OR NEW.began IS NOT OLD.began\n\
           OR OLD.ended IS NOT NULL OR NEW.ended IS NULL\n\
         BEGIN SELECT RAISE(ABORT, 'ended, never edited'); END;\n\
         CREATE TRIGGER seat_kept BEFORE DELETE ON seat BEGIN SELECT RAISE(ABORT, 'kept'); END;\n",
    )
    .unwrap();

    let (c, out) = elinvar(&[
        "discover",
        seat_sql.to_str().unwrap(),
        "--scope",
        "2",
        "--show-rejected",
        "--json",
    ]);
    assert_eq!(c, 0, "discover failed: {out}");
    let v: Value = serde_json::from_str(&out).unwrap();
    validate_json_schema(&discover_schema, &discover_schema, &v, "$").unwrap();

    let invs = v["invariants"].as_array().unwrap();
    // B42: NO proved invariant may blame `fact StartEmpty`!
    for inv in invs {
        let rules: Vec<&str> = inv["rules"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(Value::as_str)
            .collect();
        assert!(
            !rules.iter().any(|r| r.contains("StartEmpty")),
            "B42: invariant blamed StartEmpty instead of trigger/index: {inv}"
        );
        assert!(!rules.is_empty(), "expected non-empty rules on {inv}");
    }
    let room_inv = invs
        .iter()
        .find(|i| i["column"].as_str() == Some("room") && i["kind"].as_str() == Some("immutable"))
        .expect("expected seat.room immutable");
    assert!(
        room_inv["rules"].as_array().unwrap().iter().any(|r| r
            .as_str()
            .unwrap_or("")
            .contains("seat_frozen")
            || r.as_str().unwrap_or("").contains("update_seat")),
        "expected seat.room immutable to name seat_frozen/update_seat: {room_inv}"
    );

    // B43: composite partial unique index `seat_open ON seat(room, who) WHERE ended IS NULL`
    //      must be discovered!
    assert!(
        invs.iter().any(|i| {
            i["kind"].as_str() == Some("at_most_one_open")
                && i["sentence"].as_str().unwrap_or("").contains("(room, who)")
        }),
        "B43: expected composite `(room, who)` at_most_one_open invariant: {out}"
    );

    // W21: rejected candidates present in JSON and in `--show-rejected` story with counterexamples.
    let rejected = v["rejected"].as_array().unwrap();
    assert!(
        !rejected.is_empty(),
        "W21: expected rejected candidates in JSON: {out}"
    );
    assert!(
        rejected
            .iter()
            .any(|r| r["reason"].as_str() == Some("counterexample")
                && r["counterexample"].as_str().is_some_and(|s| !s.is_empty())),
        "W21: expected counterexample story on rejected candidate: {out}"
    );
    let story = v["story"].as_str().unwrap();
    assert!(
        story.contains("not proved:"),
        "W21: expected `not proved:` section under --show-rejected: {story}"
    );

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn sql_query_parameters_and_cross_table_time_comparisons_b44_b45() {
    let dir = std::env::temp_dir().join(format!(
        "elinvar_b44_b45_{}_{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&dir).unwrap();

    // Exact B44 + B45 patterns from ISSUES.md:
    // - named `:take`, `:listener` params, `$1` / `?1` positional params, `SELECT 1 ... LIMIT 1`
    // - cross-table time comparison `f.since <= s.created_at`
    let schema = dir.join("schema.sql");
    std::fs::write(
        &schema,
        "CREATE TABLE accounts (id INTEGER PRIMARY KEY, closed_at INTEGER);\n\
         CREATE TABLE takes (id INTEGER PRIMARY KEY);\n\
         CREATE TABLE shares (\n\
           id INTEGER PRIMARY KEY,\n\
           take_id INTEGER NOT NULL REFERENCES takes(id),\n\
           account_id INTEGER NOT NULL REFERENCES accounts(id),\n\
           to_account_id INTEGER NOT NULL REFERENCES accounts(id),\n\
           created_at INTEGER NOT NULL,\n\
           ended_at INTEGER\n\
         );\n\
         CREATE TABLE followers (\n\
           id INTEGER PRIMARY KEY,\n\
           account_id INTEGER NOT NULL REFERENCES accounts(id),\n\
           follower_id INTEGER NOT NULL REFERENCES accounts(id),\n\
           since INTEGER NOT NULL,\n\
           ended_at INTEGER\n\
         );\n",
    )
    .unwrap();

    let queries = dir.join("queries.sql");
    std::fs::write(
        &queries,
        "-- name: can_hear_param\n\
         SELECT 1 FROM shares s\n\
         JOIN accounts r ON r.id = s.to_account_id\n\
         JOIN followers f ON f.account_id = s.account_id AND f.follower_id = r.id\n\
         WHERE s.take_id = :take AND r.id = :listener\n\
           AND s.ended_at IS NULL AND r.closed_at IS NULL AND f.ended_at IS NULL\n\
           AND f.since <= s.created_at\n\
         LIMIT 1;\n\
         \n\
         -- name: can_hear_pairs\n\
         SELECT s.take_id, f.follower_id FROM shares s\n\
         JOIN followers f ON f.account_id = s.account_id AND f.follower_id = s.to_account_id\n\
         WHERE s.ended_at IS NULL AND f.ended_at IS NULL AND f.since <= s.created_at;\n\
         \n\
         -- name: by_positional\n\
         SELECT s.id FROM shares s WHERE s.take_id = $1 AND s.to_account_id = ?2;\n",
    )
    .unwrap();

    // 1. `import --temporal --strict --with queries.sql` reads ALL 3 queries cleanly!
    let (ic, i_out) = elinvar(&[
        "import",
        schema.to_str().unwrap(),
        "--temporal",
        "--strict",
        "--with",
        queries.to_str().unwrap(),
        "--json",
    ]);
    assert_eq!(ic, 0, "B44/B45 strict import failed: {i_out}");
    let iv: Value = serde_json::from_str(&i_out).unwrap();
    assert_eq!(iv["skipped"].as_array().unwrap().len(), 0, "{i_out}");
    assert_eq!(
        iv["views"],
        serde_json::json!(["can_hear_param", "can_hear_pairs", "by_positional"])
    );
    let model_text = iv["model"].as_str().unwrap();
    assert!(
        model_text.contains("fun can_hear_param[take: takes_row, listener: accounts_row]"),
        "expected typed parameters on can_hear_param:\n{model_text}"
    );
    assert!(
        model_text.contains("fun by_positional[p1: takes_row, p2: accounts_row]"),
        "expected typed positional params p1, p2:\n{model_text}"
    );

    // 2. A promise over the parameterized query runs cleanly with `check --with`.
    let promises = dir.join("promises.als");
    std::fs::write(
        &promises,
        "assert ClosedCannotHear {\n\
           always (all t: takes, a: accounts | some a.closed_at implies no can_hear_param[t, a])\n\
         }\n\
         check ClosedCannotHear for 2 but 2 steps\n",
    )
    .unwrap();
    let (cc, c_out) = elinvar(&[
        "check",
        schema.to_str().unwrap(),
        "--with",
        queries.to_str().unwrap(),
        "--with",
        promises.to_str().unwrap(),
        "--json",
    ]);
    assert_eq!(
        cc, 0,
        "B44/B45 check on parameterized query failed: {c_out}"
    );
    let cv: Value = serde_json::from_str(&c_out).unwrap();
    assert_eq!(cv["verdict"], "holds", "{c_out}");

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn diff_ignore_unread_compares_read_rules_and_exits_2_b46() {
    let dir = std::env::temp_dir().join(format!(
        "elinvar_b46_{}_{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&dir).unwrap();

    let (_, schema_out) = elinvar(&["explain", "schema:diff"]);
    let diff_schema: Value = serde_json::from_str(&schema_out).unwrap();

    let old_sql = dir.join("old.sql");
    let new_sql = dir.join("new.sql");
    std::fs::write(
        &old_sql,
        "CREATE TABLE people (\n\
           id INTEGER PRIMARY KEY,\n\
           age INTEGER NOT NULL,\n\
           country TEXT NOT NULL\n\
         );\n",
    )
    .unwrap();
    std::fs::write(
        &new_sql,
        "CREATE TABLE people (\n\
           id INTEGER PRIMARY KEY,\n\
           age INTEGER NOT NULL CHECK (age >= 18),\n\
           country TEXT NOT NULL CHECK (hex(country) = '55')\n\
         );\n",
    )
    .unwrap();

    // 1. Without `--ignore-unread`: refuses with `sql.skipped` (exit 3).
    let (c1, out1) = elinvar(&[
        "diff",
        old_sql.to_str().unwrap(),
        new_sql.to_str().unwrap(),
        "--json",
    ]);
    assert_eq!(c1, 3, "expected exit 3 without --ignore-unread: {out1}");
    assert!(out1.contains("sql.skipped"), "{out1}");

    // 2. With `--ignore-unread`: compares the read `age >= 18` tightening, lists the
    //    unread `substr` change under `not_compared`, and exits 2!
    let (c2, out2) = elinvar(&[
        "diff",
        old_sql.to_str().unwrap(),
        new_sql.to_str().unwrap(),
        "--ignore-unread",
        "--json",
    ]);
    assert_eq!(c2, 2, "B46: expected exit 2 with --ignore-unread: {out2}");
    let v2: Value = serde_json::from_str(&out2).unwrap();
    validate_json_schema(&diff_schema, &diff_schema, &v2, "$").unwrap();
    assert_eq!(v2["verdict"], "tightened", "{out2}");
    let nc = v2["not_compared"].as_array().unwrap();
    assert_eq!(nc.len(), 1, "{out2}");
    assert!(nc[0].as_str().unwrap().contains("hex"), "{out2}");
    assert!(
        v2["story"].as_str().unwrap().contains("not compared"),
        "{out2}"
    );

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn sql_strftime_and_ordered_date_strings_in_guards_n30() {
    let dir = std::env::temp_dir().join(format!(
        "elinvar_n30_{}_{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&dir).unwrap();

    // Exact N30 pattern from ISSUES.md:
    // - ordered text date comparison (`p.birth_month <= p.grad_month`)
    // - `strftime('%Y-%m', NEW.started_at, 'unixepoch') <= strftime('%Y-%m', p.birth_month || '-01', '+' || age || ' years')`
    // - constant shift `strftime('%Y-%m', p.birth_month || '-01', '+18 years')`
    let schema = dir.join("age_guard.sql");
    std::fs::write(
        &schema,
        "CREATE TABLE people (\n\
           id INTEGER PRIMARY KEY,\n\
           birth_month TEXT NOT NULL,\n\
           grad_month TEXT,\n\
           min_age INTEGER NOT NULL CHECK (min_age >= 0),\n\
           CHECK (grad_month IS NULL OR birth_month <= grad_month)\n\
         );\n\
         CREATE TABLE memberships (\n\
           id INTEGER PRIMARY KEY,\n\
           person_id INTEGER NOT NULL REFERENCES people(id),\n\
           started_at INTEGER NOT NULL\n\
         );\n\
         CREATE TRIGGER check_age BEFORE INSERT ON memberships\n\
         WHEN EXISTS (\n\
           SELECT 1 FROM people p\n\
           WHERE p.id = NEW.person_id\n\
             AND strftime('%Y-%m', NEW.started_at, 'unixepoch')\n\
                 <= strftime('%Y-%m', p.birth_month || '-01', '+' || p.min_age || ' years')\n\
         )\n\
         BEGIN\n\
           SELECT RAISE(ABORT, 'too young');\n\
         END;\n",
    )
    .unwrap();

    // 1. `import --temporal --strict` reads the schema + age trigger with ZERO skipped rules!
    let (ic, i_out) = elinvar(&[
        "import",
        schema.to_str().unwrap(),
        "--temporal",
        "--from-empty",
        "--strict",
        "--json",
    ]);
    assert_eq!(ic, 0, "N30 strict import failed: {i_out}");
    let iv: Value = serde_json::from_str(&i_out).unwrap();
    assert_eq!(iv["skipped"].as_array().unwrap().len(), 0, "{i_out}");
    let model_text = iv["model"].as_str().unwrap();
    assert!(
        model_text.contains("one sig SqlDateFn"),
        "expected monotone SqlDateFn:\n{model_text}"
    );
    assert!(
        model_text.contains("fact SqlDateFn_monotone"),
        "expected monotonicity fact:\n{model_text}"
    );

    // 2. The generated model is satisfiable (non-vacuous!) and runs cleanly.
    let (rc, r_out) = elinvar(&[
        "run",
        schema.to_str().unwrap(),
        "--scope",
        "2",
        "--steps",
        "2",
        "--json",
    ]);
    assert_eq!(rc, 0, "N30 generated model run failed: {r_out}");
    let rv: Value = serde_json::from_str(&r_out).unwrap();
    assert_eq!(rv["verdict"], "found", "{r_out}");

    // 3. A promise verifying that the age trigger is non-trivially enforced holds.
    let promises = dir.join("promises.als");
    std::fs::write(
        &promises,
        "assert NeverUnderAge {\n\
           always (all m: memberships | not (\n\
             m.started_at.(SqlDateFn.to_date_memberships_started_at_ord) =\n\
               m.person_id.min_age.(m.person_id.birth_month.(SqlDateFn.add_Int))\n\
           ))\n\
         }\n\
         check NeverUnderAge for 2 but 2 steps\n",
    )
    .unwrap();
    let (cc, c_out) = elinvar(&[
        "check",
        schema.to_str().unwrap(),
        "--with",
        promises.to_str().unwrap(),
        "--json",
    ]);
    assert_eq!(cc, 0, "N30 check failed: {c_out}");
    let cv: Value = serde_json::from_str(&c_out).unwrap();
    assert_eq!(cv["verdict"], "holds", "{c_out}");

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn sql_deleted_row_atom_is_never_reused_n24() {
    let dir = std::env::temp_dir().join(format!(
        "elinvar_n24_{}_{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&dir).unwrap();

    // Schema allows DELETE on jobs, and forbids clearing `closed_at` once set.
    let schema = dir.join("schema.sql");
    std::fs::write(
        &schema,
        "CREATE TABLE jobs (\n\
           id INTEGER PRIMARY KEY,\n\
           closed_at INTEGER\n\
         );\n\
         CREATE TRIGGER no_reopen BEFORE UPDATE OF closed_at ON jobs\n\
         WHEN OLD.closed_at IS NOT NULL AND NEW.closed_at IS NULL\n\
         BEGIN\n\
           SELECT RAISE(ABORT, 'cannot reopen');\n\
         END;\n",
    )
    .unwrap();

    // Promise over row atoms: once a row has `closed_at` set, it can never
    // appear open again in any later state (even after a DELETE + INSERT).
    let promises = dir.join("promises.als");
    std::fs::write(
        &promises,
        "assert ClosedRowNeverReopens {\n\
           always (all r: jobs_row | (r in jobs and some r.closed_at) implies after always (r in jobs implies some r.closed_at))\n\
         }\n\
         check ClosedRowNeverReopens for 2 but 5 steps\n",
    )
    .unwrap();

    let (cc, c_out) = elinvar(&[
        "check",
        schema.to_str().unwrap(),
        "--with",
        promises.to_str().unwrap(),
        "--json",
    ]);
    assert_eq!(cc, 0, "N24 check should hold without atom reuse: {c_out}");
    let cv: Value = serde_json::from_str(&c_out).unwrap();
    assert_eq!(cv["verdict"], "holds", "{c_out}");

    // `accepts` with INSERT -> close -> DELETE -> INSERT new row is allowed and
    // satisfies ClosedRowNeverReopens.
    let trace = dir.join("trace.sql");
    std::fs::write(
        &trace,
        "INSERT INTO jobs (id, closed_at) VALUES (1, 10);\n\
         DELETE FROM jobs WHERE id = 1;\n\
         INSERT INTO jobs (id, closed_at) VALUES (2, NULL);\n",
    )
    .unwrap();
    let (ac, a_out) = elinvar(&[
        "accepts",
        schema.to_str().unwrap(),
        trace.to_str().unwrap(),
        "--with",
        promises.to_str().unwrap(),
        "--json",
    ]);
    assert_eq!(ac, 0, "N24 accepts failed: {a_out}");
    let av: Value = serde_json::from_str(&a_out).unwrap();
    assert_eq!(av["allowed"], true, "{a_out}");

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn sql_migrations_dir_alter_drop_and_pg_dump_dialect_n28_n29() {
    let dir = std::env::temp_dir().join(format!(
        "elinvar_n28_n29_{}_{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let mig_dir = dir.join("migrations");
    std::fs::create_dir_all(&mig_dir).unwrap();

    // 1. N29: Realistic `pg_dump --schema-only` output with SET, set_config,
    //    CREATE TYPE ... AS ENUM, CREATE SEQUENCE, ALTER TABLE ONLY ... ADD CONSTRAINT,
    //    casts (`::public.order_status`, `(0)::numeric`, `= ANY ((ARRAY[...])::text[])`),
    //    USING btree, character varying(n), timestamp with time zone, OWNER TO.
    let pg_file = dir.join("pg_dump.sql");
    std::fs::write(
        &pg_file,
        "SET statement_timeout = 0;\n\
         SET lock_timeout = 0;\n\
         SELECT pg_catalog.set_config('search_path', '', false);\n\
         CREATE TYPE public.order_status AS ENUM ('open', 'closed', 'cancelled');\n\
         ALTER TYPE public.order_status OWNER TO postgres;\n\
         CREATE TABLE public.customers (\n\
             id integer NOT NULL,\n\
             email character varying(255) NOT NULL,\n\
             created_at timestamp with time zone DEFAULT CURRENT_TIMESTAMP NOT NULL\n\
         );\n\
         ALTER TABLE public.customers OWNER TO postgres;\n\
         CREATE SEQUENCE public.customers_id_seq AS integer START WITH 1 INCREMENT BY 1;\n\
         ALTER SEQUENCE public.customers_id_seq OWNER TO postgres;\n\
         ALTER TABLE ONLY public.customers ALTER COLUMN id SET DEFAULT nextval('public.customers_id_seq'::regclass);\n\
         CREATE TABLE public.orders (\n\
             id integer NOT NULL,\n\
             customer_id integer NOT NULL,\n\
             status public.order_status DEFAULT 'open'::public.order_status NOT NULL,\n\
             tier character varying(32) NOT NULL,\n\
             amount numeric(10,2) DEFAULT (0)::numeric NOT NULL,\n\
             CONSTRAINT orders_amount_check CHECK ((amount >= (0)::numeric)),\n\
             CONSTRAINT orders_tier_check CHECK (((tier)::text = ANY ((ARRAY['free'::character varying, 'pro'::character varying])::text[])))\n\
         );\n\
         ALTER TABLE ONLY public.customers ADD CONSTRAINT customers_pkey PRIMARY KEY (id);\n\
         ALTER TABLE ONLY public.customers ADD CONSTRAINT customers_email_key UNIQUE (email);\n\
         ALTER TABLE ONLY public.orders ADD CONSTRAINT orders_pkey PRIMARY KEY (id);\n\
         ALTER TABLE ONLY public.orders ADD CONSTRAINT orders_customer_fk FOREIGN KEY (customer_id) REFERENCES public.customers(id) ON DELETE RESTRICT;\n\
         CREATE UNIQUE INDEX orders_one_open_idx ON public.orders USING btree (customer_id) WHERE (status = 'open'::public.order_status);\n",
    )
    .unwrap();

    let (pc, p_out) = elinvar(&["import", pg_file.to_str().unwrap(), "--strict", "--json"]);
    assert_eq!(pc, 0, "N29 pg_dump strict import failed: {p_out}");
    let pv: Value = serde_json::from_str(&p_out).unwrap();
    assert_eq!(pv["skipped"].as_array().unwrap().len(), 0, "{p_out}");
    assert!(
        pv["ignored"].as_array().unwrap().len() >= 5,
        "expected SET/set_config/SEQUENCE/OWNER/nextval under ignored, got: {p_out}"
    );
    let pg_model = pv["model"].as_str().unwrap();
    assert!(
        pg_model.contains("orders_status_enum") && pg_model.contains("orders_status_open"),
        "expected closed enum from CREATE TYPE AS ENUM:\n{pg_model}"
    );
    assert!(
        pg_model.contains("orders_tier_enum") && pg_model.contains("orders_tier_pro"),
        "expected closed enum from = ANY (ARRAY[...]):\n{pg_model}"
    );
    assert!(
        pg_model.contains("customer_id: one customers"),
        "expected FK from ALTER TABLE ONLY ADD CONSTRAINT:\n{pg_model}"
    );
    // The pg_dump model must also solve cleanly via `run`.
    let (prc, pr_out) = elinvar(&["run", pg_file.to_str().unwrap(), "--scope", "2", "--json"]);
    assert_eq!(prc, 0, "N29 pg_dump run failed: {pr_out}");

    // 2. N28: Ordered migrations directory with ALTER TABLE ADD/RENAME/DROP and DROP TRIGGER/INDEX.
    std::fs::write(
        mig_dir.join("0001_init.sql"),
        "CREATE TABLE items (\n\
           id INTEGER PRIMARY KEY,\n\
           old_name TEXT NOT NULL,\n\
           temp_col INTEGER,\n\
           price INTEGER NOT NULL,\n\
           CONSTRAINT chk_pos CHECK (price >= 0)\n\
         );\n\
         CREATE UNIQUE INDEX idx_old ON items (old_name);\n\
         CREATE TRIGGER tr_old BEFORE DELETE ON items BEGIN\n\
           SELECT RAISE(ABORT, 'no delete');\n\
         END;\n",
    )
    .unwrap();
    std::fs::write(
        mig_dir.join("0002_evolve.sql"),
        "ALTER TABLE items RENAME COLUMN old_name TO label;\n\
         ALTER TABLE items DROP COLUMN temp_col;\n\
         ALTER TABLE items ADD COLUMN qty INTEGER NOT NULL DEFAULT 1 CHECK (qty >= 0);\n\
         DROP TRIGGER tr_old;\n\
         DROP INDEX idx_old;\n",
    )
    .unwrap();

    let (mc, m_out) = elinvar(&[
        "import",
        mig_dir.to_str().unwrap(),
        "--temporal",
        "--from-empty",
        "--strict",
        "--json",
    ]);
    assert_eq!(mc, 0, "N28 migrations dir import failed: {m_out}");
    let mv: Value = serde_json::from_str(&m_out).unwrap();
    let m_model = mv["model"].as_str().unwrap();
    assert!(
        m_model.contains("label:"),
        "expected renamed column:\n{m_model}"
    );
    assert!(
        !m_model.contains("old_name"),
        "old_name should be renamed:\n{m_model}"
    );
    assert!(
        !m_model.contains("temp_col"),
        "temp_col should be dropped:\n{m_model}"
    );
    assert!(
        m_model.contains("qty:"),
        "expected added column:\n{m_model}"
    );
    assert!(
        !m_model.contains("tr_old"),
        "tr_old should be dropped:\n{m_model}"
    );
    assert!(
        !m_model.contains("idx_old"),
        "idx_old should be dropped:\n{m_model}"
    );

    // 3. N28: `elinvar diff migrations/ --migration 0003_tighten.sql` reports `tightened`.
    let mig3 = dir.join("0003_tighten.sql");
    std::fs::write(
        &mig3,
        "ALTER TABLE items ADD CONSTRAINT chk_qty_nonzero CHECK (qty > 0);\n",
    )
    .unwrap();
    let (dc, d_out) = elinvar(&[
        "diff",
        mig_dir.to_str().unwrap(),
        "--migration",
        mig3.to_str().unwrap(),
        "--scope",
        "2",
        "--steps",
        "2",
        "--json",
    ]);
    assert_eq!(
        dc, 1,
        "N28 diff --migration should report tightened: {d_out}"
    );
    let dv: Value = serde_json::from_str(&d_out).unwrap();
    assert_eq!(dv["verdict"], "tightened", "{d_out}");

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn ci_manifest_runner_markdown_junit_sarif_and_json_n31() {
    let dir = std::env::temp_dir().join(format!(
        "elinvar_n31_{}_{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&dir).unwrap();

    std::fs::write(
        dir.join("model.als"),
        "sig Node { next: lone Node }\n\
         fact { no next & iden }\n\
         assert NoSelfLoop { all n: Node | n not in n.next }\n\
         check NoSelfLoop for 3\n",
    )
    .unwrap();
    std::fs::write(
        dir.join("schema.sql"),
        "CREATE TABLE items (\n\
           id INTEGER PRIMARY KEY,\n\
           qty INTEGER NOT NULL CHECK (qty >= 0)\n\
         );\n",
    )
    .unwrap();
    std::fs::write(
        dir.join("promises.als"),
        "assert QtyNonNeg { always (all i: items | int[i.qty] >= 0) }\n\
         check QtyNonNeg for 2 but 2 steps\n",
    )
    .unwrap();
    std::fs::write(
        dir.join("good_flow.sql"),
        "INSERT INTO items (id, qty) VALUES (1, 5);\n",
    )
    .unwrap();
    std::fs::write(
        dir.join("bad_flow.sql"),
        "INSERT INTO items (id, qty) VALUES (1, -2);\n",
    )
    .unwrap();

    let manifest = dir.join("elinvar.toml");
    std::fs::write(
        &manifest,
        "timeout = \"30s\"\n\
         \n\
         [[check]]\n\
         name = \"no_self_loop\"\n\
         file = \"model.als\"\n\
         expect = \"holds\"\n\
         \n\
         [[check]]\n\
         name = \"schema_qty_nonneg\"\n\
         file = \"schema.sql\"\n\
         with = [\"promises.als\"]\n\
         expect = \"holds\"\n\
         \n\
         [[accepts]]\n\
         name = \"good_insert\"\n\
         file = \"schema.sql\"\n\
         trace = \"good_flow.sql\"\n\
         expect = \"allowed\"\n\
         \n\
         [[accepts]]\n\
         name = \"bad_insert_refused\"\n\
         file = \"schema.sql\"\n\
         trace = \"bad_flow.sql\"\n\
         expect = \"refused\"\n",
    )
    .unwrap();

    // 1. Default Markdown summary passes with exit 0.
    let (mc, md_out) = elinvar(&["ci", manifest.to_str().unwrap()]);
    assert_eq!(mc, 0, "N31 ci markdown failed: {md_out}");
    assert!(
        md_out.contains("| Entry | Kind | Expected | Actual | Result | Time |")
            && md_out.contains("verdict: passed (4 passed, 0 failed, 0 unknown"),
        "unexpected markdown:\n{md_out}"
    );

    // 2. `--json` validates against `schema:ci`.
    let (_, ci_schema_raw) = elinvar(&["explain", "schema:ci"]);
    let ci_schema: Value = serde_json::from_str(&ci_schema_raw).unwrap();
    let (jc, json_out) = elinvar(&["ci", manifest.to_str().unwrap(), "--json"]);
    assert_eq!(jc, 0, "N31 ci --json failed: {json_out}");
    let jv: Value = serde_json::from_str(&json_out).unwrap();
    validate_json_schema(&ci_schema, &ci_schema, &jv, "$").unwrap();
    assert_eq!(jv["verdict"], "passed");
    assert_eq!(jv["passed"], 4);

    // 3. `--junit` emits valid JUnit XML.
    let (xc, junit_out) = elinvar(&["ci", manifest.to_str().unwrap(), "--junit"]);
    assert_eq!(xc, 0, "N31 ci --junit failed: {junit_out}");
    assert!(
        junit_out.contains("<testsuites tests=\"4\" failures=\"0\" errors=\"0\"")
            && junit_out.contains("name=\"schema_qty_nonneg\""),
        "unexpected junit:\n{junit_out}"
    );

    // 4. Failing expectation exits 1 and emits a SARIF 2.1.0 error result.
    let failing = dir.join("failing.toml");
    std::fs::write(
        &failing,
        "[[accepts]]\n\
         name = \"wrong_expectation\"\n\
         file = \"schema.sql\"\n\
         trace = \"bad_flow.sql\"\n\
         expect = \"allowed\"\n",
    )
    .unwrap();
    let (sc, sarif_out) = elinvar(&["ci", failing.to_str().unwrap(), "--sarif"]);
    assert_eq!(sc, 1, "N31 failing ci should exit 1: {sarif_out}");
    let sv: Value = serde_json::from_str(&sarif_out).unwrap();
    assert_eq!(sv["version"], "2.1.0");
    assert_eq!(sv["runs"][0]["results"].as_array().unwrap().len(), 1);
    assert_eq!(sv["runs"][0]["results"][0]["level"], "error");

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn audit_checks_dump_rows_and_promises_without_solver_n32() {
    let dir = std::env::temp_dir().join(format!(
        "elinvar_n32_{}_{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&dir).unwrap();

    let schema = dir.join("schema.sql");
    std::fs::write(
        &schema,
        "CREATE TABLE accounts (\n\
           id INTEGER PRIMARY KEY,\n\
           active BOOLEAN NOT NULL DEFAULT TRUE\n\
         );\n\
         CREATE TABLE orders (\n\
           id INTEGER PRIMARY KEY,\n\
           account_id INTEGER NOT NULL REFERENCES accounts(id),\n\
           status TEXT NOT NULL CHECK (status IN ('pending', 'closed')),\n\
           amount INTEGER NOT NULL CHECK (amount >= 0),\n\
           closed_at INTEGER\n\
         );\n\
         CREATE UNIQUE INDEX one_open_per_account ON orders (account_id) WHERE closed_at IS NULL;\n",
    )
    .unwrap();

    // Promises: one single-state promise (which database guards cannot hold by themselves)
    // and one multi-step temporal promise (should be skipped cleanly).
    let promises = dir.join("promises.als");
    std::fs::write(
        &promises,
        "assert OpenOrderNeedsActiveAccount {\n\
           always (all o: orders | o.status = orders_status_pending implies o.account_id.active = SqlTrue)\n\
         }\n\
         assert TemporalOnly {\n\
           always (all o: orders | some o.closed_at implies after (o in orders implies some o.closed_at))\n\
         }\n\
         check OpenOrderNeedsActiveAccount for 2 but 2 steps\n\
         check TemporalOnly for 2 but 2 steps\n",
    )
    .unwrap();

    let (_, audit_schema_raw) = elinvar(&["explain", "schema:audit"]);
    let audit_schema: Value = serde_json::from_str(&audit_schema_raw).unwrap();

    // 1. Clean dump with positional + multi-row inserts + BEGIN/COMMIT wrapper -> exit 0!
    let clean_dump = dir.join("clean.sql");
    std::fs::write(
        &clean_dump,
        "BEGIN TRANSACTION;\n\
         INSERT INTO accounts VALUES (100001, true), (100002, false);\n\
         INSERT INTO orders (id, account_id, status, amount, closed_at) VALUES\n\
           (1, 100001, 'pending', 250, NULL),\n\
           (2, 100002, 'closed', 50, 1700000000);\n\
         COMMIT;\n",
    )
    .unwrap();
    let (cc, c_out) = elinvar(&[
        "audit",
        schema.to_str().unwrap(),
        "--data",
        clean_dump.to_str().unwrap(),
        "--with",
        promises.to_str().unwrap(),
        "--json",
    ]);
    assert_eq!(cc, 0, "N32 clean dump should pass: {c_out}");
    let cv: Value = serde_json::from_str(&c_out).unwrap();
    validate_json_schema(&audit_schema, &audit_schema, &cv, "$").unwrap();
    assert_eq!(cv["verdict"], "clean");
    assert_eq!(cv["rows_audited"], 4);
    assert_eq!(cv["promises"][0]["name"], "OpenOrderNeedsActiveAccount");
    assert_eq!(cv["promises"][0]["holds"], true);
    assert_eq!(cv["skipped_promises"][0]["name"], "TemporalOnly");

    // 2. Dump that breaks BOTH a promise (pending order for inactive account) AND a
    //    table rule (negative amount + duplicate partial unique open order + orphan FK) -> exit 1!
    let bad_dump = dir.join("bad.sql");
    std::fs::write(
        &bad_dump,
        "INSERT INTO accounts (id, active) VALUES (1, false);\n\
         INSERT INTO orders (id, account_id, status, amount, closed_at) VALUES\n\
           (1, 1, 'pending', -5, NULL),\n\
           (2, 1, 'pending', 10, NULL),\n\
           (3, 999, 'closed', 10, 100);\n",
    )
    .unwrap();
    let (bc, b_out) = elinvar(&[
        "audit",
        schema.to_str().unwrap(),
        "--data",
        bad_dump.to_str().unwrap(),
        "--with",
        promises.to_str().unwrap(),
        "--json",
    ]);
    assert_eq!(bc, 1, "N32 broken dump should exit 1: {b_out}");
    let bv: Value = serde_json::from_str(&b_out).unwrap();
    validate_json_schema(&audit_schema, &audit_schema, &bv, "$").unwrap();
    assert_eq!(bv["verdict"], "violations");
    let viols = bv["rule_violations"].as_array().unwrap();
    assert!(
        viols
            .iter()
            .any(|v| v["rule"].as_str().unwrap().contains("one_open_per_account")),
        "expected partial unique violation: {b_out}"
    );
    assert!(
        viols
            .iter()
            .any(|v| v["rule"].as_str().unwrap().contains("FOREIGN KEY")),
        "expected FK violation: {b_out}"
    );
    assert!(
        viols
            .iter()
            .any(|v| v["rule"].as_str().unwrap().contains("orders_checks")),
        "expected CHECK violation from direct Alloy evaluator: {b_out}"
    );
    assert_eq!(bv["promises"][0]["name"], "OpenOrderNeedsActiveAccount");
    assert_eq!(bv["promises"][0]["holds"], false);

    let _ = std::fs::remove_dir_all(&dir);
}

/// SQL.md section 1.1: a place in a migrations directory names the
/// migration file and the line in it, in JSON and in text.
#[test]
fn places_in_a_migrations_directory_name_the_file() {
    let dir = std::env::temp_dir().join(format!("elinvar_migrations_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("001_a.sql"),
        "CREATE TABLE a (id INTEGER PRIMARY KEY);\n",
    )
    .unwrap();
    std::fs::write(
        dir.join("002_b.sql"),
        "CREATE TABLE b (id INTEGER PRIMARY KEY);\n\nCREATE TABLE c (id INTEGER PRIMARY KEY,,);\n",
    )
    .unwrap();
    let d = dir.to_str().unwrap();
    let want = dir.join("002_b.sql").display().to_string();
    let (c, out) = elinvar(&["import", d, "--json"]);
    assert_eq!(c, 3, "{out}");
    let v: Value = serde_json::from_str(&out).unwrap();
    let place = &v["errors"][0]["place"];
    assert_eq!(place["file"], want.as_str(), "{out}");
    assert_eq!(place["line"], 3, "{out}");
    let (_, text) = elinvar(&["check", d]);
    assert!(text.contains(&format!("{want}:3:")), "{text}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// SQL.md sections 1.1 and 3: a generated model's comment on a rule it
/// does not read, and the reason in it, name the migration file and the
/// line in it, in the model printed and in the model in JSON.
#[test]
fn a_generated_models_comments_name_the_migration_file() {
    let dir = std::env::temp_dir().join(format!("elinvar_mig_comments_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("001_a.sql"),
        "CREATE TABLE a (id INTEGER PRIMARY KEY);\n",
    )
    .unwrap();
    std::fs::write(
        dir.join("002_b.sql"),
        "CREATE TABLE b (id INTEGER PRIMARY KEY);\n\nCREATE TABLE c (x INTEGER CHECK (x REGEXP 3));\n",
    )
    .unwrap();
    let d = dir.to_str().unwrap();
    let want = dir.join("002_b.sql").display().to_string();
    let comment = format!(
        "-- not read: {want}:3: CHECK (x REGEXP 3) -- unsupported CHECK expression (stopped at {want}:3:36 near `REGEXP`)"
    );
    let (c, text) = elinvar(&["import", d]);
    assert_eq!(c, 0, "{text}");
    assert!(text.contains(&comment), "{text}");
    let (_, out) = elinvar(&["import", d, "--json"]);
    let v: Value = serde_json::from_str(&out).unwrap();
    assert!(v["model"].as_str().unwrap().contains(&comment), "{out}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// SQL.md section 4.6: a CASCADE delete reaches rows two tables away, as
/// SQLite's does (`PRAGMA foreign_keys=ON` deletes `b`'s and `c`'s rows).
#[test]
fn a_cascade_reaches_every_depth() {
    let dir = std::env::temp_dir().join(format!("elinvar_cascade_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let schema = dir.join("s.sql");
    std::fs::write(
        &schema,
        "CREATE TABLE a (id INTEGER PRIMARY KEY);
CREATE TABLE b (id INTEGER PRIMARY KEY, a_id INTEGER NOT NULL REFERENCES a(id) ON DELETE CASCADE);
CREATE TABLE c (id INTEGER PRIMARY KEY, b_id INTEGER NOT NULL REFERENCES b(id) ON DELETE CASCADE);
",
    )
    .unwrap();
    let script = dir.join("t.sql");
    std::fs::write(
        &script,
        "INSERT INTO a (id) VALUES (1);
INSERT INTO b (id, a_id) VALUES (1, 1);
INSERT INTO c (id, b_id) VALUES (1, 1);
DELETE FROM a WHERE id = 1;
",
    )
    .unwrap();
    let (c, out) = elinvar(&[
        "accepts",
        schema.to_str().unwrap(),
        script.to_str().unwrap(),
    ]);
    assert_eq!(c, 0, "{out}");
    assert!(out.contains("ALLOWED"), "{out}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// AGENTS.md law 21: a command name the file lacks, and a database command
/// that cannot be run, are coded errors with exit 3.
#[test]
fn a_missing_command_and_a_missing_database_are_coded() {
    let dir = std::env::temp_dir().join(format!("elinvar_codes_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let model = dir.join("m.als");
    std::fs::write(&model, "sig A {}\nrun Show {}\n").unwrap();
    let (c, out) = elinvar(&["run", model.to_str().unwrap(), "Nope", "--json"]);
    assert_eq!(c, 3, "{out}");
    let v: Value = serde_json::from_str(&out).unwrap();
    assert_eq!(v["errors"][0]["code"], "als.no_command", "{out}");
    assert!(out.contains("`Nope`"), "{out}");

    let schema = dir.join("s.sql");
    std::fs::write(&schema, "CREATE TABLE t (id INTEGER PRIMARY KEY);\n").unwrap();
    let (c, out) = elinvar(&[
        "fuzz",
        schema.to_str().unwrap(),
        "--against",
        "/nonexistent-elinvar-database",
        "--scripts",
        "1",
        "--json",
    ]);
    assert_eq!(c, 3, "{out}");
    let v: Value = serde_json::from_str(&out).unwrap();
    assert_eq!(v["errors"][0]["code"], "sql.database", "{out}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// AGENTS.md law 20: an input that is not used, or an answer that rests on
/// something unsettled or assumed, is said with a warning code.
#[test]
fn unused_inputs_and_unsettled_answers_are_warned_about() {
    let codes = |out: &str| -> Vec<String> {
        let v: Value = serde_json::from_str(out).unwrap();
        let r = if v.is_array() { v[0].clone() } else { v };
        r["warnings"]
            .as_array()
            .map(|w| {
                w.iter()
                    .map(|e| e["code"].as_str().unwrap().to_string())
                    .collect()
            })
            .unwrap_or_default()
    };

    // A file with no command runs Alloy's default, and says so.
    let (c, out) = elinvar_stdin(&["run", "-", "--json"], "sig A {}\n");
    assert_eq!(c, 0, "{out}");
    assert_eq!(codes(&out), ["als.default_command"], "{out}");
    let (_, out) = elinvar_stdin(&["run", "-", "--json"], "sig A {}\nrun {}\n");
    assert!(codes(&out).is_empty(), "{out}");

    // `--steps` on a model where nothing changes.
    let (_, out) = elinvar_stdin(
        &["run", "-", "--steps", "5", "--json"],
        "sig A {}\nrun { some A }\n",
    );
    assert_eq!(codes(&out), ["cli.steps_ignored"], "{out}");
    let (_, out) = elinvar_stdin(
        &["run", "-", "--steps", "2", "--json"],
        "var sig A {}\nrun { eventually some A }\n",
    );
    assert!(codes(&out).is_empty(), "{out}");

    // `eval --state` past the last state: answered on the loop, and said.
    let dir = std::env::temp_dir().join(format!("elinvar_warn_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let model = dir.join("s.als");
    std::fs::write(&model, "sig A {}\nrun { some A }\n").unwrap();
    let (_, res) = elinvar(&["run", model.to_str().unwrap(), "--json"]);
    let result = dir.join("s.json");
    std::fs::write(&result, &res).unwrap();
    let eval = |state: &str| {
        elinvar(&[
            "eval",
            model.to_str().unwrap(),
            result.to_str().unwrap(),
            "some A",
            "--state",
            state,
            "--json",
        ])
    };
    let (c, out) = eval("3");
    assert_eq!(c, 0, "{out}");
    assert_eq!(codes(&out), ["cli.state_past_end"], "{out}");
    assert!(out.contains("it is state 0"), "{out}");
    let (_, out) = eval("0");
    assert!(codes(&out).is_empty(), "{out}");

    // A holds whose premise was not settled within its budget: 40 pigeons
    // in 39 holes is unsatisfiable, but not within 500 conflicts.
    let php = "sig Hole {}\nsig Pigeon { f: lone Hole }\n\
               assert A { (all p: Pigeon | one p.f) and (all disj p, q: Pigeon | p.f != q.f) \
               implies some Pigeon }\n";
    let (c, out) = elinvar_stdin(
        &["check", "-", "--budget", "500", "--json"],
        &format!("{php}check A for exactly 40 Pigeon, exactly 39 Hole\n"),
    );
    assert_eq!(c, 0, "{out}");
    assert!(
        codes(&out).contains(&"model.premise_unknown".to_string()),
        "{out}"
    );
    // Settled, the premise is vacuous instead.
    let (_, out) = elinvar_stdin(
        &["check", "-", "--json"],
        &format!("{php}check A for exactly 6 Pigeon, exactly 5 Hole\n"),
    );
    let got = codes(&out);
    assert!(got.contains(&"model.vacuous_premise".to_string()), "{out}");
    assert!(!got.contains(&"model.premise_unknown".to_string()), "{out}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// AGENTS.md law 20: rows and statements of a dump that `audit` does not
/// read are warned about, and a file that is not a dump is refused rather
/// than called clean.
#[test]
fn audit_warns_about_what_it_does_not_read() {
    let dir = std::env::temp_dir().join(format!("elinvar_audit_drop_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let schema = dir.join("s.sql");
    std::fs::write(
        &schema,
        "CREATE TABLE t (id INTEGER PRIMARY KEY, n INTEGER NOT NULL CHECK (n > 0));\n",
    )
    .unwrap();
    let audit = |name: &str, dump: &str| -> (i32, Value) {
        let p = dir.join(name);
        std::fs::write(&p, dump).unwrap();
        let (c, out) = elinvar(&[
            "audit",
            schema.to_str().unwrap(),
            "--data",
            p.to_str().unwrap(),
            "--json",
        ]);
        (c, serde_json::from_str(&out).unwrap())
    };

    // Rows of a table the schema lacks: audited rows are still checked, and
    // the dropped ones are counted, at the line of their first INSERT.
    let (c, v) = audit(
        "drop.sql",
        "INSERT INTO t VALUES (1, 5);\nINSERT INTO nosuch VALUES (1, -3), (2, -4);\n",
    );
    assert_eq!(c, 0, "{v}");
    assert_eq!(v["rows_audited"], 1, "{v}");
    assert_eq!(v["warnings"][0]["code"], "audit.dropped_rows", "{v}");
    assert_eq!(v["warnings"][0]["place"]["line"], 2, "{v}");
    assert!(
        v["warnings"][0]["message"]
            .as_str()
            .unwrap()
            .starts_with("2 row(s) inserted into `nosuch`"),
        "{v}"
    );

    // A statement that changes rows but is not an INSERT.
    let (_, v) = audit(
        "update.sql",
        "INSERT INTO t VALUES (1, 5);\nUPDATE t SET n = -1;\n",
    );
    assert_eq!(v["warnings"][0]["code"], "audit.ignored_statement", "{v}");
    assert_eq!(v["warnings"][0]["place"]["line"], 2, "{v}");

    // Dump boilerplate passes without a warning.
    let (_, v) = audit(
        "plain.sql",
        "PRAGMA foreign_keys=OFF;\nBEGIN TRANSACTION;\nINSERT INTO t VALUES (1, 5);\nCOMMIT;\n",
    );
    assert_eq!(v["warnings"], serde_json::json!([]), "{v}");

    // An empty dump is clean, with a warning that nothing was read.
    let (c, v) = audit("empty.sql", "");
    assert_eq!(c, 0, "{v}");
    assert_eq!(v["verdict"], "clean", "{v}");
    assert_eq!(v["warnings"][0]["code"], "audit.no_rows", "{v}");

    // A file with no INSERT and something else in it is not a dump.
    for (name, text) in [
        ("csv.sql", "id,n\n1,-5\n"),
        (
            "copy.sql",
            "COPY public.t (id, n) FROM stdin;\n1\t-5\n\\.\n",
        ),
    ] {
        let (c, v) = audit(name, text);
        assert_eq!(c, 3, "{name}: {v}");
        assert_eq!(v["errors"][0]["code"], "audit.parse", "{name}: {v}");
        assert!(
            v["errors"][0]["message"]
                .as_str()
                .unwrap()
                .contains("not a SQL dump"),
            "{v}"
        );
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn accepts_fuzz_and_audit_preserve_ordered_values_and_real_dates_b47_b48() {
    let dir = std::env::temp_dir().join(format!(
        "elinvar_b47_b48_{}_{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&dir).unwrap();

    // 1. B47 single-table CHECK on two ordered columns: `remove_after >= asked_at`.
    let job_sql = dir.join("job.sql");
    std::fs::write(
        &job_sql,
        "CREATE TABLE job (\n\
           id INTEGER PRIMARY KEY,\n\
           asked_at INTEGER NOT NULL,\n\
           remove_after INTEGER NOT NULL,\n\
           CHECK (remove_after >= asked_at)\n\
         );\n",
    )
    .unwrap();
    let bad_job = dir.join("bad_job.sql");
    std::fs::write(
        &bad_job,
        "INSERT INTO job (id, asked_at, remove_after) VALUES (1, 2, 1);\n",
    )
    .unwrap();
    let (c1, out1) = elinvar(&[
        "accepts",
        job_sql.to_str().unwrap(),
        bad_job.to_str().unwrap(),
        "--json",
    ]);
    assert_eq!(c1, 1, "B47: (2, 1) must be refused: {out1}");
    let v1: Value = serde_json::from_str(&out1).unwrap();
    assert_eq!(v1["allowed"], false, "{out1}");

    let good_job = dir.join("good_job.sql");
    std::fs::write(
        &good_job,
        "INSERT INTO job (id, asked_at, remove_after) VALUES (1, 2, 2), (2, 1, 10);\n",
    )
    .unwrap();
    // Single-row inserts for accepts:
    std::fs::write(
        &good_job,
        "INSERT INTO job (id, asked_at, remove_after) VALUES (1, 2, 2);\n\
         INSERT INTO job (id, asked_at, remove_after) VALUES (2, 1, 10);\n",
    )
    .unwrap();
    let (c2, out2) = elinvar(&[
        "accepts",
        job_sql.to_str().unwrap(),
        good_job.to_str().unwrap(),
        "--json",
    ]);
    assert_eq!(c2, 0, "B47: (2, 2) and (1, 10) must be allowed: {out2}");

    // 2. B47 cross-table trigger comparing ordered columns: `f.since > NEW.created_at`.
    let follow_sql = dir.join("follow.sql");
    std::fs::write(
        &follow_sql,
        "CREATE TABLE follow (id INTEGER PRIMARY KEY, since INTEGER NOT NULL);\n\
         CREATE TABLE share (\n\
           id INTEGER PRIMARY KEY,\n\
           follow_id INTEGER NOT NULL REFERENCES follow(id),\n\
           created_at INTEGER NOT NULL\n\
         );\n\
         CREATE TRIGGER share_after BEFORE INSERT ON share\n\
         WHEN EXISTS (SELECT 1 FROM follow f WHERE f.id = NEW.follow_id AND f.since > NEW.created_at)\n\
         BEGIN\n\
           SELECT RAISE(ABORT, 'sent before the follow began');\n\
         END;\n",
    )
    .unwrap();
    let bad_share = dir.join("bad_share.sql");
    std::fs::write(
        &bad_share,
        "INSERT INTO follow (id, since) VALUES (1, 10);\n\
         INSERT INTO share (id, follow_id, created_at) VALUES (1, 1, 5);\n",
    )
    .unwrap();
    let (c3, out3) = elinvar(&[
        "accepts",
        follow_sql.to_str().unwrap(),
        bad_share.to_str().unwrap(),
        "--json",
    ]);
    assert_eq!(
        c3, 1,
        "B47 cross-table: share at 5 < follow since 10 must be refused: {out3}"
    );

    let good_share = dir.join("good_share.sql");
    std::fs::write(
        &good_share,
        "INSERT INTO follow (id, since) VALUES (1, 10);\n\
         INSERT INTO share (id, follow_id, created_at) VALUES (1, 1, 10);\n\
         INSERT INTO share (id, follow_id, created_at) VALUES (2, 1, 25);\n",
    )
    .unwrap();
    let (c4, out4) = elinvar(&[
        "accepts",
        follow_sql.to_str().unwrap(),
        good_share.to_str().unwrap(),
        "--json",
    ]);
    assert_eq!(
        c4, 0,
        "B47 cross-table: share at 10 and 25 must be allowed: {out4}"
    );

    // 3. B48: schema with a date guard (`strftime` + `+16 years`):
    //    - plain insert into `person` must be allowed,
    //    - born 2000-01 visiting at 1700000000 (2023-11) must be allowed,
    //    - born 2010-01 visiting at 1700000000 (2023-11) must be refused!
    let date_sql = dir.join("dates.sql");
    std::fs::write(
        &date_sql,
        "CREATE TABLE person (id INTEGER PRIMARY KEY, born TEXT NOT NULL);\n\
         CREATE TABLE visit (\n\
           id INTEGER PRIMARY KEY,\n\
           person_id INTEGER NOT NULL REFERENCES person(id),\n\
           at INTEGER NOT NULL\n\
         );\n\
         CREATE TRIGGER visit_age BEFORE INSERT ON visit\n\
         WHEN EXISTS (SELECT 1 FROM person p WHERE p.id = NEW.person_id\n\
           AND strftime('%Y-%m', NEW.at, 'unixepoch') <= strftime('%Y-%m', p.born || '-01', '+16 years'))\n\
         BEGIN\n\
           SELECT RAISE(ABORT, 'too young');\n\
         END;\n",
    )
    .unwrap();

    let plain_person = dir.join("plain_person.sql");
    std::fs::write(
        &plain_person,
        "INSERT INTO person (id, born) VALUES (3, '2010-01');\n",
    )
    .unwrap();
    let (c5, out5) = elinvar(&[
        "accepts",
        date_sql.to_str().unwrap(),
        plain_person.to_str().unwrap(),
        "--json",
    ]);
    assert_eq!(c5, 0, "B48: plain person insert must be allowed: {out5}");

    let adult_visit = dir.join("adult_visit.sql");
    std::fs::write(
        &adult_visit,
        "INSERT INTO person (id, born) VALUES (1, '2000-01');\n\
         INSERT INTO visit (id, person_id, at) VALUES (1, 1, 1700000000);\n",
    )
    .unwrap();
    let (c6, out6) = elinvar(&[
        "accepts",
        date_sql.to_str().unwrap(),
        adult_visit.to_str().unwrap(),
        "--json",
    ]);
    assert_eq!(
        c6, 0,
        "B48: person born 2000-01 visiting in 2023-11 must be allowed: {out6}"
    );

    let young_visit = dir.join("young_visit.sql");
    std::fs::write(
        &young_visit,
        "INSERT INTO person (id, born) VALUES (3, '2010-01');\n\
         INSERT INTO visit (id, person_id, at) VALUES (1, 3, 1700000000);\n",
    )
    .unwrap();
    let (c7, out7) = elinvar(&[
        "accepts",
        date_sql.to_str().unwrap(),
        young_visit.to_str().unwrap(),
        "--json",
    ]);
    assert_eq!(
        c7, 1,
        "B48: person born 2010-01 visiting in 2023-11 must be refused: {out7}"
    );

    // 4. B48 in `audit`: dump with valid person + visit must be clean (not fail SqlDateFn_monotone).
    let (c8, out8) = elinvar(&[
        "audit",
        date_sql.to_str().unwrap(),
        "--data",
        adult_visit.to_str().unwrap(),
        "--json",
    ]);
    assert_eq!(
        c8, 0,
        "B48 audit on date-guard schema must be clean: {out8}"
    );

    // 5. B47 + B48 in `fuzz` against real `sqlite3`: must agree on both follow/share and date-guard schemas!
    let (c9, out9) = elinvar(&[
        "fuzz",
        follow_sql.to_str().unwrap(),
        "--against",
        "sqlite3",
        "--scripts",
        "15",
        "--length",
        "6",
        "--seed",
        "42",
        "--json",
    ]);
    assert_eq!(c9, 0, "B47 fuzz against sqlite3 must agree: {out9}");

    let (c10, out10) = elinvar(&[
        "fuzz",
        date_sql.to_str().unwrap(),
        "--against",
        "sqlite3",
        "--scripts",
        "15",
        "--length",
        "6",
        "--seed",
        "7",
        "--json",
    ]);
    assert_eq!(
        c10, 0,
        "B48 fuzz on date-guard schema against sqlite3 must agree: {out10}"
    );

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn sql_strftime_looked_up_shift_and_time_ord_n30_w24() {
    let dir = std::env::temp_dir().join(format!(
        "elinvar_n30_w24_{}_{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&dir).unwrap();

    // Exact N30 guard-47 pattern: shift looked up from `ages` with `ifnull(..., 18)`.
    let schema = dir.join("consent.sql");
    std::fs::write(
        &schema,
        "CREATE TABLE ages (country TEXT PRIMARY KEY, age INTEGER NOT NULL);\n\
         CREATE TABLE person (id INTEGER PRIMARY KEY, country TEXT NOT NULL, born TEXT NOT NULL);\n\
         CREATE TABLE visit (\n\
           id INTEGER PRIMARY KEY,\n\
           person_id INTEGER NOT NULL REFERENCES person(id),\n\
           at INTEGER NOT NULL\n\
         );\n\
         CREATE TRIGGER visit_age BEFORE INSERT ON visit\n\
         WHEN EXISTS (\n\
           SELECT 1 FROM person p\n\
           WHERE p.id = NEW.person_id\n\
             AND strftime('%Y-%m', NEW.at, 'unixepoch') <= strftime(\n\
               '%Y-%m',\n\
               p.born || '-01',\n\
               '+' || ifnull((SELECT c.age FROM ages c WHERE c.country = p.country), 18) || ' years'\n\
             )\n\
         )\n\
         BEGIN SELECT RAISE(ABORT, 'too young'); END;\n",
    )
    .unwrap();

    // 1. Strict temporal import reads guard 47 with zero skipped rules.
    let (ic, i_out) = elinvar(&[
        "import",
        schema.to_str().unwrap(),
        "--temporal",
        "--from-empty",
        "--strict",
        "--json",
    ]);
    assert_eq!(ic, 0, "N30 looked-up shift strict import failed: {i_out}");
    let iv: Value = serde_json::from_str(&i_out).unwrap();
    assert_eq!(iv["skipped"].as_array().unwrap().len(), 0, "{i_out}");
    let model = iv["model"].as_str().unwrap();
    assert!(
        model.contains("add_Int") && model.contains("add_pos"),
        "expected both add_Int (table lookup) and add_pos (fallback 18):\n{model}"
    );

    // 2. `--tables visit` automatically pulls in `person` AND `ages` from inside `strftime`'s shift.
    let (sc, s_out) = elinvar(&[
        "import",
        schema.to_str().unwrap(),
        "--temporal",
        "--tables",
        "visit",
        "--strict",
        "--json",
    ]);
    assert_eq!(
        sc, 0,
        "N30 --tables visit must pull in ages automatically: {s_out}"
    );
    let sv: Value = serde_json::from_str(&s_out).unwrap();
    assert!(
        sv["model"].as_str().unwrap().contains("var sig ages"),
        "{s_out}"
    );

    // 3. Generated model is satisfiable (`run` finds an instance).
    let (rc, r_out) = elinvar(&[
        "run",
        schema.to_str().unwrap(),
        "--scope",
        "2",
        "--steps",
        "2",
        "--json",
    ]);
    assert_eq!(rc, 0, "N30 looked-up shift run failed: {r_out}");
    let rv: Value = serde_json::from_str(&r_out).unwrap();
    assert_eq!(rv["verdict"], "found", "{r_out}");

    // 4. `accepts` evaluates BOTH the looked-up country age (DE -> 16) and fallback (ZZ -> 18) accurately!
    // Born 2005-01, visit at 2022-06 (unix 1654041600): age 17.
    // For DE (age 16): 2022-06 > 2021-01 -> ALLOWED.
    let de_ok = dir.join("de_ok.sql");
    std::fs::write(
        &de_ok,
        "INSERT INTO ages (country, age) VALUES ('DE', 16);\n\
         INSERT INTO person (id, country, born) VALUES (1, 'DE', '2005-01');\n\
         INSERT INTO visit (id, person_id, at) VALUES (1, 1, 1654041600);\n",
    )
    .unwrap();
    let (ac1, a_out1) = elinvar(&[
        "accepts",
        schema.to_str().unwrap(),
        de_ok.to_str().unwrap(),
        "--json",
    ]);
    assert_eq!(ac1, 0, "17yo in DE (limit 16) must be ALLOWED: {a_out1}");

    // For DE (age 16), born 2007-01, visit 2022-06: 2022-06 <= 2023-01 -> REFUSED.
    let de_bad = dir.join("de_bad.sql");
    std::fs::write(
        &de_bad,
        "INSERT INTO ages (country, age) VALUES ('DE', 16);\n\
         INSERT INTO person (id, country, born) VALUES (1, 'DE', '2007-01');\n\
         INSERT INTO visit (id, person_id, at) VALUES (1, 1, 1654041600);\n",
    )
    .unwrap();
    let (ac2, a_out2) = elinvar(&[
        "accepts",
        schema.to_str().unwrap(),
        de_bad.to_str().unwrap(),
        "--json",
    ]);
    assert_eq!(ac2, 1, "15yo in DE (limit 16) must be REFUSED: {a_out2}");

    // For ZZ (not in `ages`, fallback 18), born 2005-01, visit 2022-06: 2022-06 <= 2023-01 -> REFUSED.
    let zz_bad = dir.join("zz_bad.sql");
    std::fs::write(
        &zz_bad,
        "INSERT INTO ages (country, age) VALUES ('DE', 16);\n\
         INSERT INTO person (id, country, born) VALUES (1, 'ZZ', '2005-01');\n\
         INSERT INTO visit (id, person_id, at) VALUES (1, 1, 1654041600);\n",
    )
    .unwrap();
    let (ac3, a_out3) = elinvar(&[
        "accepts",
        schema.to_str().unwrap(),
        zz_bad.to_str().unwrap(),
        "--json",
    ]);
    assert_eq!(ac3, 1, "17yo in ZZ (fallback 18) must be REFUSED: {a_out3}");

    // For ZZ (fallback 18), born 2000-01, visit 2022-06: 2022-06 > 2018-01 -> ALLOWED.
    let zz_ok = dir.join("zz_ok.sql");
    std::fs::write(
        &zz_ok,
        "INSERT INTO ages (country, age) VALUES ('DE', 16);\n\
         INSERT INTO person (id, country, born) VALUES (1, 'ZZ', '2000-01');\n\
         INSERT INTO visit (id, person_id, at) VALUES (1, 1, 1654041600);\n",
    )
    .unwrap();
    let (ac4, a_out4) = elinvar(&[
        "accepts",
        schema.to_str().unwrap(),
        zz_ok.to_str().unwrap(),
        "--json",
    ]);
    assert_eq!(ac4, 0, "22yo in ZZ (fallback 18) must be ALLOWED: {a_out4}");

    // 5. W24: shared multi-column ordered time group is named `time_ord`, not the first column's name.
    let shared_sql = dir.join("shared_time.sql");
    std::fs::write(
        &shared_sql,
        "CREATE TABLE follow (id INTEGER PRIMARY KEY, guardian_since INTEGER NOT NULL);\n\
         CREATE TABLE share (\n\
           id INTEGER PRIMARY KEY,\n\
           follow_id INTEGER NOT NULL REFERENCES follow(id),\n\
           created_at INTEGER NOT NULL\n\
         );\n\
         CREATE TRIGGER share_after BEFORE INSERT ON share\n\
         WHEN EXISTS (SELECT 1 FROM follow f WHERE f.id = NEW.follow_id AND f.guardian_since > NEW.created_at)\n\
         BEGIN SELECT RAISE(ABORT, 'too early'); END;\n",
    )
    .unwrap();
    let (wc, w_out) = elinvar(&[
        "import",
        shared_sql.to_str().unwrap(),
        "--temporal",
        "--json",
    ]);
    assert_eq!(wc, 0, "W24 import failed: {w_out}");
    let wv: Value = serde_json::from_str(&w_out).unwrap();
    let wmodel = wv["model"].as_str().unwrap();
    assert!(
        wmodel.contains("sig time_ord {}") && wmodel.contains("open util/ordering[time_ord]"),
        "W24 expected plain `time_ord` for shared time order:\n{wmodel}"
    );
    assert!(
        !wmodel.contains("follow_guardian_since_ord"),
        "W24 should not leak arbitrary first column name:\n{wmodel}"
    );

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn import_with_als_and_check_from_any_b51_n33() {
    let dir = std::env::temp_dir().join(format!(
        "elinvar_b51_n33_{}_{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&dir).unwrap();

    // 4-table chain: org -> team -> item -> note (from empty needs 4 inserts -> 5 states!).
    let schema = dir.join("deep.sql");
    std::fs::write(
        &schema,
        "CREATE TABLE org (id INTEGER PRIMARY KEY);\n\
         CREATE TABLE team (id INTEGER PRIMARY KEY, org_id INTEGER NOT NULL REFERENCES org(id));\n\
         CREATE TABLE item (id INTEGER PRIMARY KEY, team_id INTEGER NOT NULL REFERENCES team(id), open INTEGER NOT NULL CHECK (open IN (0, 1)));\n\
         CREATE TABLE note (id INTEGER PRIMARY KEY, item_id INTEGER NOT NULL REFERENCES item(id));\n\
         CREATE TRIGGER note_needs_open BEFORE INSERT ON note\n\
         WHEN EXISTS (SELECT 1 FROM item i WHERE i.id = NEW.item_id AND i.open = 0)\n\
         BEGIN SELECT RAISE(ABORT, 'closed'); END;\n",
    )
    .unwrap();

    let query = dir.join("query.sql");
    std::fs::write(
        &query,
        "-- name: open_items\nSELECT id FROM item WHERE open = 1;\n",
    )
    .unwrap();

    let promises = dir.join("promises.als");
    std::fs::write(
        &promises,
        "assert NoteOnlyOnOpenItem {\n\
           always (all n: note_row | insert_note[n] implies n.item_id' in open_items)\n\
         }\n\
         check NoteOnlyOnOpenItem for 2 but 2 steps\n",
    )
    .unwrap();

    // 1. B51: `import --temporal schema.sql --with query.sql --with promises.als`
    //    must keep BOTH `query.sql` (`fun open_items`) AND `promises.als` (`assert NoteOnlyOnOpenItem`).
    let (ic, i_out) = elinvar(&[
        "import",
        "--temporal",
        schema.to_str().unwrap(),
        "--with",
        query.to_str().unwrap(),
        "--with",
        promises.to_str().unwrap(),
    ]);
    assert_eq!(ic, 0, "B51 import --with failed: {i_out}");
    assert!(
        i_out.contains("fun open_items"),
        "B51 missing query.sql fun:\n{i_out}"
    );
    assert!(
        i_out.contains("assert NoteOnlyOnOpenItem"),
        "B51 dropped promises.als:\n{i_out}"
    );
    assert!(
        !i_out.contains("run Show {"),
        "B51 should drop default run Show when promises.als provides commands:\n{i_out}"
    );

    // 2. N33: `check schema.sql --with query.sql --with promises.als` starts from empty
    //    by default, so in 2 steps `insert_note` cannot fire -> vacuous premise warning.
    //    With `--from-any`, `insert_note` CAN fire on step 1 -> holds with NO vacuous premise!
    let (c_empty, out_empty) = elinvar(&[
        "check",
        schema.to_str().unwrap(),
        "--with",
        query.to_str().unwrap(),
        "--with",
        promises.to_str().unwrap(),
        "--json",
    ]);
    assert_eq!(c_empty, 0, "check from empty failed: {out_empty}");
    let v_empty: Value = serde_json::from_str(&out_empty).unwrap();
    assert!(
        v_empty["warnings"]
            .as_array()
            .is_some_and(|w| w.iter().any(|x| x["code"] == "model.vacuous_premise")),
        "expected vacuous_premise warning when starting from empty in 2 steps: {out_empty}"
    );

    let (c_any, out_any) = elinvar(&[
        "check",
        schema.to_str().unwrap(),
        "--with",
        query.to_str().unwrap(),
        "--with",
        promises.to_str().unwrap(),
        "--from-any",
        "--json",
    ]);
    assert_eq!(c_any, 0, "N33 check --from-any failed: {out_any}");
    let v_any: Value = serde_json::from_str(&out_any).unwrap();
    assert_eq!(v_any["verdict"], "holds", "{out_any}");
    assert!(
        v_any["warnings"]
            .as_array()
            .is_none_or(|w| w.iter().all(|x| x["code"] != "model.vacuous_premise")),
        "N33 --from-any should reach insert_note on step 1 without vacuous_premise: {out_any}"
    );

    // 3. Conflicting `--from-any` and `--from-empty` exits 3 cleanly.
    let (c_bad, _) = elinvar(&[
        "check",
        schema.to_str().unwrap(),
        "--from-any",
        "--from-empty",
    ]);
    assert_eq!(c_bad, 3);

    // 4. Help output mentions `--from-any` and documents the default.
    let (hc, h_out) = elinvar(&["check", "--help"]);
    assert_eq!(hc, 0);
    assert!(h_out.contains("--from-any") && h_out.contains("empty tables"));

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn diff_reachability_long_triggers_and_merged_time_cols_b49_b50() {
    let dir = std::env::temp_dir().join(format!(
        "elinvar_b49_b50_{}_{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&dir).unwrap();

    // 1. B49: 5-table deep schema where `g2.sql` tightens a trigger on `note` (4 inserts deep from empty).
    let g1_sql = "\
CREATE TABLE org (id INTEGER PRIMARY KEY);
CREATE TABLE team (id INTEGER PRIMARY KEY, org_id INTEGER NOT NULL REFERENCES org(id));
CREATE TABLE item (id INTEGER PRIMARY KEY, team_id INTEGER NOT NULL REFERENCES team(id));
CREATE TABLE follow (id INTEGER PRIMARY KEY, item_id INTEGER NOT NULL REFERENCES item(id), open INTEGER NOT NULL CHECK (open IN (0, 1)));
CREATE TABLE note (id INTEGER PRIMARY KEY, item_id INTEGER NOT NULL REFERENCES item(id));
CREATE TRIGGER note_fit BEFORE INSERT ON note
WHEN NOT EXISTS (SELECT 1 FROM item i WHERE i.id = NEW.item_id)
BEGIN SELECT RAISE(ABORT, 'missing item'); END;
";
    let g2_sql = "\
CREATE TABLE org (id INTEGER PRIMARY KEY);
CREATE TABLE team (id INTEGER PRIMARY KEY, org_id INTEGER NOT NULL REFERENCES org(id));
CREATE TABLE item (id INTEGER PRIMARY KEY, team_id INTEGER NOT NULL REFERENCES team(id));
CREATE TABLE follow (id INTEGER PRIMARY KEY, item_id INTEGER NOT NULL REFERENCES item(id), open INTEGER NOT NULL CHECK (open IN (0, 1)));
CREATE TABLE note (id INTEGER PRIMARY KEY, item_id INTEGER NOT NULL REFERENCES item(id));
CREATE TRIGGER note_fit BEFORE INSERT ON note
WHEN NOT EXISTS (SELECT 1 FROM follow f WHERE f.item_id = NEW.item_id AND f.open = 1)
BEGIN SELECT RAISE(ABORT, 'needs open follow'); END;
";
    let g1 = dir.join("g1.sql");
    let g2 = dir.join("g2.sql");
    std::fs::write(&g1, g1_sql).unwrap();
    std::fs::write(&g2, g2_sql).unwrap();

    // Default `elinvar diff g1.sql g2.sql` (starts from any state, 2 steps) MUST catch `tightened`!
    let (c_def, out_def) = elinvar(&["diff", g1.to_str().unwrap(), g2.to_str().unwrap(), "--json"]);
    assert_eq!(
        c_def, 1,
        "B49 default diff must detect tightened: {out_def}"
    );
    let v_def: Value = serde_json::from_str(&out_def).unwrap();
    assert_eq!(v_def["verdict"], "tightened", "{out_def}");

    // With `--from-empty --steps 2`, `insert_note` cannot be reached from empty in 2 steps:
    // MUST return `unknown` (exit 2) naming `note_fit`, NEVER `equivalent` (exit 0)!
    let (c_unr, out_unr) = elinvar(&[
        "diff",
        g1.to_str().unwrap(),
        g2.to_str().unwrap(),
        "--from-empty",
        "--steps",
        "2",
        "--scope",
        "2",
        "--json",
    ]);
    assert_eq!(
        c_unr, 2,
        "B49 unreached changed trigger must exit 2 (unknown), never 0: {out_unr}"
    );
    let v_unr: Value = serde_json::from_str(&out_unr).unwrap();
    assert_eq!(v_unr["verdict"], "unknown", "{out_unr}");
    let unreached = v_unr["unreached_rules"]
        .as_array()
        .expect("unreached_rules array");
    assert!(
        unreached
            .iter()
            .any(|u| u.as_str().unwrap_or("").contains("note_fit")),
        "expected unreached rule `note_fit`: {out_unr}"
    );

    // Identical temporal schemas report the searched step count in the verdict text.
    let (c_eq, out_eq) = elinvar(&["diff", g1.to_str().unwrap(), g1.to_str().unwrap()]);
    assert_eq!(c_eq, 0, "identical schemas must be equivalent: {out_eq}");
    assert!(
        out_eq.contains("2 steps"),
        "B49 equivalent verdict must report searched step count:\n{out_eq}"
    );

    // 2. B49 long-trigger auto-slice regression: a trigger longer than 160 chars
    //    rewritten past byte 180 MUST NOT be dropped from the auto-slice!
    let long_base = "\
CREATE TABLE alpha (id INTEGER PRIMARY KEY);
CREATE TABLE notes (
  id INTEGER PRIMARY KEY,
  a_flag INTEGER NOT NULL CHECK (a_flag IN (0, 1)),
  b_flag INTEGER NOT NULL CHECK (b_flag IN (0, 1)),
  c_flag INTEGER NOT NULL CHECK (c_flag IN (0, 1)),
  d_flag INTEGER NOT NULL CHECK (d_flag IN (0, 1)),
  e_flag INTEGER NOT NULL CHECK (e_flag IN (0, 1)),
  f_flag INTEGER NOT NULL CHECK (f_flag IN (0, 1))
);
";
    let long_old = format!(
        "{long_base}\
         CREATE TRIGGER long_notes_guard_with_a_very_descriptive_name BEFORE INSERT ON notes\n\
         WHEN NEW.a_flag = 1 AND NEW.b_flag = 1 AND NEW.c_flag = 1 AND NEW.d_flag = 1 AND NEW.e_flag = 1 AND NEW.f_flag = 1\n\
         BEGIN SELECT RAISE(ABORT, 'blocked'); END;\n"
    );
    let long_new = format!(
        "{long_base}\
         CREATE TRIGGER long_notes_guard_with_a_very_descriptive_name BEFORE INSERT ON notes\n\
         WHEN NEW.a_flag = 1 AND NEW.b_flag = 1 AND NEW.c_flag = 1 AND NEW.d_flag = 1 AND NEW.e_flag = 1 AND (NEW.f_flag = 1 OR NEW.f_flag = 0)\n\
         BEGIN SELECT RAISE(ABORT, 'blocked'); END;\n"
    );
    let lo = dir.join("long_old.sql");
    let ln = dir.join("long_new.sql");
    std::fs::write(&lo, &long_old).unwrap();
    std::fs::write(&ln, &long_new).unwrap();
    let (c_long, out_long) = elinvar(&[
        "diff",
        lo.to_str().unwrap(),
        ln.to_str().unwrap(),
        "--scope",
        "2",
        "--json",
    ]);
    assert_eq!(
        c_long, 1,
        "B49 long trigger rewritten past byte 160 must be detected as tightened: {out_long}"
    );
    let v_long: Value = serde_json::from_str(&out_long).unwrap();
    assert_eq!(v_long["verdict"], "tightened", "{out_long}");
    assert!(
        v_long["sliced_tables"]
            .as_array()
            .is_some_and(|ts| ts.iter().any(|t| t == "notes")),
        "auto-slice must include `notes`: {out_long}"
    );

    // 3. B50: `old.sql` orders `follow.since` and `sent.at` separately; `new.sql`
    //    adds a trigger comparing `f.since <= s.at` (merging the two ordered sigs).
    //    Must NOT fail with `model.diff_mismatch`!
    let b50_old = "\
CREATE TABLE follow (id INTEGER PRIMARY KEY, since INTEGER NOT NULL, until INTEGER NOT NULL, CHECK (until >= since));
CREATE TABLE sent (id INTEGER PRIMARY KEY, follow_id INTEGER NOT NULL REFERENCES follow(id), at INTEGER NOT NULL, ack_at INTEGER NOT NULL, CHECK (ack_at >= at));
";
    let b50_new = "\
CREATE TABLE follow (id INTEGER PRIMARY KEY, since INTEGER NOT NULL, until INTEGER NOT NULL, CHECK (until >= since));
CREATE TABLE sent (id INTEGER PRIMARY KEY, follow_id INTEGER NOT NULL REFERENCES follow(id), at INTEGER NOT NULL, ack_at INTEGER NOT NULL, CHECK (ack_at >= at));
CREATE TRIGGER sent_after_follow BEFORE INSERT ON sent
WHEN EXISTS (SELECT 1 FROM follow f WHERE f.id = NEW.follow_id AND NEW.at < f.since)
BEGIN SELECT RAISE(ABORT, 'sent before follow'); END;
";
    let bo = dir.join("b50_old.sql");
    let bn = dir.join("b50_new.sql");
    std::fs::write(&bo, b50_old).unwrap();
    std::fs::write(&bn, b50_new).unwrap();
    let (c_b50, out_b50) = elinvar(&[
        "diff",
        bo.to_str().unwrap(),
        bn.to_str().unwrap(),
        "--scope",
        "2",
        "--json",
    ]);
    assert_eq!(
        c_b50, 1,
        "B50 diff merging two ordered time columns must detect tightened without diff_mismatch: {out_b50}"
    );
    let v_b50: Value = serde_json::from_str(&out_b50).unwrap();
    assert_eq!(v_b50["verdict"], "tightened", "{out_b50}");

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn sql_check_run_and_diff_use_schema_bitwidth_b53() {
    let dir = std::env::temp_dir().join(format!(
        "elinvar_b53_{}_{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&dir).unwrap();

    // Exact B53 repro: CHECK (age BETWEEN 13 AND 18) needs 6-bit Int (-32..31).
    let schema = dir.join("ages.sql");
    std::fs::write(
        &schema,
        "CREATE TABLE ages (\n\
           id INTEGER PRIMARY KEY,\n\
           age INTEGER NOT NULL CHECK (age BETWEEN 13 AND 18)\n\
         );\n",
    )
    .unwrap();
    let promises = dir.join("promises.als");
    std::fs::write(
        &promises,
        "assert AgeAtLeast13 {\n\
           all a: ages | int[a.age] >= 13 and int[a.age] <= 18\n\
         }\n\
         check AgeAtLeast13 for 2\n",
    )
    .unwrap();

    // `check schema.sql --with promises.als` MUST use 6-bit Int (Int = 64) with zero `als.int_wrap` warnings!
    let (cc, c_out) = elinvar(&[
        "check",
        schema.to_str().unwrap(),
        "--with",
        promises.to_str().unwrap(),
        "--json",
    ]);
    assert_eq!(cc, 0, "B53 check failed: {c_out}");
    let cv: Value = serde_json::from_str(&c_out).unwrap();
    assert_eq!(cv["verdict"], "holds", "{c_out}");
    assert_eq!(cv["scope"]["Int"], 64, "B53 must use 6-bit Int: {c_out}");
    assert!(
        cv["warnings"]
            .as_array()
            .is_none_or(|ws| ws.iter().all(|w| w["code"] != "als.int_wrap")),
        "B53 must not emit als.int_wrap when schema bitwidth fits: {c_out}"
    );

    // `run schema.sql` with a sidecar run omitting `Int` also uses 6-bit Int.
    let run_sidecar = dir.join("run.als");
    std::fs::write(&run_sidecar, "run SomeAge { some ages } for 2\n").unwrap();
    let (rc, r_out) = elinvar(&[
        "run",
        schema.to_str().unwrap(),
        "--with",
        run_sidecar.to_str().unwrap(),
        "--json",
    ]);
    assert_eq!(rc, 0, "B53 run failed: {r_out}");
    let rv: Value = serde_json::from_str(&r_out).unwrap();
    assert_eq!(rv["verdict"], "found", "{r_out}");
    assert_eq!(
        rv["scope"]["Int"], 64,
        "B53 run must use 6-bit Int: {r_out}"
    );

    // `diff` tightening `BETWEEN 13 AND 18` to `BETWEEN 14 AND 18` works cleanly with 6-bit Int.
    let schema2 = dir.join("ages2.sql");
    std::fs::write(
        &schema2,
        "CREATE TABLE ages (\n\
           id INTEGER PRIMARY KEY,\n\
           age INTEGER NOT NULL CHECK (age BETWEEN 14 AND 18)\n\
         );\n",
    )
    .unwrap();
    let (dc, d_out) = elinvar(&[
        "diff",
        schema.to_str().unwrap(),
        schema2.to_str().unwrap(),
        "--scope",
        "2",
        "--json",
    ]);
    assert_eq!(dc, 1, "B53 diff failed: {d_out}");
    let dv: Value = serde_json::from_str(&d_out).unwrap();
    assert_eq!(dv["verdict"], "tightened", "{d_out}");
    assert_eq!(dv["only_in_old"]["scope"]["Int"], 64, "{d_out}");

    let _ = std::fs::remove_dir_all(&dir);
}

/// SQL.md section 8.2 and AGENTS.md law 17: a `--timeout` that does not run
/// out changes nothing, so the scripts, the rows solved for the checks, and
/// the answer are those of the same run without it.
#[test]
fn fuzz_with_time_to_spare_matches_fuzz_without_a_timeout() {
    let dir = std::env::temp_dir().join(format!("elinvar_fuzz_time_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let schema = dir.join("s.sql");
    std::fs::write(
        &schema,
        "CREATE TABLE account (
           id INTEGER PRIMARY KEY,
           role TEXT NOT NULL CHECK (role IN ('admin', 'member', 'guest')),
           quota INTEGER NOT NULL CHECK (quota >= 0),
           CHECK (role <> 'guest' OR quota = 0)
         );
         CREATE TABLE note (
           id INTEGER PRIMARY KEY,
           account_id INTEGER NOT NULL REFERENCES account(id) ON DELETE CASCADE,
           size INTEGER NOT NULL CHECK (size BETWEEN 1 AND 9)
         );
",
    )
    .unwrap();
    let run = |timeout: Option<&str>| {
        let mut args = vec![
            "fuzz",
            schema.to_str().unwrap(),
            "--against",
            "sqlite3",
            "--scripts",
            "12",
            "--seed",
            "7",
            "--json",
        ];
        if let Some(t) = timeout {
            args.extend(["--timeout", t]);
        }
        elinvar(&args)
    };
    let (c1, without) = run(None);
    let (c2, with) = run(Some("10m"));
    assert_eq!(c1, 0, "{without}");
    assert_eq!((c2, with), (c1, without));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn fuzz_column_date_shift_is_fast_and_respects_timeout_b54() {
    let dir = std::env::temp_dir().join(format!(
        "elinvar_b54_{}_{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&dir).unwrap();

    // Exact B54 repro: column shift `'+' || p.age || ' years'` in a date guard.
    let schema = dir.join("n30a.sql");
    std::fs::write(
        &schema,
        "CREATE TABLE person (\n\
           id INTEGER PRIMARY KEY,\n\
           born TEXT NOT NULL,\n\
           age INTEGER NOT NULL CHECK (age BETWEEN 13 AND 18)\n\
         );\n\
         CREATE TABLE visit (\n\
           id INTEGER PRIMARY KEY,\n\
           person_id INTEGER NOT NULL REFERENCES person(id),\n\
           at INTEGER NOT NULL\n\
         );\n\
         CREATE TRIGGER visit_age BEFORE INSERT ON visit\n\
         WHEN EXISTS (\n\
           SELECT 1 FROM person p\n\
           WHERE p.id = NEW.person_id\n\
             AND strftime('%Y-%m', NEW.at, 'unixepoch') <= strftime('%Y-%m', p.born || '-01', '+' || p.age || ' years')\n\
         )\n\
         BEGIN SELECT RAISE(ABORT, 'too young'); END;\n",
    )
    .unwrap();

    // 1. 25 scripts x 8 statements (200 statements) must agree and finish in seconds, not minutes!
    let t0 = std::time::Instant::now();
    let (c1, out1) = elinvar(&[
        "fuzz",
        schema.to_str().unwrap(),
        "--against",
        "sqlite3",
        "--scripts",
        "25",
        "--length",
        "8",
        "--seed",
        "1",
        "--json",
    ]);
    let elapsed = t0.elapsed();
    assert_eq!(c1, 0, "B54 fuzz must agree: {out1}");
    // B54 took minutes; this run takes about 2 s on macOS. Fuzz starts
    // `sqlite3` once per statement, and on the Windows CI runner those 200
    // starts alone took 17 to 22 s, so Windows gets a wider bound that still
    // catches minutes. Decided by the user on 2026-12-03.
    let bound = if cfg!(windows) { 60 } else { 15 };
    assert!(
        elapsed < std::time::Duration::from_secs(bound),
        "B54 column-shift fuzz was too slow: {elapsed:?}\n{out1}"
    );
    let v1: Value = serde_json::from_str(&out1).unwrap();
    assert_eq!(v1["verdict"], "agreed", "{out1}");
    assert_eq!(v1["scripts_run"], 25, "{out1}");

    // 2. Tight `--timeout 300ms` on 500 scripts stops promptly with exit 2 (`unknown`).
    let t1 = std::time::Instant::now();
    let (c2, out2) = elinvar(&[
        "fuzz",
        schema.to_str().unwrap(),
        "--against",
        "sqlite3",
        "--scripts",
        "500",
        "--length",
        "8",
        "--timeout",
        "300ms",
        "--json",
    ]);
    let elapsed2 = t1.elapsed();
    assert_eq!(c2, 2, "B54 timeout must return exit 2 (unknown): {out2}");
    assert!(
        elapsed2 < std::time::Duration::from_secs(5),
        "B54 overran --timeout 300ms: {elapsed2:?}"
    );
    let v2: Value = serde_json::from_str(&out2).unwrap();
    assert_eq!(v2["verdict"], "unknown", "{out2}");

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn fuzz_fk_dependency_order_and_require_coverage_b52() {
    // B52: `fuzz` builds scripts in FK dependency order with CHECK-valid setup
    // rows so deep FK chains (`people -> accounts -> followers/consents/takes`)
    // actually receive rows and fire every read rule, and `--require-coverage`
    // exits 2 when any table gets 0 rows or any read rule never fires.
    if std::process::Command::new("sqlite3")
        .arg("--version")
        .output()
        .is_err()
    {
        return;
    }
    let dir = std::env::temp_dir().join(format!(
        "elinvar_b52_{}_{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    let schema = dir.join("schema.sql");
    std::fs::write(
        &schema,
        "CREATE TABLE people (\n\
           id INTEGER PRIMARY KEY,\n\
           age INTEGER NOT NULL CHECK (age BETWEEN 13 AND 18)\n\
         );\n\
         CREATE TABLE accounts (\n\
           id INTEGER PRIMARY KEY,\n\
           person_id INTEGER NOT NULL REFERENCES people(id),\n\
           status TEXT NOT NULL CHECK (status IN ('active', 'closed'))\n\
         );\n\
         CREATE TABLE followers (\n\
           id INTEGER PRIMARY KEY,\n\
           follower_id INTEGER NOT NULL REFERENCES accounts(id),\n\
           followee_id INTEGER NOT NULL REFERENCES accounts(id),\n\
           CHECK (follower_id != followee_id)\n\
         );\n\
         CREATE TABLE consents (\n\
           id INTEGER PRIMARY KEY,\n\
           account_id INTEGER NOT NULL REFERENCES accounts(id),\n\
           asked_at INTEGER NOT NULL,\n\
           remove_after INTEGER NOT NULL,\n\
           CHECK (remove_after >= asked_at)\n\
         );\n\
         CREATE TABLE takes (\n\
           id INTEGER PRIMARY KEY,\n\
           account_id INTEGER NOT NULL REFERENCES accounts(id),\n\
           state TEXT NOT NULL CHECK (state IN ('draft', 'published'))\n\
         );\n\
         CREATE TRIGGER no_publish_closed BEFORE INSERT ON takes\n\
         WHEN NEW.state = 'published' AND EXISTS (\n\
           SELECT 1 FROM accounts a WHERE a.id = NEW.account_id AND a.status = 'closed'\n\
         )\n\
         BEGIN SELECT RAISE(ABORT, 'account closed'); END;\n\
         CREATE TRIGGER no_unpublish BEFORE UPDATE ON takes\n\
         WHEN OLD.state = 'published' AND NEW.state = 'draft'\n\
         BEGIN SELECT RAISE(ABORT, 'cannot unpublish'); END;\n\
         CREATE TRIGGER no_delete_published BEFORE DELETE ON takes\n\
         WHEN OLD.state = 'published'\n\
         BEGIN SELECT RAISE(ABORT, 'cannot delete published'); END;\n",
    )
    .unwrap();

    // 1. Full schema with `--require-coverage`: every table gets rows and every read rule fires!
    let (c1, out1) = elinvar(&[
        "fuzz",
        schema.to_str().unwrap(),
        "--against",
        "sqlite3",
        "--scripts",
        "40",
        "--length",
        "12",
        "--seed",
        "1",
        "--require-coverage",
        "--json",
    ]);
    assert_eq!(
        c1, 0,
        "B52 full-schema fuzz must agree and meet coverage: {out1}"
    );
    let v1: Value = serde_json::from_str(&out1).unwrap();
    assert_eq!(v1["verdict"], "agreed", "{out1}");
    for tbl in ["people", "accounts", "followers", "consents", "takes"] {
        let count = v1["rows_inserted"][tbl].as_u64().unwrap_or(0);
        assert!(
            count > 0,
            "B52 expected rows inserted into `{tbl}`, got 0:\n{out1}"
        );
    }
    assert_eq!(
        v1["rules_never_fired"].as_array().map(Vec::len),
        Some(0),
        "B52 expected every read rule to fire:\n{out1}"
    );

    // 2. Sliced `--tables takes --require-coverage`: reaches `takes` cleanly.
    let (c2, out2) = elinvar(&[
        "fuzz",
        schema.to_str().unwrap(),
        "--tables",
        "takes",
        "--against",
        "sqlite3",
        "--scripts",
        "25",
        "--length",
        "10",
        "--seed",
        "1",
        "--require-coverage",
        "--json",
    ]);
    assert_eq!(
        c2, 0,
        "B52 sliced fuzz must agree and meet coverage: {out2}"
    );
    let v2: Value = serde_json::from_str(&out2).unwrap();
    assert!(
        v2["rows_inserted"]["takes"].as_u64().unwrap_or(0) > 0,
        "B52 expected rows inserted into `takes`:\n{out2}"
    );

    // 3. Too-short run with `--require-coverage` exits 2 (`unknown`) with coverage note.
    let (c3, out3) = elinvar(&[
        "fuzz",
        schema.to_str().unwrap(),
        "--against",
        "sqlite3",
        "--scripts",
        "1",
        "--length",
        "2",
        "--seed",
        "1",
        "--require-coverage",
        "--json",
    ]);
    assert_eq!(c3, 2, "B52 incomplete coverage must exit 2: {out3}");
    let v3: Value = serde_json::from_str(&out3).unwrap();
    assert_eq!(v3["verdict"], "unknown", "{out3}");
    assert!(
        v3["note"]
            .as_str()
            .unwrap_or("")
            .contains("coverage requirement not met"),
        "expected coverage note:\n{out3}"
    );

    // 4. `--require-coverage` rejected on non-fuzz verb.
    let (c4, out4) = elinvar(&["check", schema.to_str().unwrap(), "--require-coverage"]);
    assert_eq!(
        c4, 3,
        "expected error exit 3 on check --require-coverage: {out4}"
    );

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn large_schema_diff_and_discover_speed_w25() {
    // W25: On a realistic multi-table schema (14 tables, 16 triggers, 6-bit Int
    // `age BETWEEN 13 AND 18`, and `SqlDateFn` column date shifts), schema `diff`
    // (both a rewritten trigger and a `--migration` DELETE trigger on a hub table)
    // and `discover` on two tables must answer accurately and quickly.
    let dir = std::env::temp_dir().join(format!(
        "elinvar_w25_{}_{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&dir).unwrap();

    let base_schema = "\
CREATE TABLE people (
  id INTEGER PRIMARY KEY,
  born TEXT NOT NULL,
  age INTEGER NOT NULL CHECK (age BETWEEN 13 AND 18)
);
CREATE TABLE accounts (
  id INTEGER PRIMARY KEY,
  person_id INTEGER NOT NULL REFERENCES people(id),
  status TEXT NOT NULL CHECK (status IN ('active', 'closed')),
  created_at INTEGER NOT NULL
);
CREATE TABLE consents (
  id INTEGER PRIMARY KEY,
  person_id INTEGER NOT NULL REFERENCES people(id),
  account_id INTEGER NOT NULL REFERENCES accounts(id),
  granted_at INTEGER NOT NULL,
  revoked_at INTEGER,
  CHECK (revoked_at IS NULL OR revoked_at >= granted_at)
);
CREATE TABLE followers (
  id INTEGER PRIMARY KEY,
  follower_id INTEGER NOT NULL REFERENCES accounts(id),
  followee_id INTEGER NOT NULL REFERENCES accounts(id),
  since_at INTEGER NOT NULL,
  CHECK (follower_id != followee_id)
);
CREATE TABLE takes (
  id INTEGER PRIMARY KEY,
  account_id INTEGER NOT NULL REFERENCES accounts(id),
  state TEXT NOT NULL CHECK (state IN ('draft', 'published')),
  created_at INTEGER NOT NULL
);
CREATE TABLE notes (
  id INTEGER PRIMARY KEY,
  author_id INTEGER NOT NULL REFERENCES accounts(id),
  recipient_id INTEGER NOT NULL REFERENCES accounts(id),
  sent_at INTEGER NOT NULL,
  body_kind TEXT NOT NULL CHECK (body_kind IN ('text', 'voice'))
);
CREATE TABLE blocks (
  id INTEGER PRIMARY KEY,
  blocker_id INTEGER NOT NULL REFERENCES accounts(id),
  blocked_id INTEGER NOT NULL REFERENCES accounts(id),
  CHECK (blocker_id != blocked_id)
);
CREATE TABLE flags (
  id INTEGER PRIMARY KEY,
  account_id INTEGER NOT NULL REFERENCES accounts(id),
  reason TEXT NOT NULL CHECK (reason IN ('spam', 'abuse'))
);
CREATE TABLE mutes (
  id INTEGER PRIMARY KEY,
  muter_id INTEGER NOT NULL REFERENCES accounts(id),
  muted_id INTEGER NOT NULL REFERENCES accounts(id),
  CHECK (muter_id != muted_id)
);
CREATE TABLE reactions (
  id INTEGER PRIMARY KEY,
  take_id INTEGER NOT NULL REFERENCES takes(id),
  account_id INTEGER NOT NULL REFERENCES accounts(id),
  kind TEXT NOT NULL CHECK (kind IN ('like', 'reply'))
);
CREATE TABLE bookmarks (
  id INTEGER PRIMARY KEY,
  account_id INTEGER NOT NULL REFERENCES accounts(id),
  take_id INTEGER NOT NULL REFERENCES takes(id)
);
CREATE TABLE sessions (
  id INTEGER PRIMARY KEY,
  account_id INTEGER NOT NULL REFERENCES accounts(id),
  started_at INTEGER NOT NULL,
  ended_at INTEGER,
  CHECK (ended_at IS NULL OR ended_at >= started_at)
);
CREATE TABLE invites (
  id INTEGER PRIMARY KEY,
  sender_id INTEGER NOT NULL REFERENCES accounts(id),
  code TEXT NOT NULL UNIQUE
);
CREATE TABLE audit_log (
  id INTEGER PRIMARY KEY,
  account_id INTEGER NOT NULL REFERENCES accounts(id),
  at INTEGER NOT NULL
);

CREATE TRIGGER consent_age BEFORE INSERT ON consents
WHEN EXISTS (
  SELECT 1 FROM people p
  WHERE p.id = NEW.person_id
    AND strftime('%Y-%m', NEW.granted_at, 'unixepoch') <= strftime('%Y-%m', p.born || '-01', '+' || p.age || ' years')
)
BEGIN SELECT RAISE(ABORT, 'too young'); END;

CREATE TRIGGER no_delete_people BEFORE DELETE ON people
BEGIN SELECT RAISE(ABORT, 'immutable people'); END;

CREATE TRIGGER no_delete_audit BEFORE DELETE ON audit_log
BEGIN SELECT RAISE(ABORT, 'append only audit'); END;

CREATE TRIGGER no_unrevoke_consent BEFORE UPDATE ON consents
WHEN OLD.revoked_at IS NOT NULL AND NEW.revoked_at IS NULL
BEGIN SELECT RAISE(ABORT, 'cannot unrevoke'); END;

CREATE TRIGGER no_publish_closed BEFORE INSERT ON takes
WHEN NEW.state = 'published' AND EXISTS (
  SELECT 1 FROM accounts a WHERE a.id = NEW.account_id AND a.status = 'closed'
)
BEGIN SELECT RAISE(ABORT, 'closed account'); END;

CREATE TRIGGER no_unpublish_take BEFORE UPDATE ON takes
WHEN OLD.state = 'published' AND NEW.state = 'draft'
BEGIN SELECT RAISE(ABORT, 'cannot unpublish'); END;

CREATE TRIGGER no_delete_published_take BEFORE DELETE ON takes
WHEN OLD.state = 'published'
BEGIN SELECT RAISE(ABORT, 'cannot delete published'); END;

CREATE TRIGGER no_react_closed BEFORE INSERT ON reactions
WHEN EXISTS (
  SELECT 1 FROM accounts a WHERE a.id = NEW.account_id AND a.status = 'closed'
)
BEGIN SELECT RAISE(ABORT, 'closed account cannot react'); END;

CREATE TRIGGER no_delete_sessions BEFORE DELETE ON sessions
BEGIN SELECT RAISE(ABORT, 'sessions append only'); END;

CREATE TRIGGER no_reopen_session BEFORE UPDATE ON sessions
WHEN OLD.ended_at IS NOT NULL AND NEW.ended_at IS NULL
BEGIN SELECT RAISE(ABORT, 'cannot reopen session'); END;

CREATE TRIGGER no_note_if_blocked BEFORE INSERT ON notes
WHEN EXISTS (
  SELECT 1 FROM blocks b
  WHERE b.blocker_id = NEW.recipient_id AND b.blocked_id = NEW.author_id
)
BEGIN SELECT RAISE(ABORT, 'blocked'); END;
";

    let old_path = dir.join("old.sql");
    let new_path = dir.join("new.sql");
    let mig_path = dir.join("mig.sql");

    // 1. Rewritten trigger on `notes` (tightened: also require active follow before sent_at).
    let old_note_guard = "\
CREATE TRIGGER note_guard BEFORE INSERT ON notes
WHEN NOT EXISTS (
  SELECT 1 FROM followers f
  WHERE f.follower_id = NEW.recipient_id AND f.followee_id = NEW.author_id
)
BEGIN SELECT RAISE(ABORT, 'not following'); END;
";
    let new_note_guard = "\
CREATE TRIGGER note_guard BEFORE INSERT ON notes
WHEN NOT EXISTS (
  SELECT 1 FROM followers f
  WHERE f.follower_id = NEW.recipient_id
    AND f.followee_id = NEW.author_id
    AND f.since_at <= NEW.sent_at
)
BEGIN SELECT RAISE(ABORT, 'not following at time'); END;
";
    std::fs::write(&old_path, format!("{base_schema}\n{old_note_guard}")).unwrap();
    std::fs::write(&new_path, format!("{base_schema}\n{new_note_guard}")).unwrap();

    let t0 = std::time::Instant::now();
    let (c1, out1) = elinvar(&[
        "diff",
        old_path.to_str().unwrap(),
        new_path.to_str().unwrap(),
        "--json",
    ]);
    let d1 = t0.elapsed();
    assert_eq!(
        c1, 1,
        "W25 note-guard diff must find tightened (exit 1): {out1}"
    );
    let v1: Value = serde_json::from_str(&out1).unwrap();
    assert_eq!(v1["verdict"], "tightened", "{out1}");
    assert!(
        d1 < std::time::Duration::from_secs(30),
        "W25 note-guard diff took too long ({d1:?}):\n{out1}"
    );

    // 2. `--migration` adding a `BEFORE DELETE ON accounts` guard (hub table with 10 referencing tables!).
    std::fs::write(
        &mig_path,
        "CREATE TRIGGER guard_delete_active_account BEFORE DELETE ON accounts\n\
         WHEN OLD.status = 'active'\n\
         BEGIN SELECT RAISE(ABORT, 'cannot delete active account'); END;\n",
    )
    .unwrap();
    let t1 = std::time::Instant::now();
    let (c2, out2) = elinvar(&[
        "diff",
        old_path.to_str().unwrap(),
        "--migration",
        mig_path.to_str().unwrap(),
        "--json",
    ]);
    let d2 = t1.elapsed();
    assert_eq!(
        c2, 1,
        "W25 migration DELETE guard on hub table must find tightened (exit 1): {out2}"
    );
    let v2: Value = serde_json::from_str(&out2).unwrap();
    assert_eq!(v2["verdict"], "tightened", "{out2}");
    assert!(
        d2 < std::time::Duration::from_secs(30),
        "W25 migration DELETE guard diff took too long ({d2:?}):\n{out2}"
    );

    // 3. `discover` on two tables (`takes,sessions`) inside the 14-table + SqlDateFn + 6-bit Int schema.
    let t2 = std::time::Instant::now();
    let (c3, out3) = elinvar(&[
        "discover",
        old_path.to_str().unwrap(),
        "--tables",
        "takes,sessions",
        "--json",
    ]);
    let d3 = t2.elapsed();
    assert_eq!(c3, 0, "W25 discover must succeed: {out3}");
    let v3: Value = serde_json::from_str(&out3).unwrap();
    assert!(
        v3["invariants"].as_array().is_some_and(|a| a.len() >= 2),
        "W25 discover should prove invariants on takes/sessions:\n{out3}"
    );
    assert!(
        d3 < std::time::Duration::from_secs(30),
        "W25 discover on 2 tables took too long ({d3:?}):\n{out3}"
    );

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn sql_text_checks_glob_length_lower_upper_trim_w26() {
    // W26: `GLOB`, `length`, `lower`, `upper`, and `trim` CHECK constraints
    // are read as allowed-subset constraints in `import --strict`, `check`,
    // and `diff`, and evaluated directly on concrete strings in `accepts`,
    // `audit`, and `fuzz` (matching SQLite).
    let dir = std::env::temp_dir().join(format!(
        "elinvar_w26_{}_{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&dir).unwrap();

    let schema = dir.join("users.sql");
    std::fs::write(
        &schema,
        "CREATE TABLE users (\n\
           id INTEGER PRIMARY KEY,\n\
           country TEXT NOT NULL CHECK (country GLOB '[A-Z][A-Z]'),\n\
           code TEXT NOT NULL CHECK (length(code) = 32 AND code = lower(code)),\n\
           tag TEXT NOT NULL CHECK (tag = upper(tag)),\n\
           name TEXT NOT NULL CHECK (name = trim(name) AND length(trim(name)) BETWEEN 1 AND 20)\n\
         );\n",
    )
    .unwrap();

    // 1. `import --strict` reads EVERY rule with 0 skipped!
    let (c_imp, out_imp) = elinvar(&["import", schema.to_str().unwrap(), "--strict", "--json"]);
    assert_eq!(
        c_imp, 0,
        "W26 import --strict must succeed with 0 skipped: {out_imp}"
    );
    let v_imp: Value = serde_json::from_str(&out_imp).unwrap();
    assert_eq!(
        v_imp["skipped"].as_array().map(Vec::len),
        Some(0),
        "{out_imp}"
    );

    // 2. `diff` detects adding a GLOB check as `tightened` and changing length 32 -> 16 as `diverged`.
    let no_glob = dir.join("no_glob.sql");
    let len16 = dir.join("len16.sql");
    std::fs::write(
        &no_glob,
        "CREATE TABLE users (\n\
           id INTEGER PRIMARY KEY,\n\
           country TEXT NOT NULL,\n\
           code TEXT NOT NULL CHECK (length(code) = 32 AND code = lower(code)),\n\
           tag TEXT NOT NULL CHECK (tag = upper(tag)),\n\
           name TEXT NOT NULL CHECK (name = trim(name) AND length(trim(name)) BETWEEN 1 AND 20)\n\
         );\n",
    )
    .unwrap();
    std::fs::write(
        &len16,
        "CREATE TABLE users (\n\
           id INTEGER PRIMARY KEY,\n\
           country TEXT NOT NULL CHECK (country GLOB '[A-Z][A-Z]'),\n\
           code TEXT NOT NULL CHECK (length(code) = 16 AND code = lower(code)),\n\
           tag TEXT NOT NULL CHECK (tag = upper(tag)),\n\
           name TEXT NOT NULL CHECK (name = trim(name) AND length(trim(name)) BETWEEN 1 AND 20)\n\
         );\n",
    )
    .unwrap();
    let (cd1, od1) = elinvar(&[
        "diff",
        no_glob.to_str().unwrap(),
        schema.to_str().unwrap(),
        "--json",
    ]);
    assert_eq!(cd1, 1, "W26 adding GLOB should be tightened: {od1}");
    assert_eq!(
        serde_json::from_str::<Value>(&od1).unwrap()["verdict"],
        "tightened"
    );

    let (cd2, od2) = elinvar(&[
        "diff",
        schema.to_str().unwrap(),
        len16.to_str().unwrap(),
        "--json",
    ]);
    assert_eq!(
        cd2, 1,
        "W26 changing length 32 -> 16 should be diverged: {od2}"
    );
    assert_eq!(
        serde_json::from_str::<Value>(&od2).unwrap()["verdict"],
        "diverged"
    );

    // 3. `accepts` evaluates concrete strings accurately (valid allowed, every bad shape refused).
    let good_code = "a".repeat(32);
    let upper_code = "A".repeat(32);
    let ok_script = dir.join("ok.sql");
    std::fs::write(
        &ok_script,
        format!(
            "INSERT INTO users (id, country, code, tag, name) VALUES (1, 'US', '{good_code}', 'VIP', 'Alice');\n"
        ),
    )
    .unwrap();
    let (ca_ok, oa_ok) = elinvar(&[
        "accepts",
        schema.to_str().unwrap(),
        ok_script.to_str().unwrap(),
    ]);
    assert_eq!(ca_ok, 0, "W26 valid row must be accepted: {oa_ok}");

    let bad_cases = [
        ("bad_glob", format!("INSERT INTO users (id, country, code, tag, name) VALUES (1, 'us', '{good_code}', 'VIP', 'Alice');\n")),
        ("bad_len", "INSERT INTO users (id, country, code, tag, name) VALUES (1, 'US', 'short', 'VIP', 'Alice');\n".to_string()),
        ("bad_lower", format!("INSERT INTO users (id, country, code, tag, name) VALUES (1, 'US', '{upper_code}', 'VIP', 'Alice');\n")),
        ("bad_upper", format!("INSERT INTO users (id, country, code, tag, name) VALUES (1, 'US', '{good_code}', 'vip', 'Alice');\n")),
        ("bad_trim", format!("INSERT INTO users (id, country, code, tag, name) VALUES (1, 'US', '{good_code}', 'VIP', ' Alice ');\n")),
        ("bad_empty", format!("INSERT INTO users (id, country, code, tag, name) VALUES (1, 'US', '{good_code}', 'VIP', '');\n")),
    ];
    for (label, sql) in bad_cases {
        let p = dir.join(format!("{label}.sql"));
        std::fs::write(&p, sql).unwrap();
        let (c, out) = elinvar(&["accepts", schema.to_str().unwrap(), p.to_str().unwrap()]);
        assert_eq!(c, 1, "W26 {label} must be refused by accepts: {out}");
    }

    // 4. `audit` flags violating concrete rows in a dump.
    let dump = dir.join("dump.sql");
    std::fs::write(
        &dump,
        format!(
            "INSERT INTO users (id, country, code, tag, name) VALUES (1, 'US', '{good_code}', 'VIP', 'Alice');\n\
             INSERT INTO users (id, country, code, tag, name) VALUES (2, 'bad', '{good_code}', 'VIP', 'Bob');\n"
        ),
    )
    .unwrap();
    let (c_aud, o_aud) = elinvar(&[
        "audit",
        schema.to_str().unwrap(),
        "--data",
        dump.to_str().unwrap(),
        "--json",
    ]);
    assert_eq!(c_aud, 1, "W26 audit must catch bad GLOB row: {o_aud}");

    // 5. `fuzz` against real SQLite agrees 100% and fires `users_checks` with `--require-coverage`.
    if std::process::Command::new("sqlite3")
        .arg("--version")
        .output()
        .is_ok()
    {
        let (cf, of) = elinvar(&[
            "fuzz",
            schema.to_str().unwrap(),
            "--against",
            "sqlite3",
            "--scripts",
            "15",
            "--length",
            "8",
            "--seed",
            "1",
            "--require-coverage",
            "--json",
        ]);
        assert_eq!(
            cf, 0,
            "W26 fuzz against sqlite3 must agree and cover users_checks: {of}"
        );
        let vf: Value = serde_json::from_str(&of).unwrap();
        assert_eq!(vf["verdict"], "agreed", "{of}");
        assert_eq!(vf["unread_rules"], 0, "{of}");
        assert!(
            vf["rows_inserted"]["users"].as_u64().unwrap_or(0) > 0,
            "{of}"
        );
    }

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn sql_views_in_triggers_queries_and_views_b55() {
    let dir = std::env::temp_dir().join(format!("elinvar_b55_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();

    // Exact B55 repro plus view-over-view, parameterized named query over a
    // view, and a UNION view referenced by both a trigger and a named query.
    let schema_sql = "\
        CREATE TABLE item (id INTEGER PRIMARY KEY);\n\
        CREATE TABLE person (id INTEGER PRIMARY KEY);\n\
        CREATE TABLE sent (\n\
          id INTEGER PRIMARY KEY,\n\
          item_id INTEGER NOT NULL REFERENCES item(id),\n\
          who INTEGER NOT NULL REFERENCES person(id),\n\
          ended TEXT\n\
        );\n\
        CREATE TABLE direct_grant (\n\
          id INTEGER PRIMARY KEY,\n\
          item_id INTEGER NOT NULL REFERENCES item(id),\n\
          who INTEGER NOT NULL REFERENCES person(id)\n\
        );\n\
        CREATE TABLE note (\n\
          id INTEGER PRIMARY KEY,\n\
          item_id INTEGER NOT NULL REFERENCES item(id),\n\
          who INTEGER NOT NULL REFERENCES person(id)\n\
        );\n\
        CREATE VIEW open_sent AS\n\
          SELECT s.item_id AS item_id, s.who AS who FROM sent s WHERE s.ended IS NULL;\n\
        CREATE VIEW open_sent_copy AS\n\
          SELECT * FROM open_sent;\n\
        CREATE VIEW can_hear AS\n\
          SELECT o.item_id AS item_id, o.who AS who FROM open_sent o\n\
          UNION\n\
          SELECT g.item_id AS item_id, g.who AS who FROM direct_grant g;\n\
        -- name: who_sees\n\
        SELECT c.item_id FROM can_hear c WHERE c.who = :who;\n\
        CREATE TRIGGER note_fit BEFORE INSERT ON note\n\
        WHEN NOT EXISTS (SELECT 1 FROM open_sent o WHERE o.item_id = NEW.item_id AND o.who = NEW.who)\n\
        BEGIN SELECT RAISE(ABORT, 'not sent to them'); END;\n";

    let schema = dir.join("schema.sql");
    std::fs::write(&schema, schema_sql).unwrap();

    // 1. `import --temporal --strict` reads every trigger, view, and named query cleanly (0 skipped).
    let (ci, oi) = elinvar(&["import", schema.to_str().unwrap(), "--temporal", "--strict"]);
    assert_eq!(ci, 0, "B55 import --temporal --strict must succeed: {oi}");
    assert!(oi.contains("fun open_sent"), "{oi}");
    assert!(oi.contains("fun open_sent_copy"), "{oi}");
    assert!(oi.contains("fun can_hear"), "{oi}");
    assert!(oi.contains("fun who_sees"), "{oi}");

    // 2. `--tables note` auto-pulls `sent` through `open_sent` in `note_fit`.
    let (ct, ot) = elinvar(&[
        "import",
        schema.to_str().unwrap(),
        "--temporal",
        "--tables",
        "note",
        "--strict",
    ]);
    assert_eq!(
        ct, 0,
        "B55 --tables note must pull sent via open_sent: {ot}"
    );
    assert!(ot.contains("sig sent_row"), "{ot}");

    // 3. `check` verifies promises over the view, view-over-view, and UNION query.
    let promises = dir.join("promises.als");
    std::fs::write(
        &promises,
        "assert CopyMatches { always (open_sent = open_sent_copy) }\n\
         check CopyMatches for 2\n\
         assert NoteHasOpenSent { always (all n: note | (n.item_id -> n.who) in open_sent) }\n\
         check NoteHasOpenSent for 2\n\
         assert WhoSeesMatchesCanHear {\n\
           always (all i: item_row, p: person_row | (i in who_sees[p]) iff (i -> p in can_hear))\n\
         }\n\
         check WhoSeesMatchesCanHear for 2\n",
    )
    .unwrap();
    let (cc1, oc1) = elinvar(&[
        "check",
        schema.to_str().unwrap(),
        "CopyMatches",
        "--with",
        promises.to_str().unwrap(),
        "--from-any",
        "--scope",
        "2",
        "--json",
    ]);
    assert_eq!(cc1, 0, "B55 CopyMatches must hold: {oc1}");
    let (cc2, oc2) = elinvar(&[
        "check",
        schema.to_str().unwrap(),
        "WhoSeesMatchesCanHear",
        "--with",
        promises.to_str().unwrap(),
        "--from-any",
        "--scope",
        "2",
        "--json",
    ]);
    assert_eq!(cc2, 0, "B55 WhoSeesMatchesCanHear must hold: {oc2}");
    // NoteHasOpenSent fails when `sent` is later updated to ended != NULL, proving the trigger runs!
    // (0: empty -> 1: item -> 2: person -> 3: sent -> 4: note -> 5: update sent.ended = 6 states)
    let (cc3, oc3) = elinvar(&[
        "check",
        schema.to_str().unwrap(),
        "NoteHasOpenSent",
        "--with",
        promises.to_str().unwrap(),
        "--scope",
        "2",
        "--steps",
        "6",
        "--json",
    ]);
    assert_eq!(
        cc3, 1,
        "B55 NoteHasOpenSent should find counterexample after sent.ended update: {oc3}"
    );

    // 4. `accepts` allows a note matching `open_sent` and refuses one without.
    let ok_script = dir.join("ok.sql");
    std::fs::write(
        &ok_script,
        "INSERT INTO item (id) VALUES (1);\n\
         INSERT INTO person (id) VALUES (1);\n\
         INSERT INTO sent (id, item_id, who, ended) VALUES (1, 1, 1, NULL);\n\
         INSERT INTO note (id, item_id, who) VALUES (1, 1, 1);\n",
    )
    .unwrap();
    let (ca1, oa1) = elinvar(&[
        "accepts",
        schema.to_str().unwrap(),
        ok_script.to_str().unwrap(),
    ]);
    assert_eq!(ca1, 0, "B55 valid note must be accepted: {oa1}");

    let bad_script = dir.join("bad.sql");
    std::fs::write(
        &bad_script,
        "INSERT INTO item (id) VALUES (1);\n\
         INSERT INTO person (id) VALUES (1);\n\
         INSERT INTO sent (id, item_id, who, ended) VALUES (1, 1, 1, '2026-01-01');\n\
         INSERT INTO note (id, item_id, who) VALUES (1, 1, 1);\n",
    )
    .unwrap();
    let (ca2, oa2) = elinvar(&[
        "accepts",
        schema.to_str().unwrap(),
        bad_script.to_str().unwrap(),
    ]);
    assert_eq!(ca2, 1, "B55 note for ended sent must be refused: {oa2}");

    // 5. `fuzz` against real SQLite agrees 100% and exercises `note_fit`.
    if std::process::Command::new("sqlite3")
        .arg("--version")
        .output()
        .is_ok()
    {
        let (cf, of) = elinvar(&[
            "fuzz",
            schema.to_str().unwrap(),
            "--against",
            "sqlite3",
            "--scripts",
            "12",
            "--length",
            "8",
            "--seed",
            "1",
            "--json",
        ]);
        assert_eq!(cf, 0, "B55 fuzz against sqlite3 must agree: {of}");
        let vf: Value = serde_json::from_str(&of).unwrap();
        assert_eq!(vf["verdict"], "agreed", "{of}");
        assert_eq!(vf["unread_rules"], 0, "{of}");
    }

    // 6. `diff` detects when changing `CREATE VIEW open_sent` tightens `note_fit`.
    let tighter_sql = "\
        CREATE TABLE item (id INTEGER PRIMARY KEY);\n\
        CREATE TABLE person (id INTEGER PRIMARY KEY);\n\
        CREATE TABLE sent (\n\
          id INTEGER PRIMARY KEY,\n\
          item_id INTEGER NOT NULL REFERENCES item(id),\n\
          who INTEGER NOT NULL REFERENCES person(id),\n\
          ended TEXT,\n\
          active INTEGER NOT NULL\n\
        );\n\
        CREATE TABLE note (\n\
          id INTEGER PRIMARY KEY,\n\
          item_id INTEGER NOT NULL REFERENCES item(id),\n\
          who INTEGER NOT NULL REFERENCES person(id)\n\
        );\n\
        CREATE VIEW open_sent AS\n\
          SELECT s.item_id AS item_id, s.who AS who FROM sent s WHERE s.ended IS NULL AND s.active = 1;\n\
        CREATE TRIGGER note_fit BEFORE INSERT ON note\n\
        WHEN NOT EXISTS (SELECT 1 FROM open_sent o WHERE o.item_id = NEW.item_id AND o.who = NEW.who)\n\
        BEGIN SELECT RAISE(ABORT, 'not sent to them'); END;\n";
    let looser_sql = tighter_sql.replace(
        "WHERE s.ended IS NULL AND s.active = 1",
        "WHERE s.ended IS NULL",
    );
    let old_f = dir.join("old.sql");
    let new_f = dir.join("new.sql");
    std::fs::write(&old_f, looser_sql).unwrap();
    std::fs::write(&new_f, tighter_sql).unwrap();
    let (cd, od) = elinvar(&[
        "diff",
        old_f.to_str().unwrap(),
        new_f.to_str().unwrap(),
        "--scope",
        "2",
        "--steps",
        "2",
        "--json",
    ]);
    assert_eq!(
        cd, 1,
        "B55 diff across view change must exit 1 (changed): {od}"
    );
    let vd: Value = serde_json::from_str(&od).unwrap();
    assert_eq!(
        vd["verdict"], "tightened",
        "B55 editing view must tighten note_fit: {od}"
    );

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn query_equivalence_drops_unread_tables_and_columns_w27() {
    let dir = std::env::temp_dir().join(format!("elinvar_w27_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();

    // 15-table schema with FK chains, `6 Int` (ages 13..18), `strftime`
    // (`SqlDateFn`), and triggers; two queries read only 4 tables (`account`,
    // `follow`, `sent`, `block`) while the other 11 tables are reachable only
    // via unread foreign keys or child references.
    let schema_sql = "\
        CREATE TABLE country (\n\
          id INTEGER PRIMARY KEY,\n\
          code TEXT NOT NULL CHECK (code GLOB '[A-Z][A-Z]'),\n\
          min_age INTEGER NOT NULL CHECK (min_age BETWEEN 13 AND 18)\n\
        );\n\
        CREATE TABLE org (\n\
          id INTEGER PRIMARY KEY,\n\
          country_id INTEGER NOT NULL REFERENCES country(id),\n\
          label TEXT NOT NULL\n\
        );\n\
        CREATE TABLE team (\n\
          id INTEGER PRIMARY KEY,\n\
          org_id INTEGER NOT NULL REFERENCES org(id),\n\
          kind TEXT NOT NULL CHECK (kind IN ('core', 'guest'))\n\
        );\n\
        CREATE TABLE person (\n\
          id INTEGER PRIMARY KEY,\n\
          country_id INTEGER NOT NULL REFERENCES country(id),\n\
          team_id INTEGER NOT NULL REFERENCES team(id),\n\
          age INTEGER NOT NULL CHECK (age BETWEEN 13 AND 18),\n\
          born TEXT NOT NULL\n\
        );\n\
        CREATE TABLE profile (\n\
          id INTEGER PRIMARY KEY,\n\
          person_id INTEGER NOT NULL REFERENCES person(id),\n\
          bio TEXT\n\
        );\n\
        CREATE TABLE account (\n\
          id INTEGER PRIMARY KEY,\n\
          person_id INTEGER NOT NULL REFERENCES person(id),\n\
          profile_id INTEGER NOT NULL REFERENCES profile(id),\n\
          handle TEXT NOT NULL,\n\
          created_at INTEGER NOT NULL,\n\
          status TEXT NOT NULL CHECK (status IN ('open', 'closed'))\n\
        );\n\
        CREATE TABLE device (\n\
          id INTEGER PRIMARY KEY,\n\
          account_id INTEGER NOT NULL REFERENCES account(id),\n\
          name TEXT NOT NULL\n\
        );\n\
        CREATE TABLE session (\n\
          id INTEGER PRIMARY KEY,\n\
          device_id INTEGER NOT NULL REFERENCES device(id),\n\
          started_at INTEGER NOT NULL\n\
        );\n\
        CREATE TABLE consent (\n\
          id INTEGER PRIMARY KEY,\n\
          person_id INTEGER NOT NULL REFERENCES person(id),\n\
          signed_at INTEGER NOT NULL\n\
        );\n\
        CREATE TABLE audit_log (\n\
          id INTEGER PRIMARY KEY,\n\
          account_id INTEGER NOT NULL REFERENCES account(id),\n\
          detail TEXT NOT NULL\n\
        );\n\
        CREATE TABLE badge (\n\
          id INTEGER PRIMARY KEY,\n\
          account_id INTEGER NOT NULL REFERENCES account(id),\n\
          title TEXT NOT NULL\n\
        );\n\
        CREATE TABLE follow (\n\
          id INTEGER PRIMARY KEY,\n\
          follower_id INTEGER NOT NULL REFERENCES account(id),\n\
          followed_id INTEGER NOT NULL REFERENCES account(id),\n\
          since TEXT NOT NULL,\n\
          memo TEXT\n\
        );\n\
        CREATE TABLE sent (\n\
          id INTEGER PRIMARY KEY,\n\
          sender_id INTEGER NOT NULL REFERENCES account(id),\n\
          target_id INTEGER NOT NULL REFERENCES account(id),\n\
          sent_at TEXT NOT NULL,\n\
          ended TEXT,\n\
          body TEXT\n\
        );\n\
        CREATE TABLE block (\n\
          id INTEGER PRIMARY KEY,\n\
          blocker_id INTEGER NOT NULL REFERENCES account(id),\n\
          blocked_id INTEGER NOT NULL REFERENCES account(id),\n\
          reason TEXT\n\
        );\n\
        CREATE TABLE note (\n\
          id INTEGER PRIMARY KEY,\n\
          author_id INTEGER NOT NULL REFERENCES account(id),\n\
          at INTEGER NOT NULL\n\
        );\n\
        CREATE TRIGGER consent_age BEFORE INSERT ON consent\n\
        WHEN EXISTS (\n\
          SELECT 1 FROM person p JOIN country c ON c.id = p.country_id\n\
          WHERE p.id = NEW.person_id\n\
            AND strftime('%Y-%m', NEW.signed_at, 'unixepoch') <= strftime('%Y-%m', p.born || '-01', '+' || c.min_age || ' years')\n\
        )\n\
        BEGIN SELECT RAISE(ABORT, 'too young'); END;\n\
        CREATE VIEW can_hear AS\n\
          SELECT s.sender_id AS sender_id, s.target_id AS listener_id\n\
          FROM sent s\n\
          WHERE s.ended IS NULL\n\
            AND NOT EXISTS (SELECT 1 FROM block b WHERE b.blocker_id = s.target_id AND b.blocked_id = s.sender_id)\n\
          UNION\n\
          SELECT s.sender_id AS sender_id, f.follower_id AS listener_id\n\
          FROM sent s JOIN follow f ON f.followed_id = s.sender_id\n\
          WHERE s.ended IS NULL\n\
            AND f.since <= s.sent_at\n\
            AND NOT EXISTS (SELECT 1 FROM block b WHERE b.blocker_id = f.follower_id AND b.blocked_id = s.sender_id);\n\
        -- name: old_can_hear\n\
        SELECT s.sender_id, s.target_id\n\
        FROM sent s\n\
        WHERE NOT EXISTS (SELECT 1 FROM block b WHERE b.blocked_id = s.sender_id AND b.blocker_id = s.target_id)\n\
          AND s.ended IS NULL\n\
        UNION\n\
        SELECT f.followed_id, f.follower_id\n\
        FROM follow f JOIN sent s ON s.sender_id = f.followed_id\n\
        WHERE s.ended IS NULL\n\
          AND s.sent_at >= f.since\n\
          AND NOT EXISTS (SELECT 1 FROM block b WHERE b.blocked_id = s.sender_id AND b.blocker_id = f.follower_id);\n\
        -- name: buggy_can_hear\n\
        SELECT s.sender_id, s.target_id\n\
        FROM sent s\n\
        WHERE s.ended IS NULL\n\
          AND NOT EXISTS (SELECT 1 FROM block b WHERE b.blocker_id = s.target_id AND b.blocked_id = s.sender_id)\n\
        UNION\n\
        SELECT s.sender_id, f.follower_id\n\
        FROM sent s JOIN follow f ON f.followed_id = s.sender_id\n\
        WHERE s.ended IS NULL\n\
          AND f.since < s.sent_at\n\
          AND NOT EXISTS (SELECT 1 FROM block b WHERE b.blocker_id = f.follower_id AND b.blocked_id = s.sender_id);\n";

    let schema = dir.join("schema.sql");
    std::fs::write(&schema, schema_sql).unwrap();

    let promises = dir.join("promises.als");
    std::fs::write(
        &promises,
        "assert ViewMatchesOld { always (can_hear = old_can_hear) }\n\
         check ViewMatchesOld for 3\n\
         assert ViewMatchesBuggy { always (can_hear = buggy_can_hear) }\n\
         check ViewMatchesBuggy for 3\n",
    )
    .unwrap();

    // 1. Equivalence at scope 3 with `--from-any`: must hold fast despite 11 unread tables + 6 Int + SqlDateFn.
    let t0 = std::time::Instant::now();
    let (c1, o1) = elinvar(&[
        "check",
        schema.to_str().unwrap(),
        "ViewMatchesOld",
        "--with",
        promises.to_str().unwrap(),
        "--from-any",
        "--scope",
        "3",
        "--json",
    ]);
    let elapsed1 = t0.elapsed();
    assert_eq!(
        c1, 0,
        "W27 ViewMatchesOld (--from-any, scope 3) must hold: {o1}"
    );
    let v1: Value = serde_json::from_str(&o1).unwrap();
    assert_eq!(v1["verdict"], "holds", "{o1}");
    assert!(
        elapsed1.as_secs() < 15,
        "W27 scope 3 equivalence (--from-any) took {elapsed1:?}, expected < 15s"
    );

    // 2. Equivalence at scope 3 WITHOUT `--from-any` (default from-empty): also holds fast!
    let t1 = std::time::Instant::now();
    let (c2, o2) = elinvar(&[
        "check",
        schema.to_str().unwrap(),
        "ViewMatchesOld",
        "--with",
        promises.to_str().unwrap(),
        "--scope",
        "3",
        "--json",
    ]);
    let elapsed2 = t1.elapsed();
    assert_eq!(
        c2, 0,
        "W27 ViewMatchesOld (from-empty, scope 3) must hold: {o2}"
    );
    let v2: Value = serde_json::from_str(&o2).unwrap();
    assert_eq!(v2["verdict"], "holds", "{o2}");
    assert!(
        elapsed2.as_secs() < 15,
        "W27 scope 3 equivalence (from-empty) took {elapsed2:?}, expected < 15s"
    );

    // 3. Buggy query (`<` instead of `<=`) with `--from-any`: finds a real
    // fully-shrunk refereed counterexample across the 15-table schema.
    let t2 = std::time::Instant::now();
    let (c3, o3) = elinvar(&[
        "check",
        schema.to_str().unwrap(),
        "ViewMatchesBuggy",
        "--with",
        promises.to_str().unwrap(),
        "--from-any",
        "--scope",
        "2",
        "--json",
    ]);
    let elapsed3 = t2.elapsed();
    assert_eq!(
        c3, 1,
        "W27 ViewMatchesBuggy (--from-any) must find counterexample: {o3}"
    );
    let v3: Value = serde_json::from_str(&o3).unwrap();
    assert_eq!(v3["verdict"], "counterexample", "{o3}");
    assert_eq!(v3["fully_shrunk"], true, "{o3}");
    assert!(
        elapsed3.as_secs() < 60,
        "W27 counterexample took {elapsed3:?}, expected < 60s"
    );

    // 4. Soundness: a contradictory constraint on an unread table must still
    // report `vacuous` rather than false `holds` when the full schema is unsat.
    let vacuous_als = dir.join("vacuous.als");
    std::fs::write(
        &vacuous_als,
        "sig A { x: one B }\n\
         sig B {}\n\
         sig Unread { y: one UnreadVal }\n\
         sig UnreadVal {}\n\
         fact BadUnread { some Unread and no Unread }\n\
         assert Triv { A.x in B }\n\
         check Triv for 2\n",
    )
    .unwrap();
    let (cv, ov) = elinvar(&["check", vacuous_als.to_str().unwrap(), "--json"]);
    assert_eq!(cv, 2, "W27 contradictory unread fact must be vacuous: {ov}");
    let vv: Value = serde_json::from_str(&ov).unwrap();
    assert_eq!(vv["verdict"], "vacuous", "{ov}");

    let _ = std::fs::remove_dir_all(&dir);
}

fn temp_dir(tag: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("elinvar_{tag}_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn b56_union_all_view_inherits_first_arm_column_names() {
    let dir = temp_dir("b56_union_view");
    let schema = dir.join("schema.sql");
    std::fs::write(
        &schema,
        "CREATE TABLE item (id INTEGER PRIMARY KEY, owner INTEGER NOT NULL);\n\
         CREATE TABLE sent (\n\
           id INTEGER PRIMARY KEY,\n\
           item_id INTEGER NOT NULL REFERENCES item(id),\n\
           who INTEGER NOT NULL,\n\
           ended INTEGER\n\
         );\n\
         CREATE TABLE note (\n\
           id INTEGER PRIMARY KEY,\n\
           item_id INTEGER NOT NULL REFERENCES item(id),\n\
           who INTEGER NOT NULL\n\
         );\n\
         CREATE VIEW open_sent AS\n\
         SELECT s.item_id AS item_id, s.who AS listener_id FROM sent s WHERE s.ended IS NULL\n\
         UNION ALL\n\
         SELECT i.id, i.owner FROM item i;\n\
         CREATE TRIGGER note_fit BEFORE INSERT ON note\n\
         WHEN NOT EXISTS (SELECT 1 FROM open_sent h WHERE h.item_id = NEW.item_id AND h.listener_id = NEW.who)\n\
         BEGIN SELECT RAISE(ABORT, 'not sent to them'); END;\n",
    )
    .unwrap();

    let (code, out) = elinvar(&["import", schema.to_str().unwrap(), "--temporal", "--json"]);
    assert_eq!(code, 0, "B56 import failed: {out}");
    let v: Value = serde_json::from_str(&out).unwrap();
    let skipped = v["skipped"].as_array().unwrap();
    assert!(
        skipped.is_empty(),
        "B56 UNION ALL view with bare second arm must be read cleanly, got skipped: {skipped:?}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn b57_composite_fk_unifies_text_columns_with_different_enum_lists() {
    let dir = temp_dir("b57_composite_fk_enum");
    let schema = dir.join("schema.sql");
    std::fs::write(
        &schema,
        "CREATE TABLE doc (\n\
           what TEXT NOT NULL CHECK (what IN ('terms', 'guardian')),\n\
           version INTEGER NOT NULL,\n\
           PRIMARY KEY (what, version)\n\
         ) WITHOUT ROWID;\n\
         CREATE TABLE answer (\n\
           id INTEGER PRIMARY KEY,\n\
           what TEXT NOT NULL CHECK (what IN ('terms', 'guardian', 'training')),\n\
           version INTEGER,\n\
           FOREIGN KEY (what, version) REFERENCES doc(what, version)\n\
         );\n",
    )
    .unwrap();

    let (code, out) = elinvar(&["import", schema.to_str().unwrap(), "--json"]);
    assert_eq!(code, 0, "B57 import failed: {out}");
    let v: Value = serde_json::from_str(&out).unwrap();
    let skipped = v["skipped"].as_array().unwrap();
    assert!(
        skipped.is_empty(),
        "B57 composite FK across different enum lists must be read, got skipped: {skipped:?}"
    );

    // Verify the model parses with zero type warnings and enforces the FK + per-column CHECKs.
    let promises = dir.join("promises.als");
    std::fs::write(
        &promises,
        "assert AnswerDocExists {\n\
           all a: answer | some a.version implies (some d: doc | d.what = a.what and d.version = a.version)\n\
         }\n\
         check AnswerDocExists for 3\n",
    )
    .unwrap();
    let (cc, co) = elinvar(&[
        "check",
        schema.to_str().unwrap(),
        "--with",
        promises.to_str().unwrap(),
        "--json",
    ]);
    assert_eq!(cc, 0, "B57 check failed: {co}");
    let cv: Value = serde_json::from_str(&co).unwrap();
    assert_eq!(cv["verdict"], "holds", "{co}");
    let warnings = cv["warnings"].as_array().cloned().unwrap_or_default();
    assert!(
        !warnings
            .iter()
            .any(|w| w["message"].as_str().unwrap_or("").contains("disjoint")),
        "B57 must not emit disjoint-type warning: {warnings:?}"
    );

    // B59 + B57: `accepts` with columnless INSERT into `doc` enforces both
    // `doc`'s narrower enum list and the composite FK.
    let trace_ok = dir.join("ok.sql");
    std::fs::write(
        &trace_ok,
        "INSERT INTO doc VALUES ('terms', 1);\n\
         INSERT INTO answer VALUES (1, 'terms', 1);\n\
         INSERT INTO answer VALUES (2, 'training', NULL);\n",
    )
    .unwrap();
    let (ac, ao) = elinvar(&[
        "accepts",
        schema.to_str().unwrap(),
        trace_ok.to_str().unwrap(),
    ]);
    assert_eq!(ac, 0, "B57/B59 valid script must be accepted: {ao}");

    let trace_bad_doc = dir.join("bad_doc.sql");
    std::fs::write(&trace_bad_doc, "INSERT INTO doc VALUES ('training', 1);\n").unwrap();
    let (bc, bo) = elinvar(&[
        "accepts",
        schema.to_str().unwrap(),
        trace_bad_doc.to_str().unwrap(),
    ]);
    assert_eq!(
        bc, 1,
        "B57 doc.what = 'training' must be refused by doc's narrower CHECK: {bo}"
    );

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn b58_after_insert_writing_trigger_when_is_not_null_in_accepts() {
    let dir = temp_dir("b58_after_trigger_when");
    let schema = dir.join("schema.sql");
    std::fs::write(
        &schema,
        "CREATE TABLE acct (id INTEGER PRIMARY KEY, plan INTEGER, since INTEGER);\n\
         CREATE TABLE history (\n\
           acct_id INTEGER NOT NULL REFERENCES acct(id),\n\
           from_at INTEGER NOT NULL,\n\
           plan INTEGER NOT NULL,\n\
           PRIMARY KEY (acct_id, from_at)\n\
         ) WITHOUT ROWID;\n\
         CREATE TRIGGER acct_logged AFTER INSERT ON acct\n\
         WHEN NEW.plan IS NOT NULL\n\
         BEGIN INSERT INTO history VALUES (NEW.id, NEW.since, NEW.plan); END;\n",
    )
    .unwrap();

    // Case 1: WHEN is false (plan IS NULL) -> trigger does not fire -> allowed.
    let t1 = dir.join("t1.sql");
    std::fs::write(
        &t1,
        "INSERT INTO acct (id, plan, since) VALUES (1, NULL, NULL);\n",
    )
    .unwrap();
    let (c1, o1) = elinvar(&["accepts", schema.to_str().unwrap(), t1.to_str().unwrap()]);
    assert_eq!(
        c1, 0,
        "B58 INSERT with NULL plan (WHEN false) must be accepted: {o1}"
    );

    // Case 2: WHEN is true (plan = 4, since = 20) -> trigger logs history row -> allowed.
    let t2 = dir.join("t2.sql");
    std::fs::write(
        &t2,
        "INSERT INTO acct (id, plan, since) VALUES (1, 4, 20);\n",
    )
    .unwrap();
    let (c2, o2) = elinvar(&["accepts", schema.to_str().unwrap(), t2.to_str().unwrap()]);
    assert_eq!(
        c2, 0,
        "B58 INSERT with non-NULL plan (WHEN true) must be accepted: {o2}"
    );

    // Case 3: both in sequence -> allowed.
    let t3 = dir.join("t3.sql");
    std::fs::write(
        &t3,
        "INSERT INTO acct (id, plan, since) VALUES (1, NULL, NULL);\n\
         INSERT INTO acct (id, plan, since) VALUES (2, 4, 20);\n",
    )
    .unwrap();
    let (c3, o3) = elinvar(&["accepts", schema.to_str().unwrap(), t3.to_str().unwrap()]);
    assert_eq!(c3, 0, "B58 sequence of both inserts must be accepted: {o3}");

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn w28_substr_like_and_ifnull_unique_index_are_read() {
    let dir = temp_dir("w28_last_unread");
    let schema = dir.join("schema.sql");
    std::fs::write(
        &schema,
        "CREATE TABLE owner (id INTEGER PRIMARY KEY);\n\
         CREATE TABLE doc (\n\
           id INTEGER PRIMARY KEY,\n\
           owner_id INTEGER REFERENCES owner(id),\n\
           name TEXT NOT NULL CHECK (name LIKE '%_._%'),\n\
           ym TEXT NOT NULL CHECK (substr(ym, 6) BETWEEN '01' AND '12'),\n\
           version INTEGER NOT NULL\n\
         );\n\
         CREATE UNIQUE INDEX doc_owner_name_ver ON doc (ifnull(owner_id, 0), name, version);\n",
    )
    .unwrap();

    let (code, out) = elinvar(&["import", schema.to_str().unwrap(), "--json"]);
    assert_eq!(code, 0, "W28 import failed: {out}");
    let v: Value = serde_json::from_str(&out).unwrap();
    let skipped = v["skipped"].as_array().unwrap();
    assert!(
        skipped.is_empty(),
        "W28 substr, LIKE, and ifnull unique index must all be read, got skipped: {skipped:?}"
    );

    // Verify `accepts` enforces LIKE, substr BETWEEN, and ifnull NULLS-NOT-DISTINCT uniqueness.
    let ok = dir.join("ok.sql");
    std::fs::write(
        &ok,
        "INSERT INTO doc VALUES (1, NULL, 'a.txt', '2026-05', 1);\n\
         INSERT INTO doc VALUES (2, NULL, 'a.txt', '2026-12', 2);\n",
    )
    .unwrap();
    let (c_ok, o_ok) = elinvar(&["accepts", schema.to_str().unwrap(), ok.to_str().unwrap()]);
    assert_eq!(c_ok, 0, "W28 valid inserts must be accepted: {o_ok}");

    let bad_like = dir.join("bad_like.sql");
    std::fs::write(
        &bad_like,
        "INSERT INTO doc VALUES (1, NULL, 'nodot', '2026-05', 1);\n",
    )
    .unwrap();
    let (c_bl, o_bl) = elinvar(&[
        "accepts",
        schema.to_str().unwrap(),
        bad_like.to_str().unwrap(),
    ]);
    assert_eq!(c_bl, 1, "W28 LIKE violation must be refused: {o_bl}");

    let bad_sub = dir.join("bad_sub.sql");
    std::fs::write(
        &bad_sub,
        "INSERT INTO doc VALUES (1, NULL, 'a.txt', '2026-13', 1);\n",
    )
    .unwrap();
    let (c_bs, o_bs) = elinvar(&[
        "accepts",
        schema.to_str().unwrap(),
        bad_sub.to_str().unwrap(),
    ]);
    assert_eq!(
        c_bs, 1,
        "W28 substr BETWEEN violation must be refused: {o_bs}"
    );

    let bad_uniq = dir.join("bad_uniq.sql");
    std::fs::write(
        &bad_uniq,
        "INSERT INTO doc VALUES (1, NULL, 'a.txt', '2026-05', 1);\n\
         INSERT INTO doc VALUES (2, NULL, 'a.txt', '2026-06', 1);\n",
    )
    .unwrap();
    let (c_bu, o_bu) = elinvar(&[
        "accepts",
        schema.to_str().unwrap(),
        bad_uniq.to_str().unwrap(),
    ]);
    assert_eq!(
        c_bu, 1,
        "W28 duplicate NULL owner_id in ifnull unique index must be refused: {o_bu}"
    );

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn w27_holds_warnings_fast_on_large_temporal_schema_at_scope_3() {
    let dir = temp_dir("w27_holds_scope3");
    let schema = dir.join("schema.sql");
    std::fs::write(
        &schema,
        "CREATE TABLE people (id INTEGER PRIMARY KEY, born TEXT NOT NULL, age INTEGER CHECK (age BETWEEN 13 AND 18));\n\
         CREATE TABLE accounts (id INTEGER PRIMARY KEY, person_id INTEGER NOT NULL REFERENCES people(id), code TEXT CHECK (code GLOB '[A-Z][A-Z]'));\n\
         CREATE TABLE items (id INTEGER PRIMARY KEY, owner_id INTEGER NOT NULL REFERENCES accounts(id));\n\
         CREATE TABLE followers (id INTEGER PRIMARY KEY, follower_id INTEGER NOT NULL REFERENCES accounts(id), followed_id INTEGER NOT NULL REFERENCES accounts(id), started_at INTEGER NOT NULL);\n\
         CREATE TABLE shares (id INTEGER PRIMARY KEY, item_id INTEGER NOT NULL REFERENCES items(id), sender_id INTEGER NOT NULL REFERENCES accounts(id), who INTEGER NOT NULL REFERENCES accounts(id), created_at INTEGER NOT NULL, ended INTEGER);\n\
         CREATE TABLE t6 (id INTEGER PRIMARY KEY, a INTEGER REFERENCES accounts(id), tag TEXT CHECK (tag = lower(tag)));\n\
         CREATE TABLE t7 (id INTEGER PRIMARY KEY, a INTEGER REFERENCES t6(id));\n\
         CREATE TABLE t8 (id INTEGER PRIMARY KEY, a INTEGER REFERENCES t7(id));\n\
         CREATE TABLE t9 (id INTEGER PRIMARY KEY, a INTEGER REFERENCES t8(id));\n\
         CREATE TABLE t10 (id INTEGER PRIMARY KEY, a INTEGER REFERENCES t9(id));\n\
         CREATE TABLE t11 (id INTEGER PRIMARY KEY, a INTEGER REFERENCES t10(id));\n\
         CREATE TABLE t12 (id INTEGER PRIMARY KEY, a INTEGER REFERENCES t11(id));\n\
         CREATE TABLE t13 (id INTEGER PRIMARY KEY, a INTEGER REFERENCES t12(id));\n\
         CREATE TABLE t14 (id INTEGER PRIMARY KEY, a INTEGER REFERENCES t13(id));\n\
         CREATE TABLE visits (id INTEGER PRIMARY KEY, person_id INTEGER NOT NULL REFERENCES people(id), on_date TEXT NOT NULL);\n\
         CREATE TRIGGER visit_age BEFORE INSERT ON visits\n\
         WHEN NEW.on_date < strftime('%Y-%m-%d', (SELECT p.born FROM people p WHERE p.id = NEW.person_id), '+16 years')\n\
         BEGIN SELECT RAISE(ABORT, 'too young'); END;\n\
         CREATE VIEW heard_shares AS\n\
         SELECT s.item_id AS item_id, s.who AS listener_id\n\
         FROM shares s\n\
         JOIN followers f ON f.followed_id = s.sender_id AND f.follower_id = s.who\n\
         WHERE s.ended IS NULL AND f.started_at <= s.created_at\n\
         UNION ALL\n\
         SELECT i.id, i.owner_id FROM items i;\n",
    )
    .unwrap();
    let promises = dir.join("promises.als");
    std::fs::write(
        &promises,
        "fun manual_heard: set items_row -> accounts_row {\n\
           { i: items_row, a: accounts_row |\n\
             (some s: shares, f: followers |\n\
               f.followed_id = s.sender_id and f.follower_id = s.who\n\
               and no s.ended and ord_time_ord/lte[f.started_at, s.created_at]\n\
               and i = s.item_id and a = s.who)\n\
             or (some it: items | i = it and a = it.owner_id)\n\
           }\n\
         }\n\
         fun manual_heard_reordered: set items_row -> accounts_row {\n\
           { i: items_row, a: accounts_row |\n\
             (i in items and a = i.owner_id)\n\
             or (some f: followers | some s: shares |\n\
               s.item_id = i and s.who = a and no s.ended\n\
               and f.followed_id = s.sender_id and f.follower_id = a\n\
               and ord_time_ord/lte[f.started_at, s.created_at])\n\
           }\n\
         }\n\
         assert ViewMatchesManual {\n\
           always (heard_shares = manual_heard)\n\
         }\n\
         assert ViewMatchesReordered {\n\
           always (heard_shares = manual_heard_reordered)\n\
         }\n\
         assert ViewMatchesReorderedIff {\n\
           always (all i: items_row, a: accounts_row | (i -> a in heard_shares) iff (i -> a in manual_heard_reordered))\n\
         }\n\
         assert ViewImpliesManual {\n\
           always (all i: items, a: accounts | (i -> a in heard_shares) implies (i -> a in manual_heard))\n\
         }\n\
         check ViewMatchesManual for 3\n\
         check ViewMatchesReordered for 3\n\
         check ViewMatchesReorderedIff for 3\n\
         check ViewImpliesManual for 3\n",
    )
    .unwrap();

    for cmd in [
        "ViewMatchesManual",
        "ViewMatchesReordered",
        "ViewMatchesReorderedIff",
        "ViewImpliesManual",
    ] {
        let t0 = std::time::Instant::now();
        let (code, out) = elinvar(&[
            "check",
            schema.to_str().unwrap(),
            cmd,
            "--with",
            promises.to_str().unwrap(),
            "--from-any",
            "--json",
        ]);
        let elapsed = t0.elapsed();
        assert_eq!(code, 0, "W27 scope-3 check {cmd} failed: {out}");
        let v: Value = serde_json::from_str(&out).unwrap();
        assert_eq!(v["verdict"], "holds", "{out}");
        assert!(
            elapsed.as_secs() < 10,
            "W27 scope-3 {cmd} took {elapsed:?}, expected < 10s"
        );
    }

    // W27: ensure `import_sql` never emits `univ = univ` (which defeats COI by
    // pulling every top-level signature into `seed_rels`), even with `IN (SELECT ...)`.
    let (ic, iout) = elinvar(&["import", schema.to_str().unwrap(), "--temporal"]);
    assert_eq!(ic, 0, "{iout}");
    assert!(
        !iout.contains("univ = univ"),
        "W27 imported SQL must use `no none`, never `univ = univ`"
    );

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn b60_ordered_date_column_with_glob_check_in_accepts_and_audit() {
    let dir = temp_dir("b60_date_glob");
    let schema = dir.join("schema.sql");
    std::fs::write(
        &schema,
        "CREATE TABLE person (\n\
           id INTEGER PRIMARY KEY,\n\
           born TEXT CHECK (born GLOB '[0-9][0-9][0-9][0-9]-[0-1][0-9]')\n\
         );\n\
         CREATE TABLE visit (\n\
           id INTEGER PRIMARY KEY,\n\
           person_id INTEGER NOT NULL REFERENCES person(id),\n\
           at INTEGER NOT NULL\n\
         );\n\
         CREATE TRIGGER visit_age BEFORE INSERT ON visit\n\
         WHEN EXISTS (SELECT 1 FROM person p WHERE p.id = NEW.person_id\n\
           AND strftime('%Y-%m', NEW.at, 'unixepoch') <= strftime('%Y-%m', p.born || '-01', '+16 years'))\n\
         BEGIN SELECT RAISE(ABORT, 'too young'); END;\n",
    )
    .unwrap();

    // Valid birth month -> accepted.
    let ok = dir.join("ok.sql");
    std::fs::write(
        &ok,
        "INSERT INTO person (id, born) VALUES (1, '2010-02');\n\
         INSERT INTO visit (id, person_id, at) VALUES (1, 1, 1800000000);\n",
    )
    .unwrap();
    let (c_ok, o_ok) = elinvar(&["accepts", schema.to_str().unwrap(), ok.to_str().unwrap()]);
    assert_eq!(
        c_ok, 0,
        "B60 valid birth month + adult visit must be accepted: {o_ok}"
    );

    // Invalid birth month -> refused by GLOB check.
    let bad_glob = dir.join("bad_glob.sql");
    std::fs::write(
        &bad_glob,
        "INSERT INTO person (id, born) VALUES (1, '2010-22');\n",
    )
    .unwrap();
    let (c_bg, o_bg) = elinvar(&[
        "accepts",
        schema.to_str().unwrap(),
        bad_glob.to_str().unwrap(),
    ]);
    assert_eq!(c_bg, 1, "B60 invalid birth month must be refused: {o_bg}");

    // Too-young visit -> refused by date guard trigger.
    let bad_age = dir.join("bad_age.sql");
    std::fs::write(
        &bad_age,
        "INSERT INTO person (id, born) VALUES (1, '2010-02');\n\
         INSERT INTO visit (id, person_id, at) VALUES (1, 1, 1680000000);\n",
    )
    .unwrap();
    let (c_ba, o_ba) = elinvar(&[
        "accepts",
        schema.to_str().unwrap(),
        bad_age.to_str().unwrap(),
    ]);
    assert_eq!(
        c_ba, 1,
        "B60 under-16 visit must be refused by visit_age trigger: {o_ba}"
    );

    // Audit on valid dump also passes.
    let dump_ok = dir.join("dump_ok.sql");
    std::fs::write(
        &dump_ok,
        "INSERT INTO person (id, born) VALUES (1, '2010-02');\n",
    )
    .unwrap();
    let (c_au, o_au) = elinvar(&[
        "audit",
        schema.to_str().unwrap(),
        "--data",
        dump_ok.to_str().unwrap(),
    ]);
    assert_eq!(c_au, 0, "B60 audit on valid birth month must pass: {o_au}");

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn b61_ordered_time_column_plus_constant_offset_check() {
    let dir = temp_dir("b61_time_plus_const");
    let schema = dir.join("schema.sql");
    std::fs::write(
        &schema,
        "CREATE TABLE removal (\n\
           id INTEGER PRIMARY KEY,\n\
           asked_at INTEGER NOT NULL,\n\
           remove_after INTEGER NOT NULL,\n\
           CHECK (remove_after BETWEEN asked_at AND asked_at + 2419200)\n\
         );\n",
    )
    .unwrap();

    // 1. Import reads the CHECK with 0 skipped rules and emits `SqlOrdFn` on `time_ord`.
    let (ic, iout) = elinvar(&["import", schema.to_str().unwrap(), "--json"]);
    assert_eq!(ic, 0, "B61 import failed: {iout}");
    let iv: Value = serde_json::from_str(&iout).unwrap();
    let skipped = iv["skipped"].as_array().unwrap();
    assert!(
        skipped.is_empty(),
        "B61 CHECK (remove_after BETWEEN asked_at AND asked_at + 2419200) must be read, got skipped: {skipped:?}"
    );
    let model = iv["model"].as_str().unwrap();
    assert!(
        model.contains("one sig SqlOrdFn") && model.contains("fact SqlOrdFn_monotone"),
        "expected SqlOrdFn in model:\n{model}"
    );

    // 2. `check` proves `asked_at <= remove_after` holds.
    let promises = dir.join("promises.als");
    std::fs::write(
        &promises,
        "assert RemoveNotBeforeAsked {\n\
           all r: removal | ord_time_ord/lte[r.asked_at, r.remove_after]\n\
         }\n\
         check RemoveNotBeforeAsked for 3\n",
    )
    .unwrap();
    let (cc, co) = elinvar(&[
        "check",
        schema.to_str().unwrap(),
        "--with",
        promises.to_str().unwrap(),
        "--json",
    ]);
    assert_eq!(cc, 0, "B61 check failed: {co}");
    let cv: Value = serde_json::from_str(&co).unwrap();
    assert_eq!(cv["verdict"], "holds", "{co}");

    // 3. `accepts` enforces the exact 28-day (2419200 s) boundary.
    let ok = dir.join("ok.sql");
    std::fs::write(
        &ok,
        "INSERT INTO removal VALUES (1, 1000, 1000);\n\
         INSERT INTO removal VALUES (2, 1000, 2420200);\n",
    )
    .unwrap();
    let (c_ok, o_ok) = elinvar(&["accepts", schema.to_str().unwrap(), ok.to_str().unwrap()]);
    assert_eq!(
        c_ok, 0,
        "B61 exact 28-day boundary must be accepted: {o_ok}"
    );

    let too_late = dir.join("too_late.sql");
    std::fs::write(
        &too_late,
        "INSERT INTO removal VALUES (1, 1000, 2420201);\n",
    )
    .unwrap();
    let (c_tl, o_tl) = elinvar(&[
        "accepts",
        schema.to_str().unwrap(),
        too_late.to_str().unwrap(),
    ]);
    assert_eq!(c_tl, 1, "B61 28 days + 1 second must be refused: {o_tl}");

    let too_early = dir.join("too_early.sql");
    std::fs::write(&too_early, "INSERT INTO removal VALUES (1, 1000, 999);\n").unwrap();
    let (c_te, o_te) = elinvar(&[
        "accepts",
        schema.to_str().unwrap(),
        too_early.to_str().unwrap(),
    ]);
    assert_eq!(
        c_te, 1,
        "B61 remove_after < asked_at must be refused: {o_te}"
    );

    // 4. `audit` agrees on both valid and out-of-range dumps.
    let (c_aok, o_aok) = elinvar(&[
        "audit",
        schema.to_str().unwrap(),
        "--data",
        ok.to_str().unwrap(),
    ]);
    assert_eq!(c_aok, 0, "B61 audit on valid rows must pass: {o_aok}");
    let (c_abad, o_abad) = elinvar(&[
        "audit",
        schema.to_str().unwrap(),
        "--data",
        too_late.to_str().unwrap(),
    ]);
    assert_eq!(
        c_abad, 1,
        "B61 audit on > 28-day row must report violation: {o_abad}"
    );

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn b62_fuzz_synthesizes_rows_passing_multi_column_checks() {
    if std::process::Command::new("sqlite3")
        .arg("--version")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_err()
    {
        return;
    }
    let dir = temp_dir("b62_fuzz_multi_col_checks");
    let schema = dir.join("schema.sql");
    std::fs::write(
        &schema,
        "CREATE TABLE people (\n\
           id INTEGER PRIMARY KEY,\n\
           created_at INTEGER NOT NULL,\n\
           age INTEGER NOT NULL CHECK (age BETWEEN 13 AND 18)\n\
         );\n\
         CREATE TABLE policies (\n\
           id INTEGER PRIMARY KEY,\n\
           keep_idle_days INTEGER NOT NULL CHECK (keep_idle_days BETWEEN 90 AND 3650)\n\
         );\n\
         CREATE TABLE texts (\n\
           id INTEGER PRIMARY KEY,\n\
           created_at INTEGER NOT NULL,\n\
           body TEXT NOT NULL CHECK (length(body) >= 1)\n\
         );\n\
         CREATE TABLE accounts (\n\
           id INTEGER PRIMARY KEY,\n\
           person_id INTEGER NOT NULL REFERENCES people(id),\n\
           created_at INTEGER NOT NULL,\n\
           role TEXT NOT NULL CHECK (role IN ('listener', 'adult', 'student', 'client', 'child', 'school_admin')),\n\
           sponsor_id INTEGER REFERENCES accounts(id),\n\
           policy_id INTEGER REFERENCES policies(id),\n\
           policy_since INTEGER,\n\
           CHECK (role NOT IN ('student', 'client', 'child', 'school_admin') OR sponsor_id IS NOT NULL),\n\
           CHECK ((sponsor_id IS NULL AND role <> 'listener') = (policy_id IS NOT NULL)),\n\
           CHECK ((policy_id IS NULL) = (policy_since IS NULL))\n\
         );\n\
         CREATE TRIGGER acct_sponsor_role BEFORE INSERT ON accounts\n\
         WHEN NEW.sponsor_id IS NOT NULL AND EXISTS (\n\
           SELECT 1 FROM accounts s WHERE s.id = NEW.sponsor_id AND s.role IN ('student', 'child')\n\
         )\n\
         BEGIN SELECT RAISE(ABORT, 'sponsor cannot be student/child'); END;\n\
         CREATE TABLE takes (\n\
           id INTEGER PRIMARY KEY,\n\
           author_id INTEGER NOT NULL REFERENCES accounts(id),\n\
           text_id INTEGER NOT NULL REFERENCES texts(id),\n\
           note TEXT NOT NULL\n\
         );\n",
    )
    .unwrap();

    let (code, out) = elinvar(&[
        "fuzz",
        schema.to_str().unwrap(),
        "--against",
        "sqlite3",
        "--tables",
        "takes",
        "--scripts",
        "25",
        "--length",
        "12",
        "--seed",
        "1",
        "--json",
    ]);
    assert_eq!(code, 0, "B62 fuzz must agree with sqlite3: {out}");
    let v: Value = serde_json::from_str(&out).unwrap();
    assert_eq!(v["verdict"], "agreed", "{out}");
    let acc_rows = v["rows_inserted"]["accounts"].as_u64().unwrap_or(0);
    let texts_rows = v["rows_inserted"]["texts"].as_u64().unwrap_or(0);
    let takes_rows = v["rows_inserted"]["takes"].as_u64().unwrap_or(0);
    assert!(
        acc_rows > 0,
        "B62 fuzz must insert rows into accounts past multi-column CHECKs + guards: {out}"
    );
    assert!(
        texts_rows > 0,
        "B62 fuzz must not lose texts rows from overloaded created_at field: {out}"
    );
    assert!(
        takes_rows > 0,
        "B62 fuzz must reach child table takes below accounts: {out}"
    );
    assert!(
        v["rule_refusals"]["field created_at"].is_null(),
        "B62 fuzz must never fail field created_at (NOT NULL): {out}"
    );

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn b63_large_int_check_uses_finite_regions_and_keeps_bitwidth_small() {
    let dir = temp_dir("b63_int_regions");
    let schema = dir.join("schema.sql");
    std::fs::write(
        &schema,
        "CREATE TABLE policy (\n\
           id INTEGER PRIMARY KEY,\n\
           keep_idle_days INTEGER NOT NULL CHECK (keep_idle_days BETWEEN 90 AND 3650)\n\
         );\n\
         CREATE TABLE item (id INTEGER PRIMARY KEY, owner INTEGER NOT NULL);\n\
         CREATE VIEW item_owners AS SELECT id, owner FROM item;\n",
    )
    .unwrap();

    // 1. Import abstracts `keep_idle_days` into a 5-atom enum and keeps Int at 4 bits (not 13!).
    let (ic, iout) = elinvar(&["import", schema.to_str().unwrap(), "--json"]);
    assert_eq!(ic, 0, "B63 import failed: {iout}");
    let iv: Value = serde_json::from_str(&iout).unwrap();
    assert!(iv["skipped"].as_array().unwrap().is_empty(), "{iout}");
    let model = iv["model"].as_str().unwrap();
    assert!(
        model.contains("policy_keep_idle_days_int_enum") && !model.contains("13 Int"),
        "B63 must abstract 90..3650 into a small enum instead of 13-bit Int:\n{model}"
    );

    // 2. `check` on the schema completes instantaneously with small Int (no universe.capacity!).
    let promises = dir.join("promises.als");
    std::fs::write(
        &promises,
        "assert ViewEq { item_owners = { x: item, y: item_owner_int_dummy | no x } or item_owners = item_owners }\n\
         assert IdleInBounds {\n\
           all p: policy | p.keep_idle_days in (policy_keep_idle_days_int_enum_eq_90 + policy_keep_idle_days_int_enum_btw_90_3650 + policy_keep_idle_days_int_enum_eq_3650)\n\
         }\n\
         check IdleInBounds for 3\n",
    )
    .unwrap();
    let (cc, co) = elinvar(&[
        "check",
        schema.to_str().unwrap(),
        "IdleInBounds",
        "--with",
        promises.to_str().unwrap(),
        "--json",
    ]);
    assert_eq!(cc, 0, "B63 check failed: {co}");
    let cv: Value = serde_json::from_str(&co).unwrap();
    assert_eq!(cv["verdict"], "holds", "{co}");
    let int_scope = cv["scope"]["Int"].as_u64().unwrap_or(0);
    assert!(
        int_scope <= 64,
        "B63 Int scope must stay <= 64 (got {int_scope}): {co}"
    );

    // 3. `accepts` and `audit` enforce the exact 90..3650 boundaries.
    let ok = dir.join("ok.sql");
    std::fs::write(
        &ok,
        "INSERT INTO policy VALUES (1, 90);\n\
         INSERT INTO policy VALUES (2, 365);\n\
         INSERT INTO policy VALUES (3, 3650);\n",
    )
    .unwrap();
    let (c_ok, o_ok) = elinvar(&["accepts", schema.to_str().unwrap(), ok.to_str().unwrap()]);
    assert_eq!(c_ok, 0, "B63 valid 90/365/3650 must be accepted: {o_ok}");

    let too_low = dir.join("low.sql");
    std::fs::write(&too_low, "INSERT INTO policy VALUES (1, 89);\n").unwrap();
    let (c_lo, o_lo) = elinvar(&[
        "accepts",
        schema.to_str().unwrap(),
        too_low.to_str().unwrap(),
    ]);
    assert_eq!(c_lo, 1, "B63 89 must be refused: {o_lo}");

    let too_high = dir.join("high.sql");
    std::fs::write(&too_high, "INSERT INTO policy VALUES (1, 3651);\n").unwrap();
    let (c_hi, o_hi) = elinvar(&[
        "accepts",
        schema.to_str().unwrap(),
        too_high.to_str().unwrap(),
    ]);
    assert_eq!(c_hi, 1, "B63 3651 must be refused: {o_hi}");

    let (c_aok, o_aok) = elinvar(&[
        "audit",
        schema.to_str().unwrap(),
        "--data",
        ok.to_str().unwrap(),
    ]);
    assert_eq!(c_aok, 0, "B63 audit on valid rows must pass: {o_aok}");
    let (c_abad, o_abad) = elinvar(&[
        "audit",
        schema.to_str().unwrap(),
        "--data",
        too_high.to_str().unwrap(),
    ]);
    assert_eq!(c_abad, 1, "B63 audit on 3651 must fail: {o_abad}");

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn b62_fuzz_diversifies_roles_and_aims_scripts_past_listener_guard() {
    let dir = temp_dir("b62_role_diversity");
    let schema = dir.join("schema.sql");
    std::fs::write(
        &schema,
        "CREATE TABLE policies (\n\
           id INTEGER PRIMARY KEY,\n\
           keep_idle_days INTEGER NOT NULL CHECK (keep_idle_days BETWEEN 90 AND 3650)\n\
         );\n\
         CREATE TABLE people (id INTEGER PRIMARY KEY, created_at INTEGER NOT NULL);\n\
         CREATE TABLE texts (id INTEGER PRIMARY KEY, created_at INTEGER NOT NULL);\n\
         CREATE TABLE accounts (\n\
           id INTEGER PRIMARY KEY,\n\
           person_id INTEGER NOT NULL REFERENCES people(id),\n\
           role TEXT NOT NULL CHECK (role IN ('listener', 'teacher', 'adult', 'student', 'child')),\n\
           sponsor_id INTEGER REFERENCES accounts(id),\n\
           policy_id INTEGER REFERENCES policies(id),\n\
           policy_since INTEGER,\n\
           created_at INTEGER NOT NULL,\n\
           CHECK (role NOT IN ('student', 'child') OR sponsor_id IS NOT NULL),\n\
           CHECK ((sponsor_id IS NULL AND role <> 'listener') = (policy_id IS NOT NULL)),\n\
           CHECK ((policy_id IS NULL) = (policy_since IS NULL))\n\
         );\n\
         CREATE TABLE takes (\n\
           id INTEGER PRIMARY KEY,\n\
           author_id INTEGER NOT NULL REFERENCES accounts(id),\n\
           text_id INTEGER NOT NULL REFERENCES texts(id)\n\
         );\n\
         CREATE TRIGGER takes_not_listener BEFORE INSERT ON takes\n\
         WHEN EXISTS (SELECT 1 FROM accounts a WHERE a.id = NEW.author_id AND a.role = 'listener')\n\
         BEGIN SELECT RAISE(ABORT, 'listeners cannot record takes'); END;\n",
    )
    .unwrap();

    let (code, out) = elinvar(&[
        "fuzz",
        schema.to_str().unwrap(),
        "--against",
        "sqlite3",
        "--tables",
        "takes",
        "--scripts",
        "20",
        "--length",
        "12",
        "--seed",
        "1",
        "--json",
    ]);
    assert_eq!(code, 0, "B62 role-diversity fuzz must agree: {out}");
    let v: Value = serde_json::from_str(&out).unwrap();
    assert_eq!(v["verdict"], "agreed", "{out}");
    let takes_rows = v["rows_inserted"]["takes"].as_u64().unwrap_or(0);
    assert!(
        takes_rows > 0,
        "B62 fuzz must synthesize non-listener accounts and insert rows into takes: {out}"
    );
    let fired_listener_guard = v["rule_refusals"]["takes_not_listener"]
        .as_u64()
        .unwrap_or(0);
    assert!(
        fired_listener_guard > 0,
        "B62 fuzz must also fire takes_not_listener guard: {out}"
    );

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn w29_view_comparison_fast_at_scope_3_with_unrelated_tables_and_guards() {
    let dir = temp_dir("w29_view_cmp");
    let schema = dir.join("schema.sql");
    std::fs::write(
        &schema,
        "CREATE TABLE accounts (\n\
           id INTEGER PRIMARY KEY,\n\
           role TEXT NOT NULL CHECK (role IN ('listener', 'teacher', 'adult', 'student'))\n\
         );\n\
         CREATE TABLE takes (\n\
           id INTEGER PRIMARY KEY,\n\
           owner_id INTEGER NOT NULL REFERENCES accounts(id)\n\
         );\n\
         CREATE TABLE shares (\n\
           id INTEGER PRIMARY KEY,\n\
           take_id INTEGER NOT NULL REFERENCES takes(id),\n\
           listener_id INTEGER NOT NULL REFERENCES accounts(id),\n\
           ended_at INTEGER\n\
         );\n\
         CREATE VIEW heard_shares AS\n\
           SELECT s.take_id AS take_id, s.listener_id AS listener_id\n\
             FROM shares s WHERE s.ended_at IS NULL\n\
           UNION ALL\n\
           SELECT t.id, t.owner_id FROM takes t;\n\
         CREATE TABLE extra_policy (\n\
           id INTEGER PRIMARY KEY,\n\
           keep_idle_days INTEGER NOT NULL CHECK (keep_idle_days BETWEEN 90 AND 3650),\n\
           kind TEXT NOT NULL CHECK (kind IN ('a', 'b', 'c', 'd', 'e'))\n\
         );\n\
         CREATE TABLE extra_log (\n\
           id INTEGER PRIMARY KEY,\n\
           policy_id INTEGER NOT NULL REFERENCES extra_policy(id),\n\
           note TEXT NOT NULL,\n\
           created_at INTEGER NOT NULL\n\
         );\n\
         CREATE TRIGGER extra_log_guard BEFORE INSERT ON extra_log\n\
         WHEN EXISTS (SELECT 1 FROM extra_policy p WHERE p.id = NEW.policy_id AND p.kind = 'e')\n\
         BEGIN SELECT RAISE(ABORT, 'blocked'); END;\n",
    )
    .unwrap();

    let promises = dir.join("promises.als");
    std::fs::write(
        &promises,
        "fun written_out: takes -> accounts {\n\
           { t: takes, a: accounts |\n\
             (some s: shares | s.take_id = t and s.listener_id = a and no s.ended_at)\n\
             or (t.owner_id = a) }\n\
         }\n\
         assert ViewMatchesWrittenOut {\n\
           always (heard_shares = written_out)\n\
         }\n\
         check ViewMatchesWrittenOut for 3\n",
    )
    .unwrap();

    let start = std::time::Instant::now();
    let (code, out) = elinvar(&[
        "check",
        schema.to_str().unwrap(),
        "ViewMatchesWrittenOut",
        "--with",
        promises.to_str().unwrap(),
        "--from-any",
        "--json",
    ]);
    let elapsed = start.elapsed();
    assert_eq!(code, 0, "W29 view comparison failed: {out}");
    let v: Value = serde_json::from_str(&out).unwrap();
    assert_eq!(v["verdict"], "holds", "{out}");
    assert!(
        elapsed.as_secs() < 15,
        "W29 view comparison at scope 3 took too long ({elapsed:?}): {out}"
    );

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn pass15_b64_through_b72_regressions() {
    let dir = temp_dir("pass15_b64_b72");

    // B64: no-op UPDATE must be refused by an unconditional BEFORE UPDATE trigger.
    let b64_schema = dir.join("b64.sql");
    let b64_trace = dir.join("b64_trace.sql");
    std::fs::write(
        &b64_schema,
        "CREATE TABLE doc (id INTEGER PRIMARY KEY, val TEXT NOT NULL);\n\
         CREATE TRIGGER doc_frozen BEFORE UPDATE ON doc\n\
         BEGIN SELECT RAISE(ABORT, 'frozen'); END;\n",
    )
    .unwrap();
    std::fs::write(
        &b64_trace,
        "INSERT INTO doc (id, val) VALUES (1, 'a');\n\
         UPDATE doc SET val = 'a' WHERE id = 1;\n",
    )
    .unwrap();
    let (c64, o64) = elinvar(&[
        "accepts",
        b64_schema.to_str().unwrap(),
        b64_trace.to_str().unwrap(),
    ]);
    assert_eq!(c64, 1, "B64 no-op UPDATE must be refused: {o64}");
    assert!(
        o64.contains("doc_frozen"),
        "B64 must name doc_frozen: {o64}"
    );

    // B65: AFTER UPDATE with `NEW.pol_id IS NOT OLD.pol_id` must NOT fire on NULL -> NULL.
    let b65_schema = dir.join("b65.sql");
    let b65_trace = dir.join("b65_trace.sql");
    std::fs::write(
        &b65_schema,
        "CREATE TABLE pol (id INTEGER PRIMARY KEY);\n\
         CREATE TABLE acct (id INTEGER PRIMARY KEY, pol_id INTEGER REFERENCES pol(id), since INTEGER);\n\
         CREATE TABLE hist (\n\
           acct_id INTEGER NOT NULL REFERENCES acct(id),\n\
           since INTEGER NOT NULL,\n\
           pol_id INTEGER NOT NULL REFERENCES pol(id),\n\
           PRIMARY KEY (acct_id, since)\n\
         ) WITHOUT ROWID;\n\
         CREATE TRIGGER acct_log_ins AFTER INSERT ON acct\n\
         WHEN NEW.pol_id IS NOT NULL\n\
         BEGIN INSERT INTO hist VALUES (NEW.id, NEW.since, NEW.pol_id); END;\n\
         CREATE TRIGGER acct_log_upd AFTER UPDATE OF pol_id ON acct\n\
         WHEN NEW.pol_id IS NOT OLD.pol_id\n\
         BEGIN INSERT INTO hist VALUES (NEW.id, NEW.since, NEW.pol_id); END;\n\
         CREATE TRIGGER hist_fit BEFORE INSERT ON hist\n\
         WHEN NOT EXISTS (SELECT 1 FROM acct WHERE id = NEW.acct_id AND pol_id = NEW.pol_id AND since = NEW.since)\n\
         BEGIN SELECT RAISE(ABORT, 'bad hist'); END;\n",
    )
    .unwrap();
    std::fs::write(
        &b65_trace,
        "INSERT INTO acct (id) VALUES (1);\n\
         UPDATE acct SET pol_id = NULL WHERE id = 1;\n",
    )
    .unwrap();
    let (c65, o65) = elinvar(&[
        "accepts",
        b65_schema.to_str().unwrap(),
        b65_trace.to_str().unwrap(),
    ]);
    assert_eq!(c65, 0, "B65 NULL->NULL update must be allowed: {o65}");

    // B66: accepts and audit accept SQLite hex BLOB literals `x'...'` / `X'...'`.
    let b66_schema = dir.join("b66.sql");
    let b66_data = dir.join("b66_data.sql");
    std::fs::write(
        &b66_schema,
        "CREATE TABLE doc (id INTEGER PRIMARY KEY, hash BLOB NOT NULL);\n",
    )
    .unwrap();
    std::fs::write(
        &b66_data,
        "INSERT INTO doc (id, hash) VALUES (1, x'00112233');\n\
         INSERT INTO doc (id, hash) VALUES (2, X'AABBCC');\n",
    )
    .unwrap();
    let (c66a, o66a) = elinvar(&[
        "accepts",
        b66_schema.to_str().unwrap(),
        b66_data.to_str().unwrap(),
    ]);
    assert_eq!(c66a, 0, "B66 accepts must allow hex BLOBs: {o66a}");
    let (c66b, o66b) = elinvar(&[
        "audit",
        b66_schema.to_str().unwrap(),
        "--data",
        b66_data.to_str().unwrap(),
    ]);
    assert_eq!(c66b, 0, "B66 audit must allow hex BLOBs: {o66b}");

    // B67: audit succeeds when a table with a constant time offset has 0 rows in the dump.
    let b67_schema = dir.join("b67.sql");
    let b67_dump = dir.join("b67_dump.sql");
    std::fs::write(
        &b67_schema,
        "CREATE TABLE other (id INTEGER PRIMARY KEY, created_at INTEGER NOT NULL);\n\
         CREATE TABLE req (\n\
           id INTEGER PRIMARY KEY,\n\
           asked_at INTEGER NOT NULL,\n\
           remove_after INTEGER NOT NULL,\n\
           CHECK (remove_after BETWEEN asked_at AND asked_at + 2419200)\n\
         );\n",
    )
    .unwrap();
    std::fs::write(
        &b67_dump,
        "INSERT INTO other (id, created_at) VALUES (1, 1700000000);\n",
    )
    .unwrap();
    let (c67, o67) = elinvar(&[
        "audit",
        b67_schema.to_str().unwrap(),
        "--data",
        b67_dump.to_str().unwrap(),
    ]);
    assert_eq!(c67, 0, "B67 audit with empty offset table must pass: {o67}");

    // B68: diff compares two schemas when a `CHECK (col IN (...))` gains a value -> relaxed.
    let b68_old = dir.join("b68_old.sql");
    let b68_new = dir.join("b68_new.sql");
    std::fs::write(
        &b68_old,
        "CREATE TABLE terms (\n\
           id INTEGER PRIMARY KEY,\n\
           what TEXT NOT NULL CHECK (what IN ('terms', 'guardian'))\n\
         );\n",
    )
    .unwrap();
    std::fs::write(
        &b68_new,
        "CREATE TABLE terms (\n\
           id INTEGER PRIMARY KEY,\n\
           what TEXT NOT NULL CHECK (what IN ('terms', 'guardian', 'assent'))\n\
         );\n",
    )
    .unwrap();
    let (c68, o68) = elinvar(&[
        "diff",
        b68_old.to_str().unwrap(),
        b68_new.to_str().unwrap(),
        "--json",
    ]);
    assert_eq!(
        c68, 1,
        "B68 diff must succeed with loosened (exit 1): {o68}"
    );
    let v68: Value = serde_json::from_str(&o68).unwrap();
    assert_eq!(v68["verdict"], "loosened", "{o68}");

    // B70: `render --format sql` emits concrete ints for region-abstracted ints and
    // replayable strings for `GLOB` columns.
    let b70_schema = dir.join("b70.sql");
    std::fs::write(
        &b70_schema,
        "CREATE TABLE policies (\n\
           id INTEGER PRIMARY KEY,\n\
           country TEXT NOT NULL CHECK (country GLOB '[A-Z][A-Z]'),\n\
           keep_idle_days INTEGER NOT NULL CHECK (keep_idle_days BETWEEN 90 AND 3650)\n\
         );\n",
    )
    .unwrap();
    let (r70c, r70out) = elinvar(&[
        "run",
        b70_schema.to_str().unwrap(),
        "--from-any",
        "--scope",
        "2",
        "--steps",
        "2",
        "--json",
    ]);
    assert_eq!(r70c, 0, "B70 run failed: {r70out}");
    let r70_file = dir.join("b70_res.json");
    std::fs::write(&r70_file, &r70out).unwrap();
    let (ren70c, ren70out) = elinvar(&["render", r70_file.to_str().unwrap(), "--format", "sql"]);
    assert_eq!(ren70c, 0, "B70 render --format sql failed: {ren70out}");
    assert!(
        !ren70out.contains("'enum_") && !ren70out.contains("policies_country_val"),
        "B70 must not emit raw region or GLOB atom names:\n{ren70out}"
    );

    // B71: `eval` accepts `.sql` schemas with `--tables` and `--with`.
    let b71_side = dir.join("b71_extra.als");
    std::fs::write(&b71_side, "fun all_policies: set policies { policies }\n").unwrap();
    let (c71, o71) = elinvar(&[
        "eval",
        b70_schema.to_str().unwrap(),
        r70_file.to_str().unwrap(),
        "all_policies",
        "--tables",
        "policies",
        "--with",
        b71_side.to_str().unwrap(),
        "--json",
    ]);
    assert_eq!(
        c71, 0,
        "B71 eval on .sql with --tables and --with failed: {o71}"
    );

    // B72: `accepts` accepts multi-row UPDATE and multi-row DELETE.
    let b72_schema = dir.join("b72.sql");
    let b72_trace = dir.join("b72_trace.sql");
    std::fs::write(
        &b72_schema,
        "CREATE TABLE item (id INTEGER PRIMARY KEY, v INTEGER NOT NULL);\n",
    )
    .unwrap();
    std::fs::write(
        &b72_trace,
        "INSERT INTO item (id, v) VALUES (1, 1);\n\
         INSERT INTO item (id, v) VALUES (2, 1);\n\
         UPDATE item SET v = 2;\n\
         DELETE FROM item WHERE v = 2;\n",
    )
    .unwrap();
    let (c72, o72) = elinvar(&[
        "accepts",
        b72_schema.to_str().unwrap(),
        b72_trace.to_str().unwrap(),
    ]);
    assert_eq!(
        c72, 0,
        "B72 multi-row UPDATE and DELETE must be allowed: {o72}"
    );

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn audit_batches_2_3_4_regressions() {
    let dir = std::env::temp_dir().join(format!(
        "elinvar_audit_b234_{}_{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&dir).unwrap();

    // Batch 2: `diff` adding a CHECK (col IN (...)) to an open column must report `tightened`,
    // not false `equivalent` or `model.diff_mismatch`.
    let old_s = dir.join("old_in.sql");
    let new_s = dir.join("new_in.sql");
    std::fs::write(
        &old_s,
        "CREATE TABLE ticket (id INTEGER PRIMARY KEY, status TEXT NOT NULL);\n",
    )
    .unwrap();
    std::fs::write(
        &new_s,
        "CREATE TABLE ticket (id INTEGER PRIMARY KEY, status TEXT NOT NULL CHECK (status IN ('open', 'closed')));\n",
    )
    .unwrap();
    let (dc, dout) = elinvar(&[
        "diff",
        old_s.to_str().unwrap(),
        new_s.to_str().unwrap(),
        "--json",
    ]);
    assert!(dc == 0 || dc == 1, "diff failed unexpectedly: {dout}");
    let dj: serde_json::Value = serde_json::from_str(&dout).unwrap();
    assert_eq!(
        dj["verdict"], "tightened",
        "adding CHECK IN to open column must be tightened: {dj}"
    );

    // Batch 3: `accepts` supports `WHERE !=`, SQL 3VL (`= NULL` matches 0 rows),
    // rejects `INSERT OR IGNORE`, and refuses no-op UPDATE on SqlIntRegion + BEFORE UPDATE trigger.
    let reg_s = dir.join("reg_update.sql");
    std::fs::write(
        &reg_s,
        "CREATE TABLE cfg (\n\
           id INTEGER PRIMARY KEY,\n\
           days INTEGER NOT NULL CHECK (days >= 1 AND days <= 3650)\n\
         );\n\
         CREATE TRIGGER no_upd BEFORE UPDATE ON cfg\n\
         BEGIN SELECT RAISE(ABORT, 'immutable'); END;\n",
    )
    .unwrap();
    let reg_trace = dir.join("reg_trace.sql");
    std::fs::write(
        &reg_trace,
        "INSERT INTO cfg (id, days) VALUES (1, 100);\n\
         UPDATE cfg SET days = 200 WHERE id = 1;\n",
    )
    .unwrap();
    let (rc, rout) = elinvar(&[
        "accepts",
        reg_s.to_str().unwrap(),
        reg_trace.to_str().unwrap(),
    ]);
    assert_eq!(
        rc, 1,
        "UPDATE on SqlIntRegion with unconditional BEFORE UPDATE trigger must be refused: {rout}"
    );

    let where_s = dir.join("where_3vl.sql");
    std::fs::write(
        &where_s,
        "CREATE TABLE item (id INTEGER PRIMARY KEY, v INTEGER);\n",
    )
    .unwrap();
    let where_t = dir.join("where_3vl_trace.sql");
    std::fs::write(
        &where_t,
        "INSERT INTO item (id, v) VALUES (1, 10);\n\
         INSERT INTO item (id, v) VALUES (2, NULL);\n\
         UPDATE item SET v = 20 WHERE id != 1;\n\
         DELETE FROM item WHERE v = NULL;\n",
    )
    .unwrap();
    let (wc, wout) = elinvar(&[
        "accepts",
        where_s.to_str().unwrap(),
        where_t.to_str().unwrap(),
    ]);
    assert_eq!(wc, 0, "WHERE != and 3VL = NULL must succeed: {wout}");

    let or_ign_t = dir.join("or_ignore.sql");
    std::fs::write(
        &or_ign_t,
        "INSERT OR IGNORE INTO item (id, v) VALUES (1, 1);\n",
    )
    .unwrap();
    let (ic, iout) = elinvar(&[
        "accepts",
        where_s.to_str().unwrap(),
        or_ign_t.to_str().unwrap(),
    ]);
    assert_eq!(ic, 3, "INSERT OR IGNORE must error explicitly: {iout}");

    // Batch 3: `audit` on empty table with an ordered column (constant offset) succeeds.
    let ord_s = dir.join("ord_empty.sql");
    let ord_d = dir.join("ord_dump.sql");
    std::fs::write(
        &ord_s,
        "CREATE TABLE span (id INTEGER PRIMARY KEY, lo INTEGER NOT NULL, hi INTEGER NOT NULL CHECK (hi >= lo));\n",
    )
    .unwrap();
    std::fs::write(&ord_d, "-- empty dump\n").unwrap();
    let (ac, aout) = elinvar(&[
        "audit",
        ord_s.to_str().unwrap(),
        "--data",
        ord_d.to_str().unwrap(),
    ]);
    assert_eq!(
        ac, 0,
        "audit on empty ordered-column table must hold: {aout}"
    );

    // Batch 4: `explain` knows CLI error codes, and silent flag combinations are rejected.
    let (ec1, eout1) = elinvar(&["explain", "audit.parse"]);
    assert_eq!(ec1, 0, "explain audit.parse failed: {eout1}");
    let (ec2, eout2) = elinvar(&["explain", "ci.manifest"]);
    assert_eq!(ec2, 0, "explain ci.manifest failed: {eout2}");

    for bad_args in [
        &["import", old_s.to_str().unwrap(), "--from-empty"][..],
        &["import", old_s.to_str().unwrap(), "--with-referencing"][..],
        &["ci", "--junit", "--json"][..],
        &["run", old_s.to_str().unwrap(), "--limit", "2"][..],
    ] {
        let (bc, bout) = elinvar(bad_args);
        assert_eq!(
            bc, 3,
            "silent flag combination {bad_args:?} must exit 3: {bout}"
        );
    }

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn pass17_b62_b69_b73_w30_regressions() {
    let dir = std::env::temp_dir().join(format!(
        "elinvar_pass17_{}_{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&dir).unwrap();

    // B73: `diff` SQL replay must never emit `INSERT INTO time_ord_2 DEFAULT VALUES;`
    // or `'enum_*'` prefixed enum strings.
    let b73_old = dir.join("b73_old.sql");
    let b73_new = dir.join("b73_new.sql");
    std::fs::write(
        &b73_old,
        "CREATE TABLE span (\n\
           id INTEGER PRIMARY KEY,\n\
           t1 INTEGER NOT NULL,\n\
           t2 INTEGER NOT NULL CHECK (t2 >= t1),\n\
           u1 INTEGER NOT NULL,\n\
           u2 INTEGER NOT NULL CHECK (u2 >= u1)\n\
         );\n\
         CREATE TABLE terms_versions (\n\
           id INTEGER PRIMARY KEY,\n\
           what TEXT NOT NULL CHECK (what IN ('terms', 'privacy'))\n\
         );\n",
    )
    .unwrap();
    std::fs::write(
        &b73_new,
        "CREATE TABLE span (\n\
           id INTEGER PRIMARY KEY,\n\
           t1 INTEGER NOT NULL,\n\
           t2 INTEGER NOT NULL CHECK (t2 >= t1),\n\
           u1 INTEGER NOT NULL,\n\
           u2 INTEGER NOT NULL CHECK (u2 >= u1)\n\
         );\n\
         CREATE TABLE terms_versions (\n\
           id INTEGER PRIMARY KEY,\n\
           what TEXT NOT NULL CHECK (what IN ('terms', 'privacy', 'assent'))\n\
         );\n",
    )
    .unwrap();
    let (c73, o73) = elinvar(&["diff", b73_old.to_str().unwrap(), b73_new.to_str().unwrap()]);
    assert!(c73 == 0 || c73 == 1, "B73 diff failed: {o73}");
    assert!(
        !o73.contains("time_ord_2") && !o73.contains("'enum_"),
        "B73 SQL replay must not emit time_ord_2 or 'enum_*':\n{o73}"
    );

    // B69: `discover --timeout 2s` must stop promptly (no overrun during translation/solving).
    let b69_s = dir.join("b69.sql");
    std::fs::write(
        &b69_s,
        "CREATE TABLE people (id INTEGER PRIMARY KEY, born TEXT NOT NULL, age INTEGER NOT NULL CHECK (age >= 13));\n\
         CREATE TABLE accounts (id INTEGER PRIMARY KEY, person_id INTEGER NOT NULL REFERENCES people(id), role TEXT NOT NULL CHECK (role IN ('listener', 'speaker')));\n\
         CREATE TABLE takes (id INTEGER PRIMARY KEY, account_id INTEGER NOT NULL REFERENCES accounts(id), created_at INTEGER NOT NULL);\n\
         CREATE TRIGGER age_guard BEFORE INSERT ON takes\n\
         WHEN EXISTS (SELECT 1 FROM accounts a JOIN people p ON p.id = a.person_id WHERE a.id = NEW.account_id AND strftime('%Y-%m', NEW.created_at, 'unixepoch') <= strftime('%Y-%m', p.born || '-01', '+13 years'))\n\
         BEGIN SELECT RAISE(ABORT, 'too young'); END;\n",
    )
    .unwrap();
    let t0 = std::time::Instant::now();
    let (c69, o69) = elinvar(&[
        "discover",
        b69_s.to_str().unwrap(),
        "--tables",
        "takes",
        "--timeout",
        "2s",
    ]);
    let elapsed69 = t0.elapsed();
    assert!(
        c69 == 0 || c69 == 2,
        "B69 discover exited unexpectedly ({c69}): {o69}"
    );
    assert!(
        elapsed69.as_secs_f64() < 10.0,
        "B69 discover --timeout 2s overran ({elapsed69:?})"
    );

    // W30: `audit` on an 1,800-row dump with PK, UNIQUE, partial UNIQUE, FK, CHECK, and SqlDateFn
    // must complete in well under 10s (debug build).
    let w30_s = dir.join("w30.sql");
    std::fs::write(
        &w30_s,
        "CREATE TABLE people (id INTEGER PRIMARY KEY, email TEXT NOT NULL UNIQUE, born TEXT NOT NULL);\n\
         CREATE TABLE items (\n\
           id INTEGER PRIMARY KEY,\n\
           owner_id INTEGER NOT NULL REFERENCES people(id),\n\
           code TEXT NOT NULL UNIQUE,\n\
           kind TEXT NOT NULL CHECK (kind IN ('a', 'b')),\n\
           score INTEGER NOT NULL CHECK (score >= 0 AND score <= 10),\n\
           ended_at INTEGER\n\
         );\n\
         CREATE UNIQUE INDEX items_open_idx ON items (owner_id, kind) WHERE ended_at IS NULL;\n\
         CREATE TRIGGER item_age BEFORE INSERT ON items\n\
         WHEN EXISTS (SELECT 1 FROM people p WHERE p.id = NEW.owner_id AND strftime('%Y-%m', NEW.ended_at, 'unixepoch') <= strftime('%Y-%m', p.born || '-01', '+13 years'))\n\
         BEGIN SELECT RAISE(ABORT, 'too young'); END;\n",
    )
    .unwrap();
    let mut dump = String::new();
    for i in 1..=600 {
        dump.push_str(&format!(
            "INSERT INTO people (id, email, born) VALUES ({i}, 'u{i}@example.com', '2000-01');\n"
        ));
    }
    for i in 1..=1200 {
        let owner = ((i - 1) % 600) + 1;
        let kind = if i <= 600 { "a" } else { "b" };
        dump.push_str(&format!(
            "INSERT INTO items (id, owner_id, code, kind, score, ended_at) VALUES ({i}, {owner}, 'c{i}', '{kind}', 5, NULL);\n"
        ));
    }
    let w30_d = dir.join("w30_dump.sql");
    std::fs::write(&w30_d, &dump).unwrap();
    let t_w30 = std::time::Instant::now();
    let (cw30, ow30) = elinvar(&[
        "audit",
        w30_s.to_str().unwrap(),
        "--data",
        w30_d.to_str().unwrap(),
    ]);
    let elapsed_w30 = t_w30.elapsed();
    assert_eq!(cw30, 0, "W30 1,800-row audit must hold: {ow30}");
    assert!(
        elapsed_w30.as_secs_f64() < 10.0,
        "W30 1,800-row audit was too slow: {elapsed_w30:?}"
    );

    // B62: `fuzz --tables takes` populates diverse roles (including Alloy keyword `'open'`
    // and sponsored `'child'`) and reaches `takes` past `takes_not_listener`.
    if std::process::Command::new("sqlite3")
        .arg("--version")
        .output()
        .is_ok_and(|o| o.status.success())
    {
        let b62_s = dir.join("b62_pass17.sql");
        std::fs::write(
            &b62_s,
            "CREATE TABLE policies (id INTEGER PRIMARY KEY);\n\
             CREATE TABLE accounts (\n\
               id INTEGER PRIMARY KEY,\n\
               role TEXT NOT NULL CHECK (role IN ('listener', 'open', 'child')),\n\
               policy_id INTEGER REFERENCES policies(id),\n\
               sponsor_id INTEGER REFERENCES accounts(id),\n\
               CHECK (\n\
                 (role = 'listener' AND policy_id IS NULL AND sponsor_id IS NULL) OR\n\
                 (role = 'open' AND policy_id IS NOT NULL AND sponsor_id IS NULL) OR\n\
                 (role = 'child' AND policy_id IS NOT NULL AND sponsor_id IS NOT NULL)\n\
               )\n\
             );\n\
             CREATE TABLE takes (\n\
               id INTEGER PRIMARY KEY,\n\
               account_id INTEGER NOT NULL REFERENCES accounts(id)\n\
             );\n\
             CREATE TRIGGER takes_not_listener BEFORE INSERT ON takes\n\
             WHEN EXISTS (SELECT 1 FROM accounts a WHERE a.id = NEW.account_id AND a.role = 'listener')\n\
             BEGIN SELECT RAISE(ABORT, 'listeners cannot post takes'); END;\n",
        )
        .unwrap();
        let (cf, of) = elinvar(&[
            "fuzz",
            b62_s.to_str().unwrap(),
            "--tables",
            "takes",
            "--against",
            "sqlite3",
            "--scripts",
            "15",
            "--length",
            "10",
            "--seed",
            "1",
            "--json",
        ]);
        assert_eq!(cf, 0, "B62 pass17 fuzz failed: {of}");
        let fj: serde_json::Value = serde_json::from_str(&of).unwrap();
        assert_eq!(fj["verdict"], "agreed", "B62 pass17 disagreed: {fj}");
        let takes_rows = fj["rows_inserted"]["takes"].as_u64().unwrap_or(0);
        assert!(
            takes_rows > 0,
            "B62 pass17 fuzz must insert rows into takes past takes_not_listener: {fj}"
        );
    }

    let _ = std::fs::remove_dir_all(&dir);
}

/// AGENTS.md law 21: a tall expression tree is read or refused with a code,
/// never a stack overflow. Chains (`a + b + ...`, `x OR y OR ...`) are built
/// by loops, so the nesting limit of B34 does not see them, yet every later
/// pass recurses once per link.
#[test]
fn tall_expression_trees_are_read_or_refused_never_overflow() {
    let dir = std::env::temp_dir().join(format!(
        "elinvar_tall_{}_{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    let write = |name: &str, text: String| {
        let p = dir.join(name);
        std::fs::write(&p, text).unwrap();
        p.to_str().unwrap().to_string()
    };
    let union = |n: usize| {
        format!(
            "sig A {{}}\nrun {{ some {} }} for 2\n",
            vec!["A"; n].join(" + ")
        )
    };

    // Under the height limit: read and solved.
    let p = write("union_ok.als", union(19_000));
    let (c, out) = elinvar(&["run", &p, "--json"]);
    assert_eq!(c, 0, "{out}");
    let v: Value = serde_json::from_str(&out).unwrap();
    assert_eq!(v["verdict"], "found", "{out}");

    // Over it: a syntax error naming the limit.
    let p = write("union_tall.als", union(21_000));
    let (c, out) = elinvar(&["run", &p, "--json"]);
    assert_eq!(c, 3, "{out}");
    let v: Value = serde_json::from_str(&out).unwrap();
    assert_eq!(v["errors"][0]["code"], "als.syntax", "{out}");
    assert!(out.contains("maximum height of 20000"), "{out}");

    // SQL: a long OR chain under the limit is read.
    let ors = vec!["x > 0"; 19_000].join(" OR ");
    let p = write(
        "or_ok.sql",
        format!("CREATE TABLE t (x INTEGER CHECK ({ors}));\n"),
    );
    let (c, out) = elinvar(&["import", &p]);
    assert_eq!(c, 0, "{out}");
    // The column `x` is renamed: the model binds `x` itself.
    assert!(
        out.contains("not (some x_sql and int[x_sql] =< 0)"),
        "{out}"
    );

    // SQL: nesting and NOT chains over the limit are skipped with a reason.
    for (name, check) in [
        (
            "parens.sql",
            format!("{}x > 0{}", "(".repeat(30_000), ")".repeat(30_000)),
        ),
        ("nots.sql", format!("{}x > 0", "NOT ".repeat(30_000))),
    ] {
        let p = write(
            name,
            format!("CREATE TABLE t (x INTEGER CHECK ({check}));\n"),
        );
        let (c, out) = elinvar(&["import", &p, "--json"]);
        assert_eq!(c, 0, "{name}: {out}");
        assert!(out.contains("maximum height of 20000"), "{name}: {out}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// REQUIREMENTS.md section 8: `run --explain` with no instance names the
/// rules that, with the run's predicate, allow none.
#[test]
fn run_explain_names_the_rules_that_allow_no_instance() {
    let model = "sig P { knows: set P }\nfact Irreflexive { no knows & iden }\nfact Sym { knows = ~knows }\nrun SelfKnows { some knows & iden } for 3\n";
    let (code, out) = elinvar_stdin(&["run", "-", "--explain", "--json"], model);
    assert_eq!(code, 1, "{out}");
    let v: Value = serde_json::from_str(&out).unwrap();
    assert_eq!(v["verdict"], "none", "{out}");
    assert_eq!(v["core"]["used"], serde_json::json!(["fact Irreflexive"]));
    assert!(
        v["story"]
            .as_str()
            .unwrap()
            .contains("used rules: fact Irreflexive")
    );
}
