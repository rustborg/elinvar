//! `cargo x <verb>`: every operation on the workspace (AGENTS.md law 31).

mod anchors;
mod fetch;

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
  verify   everything CI runs";

/// The result of a verb: `Err` carries the name of the step that failed.
type Outcome = Result<(), String>;

fn main() -> ExitCode {
    let args: Vec<String> = env::args().skip(1).collect();
    let Some(verb) = args.first() else {
        eprintln!("{USAGE}");
        return ExitCode::FAILURE;
    };
    let rest = &args[1..];
    if verb != "docs" && !rest.is_empty() {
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
fn cargo(root: &Path) -> Command {
    let mut cmd = Command::new(env::var_os("CARGO").unwrap_or_else(|| OsString::from("cargo")));
    cmd.current_dir(root);
    cmd
}

/// Prints the command, runs it, and names `step` if it fails.
fn run(step: &str, cmd: &mut Command) -> Outcome {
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
    // AGENTS.md laws 6 and 10: licenses, advisories, and no C toolchain.
    run("deny", cargo(root).args(["deny", "--locked", "check"]))
}
