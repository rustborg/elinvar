//! `cargo x kani`: runs the optional Kani bounded model checker on
//! `#[cfg(kani)]` harnesses in `elinvar-logic` and `elinvar-engine`
//! (under `--no-default-features` so scalar fallbacks are verified cleanly).

use crate::{Outcome, run};
use std::path::Path;
use std::process::Command;

/// Runs `cargo kani` on the verification harnesses in `elinvar-logic` and
/// `elinvar-engine`.
pub fn run_kani(root: &Path, extra_args: &[&str]) -> Outcome {
    if Command::new("cargo-kani")
        .arg("--version")
        .output()
        .is_err()
    {
        eprintln!(
            "kani: `cargo-kani` is not on PATH; install with `cargo install --locked kani-verifier && cargo kani setup`"
        );
        return Err("kani".to_string());
    }
    let packages = [
        ("elinvar-logic", &[][..]),
        ("elinvar-engine", &["--no-default-features"][..]),
    ];
    for (pkg, pkg_flags) in packages {
        let mut cmd = Command::new("cargo");
        cmd.current_dir(root)
            .args(["kani", "--package", pkg])
            .args(pkg_flags)
            .args(extra_args);
        run(&format!("kani ({pkg})"), &mut cmd)?;
    }
    Ok(())
}
