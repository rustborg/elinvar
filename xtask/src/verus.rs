//! `cargo x verus`: runs the optional Verus formal verifier on `proofs/`.
//!
//! `proofs/` lives outside `[workspace] members` so building and testing
//! Elinvar on stable Rust never depends on Verus (AGENTS.md laws 6 and 9).

use crate::{Outcome, run};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

/// Runs `verus` on every `.rs` proof file under `proofs/`.
pub fn run_verus(root: &Path) -> Outcome {
    if Command::new("verus").arg("--version").output().is_err() {
        eprintln!(
            "verus: `verus` is not on PATH; see proofs/README.md for installation instructions"
        );
        return Err("verus".to_string());
    }
    let dir = root.join("proofs");
    let mut files: Vec<PathBuf> = fs::read_dir(&dir)
        .map_err(|e| format!("verus: {}: {e}", dir.display()))?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().is_some_and(|x| x == "rs"))
        .collect();
    files.sort();
    if files.is_empty() {
        println!("verus: no proof files in {}", dir.display());
        return Ok(());
    }
    for file in files {
        let mut cmd = Command::new("verus");
        cmd.current_dir(root).arg(&file);
        run("verus", &mut cmd)?;
    }
    Ok(())
}
