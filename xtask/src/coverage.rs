//! `cargo x coverage`: workspace line and region coverage reports via
//! `cargo-llvm-cov`, written under `target/coverage/`.

use crate::{Outcome, cargo, run};
use std::path::Path;
use std::process::Command;

/// Generates LCOV (`target/coverage/lcov.info`) and summary reports; also
/// builds HTML (`target/coverage/html/`) when `html` is true.
pub fn coverage(root: &Path, html: bool) -> Outcome {
    if Command::new("cargo")
        .args(["llvm-cov", "--version"])
        .output()
        .is_err()
    {
        eprintln!(
            "coverage: cargo-llvm-cov is not installed; install it with `cargo install cargo-llvm-cov`"
        );
        return Err("coverage".to_string());
    }
    let dir = root.join("target/coverage");
    std::fs::create_dir_all(&dir).map_err(|e| format!("coverage: {e}"))?;
    let lcov = dir.join("lcov.info");
    run(
        "coverage",
        cargo(root).args([
            "llvm-cov",
            "--workspace",
            "--all-features",
            "--locked",
            "--lcov",
            "--output-path",
            &lcov.to_string_lossy(),
        ]),
    )?;
    if html {
        let html_dir = dir.join("html");
        run(
            "coverage --html",
            cargo(root).args([
                "llvm-cov",
                "--workspace",
                "--all-features",
                "--locked",
                "--no-run",
                "--html",
                "--output-dir",
                &html_dir.to_string_lossy(),
            ]),
        )?;
    }
    println!("wrote {}", lcov.display());
    Ok(())
}
