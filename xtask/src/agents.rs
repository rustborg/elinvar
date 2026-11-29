//! The agent suite (DESIGN.md section 9.8, R35): designs told in prose,
//! each with a reference model. An agent passes a task with a hole when the
//! counterexample it reports replays against the reference, and a task
//! without one when it reports that the promise holds.

use crate::Outcome;
use serde_json::Value;
use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};

struct Task {
    name: String,
    model: String,
    command: String,
    hole: bool,
    prose: String,
}

fn tasks(root: &Path) -> Result<Vec<Task>, String> {
    let dir = root.join("agents/tasks");
    let mut paths: Vec<_> = std::fs::read_dir(&dir)
        .map_err(|e| format!("agents: {}: {e}", dir.display()))?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().is_some_and(|x| x == "md"))
        .collect();
    paths.sort();
    paths
        .into_iter()
        .map(|p| {
            let text = std::fs::read_to_string(&p).map_err(|e| format!("agents: {e}"))?;
            let name = p
                .file_stem()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned();
            let (header, prose) = text
                .strip_prefix("---\n")
                .and_then(|t| t.split_once("\n---\n"))
                .ok_or_else(|| format!("agents: {name}: no `---` header"))?;
            let field = |k: &str| {
                header
                    .lines()
                    .find_map(|l| l.strip_prefix(&format!("{k}: ")))
                    .map(str::to_string)
                    .ok_or_else(|| format!("agents: {name}: no `{k}`"))
            };
            Ok(Task {
                model: field("model")?,
                command: field("command")?,
                hole: field("hole")? == "true",
                prose: prose.trim().to_string(),
                name,
            })
        })
        .collect()
}

/// Whether an answer passes a task.
fn passes(root: &Path, task: &Task, answer: &Value) -> Result<bool, String> {
    if !task.hole {
        return Ok(answer["verdict"] == "holds");
    }
    let text = std::fs::read_to_string(root.join(&task.model)).map_err(|e| e.to_string())?;
    elinvar_cli::verbs::replay(&task.model, &text, &task.command, answer)
}

/// Validates the tasks: each reference command gives the expected verdict,
/// and for a task with a hole, the reference's own counterexample replays.
pub fn check(root: &Path) -> Outcome {
    println!("$ check the agent suite's tasks");
    let all = tasks(root)?;
    for t in &all {
        let text =
            std::fs::read_to_string(root.join(&t.model)).map_err(|e| format!("agents: {e}"))?;
        let out = elinvar_cli::verbs::solve(
            "check",
            &t.model,
            &text,
            Some(&t.command),
            Default::default(),
        );
        let want = if t.hole { "counterexample" } else { "holds" };
        if out.json["verdict"] != want {
            eprintln!(
                "agents: {}: the reference gives {}, not {want}",
                t.name, out.json["verdict"]
            );
            return Err("agents --check".to_string());
        }
        if !passes(root, t, &out.json)? {
            eprintln!(
                "agents: {}: the reference's own answer does not pass",
                t.name
            );
            return Err("agents --check".to_string());
        }
    }
    println!("  {} tasks valid", all.len());
    Ok(())
}

const INSTRUCTIONS: &str = "You have the `elinvar` command line (its path is in the ELINVAR \
environment variable) and its guide, SKILL.md (its path is in ELINVAR_SKILL). Model the \
design below as Alloy, with the names it gives, and check it. As your final answer, print \
the JSON of the one result of `elinvar check --json` that settles the question, and \
nothing after it.";

/// Runs the suite with an agent: `cmd` is run by the shell once per task,
/// with the prompt on stdin. Records the agent's baseline in
/// `target/agents/`.
pub fn run(root: &Path, cmd: &str) -> Outcome {
    crate::run(
        "agents",
        crate::cargo(root).args(["build", "--release", "--locked", "--package", "elinvar-cli"]),
    )?;
    let exe = root.join("target/release/elinvar");
    let skill = root.join("skills/elinvar/SKILL.md");
    let mut passed = 0;
    let all = tasks(root)?;
    let mut lines = Vec::new();
    for t in &all {
        let prompt = format!("{INSTRUCTIONS}\n\n{}\n", t.prose);
        println!("$ sh -c '{cmd}'  < task {}", t.name);
        let mut child = Command::new("sh")
            .args(["-c", cmd])
            .env("ELINVAR", &exe)
            .env("ELINVAR_SKILL", &skill)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .map_err(|e| format!("agents: cannot run the agent: {e}"))?;
        if let Some(mut stdin) = child.stdin.take() {
            let _ = stdin.write_all(prompt.as_bytes());
        }
        let out = child
            .wait_with_output()
            .map_err(|e| format!("agents: {e}"))?;
        let stdout = String::from_utf8_lossy(&out.stdout);
        // The last JSON object the agent printed is its answer.
        let answer = stdout
            .match_indices('{')
            .filter_map(|(i, _)| serde_json::from_str::<Value>(stdout[i..].trim()).ok())
            .next()
            .unwrap_or(Value::Null);
        let dir = root.join("target/agents");
        std::fs::create_dir_all(&dir).map_err(|e| format!("agents: {e}"))?;
        std::fs::write(dir.join(format!("{}.out", t.name)), stdout.as_bytes())
            .map_err(|e| format!("agents: {e}"))?;
        let ok = passes(root, t, &answer).unwrap_or(false);
        passed += usize::from(ok);
        let line = format!("{} {}", if ok { "pass" } else { "fail" }, t.name);
        println!("  {line}");
        lines.push(line);
    }
    let summary = format!("{passed} of {} tasks passed by `{cmd}`", all.len());
    println!("{summary}");
    let dir = root.join("target/agents");
    std::fs::create_dir_all(&dir).map_err(|e| format!("agents: {e}"))?;
    let slug: String = cmd
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
        .collect();
    std::fs::write(
        dir.join(format!("{slug}.txt")),
        format!("{summary}\n{}\n", lines.join("\n")),
    )
    .map_err(|e| format!("agents: {e}"))?;
    Ok(())
}
