//! DESIGN.md sections 9.3 and 9.7: the command line and the MCP server, run
//! as a user or an agent runs them.

#![allow(clippy::unwrap_used)] // test helpers, as clippy.toml allows in tests

use serde_json::Value;
use std::io::Write;
use std::process::{Command, Stdio};

const BIN: &str = env!("CARGO_BIN_EXE_elinvar");

fn hole(name: &str) -> String {
    format!("{}/../../corpus/holes/{name}", env!("CARGO_MANIFEST_DIR"))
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
    let file = hole("hierarchy.als");
    let (code, text) = elinvar(&["check", &file, "EveryoneHasATop"]);
    assert_eq!(code, 1, "{text}");
    assert!(text.contains("COUNTEREXAMPLE"));
    let (code, json) = elinvar(&["check", &file, "EveryoneHasATop", "--json"]);
    assert_eq!(code, 1);
    let v: Value = serde_json::from_str(&json).unwrap();
    assert_eq!(v["verdict"], "counterexample");
    assert_eq!(v["elinvar"], 1);
    let (code, _) = elinvar(&["check", &file, "check$2"]);
    assert_eq!(code, 0);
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
    let (code, _) = elinvar(&["check", &hole("hierarchy.als"), "NoSuch"]);
    assert_eq!(code, 3);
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
    let file = hole("sharing.als");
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
        "check", "run", "diff", "import", "render", "eval", "explain", "serve",
    ] {
        let (code, text) = elinvar(&[verb, "--help"]);
        assert_eq!(code, 0, "{verb}");
        assert!(text.starts_with("elinvar"), "{verb}");
    }
}

#[test]
fn mcp_session() {
    let mut child = Command::new(BIN)
        .args(["serve", "--mcp"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let model = std::fs::read_to_string(hole("access.als")).unwrap();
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
            "elinvar://schema/result-v1.json"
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
}

#[test]
fn render_dot_and_mermaid_for_instance_and_trace() {
    let dir = std::env::temp_dir().join(format!("elinvar-cli-render-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();

    // Static instance (hierarchy counterexample).
    let (_, json) = elinvar(&["check", &hole("hierarchy.als"), "EveryoneHasATop", "--json"]);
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
    let (_, json) = elinvar(&["check", &hole("sharing.als"), "NotesNeedAccess", "--json"]);
    let trace_res = dir.join("sharing.json");
    std::fs::write(&trace_res, json).unwrap();
    let (code, dot) = elinvar(&["render", trace_res.to_str().unwrap(), "--dot"]);
    assert_eq!(code, 0, "{dot}");
    assert!(dot.contains("subgraph cluster_state_0"));
    assert!(dot.contains("subgraph cluster_state_3"));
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

    // 4. Structured JSON errors on bad flags, unknown verbs, and missing files.
    for args in [
        &["check", "--json", "--bogus"][..],
        &["check", "/nonexistent-elinvar-model.als", "--json"][..],
        &["nosuchverb", "--json"][..],
    ] {
        let (code, out) = elinvar(args);
        assert_eq!(code, 3, "{args:?}: {out}");
        let v: Value = serde_json::from_str(&out).unwrap();
        assert_eq!(v["elinvar"], 1);
        assert!(v["error"].as_str().is_some());
    }
}
