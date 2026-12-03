//! `cargo x coverage`: workspace line and region coverage reports via
//! `cargo-llvm-cov`, written under `target/coverage/`.

use crate::{Outcome, cargo, run};
use std::path::Path;
use std::process::Command;

/// Generates LCOV (`target/coverage/lcov.info`) and summary reports; also
/// builds HTML (`target/coverage/html/`) when `html` is true, and enforces a
/// minimum workspace line-coverage percentage when `min_pct` is set.
pub fn coverage(root: &Path, html: bool, min_pct: Option<f64>) -> Outcome {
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
        run(
            "coverage --html",
            cargo(root).args([
                "llvm-cov",
                "report",
                "--html",
                "--output-dir",
                &dir.to_string_lossy(),
            ]),
        )?;
    }
    let text = std::fs::read_to_string(&lcov)
        .map_err(|e| format!("coverage: could not read {}: {e}", lcov.display()))?;
    let (mut found, mut hit) = (0u64, 0u64);
    for line in text.lines() {
        if let Some(n) = line.strip_prefix("LF:").and_then(|s| s.parse::<u64>().ok()) {
            found += n;
        } else if let Some(n) = line.strip_prefix("LH:").and_then(|s| s.parse::<u64>().ok()) {
            hit += n;
        }
    }
    let pct = if found > 0 {
        100.0 * (hit as f64) / (found as f64)
    } else {
        0.0
    };
    println!("wrote {} (lines: {hit}/{found}, {pct:.2}%)", lcov.display());
    if let Some(floor) = min_pct
        && pct < floor
    {
        eprintln!("coverage: {pct:.2}% is below the floor of {floor:.2}%");
        return Err("coverage".to_string());
    }
    Ok(())
}
