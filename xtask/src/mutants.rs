//! `cargo x mutants`: mutation testing via `cargo-mutants`, configured by
//! `mutants.toml` at the workspace root.

use crate::{Outcome, run};
use std::path::Path;
use std::process::Command;

/// Runs `cargo-mutants` into `target/mutants/`, forwarding any optional
/// `--package <name>` or `--in-diff` flags.
pub fn run_mutants(root: &Path, args: &[&str]) -> Outcome {
    if Command::new("cargo")
        .args(["mutants", "--version"])
        .output()
        .is_err()
    {
        eprintln!(
            "mutants: cargo-mutants is not installed; install it with `cargo install cargo-mutants`"
        );
        return Err("mutants".to_string());
    }
    let out_dir = root.join("target/mutants");
    let config = root.join("mutants.toml");
    let mut cmd = crate::cargo(root);
    cmd.args([
        "mutants",
        "--config",
        &config.to_string_lossy(),
        "--output",
        &out_dir.to_string_lossy(),
    ]);
    if !args
        .iter()
        .any(|a| *a == "-j" || *a == "--jobs" || a.starts_with("-j") || a.starts_with("--jobs="))
    {
        let jobs = std::thread::available_parallelism()
            .map(|n| n.get().clamp(1, 4))
            .unwrap_or(2);
        cmd.args(["--jobs", &jobs.to_string()]);
    }
    cmd.args(args);
    run("mutants", &mut cmd)
}
