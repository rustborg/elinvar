//! `cargo x <verb>`: every operation on the workspace (AGENTS.md law 31).

mod agents;
mod anchors;
mod bench;
mod coverage;
mod crap;
mod fetch;
mod kani;
mod mutants;
mod oracle;
mod verus;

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
  bench corpus [--save] | micro [--save] | profile FILE
           the corpus's times beside Alloy and baseline, microbenchmarks, or
           per-command profiling; --save stores the baseline in target/bench/
  oracle [--only FILE]
           run Alloy 6.2.0 on every corpus model and write corpus/expected.txt;
           with --only, on that model alone, keeping the other answers
           (needs Java: $JAVA, a JDK in target/oracle/jdk, or java on PATH)
  generate [--check]
           write the generated files: the result's JSON Schema, the table
           of error codes, embedded SKILL.md, and crate license copies;
           --check fails if they are out of date
  agents --agent CMD | --check | --replay
           the agent suite: run CMD on each task in agents/tasks/ and replay
           its answer against the task's reference model; --check validates
           the tasks, as verify does; --replay re-scores the outputs saved in
           target/agents/
  msrv     the workspace's tests on the minimum supported Rust version (1.94)
  package  verify crates.io packaging and feature matrix for all publishable
           crates
  coverage [--html] [--min N]
           run cargo-llvm-cov across the workspace into target/coverage/
  crap [--max N]
           compute Change Risk Anti-Patterns (CRAP) score per function from
           target/coverage/lcov.info
  mutants [--package CRATE] [--in-diff]
           run cargo-mutants using mutants.toml into target/mutants/
  kani     run optional Kani bounded model-checking harnesses
  verus    run the optional Verus verifier over proofs/
  dist [--tag vX.Y.Z]
           build the release binary and package it with the licenses,
           archive, and SHA-256 checksum into target/dist/; with --tag,
           first check that the tag names the workspace version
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
        "docs"
            | "bench"
            | "bless"
            | "generate"
            | "agents"
            | "coverage"
            | "crap"
            | "mutants"
            | "kani"
            | "dist"
            | "oracle"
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
        "dist" => match rest.iter().map(String::as_str).collect::<Vec<_>>()[..] {
            [] => dist(&root, None),
            ["--tag", tag] => dist(&root, Some(tag)),
            _ => {
                eprintln!("cargo x dist: expected no arguments or `--tag vX.Y.Z`\n\n{USAGE}");
                return ExitCode::FAILURE;
            }
        },
        "msrv" => msrv(&root),
        "package" => package(&root),
        "coverage" => match rest.iter().map(String::as_str).collect::<Vec<_>>()[..] {
            [] => coverage::coverage(&root, false, None),
            ["--html"] => coverage::coverage(&root, true, None),
            ["--min", n] => match n.parse::<f64>() {
                Ok(v) => coverage::coverage(&root, false, Some(v)),
                Err(_) => {
                    eprintln!("cargo x coverage: `--min` needs a number\n\n{USAGE}");
                    return ExitCode::FAILURE;
                }
            },
            ["--html", "--min", n] | ["--min", n, "--html"] => match n.parse::<f64>() {
                Ok(v) => coverage::coverage(&root, true, Some(v)),
                Err(_) => {
                    eprintln!("cargo x coverage: `--min` needs a number\n\n{USAGE}");
                    return ExitCode::FAILURE;
                }
            },
            _ => {
                eprintln!(
                    "cargo x coverage: expected no arguments, `--html`, and/or `--min N`\n\n{USAGE}"
                );
                return ExitCode::FAILURE;
            }
        },
        "crap" => match rest.iter().map(String::as_str).collect::<Vec<_>>()[..] {
            [] => crap::run_crap(&root, None),
            ["--max", n] => match n.parse::<f64>() {
                Ok(v) => crap::run_crap(&root, Some(v)),
                Err(_) => {
                    eprintln!("cargo x crap: `--max` needs a number\n\n{USAGE}");
                    return ExitCode::FAILURE;
                }
            },
            _ => {
                eprintln!("cargo x crap: expected no arguments or `--max N`\n\n{USAGE}");
                return ExitCode::FAILURE;
            }
        },
        "mutants" => {
            let borrowed: Vec<&str> = rest.iter().map(String::as_str).collect();
            mutants::run_mutants(&root, &borrowed)
        }
        "kani" => {
            let borrowed: Vec<&str> = rest.iter().map(String::as_str).collect();
            kani::run_kani(&root, &borrowed)
        }
        "verus" => verus::run_verus(&root),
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
        "oracle" => match rest.iter().map(String::as_str).collect::<Vec<_>>()[..] {
            [] => oracle::oracle(&root, None),
            ["--only", file] => oracle::oracle(&root, Some(file)),
            _ => {
                eprintln!("cargo x oracle: expected no arguments or `--only FILE`\n\n{USAGE}");
                return ExitCode::FAILURE;
            }
        },
        "bench" => match rest.iter().map(String::as_str).collect::<Vec<_>>()[..] {
            ["corpus"] => bench::bench_corpus(&root, false),
            ["corpus", "--save"] => bench::bench_corpus(&root, true),
            ["micro"] => bench::bench_micro(&root, false),
            ["micro", "--save"] => bench::bench_micro(&root, true),
            ["profile", file] => bench::bench_profile(&root, file),
            _ => {
                eprintln!(
                    "cargo x bench: expected `corpus [--save]`, `micro [--save]`, or `profile FILE`\n\n{USAGE}"
                );
                return ExitCode::FAILURE;
            }
        },
        "bless" => match rest.iter().map(String::as_str).collect::<Vec<_>>()[..] {
            ["instances"] => bless(&root, "instances", "elinvar-engine", "golden"),
            ["results"] => bless(&root, "results", "elinvar", "readme"),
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
    use std::io::Write as _;
    match outcome {
        Ok(()) => {
            let _ = writeln!(std::io::stdout(), "cargo x {verb}: ok");
            ExitCode::SUCCESS
        }
        Err(step) => {
            let _ = writeln!(std::io::stdout(), "cargo x {verb}: FAILED at {step}");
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
pub(crate) fn corpus(root: &Path) -> Result<Vec<String>, String> {
    let mut cmd = cargo(root);
    cmd.args([
        "test",
        "--release",
        "--locked",
        "--package",
        "elinvar-engine",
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
        cargo(root)
            .args([
                "test",
                "--release",
                "--locked",
                "--package",
                "elinvar-als",
                "--test",
                "text",
                "--",
                "--include-ignored",
            ])
            // Alloy's models must be there, not skipped (CORPUS.md section 3).
            .env("ELINVAR_UPSTREAM", "required"),
    )?;
    Ok(stdout
        .lines()
        // The test harness may print `test name ... ` before the report.
        .filter_map(|l| l.find("corpus ").map(|i| l[i..].to_string()))
        .collect())
}

/// Verifies crates.io packaging and feature combinations (`--no-default-features`
/// and `--all-features`) for all publishable crates.
fn package(root: &Path) -> Outcome {
    run(
        "check --no-default-features",
        cargo(root).args([
            "check",
            "--package",
            "elinvar-engine",
            "--no-default-features",
            "--locked",
        ]),
    )?;
    run(
        "clippy --all-features",
        cargo(root).args([
            "clippy",
            "--workspace",
            "--all-features",
            "--all-targets",
            "--locked",
            "--",
            "-D",
            "warnings",
        ]),
    )?;
    // Verify packaging in a fresh target directory so stale tmp-registry
    // artifacts from an earlier uncommitted run cannot mask edits.
    let pkg_target = root.join("target/package-verify");
    let _ = std::fs::remove_dir_all(&pkg_target);
    run(
        "package",
        cargo(root)
            .args([
                "package",
                "--workspace",
                "--exclude",
                "xtask",
                "--locked",
                "--allow-dirty",
            ])
            .env("CARGO_TARGET_DIR", &pkg_target),
    )
}

/// AGENTS.md law 30: golden files change only through this verb.
fn bless(root: &Path, format: &str, package: &str, test: &str) -> Outcome {
    run(
        "bless",
        cargo(root)
            .args(["test", "--locked", "--package", package, "--test", test])
            .env("ELINVAR_BLESS", format),
    )
}

/// The generated files and their contents (AGENTS.md law 31, R31).
fn generated(root: &Path) -> Result<Vec<(&'static str, String)>, String> {
    let mut codes = String::from(
        "# Error codes\n\n\
         Generated by `cargo x generate` from the code tables of `elinvar-logic`,\n\
         `elinvar-engine`, `elinvar-als`, and `elinvar`; do not edit. Each is specified in [LOGIC.md](LOGIC.md), and every\n\
         error carries its code, a message with the names and numbers involved, its\n\
         fix, and its place (AGENTS.md law 21).\n\n\
         | Code | When | Fix |\n|---|---|---|\n",
    );
    for c in elinvar::codes()
        .chain(elinvar_als::ALS_CODES)
        .chain(elinvar::cli::verbs::CLI_CODES)
    {
        codes.push_str(&format!("| `{}` | {} | {} |\n", c.code, c.when, c.fix));
    }
    let skill = std::fs::read_to_string(root.join("skills/elinvar/SKILL.md"))
        .map_err(|e| format!("generate: skills/elinvar/SKILL.md: {e}"))?;
    let license_mit = std::fs::read_to_string(root.join("LICENSE-MIT"))
        .map_err(|e| format!("generate: LICENSE-MIT: {e}"))?;
    let license_apache = std::fs::read_to_string(root.join("LICENSE-APACHE"))
        .map_err(|e| format!("generate: LICENSE-APACHE: {e}"))?;
    let mut files: Vec<(&'static str, String)> = elinvar::cli::schemas::SCHEMAS
        .iter()
        .map(|s| (s.file, s.text.to_string()))
        .collect();
    files.extend([
        ("docs/CODES.md", codes),
        ("crates/elinvar/src/cli/SKILL.md", skill),
        ("crates/elinvar-logic/LICENSE-MIT", license_mit.clone()),
        (
            "crates/elinvar-logic/LICENSE-APACHE",
            license_apache.clone(),
        ),
        ("crates/elinvar-engine/LICENSE-MIT", license_mit.clone()),
        (
            "crates/elinvar-engine/LICENSE-APACHE",
            license_apache.clone(),
        ),
        ("crates/elinvar-als/LICENSE-MIT", license_mit.clone()),
        ("crates/elinvar-als/LICENSE-APACHE", license_apache.clone()),
        ("crates/elinvar/LICENSE-MIT", license_mit),
        ("crates/elinvar/LICENSE-APACHE", license_apache),
    ]);
    Ok(files)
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

/// Host target triple as reported by `rustc -vV`, falling back to OS/arch.
fn host_target() -> String {
    if let Ok(out) = Command::new("rustc").arg("-vV").output() {
        let text = String::from_utf8_lossy(&out.stdout);
        for line in text.lines() {
            if let Some(host) = line.strip_prefix("host: ") {
                return host.trim().to_string();
            }
        }
    }
    format!("{}-{}", env::consts::ARCH, env::consts::OS)
}

/// Builds the release binary and packages it with the licenses, notices,
/// README, `SKILL.md`, a `.tar.gz` or `.zip` archive, and a `.sha256`
/// checksum (DESIGN.md section 9.7).
fn dist(root: &Path, tag: Option<&str>) -> Outcome {
    // A release's tag names the version it builds, so an archive can never
    // carry one version's name and another's binary.
    let version = env!("CARGO_PKG_VERSION");
    if let Some(tag) = tag {
        println!("$ check tag {tag} against version {version}");
        if tag != format!("v{version}") {
            eprintln!("cargo x dist: the tag `{tag}` is not `v{version}`, the workspace version");
            return Err("dist tag".to_string());
        }
    }
    run(
        "dist",
        cargo(root).args(["build", "--release", "--locked", "--package", "elinvar"]),
    )?;
    let target = host_target();
    let stem = format!("elinvar-{version}-{target}");
    let dist_root = root.join("target/dist");
    let dir = dist_root.join(&stem);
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
    let archive_name = if cfg!(windows) {
        format!("{stem}.zip")
    } else {
        format!("{stem}.tar.gz")
    };
    let archive = dist_root.join(&archive_name);
    let _ = std::fs::remove_file(&archive);
    if cfg!(windows) {
        let mut cmd = Command::new("powershell");
        cmd.current_dir(&dist_root).args([
            "-NoProfile",
            "-Command",
            &format!("Compress-Archive -Path '{stem}' -DestinationPath '{archive_name}'"),
        ]);
        run("dist archive", &mut cmd)?;
    } else {
        let mut cmd = Command::new("tar");
        cmd.current_dir(&dist_root)
            .args(["-czf", &archive_name, &stem]);
        run("dist archive", &mut cmd)?;
    }
    let bytes = std::fs::read(&archive).map_err(|e| format!("dist sha256: {e}"))?;
    let digest = oracle::sha256_hex(&bytes);
    let sha_path = dist_root.join(format!("{archive_name}.sha256"));
    std::fs::write(&sha_path, format!("{digest}  {archive_name}\n"))
        .map_err(|e| format!("dist sha256: {e}"))?;
    println!("wrote {} and {}", archive.display(), sha_path.display());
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
