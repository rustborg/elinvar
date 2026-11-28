//! `cargo x fetch`: the pinned upstream sources, for reading only (AGENTS.md law 2).

use std::path::Path;
use std::process::Command;

use crate::{Outcome, run};

/// Directory under `target/upstream/`, repository, and the commit the documents cite.
const PINNED: [(&str, &str, &str); 3] = [
    (
        "alloy",
        "https://github.com/AlloyTools/org.alloytools.alloy",
        "59ba2033993449d483d54acad0e11a7bbf20354f",
    ),
    (
        "kodkod",
        "https://github.com/emina/kodkod",
        "6e802440a20ca6a5e6817e410b308fdcef87fade",
    ),
    (
        "pardinus",
        "https://github.com/haslab/Pardinus",
        "d3e7aeac73d052a28cff7f5946c85f745e3ad14c",
    ),
];

pub fn fetch(root: &Path) -> Outcome {
    for (name, url, commit) in PINNED {
        let dir = root.join("target/upstream").join(name);
        if head(&dir).as_deref() == Some(commit) {
            println!("{name}: already at {}", &commit[..7]);
            continue;
        }
        std::fs::create_dir_all(&dir).map_err(|e| {
            eprintln!("fetch: cannot create {}: {e}", dir.display());
            name.to_string()
        })?;
        let git = |args: &[&str]| {
            let mut cmd = Command::new("git");
            cmd.arg("-C").arg(&dir).args(args);
            cmd
        };
        if !dir.join(".git").exists() {
            run(name, &mut git(&["init", "--quiet"]))?;
            run(name, &mut git(&["remote", "add", "origin", url]))?;
        }
        run(
            name,
            &mut git(&["fetch", "--quiet", "--depth", "1", "origin", commit]),
        )?;
        run(
            name,
            &mut git(&["checkout", "--quiet", "--detach", "FETCH_HEAD"]),
        )?;
    }
    Ok(())
}

fn head(dir: &Path) -> Option<String> {
    let out = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(["rev-parse", "HEAD"])
        .output()
        .ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).trim().to_string())
}
