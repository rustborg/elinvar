//! `elinvar serve --mcp`: the verbs as Model Context Protocol tools over
//! stdio, one JSON-RPC message per line (DESIGN.md section 9.7). An
//! adapter: it keeps no state, and does nothing the command line cannot.

use crate::verbs::{self, Output, Overrides};
use serde_json::{Value, json};
use std::io::{BufRead, Write};

const PROTOCOL: &str = "2025-06-18";

fn model_props() -> Value {
    json!({
        "model": { "type": "string", "description": "the model, as Alloy 6 text in the subset of LOGIC.md section 15" },
        "command": { "type": "string", "description": "the command to run, by name; all of this kind when absent" },
        "scope": { "type": "integer", "minimum": 0, "description": "the scope of every top-level signature the command does not name" },
        "steps": { "type": "integer", "minimum": 1, "description": "at most this many states in a trace" },
        "budget": { "type": "integer", "minimum": 1, "description": "at most this many solver conflicts per solve" },
        "explain": { "type": "boolean", "description": "on holds or vacuous checks, extract the minimal unsat core of rules that established the verdict" }
    })
}

fn tools() -> Value {
    json!([
        {
            "name": "check",
            "description": "Check every assertion of a model, or the one named. Each result is holds (up to the scope), counterexample (shrunk, as a story and as data), vacuous (the rules allow no case: fix the rules), or unknown (budget ran out).",
            "inputSchema": { "type": "object", "properties": model_props(), "required": ["model"] }
        },
        {
            "name": "run",
            "description": "Find an instance of every run command of a model, or the one named.",
            "inputSchema": { "type": "object", "properties": model_props(), "required": ["model"] }
        },
        {
            "name": "diff",
            "description": "Compare two Alloy models sharing the same signatures and fields, finding minimal shrunk cases allowed by one and forbidden by the other.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "old_model": { "type": "string", "description": "the old model text" },
                    "new_model": { "type": "string", "description": "the new model text" },
                    "scope": { "type": "integer", "minimum": 0, "description": "scope per top-level signature (default 3)" },
                    "steps": { "type": "integer", "minimum": 1, "description": "at most this many states in a trace" },
                    "budget": { "type": "integer", "minimum": 1, "description": "at most this many solver conflicts per solve" }
                },
                "required": ["old_model", "new_model"]
            }
        },
        {
            "name": "import_sql",
            "description": "Import SQL DDL (CREATE TABLE, PRIMARY KEY, NOT NULL, UNIQUE, FOREIGN KEY / REFERENCES, CHECK) into an Alloy 6 model in Elinvar's subset.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "sql": { "type": "string", "description": "SQL DDL schema text" }
                },
                "required": ["sql"]
            }
        },
        {
            "name": "render",
            "description": "Render an instance or trace from a check or run result as Graphviz DOT or Mermaid.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "result": { "type": "object", "description": "one result object from check or run" },
                    "format": { "type": "string", "enum": ["dot", "mermaid"], "description": "output diagram format (default dot)" },
                    "state": { "type": "integer", "minimum": 0, "description": "for a trace, render only this state" }
                },
                "required": ["result"]
            }
        },
        {
            "name": "eval",
            "description": "Evaluate an expression or formula on the instance or trace of a result from check or run, at a state, without solving again.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "model": { "type": "string", "description": "the model text the result came from" },
                    "result": { "type": "object", "description": "one result object from check or run" },
                    "expression": { "type": "string", "description": "an expression or formula in the model" },
                    "state": { "type": "integer", "minimum": 0, "description": "the state, from 0" }
                },
                "required": ["model", "result", "expression"]
            }
        },
        {
            "name": "explain",
            "description": "Explain an error code, give the result's JSON Schema (schema:result), print the embedded agent guide (skill), or list every code.",
            "inputSchema": {
                "type": "object",
                "properties": { "code": { "type": "string" } }
            }
        }
    ])
}

fn call(name: &str, args: &Value) -> Result<Output, String> {
    let model = || {
        args["model"]
            .as_str()
            .ok_or_else(|| "`model` must be the model's text".to_string())
    };
    let over = Overrides {
        scope: args["scope"].as_u64().map(|n| n as usize),
        steps: args["steps"].as_u64().map(|n| n as usize),
        budget: args["budget"].as_u64(),
        explain: args["explain"].as_bool().unwrap_or(false),
    };
    match name {
        "check" | "run" => {
            let verb = if name == "check" { "check" } else { "run" };
            Ok(verbs::solve(
                verb,
                "model.als",
                model()?,
                args["command"].as_str(),
                over,
            ))
        }
        "diff" => {
            let old = args["old_model"]
                .as_str()
                .ok_or("`old_model` must be the old model's text")?;
            let new = args["new_model"]
                .as_str()
                .ok_or("`new_model` must be the new model's text")?;
            Ok(verbs::diff("old.als", old, "new.als", new, over))
        }
        "import_sql" => {
            let sql = args["sql"].as_str().ok_or("`sql` must be SQL DDL text")?;
            Ok(verbs::import_sql("schema.sql", sql))
        }
        "render" => {
            let format = match args["format"].as_str() {
                None | Some("dot") => elinvar::DiagramFormat::Dot,
                Some("mermaid") => elinvar::DiagramFormat::Mermaid,
                Some(other) => return Err(format!("unknown format `{other}`")),
            };
            let state = args["state"].as_u64().map(|n| n as usize);
            Ok(verbs::render(&args["result"], format, state))
        }
        "eval" => {
            let expr = args["expression"]
                .as_str()
                .ok_or("`expression` must be text")?;
            let state = args["state"].as_u64().unwrap_or(0) as usize;
            Ok(verbs::eval(
                "model.als",
                model()?,
                &args["result"],
                expr,
                state,
            ))
        }
        "explain" => Ok(verbs::explain(args["code"].as_str())),
        other => Err(format!("no tool `{other}`")),
    }
}

fn respond(id: &Value, result: Result<Value, (i64, String)>) -> Value {
    match result {
        Ok(r) => json!({ "jsonrpc": "2.0", "id": id, "result": r }),
        Err((code, message)) => {
            json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message } })
        }
    }
}

/// Answers one message; `None` for a notification.
pub fn handle(msg: &Value) -> Option<Value> {
    let id = msg.get("id")?.clone();
    let method = msg["method"].as_str().unwrap_or("");
    let result = match method {
        "initialize" => Ok(json!({
            "protocolVersion": PROTOCOL,
            "capabilities": { "tools": {} },
            "serverInfo": { "name": "elinvar", "version": env!("CARGO_PKG_VERSION") }
        })),
        "ping" => Ok(json!({})),
        "tools/list" => Ok(json!({ "tools": tools() })),
        "tools/call" => {
            let name = msg["params"]["name"].as_str().unwrap_or("");
            match call(name, &msg["params"]["arguments"]) {
                Ok(out) => Ok(json!({
                    "content": [{ "type": "text", "text": out.json.to_string() }],
                    "structuredContent": if out.json.is_object() { out.json.clone() } else { json!({ "results": out.json }) },
                    "isError": false
                })),
                Err(m) => Ok(json!({
                    "content": [{ "type": "text", "text": m }],
                    "isError": true
                })),
            }
        }
        other => Err((-32601, format!("no method `{other}`"))),
    };
    Some(respond(&id, result))
}

/// Serves until stdin closes.
pub fn serve() {
    let stdin = std::io::stdin();
    let mut stdout = std::io::stdout();
    for line in stdin.lock().lines() {
        let Ok(line) = line else { break };
        if line.trim().is_empty() {
            continue;
        }
        let reply = match serde_json::from_str::<Value>(&line) {
            Ok(msg) => handle(&msg),
            Err(e) => Some(json!({
                "jsonrpc": "2.0",
                "id": null,
                "error": { "code": -32700, "message": format!("not JSON: {e}") }
            })),
        };
        if let Some(r) = reply {
            let _ = writeln!(stdout, "{r}");
            let _ = stdout.flush();
        }
    }
}
