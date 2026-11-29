//! `cargo x <verb>`: every operation on the workspace (AGENTS.md law 31).

mod agents;
mod anchors;
mod fetch;
mod oracle;

use std::env;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};

const USAGE: &str = "usage: cargo x <verb>

verbs:
  fetch    check out the pinned upstream sources into target/upstream/
  fmt      format the workspace
  lint     clippy on all targets, warnings as errors
  test     workspace tests
  doc      rustdoc with warnings as errors, private items included, and every
           Markdown anchor link
  docs [--build]
           serve the mdbook in docs/, rebuilt on change, and open it in a
           browser; --build only builds it into target/book/
  verify   everything CI runs
  corpus   every corpus command and planted hole in a release build, slow
           ones included, with each command's time
  bench corpus [--save]
           the corpus's times beside the local baseline; --save stores them
           as the baseline in target/bench/
  oracle   run Alloy 6.2.0 on every corpus model and write corpus/expected.txt
           (needs Java: $JAVA, a JDK in target/oracle/jdk, or java on PATH)
  generate [--check]
           write the generated files: the result's JSON Schema and the table
           of error codes; --check fails if they are out of date
  agents --agent CMD | --check | --replay
           the agent suite: run CMD on each task in agents/tasks/ and replay
           its answer against the task's reference model; --check validates
           the tasks, as verify does; --replay re-scores the outputs saved in
           target/agents/
  msrv     the workspace's tests on the minimum supported Rust version (1.94)
  dist     build the release binary and package it with the licenses and
           SKILL.md into target/dist/
  bless <format>
           rewrite one format's golden files after an intended change;
           formats: instances, results";

/// The result of a verb: `Err` carries the name of the step that failed.
pub(crate) type Outcome = Result<(), String>;

fn main() -> ExitCode {
    let args: Vec<String> = env::args().skip(1).collect();
    let Some(verb) = args.first() else {
        eprintln!("{USAGE}");
        return ExitCode::FAILURE;
    };
    let rest = &args[1..];
    if !matches!(
        verb.as_str(),
        "docs" | "bench" | "bless" | "generate" | "agents"
    ) && !rest.is_empty()
    {
        eprintln!("cargo x {verb}: unexpected arguments {rest:?}\n\n{USAGE}");
        return ExitCode::FAILURE;
    }
    let root = workspace_root();
    let outcome = match verb.as_str() {
        "fetch" => fetch::fetch(&root),
        "fmt" => fmt(&root),
        "lint" => lint(&root),
        "test" => test(&root),
        "doc" => doc(&root),
        "docs" => match rest.iter().map(String::as_str).collect::<Vec<_>>()[..] {
            [] => docs(&root, true),
            ["--build"] => docs(&root, false),
            _ => {
                eprintln!("cargo x docs: expected no arguments or `--build`\n\n{USAGE}");
                return ExitCode::FAILURE;
            }
        },
        "verify" => verify(&root),
        "corpus" => corpus(&root).map(|_| ()),
        "dist" => dist(&root),
        "msrv" => msrv(&root),
        "agents" => match rest.iter().map(String::as_str).collect::<Vec<_>>()[..] {
            ["--check"] => agents::check(&root),
            ["--replay"] => agents::replay(&root),
            ["--agent", cmd] => agents::run(&root, cmd),
            _ => {
                eprintln!("cargo x agents: expected `--agent CMD` or `--check`\n\n{USAGE}");
                return ExitCode::FAILURE;
            }
        },
        "generate" => match rest.iter().map(String::as_str).collect::<Vec<_>>()[..] {
            [] => generate(&root, false),
            ["--check"] => generate(&root, true),
            _ => {
                eprintln!("cargo x generate: expected no arguments or `--check`\n\n{USAGE}");
                return ExitCode::FAILURE;
            }
        },
        "oracle" => oracle::oracle(&root),
        "bench" => match rest.iter().map(String::as_str).collect::<Vec<_>>()[..] {
            ["corpus"] => bench(&root, false),
            ["corpus", "--save"] => bench(&root, true),
            _ => {
                eprintln!("cargo x bench: expected `corpus` or `corpus --save`\n\n{USAGE}");
                return ExitCode::FAILURE;
            }
        },
        "bless" => match rest.iter().map(String::as_str).collect::<Vec<_>>()[..] {
            ["instances"] => bless(&root, "instances", "golden"),
            ["results"] => bless(&root, "results", "readme"),
            _ => {
                eprintln!("cargo x bless: expected a format: instances or results\n\n{USAGE}");
                return ExitCode::FAILURE;
            }
        },
        _ => {
            eprintln!("cargo x: unknown verb `{verb}`\n\n{USAGE}");
            return ExitCode::FAILURE;
        }
    };
    match outcome {
        Ok(()) => {
            println!("cargo x {verb}: ok");
            ExitCode::SUCCESS
        }
        Err(step) => {
            println!("cargo x {verb}: FAILED at {step}");
            ExitCode::FAILURE
        }
    }
}

fn workspace_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("xtask lives one level below the workspace root")
        .to_path_buf()
}

/// The cargo that launched us, so `cargo +<toolchain> x verify` checks that
/// toolchain throughout.
pub(crate) fn cargo(root: &Path) -> Command {
    let mut cmd = Command::new(env::var_os("CARGO").unwrap_or_else(|| OsString::from("cargo")));
    cmd.current_dir(root);
    cmd
}

/// Prints the command, runs it, and names `step` if it fails.
pub(crate) fn run(step: &str, cmd: &mut Command) -> Outcome {
    let program = Path::new(cmd.get_program())
        .file_stem()
        .unwrap_or(cmd.get_program())
        .to_string_lossy()
        .into_owned();
    let args: Vec<_> = cmd.get_args().map(|a| a.to_string_lossy()).collect();
    let envs: Vec<_> = cmd
        .get_envs()
        .filter_map(|(k, v)| Some(format!("{}={} ", k.to_string_lossy(), v?.to_string_lossy())))
        .collect();
    println!("$ {}{program} {}", envs.concat(), args.join(" "));
    match cmd.status() {
        Ok(status) if status.success() => Ok(()),
        Ok(status) => {
            eprintln!("{step}: {program} exited with {status}");
            Err(step.to_string())
        }
        Err(e) => {
            eprintln!("{step}: could not run {program}: {e}");
            Err(step.to_string())
        }
    }
}

fn fmt(root: &Path) -> Outcome {
    run("fmt", cargo(root).args(["fmt", "--all"]))
}

fn lint(root: &Path) -> Outcome {
    run(
        "lint",
        cargo(root).args([
            "clippy",
            "--workspace",
            "--all-targets",
            "--locked",
            "--",
            "-D",
            "warnings",
        ]),
    )
}

fn test(root: &Path) -> Outcome {
    run(
        "test",
        cargo(root).args(["test", "--workspace", "--locked"]),
    )
}

fn doc(root: &Path) -> Outcome {
    run(
        "doc",
        cargo(root)
            .args([
                "doc",
                "--workspace",
                "--all-features",
                "--no-deps",
                "--document-private-items",
                "--locked",
            ])
            .env("RUSTDOCFLAGS", "-D warnings"),
    )?;
    println!("$ check Markdown anchor links");
    anchors::check(root).map_err(|n| {
        eprintln!("doc: {n} broken Markdown links");
        "doc".to_string()
    })
}

/// The book in `docs/` (its `book.toml` names the output directory). mdbook
/// is a separate install, and CI does not build it.
fn docs(root: &Path, serve: bool) -> Outcome {
    if Command::new("mdbook").arg("--version").output().is_err() {
        eprintln!("docs: mdbook is not installed; install it with `cargo install mdbook`");
        return Err("docs".to_string());
    }
    let mut cmd = Command::new("mdbook");
    cmd.current_dir(root);
    if serve {
        cmd.args(["serve", "docs", "--open"]);
    } else {
        cmd.args(["build", "docs"]);
    }
    run("docs", &mut cmd)
}

fn verify(root: &Path) -> Outcome {
    run("fmt --check", cargo(root).args(["fmt", "--all", "--check"]))?;
    lint(root)?;
    test(root)?;
    doc(root)?;
    generate(root, true)?;
    agents::check(root)?;
    // AGENTS.md laws 6 and 10: licenses, advisories, and no C toolchain.
    run("deny", cargo(root).args(["deny", "--locked", "check"]))
}

/// Runs the corpus and the planted holes in a release build, slow commands
/// included (CORPUS.md section 3), and returns the lines that report each
/// command.
fn corpus(root: &Path) -> Result<Vec<String>, String> {
    let mut cmd = cargo(root);
    cmd.args([
        "test",
        "--release",
        "--locked",
        "--package",
        "elinvar",
        "--test",
        "corpus",
        "--test",
        "holes",
        "--",
        "--include-ignored",
        "--nocapture",
        "--test-threads=1",
    ]);
    let args: Vec<_> = cmd.get_args().map(|a| a.to_string_lossy()).collect();
    println!("$ cargo {}", args.join(" "));
    let output = cmd
        .output()
        .map_err(|e| format!("corpus: could not run cargo: {e}"))?;
    let stdout = String::from_utf8_lossy(&output.stdout);
    eprint!("{}", String::from_utf8_lossy(&output.stderr));
    print!("{stdout}");
    if !output.status.success() {
        return Err("corpus".to_string());
    }
    // The same models read as text, unmodified (CORPUS.md section 3).
    run(
        "corpus",
        cargo(root).args([
            "test",
            "--release",
            "--locked",
            "--package",
            "elinvar-als",
            "--test",
            "text",
            "--",
            "--include-ignored",
        ]),
    )?;
    Ok(stdout
        .lines()
        // The test harness may print `test name ... ` before the report.
        .filter_map(|l| l.find("corpus ").map(|i| l[i..].to_string()))
        .collect())
}

/// Maps a Rust-translated corpus command name to its `(file, index)` in
/// `corpus/expected.txt`, so `cargo x bench corpus` can show Alloy's recorded
/// time beside Elinvar's (R29).
fn alloy_key(name: &str) -> Option<(&'static str, usize)> {
    Some(match name {
        "addressBook1a run show for 3 but 1 Book" => ("book/chapter2/addressBook1a.als", 0),
        "buffer run" => ("examples/temporal/buffer.als", 0),
        "buffer check everyReceivedValueWasSent for 4" => ("examples/temporal/buffer.als", 1),
        "buffer check orderIsPreserved for 3" => ("examples/temporal/buffer.als", 2),
        "buffer run receiveWeakFairness" => ("examples/temporal/buffer.als", 3),
        "buffer check everySentValueWillBeReceived for 3" => ("examples/temporal/buffer.als", 4),
        "ceilingsAndFloors check BelowToo for 2 expect 1" => {
            ("examples/toys/ceilingsAndFloors.als", 0)
        }
        "ceilingsAndFloors check BelowToo' for 2 expect 0" => {
            ("examples/toys/ceilingsAndFloors.als", 1)
        }
        "ceilingsAndFloors check BelowToo' for 3 expect 1" => {
            ("examples/toys/ceilingsAndFloors.als", 2)
        }
        "ceilingsAndFloors check BelowToo'' for 6 expect 0" => {
            ("examples/toys/ceilingsAndFloors.als", 3)
        }
        "ceilingsAndFloors check BelowToo'' for 10 expect 0" => {
            ("examples/toys/ceilingsAndFloors.als", 4)
        }
        "filesystem check SomeDir" => ("book/chapter4/filesystem.als", 0),
        "filesystem check RootTop" => ("book/chapter4/filesystem.als", 1),
        "filesystem check FileInDir" => ("book/chapter4/filesystem.als", 2),
        "grandpa1 check NoSelfFather" => ("book/chapter4/grandpa1.als", 0),
        "grandpa1 run ownGrandpa for 4 Person" => ("book/chapter4/grandpa1.als", 1),
        "grandpa1 check NoSelfGrandpa for 4 Person" => ("book/chapter4/grandpa1.als", 2),
        "grandpa2 check NoSelfFather" => ("book/chapter4/grandpa2.als", 0),
        "grandpa2 run ownGrandpa for 4 Person" => ("book/chapter4/grandpa2.als", 1),
        "grandpa3 check NoSelfFather" => ("book/chapter4/grandpa3.als", 0),
        "grandpa3 run ownGrandpa for 4 Person" => ("book/chapter4/grandpa3.als", 1),
        "grandpa3 check Same" => ("book/chapter4/grandpa3.als", 2),
        "lists check FalseAssertion" => ("book/chapter5/lists.als", 0),
        "marksweepgc check Soundness1 for 3 expect 0" => ("examples/systems/marksweepgc.als", 0),
        "marksweepgc check Soundness2 for 3 expect 0" => ("examples/systems/marksweepgc.als", 1),
        "marksweepgc check Completeness for 3 expect 0" => ("examples/systems/marksweepgc.als", 2),
        "sets1 check Closed" => ("book/chapter5/sets1.als", 0),
        "sets2 check Closed for 4 Element, 16 Set" => ("book/chapter5/sets2.als", 0),
        "trash run example" => ("examples/temporal/trash.als", 0),
        "trash check restoreAfterDelete for 10 steps" => ("examples/temporal/trash.als", 1),
        _ => return None,
    })
}

/// Alloy's recorded run times from `corpus/expected.txt` (ms, JVM startup
/// included), keyed by `(file, command index)`.
fn alloy_times(root: &Path) -> std::collections::BTreeMap<(String, usize), u128> {
    let mut out = std::collections::BTreeMap::new();
    let Ok(text) = std::fs::read_to_string(root.join("corpus/expected.txt")) else {
        return out;
    };
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let cols: Vec<&str> = line.split('\t').collect();
        if cols.len() >= 5
            && let (Ok(idx), Ok(ms)) = (cols[1].parse::<usize>(), cols[4].parse::<u128>())
        {
            out.insert((cols[0].to_string(), idx), ms);
        }
    }
    out
}

/// R29: each corpus command's time beside Alloy's recorded time in
/// `corpus/expected.txt` and the stored local baseline. Fails only if the
/// corpus fails.
fn bench(root: &Path, save: bool) -> Outcome {
    let lines = corpus(root)?;
    let times: Vec<(String, u128)> = lines
        .iter()
        .filter_map(|l| {
            let (name, rest) = l.strip_prefix("corpus ")?.split_once(": ")?;
            let ms = rest
                .split(" in ")
                .nth(1)?
                .split(" ms")
                .next()?
                .parse()
                .ok()?;
            Some((name.to_string(), ms))
        })
        .collect();
    let alloy = alloy_times(root);
    let dir = root.join("target/bench");
    let path = dir.join("corpus.txt");
    let baseline: Vec<(String, u128)> = std::fs::read_to_string(&path)
        .unwrap_or_default()
        .lines()
        .filter_map(|l| {
            let (ms, name) = l.split_once(' ')?;
            Some((name.to_string(), ms.parse().ok()?))
        })
        .collect();
    println!(
        "\n{:>9} {:>9} {:>9} {:>9}  command",
        "ms", "alloy_ms", "baseline", "delta"
    );
    for (name, ms) in &times {
        let alloy_col = alloy_key(name)
            .and_then(|(f, i)| alloy.get(&(f.to_string(), i)).copied())
            .map_or_else(|| "-".to_string(), |a| a.to_string());
        let (base_col, delta_col) = match baseline.iter().find(|(n, _)| n == name) {
            Some((_, b)) => {
                let d = *ms as i128 - *b as i128;
                let delta = if d > 0 {
                    format!("+{d}")
                } else {
                    d.to_string()
                };
                (b.to_string(), delta)
            }
            None => ("-".to_string(), "-".to_string()),
        };
        println!("{ms:>9} {alloy_col:>9} {base_col:>9} {delta_col:>9}  {name}");
    }
    println!("alloy_ms is from corpus/expected.txt (includes JVM startup).");
    if save {
        let text: String = times.iter().map(|(n, ms)| format!("{ms} {n}\n")).collect();
        std::fs::create_dir_all(&dir).map_err(|e| format!("bench: {e}"))?;
        std::fs::write(&path, text).map_err(|e| format!("bench: {e}"))?;
        println!("saved the baseline in {}", path.display());
    }
    Ok(())
}

/// AGENTS.md law 30: golden files change only through this verb.
fn bless(root: &Path, format: &str, test: &str) -> Outcome {
    run(
        "bless",
        cargo(root)
            .args(["test", "--locked", "--package", "elinvar", "--test", test])
            .env("ELINVAR_BLESS", format),
    )
}

/// The generated files and their contents (AGENTS.md law 31, R31).
fn generated(root: &Path) -> Result<Vec<(&'static str, String)>, String> {
    let mut codes = String::from(
        "# Error codes\n\n\
         Generated by `cargo x generate` from the code tables of `elinvar-logic`,\n\
         `elinvar`, and `elinvar-als`; do not edit. Each is specified in [LOGIC.md](LOGIC.md), and every\n\
         error carries its code, a message with the names and numbers involved, its\n\
         fix, and its place (AGENTS.md law 21).\n\n\
         | Code | When | Fix |\n|---|---|---|\n",
    );
    for c in elinvar::codes().chain(elinvar_als::ALS_CODES) {
        codes.push_str(&format!("| `{}` | {} | {} |\n", c.code, c.when, c.fix));
    }
    let skill = std::fs::read_to_string(root.join("skills/elinvar/SKILL.md"))
        .map_err(|e| format!("generate: skills/elinvar/SKILL.md: {e}"))?;
    Ok(vec![
        (
            "docs/schema/result-v1.json",
            elinvar::RESULT_SCHEMA.to_string(),
        ),
        ("docs/CODES.md", codes),
        ("crates/elinvar-cli/src/SKILL.md", skill),
    ])
}

fn generate(root: &Path, check: bool) -> Outcome {
    let mut stale = Vec::new();
    for (path, text) in generated(root)? {
        let full = root.join(path);
        let current = std::fs::read_to_string(&full).unwrap_or_default();
        if current == text {
            continue;
        }
        if check {
            stale.push(path);
        } else {
            if let Some(dir) = full.parent() {
                std::fs::create_dir_all(dir).map_err(|e| format!("generate: {e}"))?;
            }
            std::fs::write(&full, text).map_err(|e| format!("generate: {e}"))?;
            println!("wrote {path}");
        }
    }
    if stale.is_empty() {
        if check {
            println!("$ check generated files are current");
        }
        Ok(())
    } else {
        eprintln!(
            "generate: out of date, run `cargo x generate`: {}",
            stale.join(", ")
        );
        Err("generate --check".to_string())
    }
}

/// Builds the release binary and packages it with the licenses, the
/// notices, the README, and `SKILL.md` (DESIGN.md section 9.7).
fn dist(root: &Path) -> Outcome {
    run(
        "dist",
        cargo(root).args(["build", "--release", "--locked", "--package", "elinvar-cli"]),
    )?;
    let version = env!("CARGO_PKG_VERSION");
    let dir = root.join(format!("target/dist/elinvar-{version}"));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("skills/elinvar")).map_err(|e| format!("dist: {e}"))?;
    let exe = if cfg!(windows) {
        "elinvar.exe"
    } else {
        "elinvar"
    };
    let files = [
        (format!("target/release/{exe}"), exe.to_string()),
        ("LICENSE-MIT".to_string(), "LICENSE-MIT".to_string()),
        ("LICENSE-APACHE".to_string(), "LICENSE-APACHE".to_string()),
        ("NOTICES.md".to_string(), "NOTICES.md".to_string()),
        ("README.md".to_string(), "README.md".to_string()),
        (
            "skills/elinvar/SKILL.md".to_string(),
            "skills/elinvar/SKILL.md".to_string(),
        ),
    ];
    for (from, to) in files {
        println!("$ copy {from} {}", dir.join(&to).display());
        std::fs::copy(root.join(&from), dir.join(&to)).map_err(|e| format!("dist: {from}: {e}"))?;
    }
    Ok(())
}

/// AGENTS.md law 9: the tests on the minimum supported Rust version.
fn msrv(root: &Path) -> Outcome {
    let version = "1.94.0";
    run(
        "msrv",
        Command::new("cargo")
            .current_dir(root)
            .arg(format!("+{version}"))
            .args(["test", "--workspace", "--locked"])
            .env("CARGO_TARGET_DIR", root.join("target/msrv")),
    )
}
