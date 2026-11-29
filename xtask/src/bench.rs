//! `cargo x bench`: corpus benchmarks beside Alloy 6.2.0, microbenchmarks,
//! and per-command profiling (R29).

use crate::{Outcome, cargo, corpus, run};
use std::collections::BTreeMap;
use std::path::Path;
use std::time::Instant;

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
fn alloy_times(root: &Path) -> BTreeMap<(String, usize), u128> {
    let mut out = BTreeMap::new();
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
/// `corpus/expected.txt` and the stored local baseline.
pub fn bench_corpus(root: &Path, save: bool) -> Outcome {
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

/// Runs workspace microbenchmarks (`crates/*/benches/`), comparing with and
/// optionally saving a baseline in `target/bench/micro.txt`.
pub fn bench_micro(root: &Path, save: bool) -> Outcome {
    let mut cmd = cargo(root);
    cmd.args(["bench", "--workspace", "--locked"]);
    let args: Vec<_> = cmd.get_args().map(|a| a.to_string_lossy()).collect();
    println!("$ cargo {}", args.join(" "));
    let output = cmd
        .output()
        .map_err(|e| format!("bench micro: could not run cargo: {e}"))?;
    let stdout = String::from_utf8_lossy(&output.stdout);
    eprint!("{}", String::from_utf8_lossy(&output.stderr));
    if !output.status.success() {
        print!("{stdout}");
        return Err("bench micro".to_string());
    }
    let times: Vec<(String, u128)> = stdout
        .lines()
        .filter_map(|l| {
            let rest = l.strip_prefix("bench ")?;
            let (name, us_part) = rest.split_once(": ")?;
            let us = us_part.split(" us").next()?.trim().parse::<u128>().ok()?;
            Some((name.to_string(), us))
        })
        .collect();
    let dir = root.join("target/bench");
    let path = dir.join("micro.txt");
    let baseline: BTreeMap<String, u128> = std::fs::read_to_string(&path)
        .unwrap_or_default()
        .lines()
        .filter_map(|l| {
            let (us, name) = l.split_once(' ')?;
            Some((name.to_string(), us.parse().ok()?))
        })
        .collect();
    println!(
        "\n{:>10} {:>10} {:>10}  benchmark",
        "us", "baseline", "delta"
    );
    for (name, us) in &times {
        let (base_col, delta_col) = match baseline.get(name) {
            Some(&b) => {
                let d = *us as i128 - b as i128;
                let delta = if d > 0 {
                    format!("+{d}")
                } else {
                    d.to_string()
                };
                (b.to_string(), delta)
            }
            None => ("-".to_string(), "-".to_string()),
        };
        println!("{us:>10} {base_col:>10} {delta_col:>10}  {name}");
    }
    if save {
        let text: String = times.iter().map(|(n, us)| format!("{us} {n}\n")).collect();
        std::fs::create_dir_all(&dir).map_err(|e| format!("bench micro: {e}"))?;
        std::fs::write(&path, text).map_err(|e| format!("bench micro: {e}"))?;
        println!("saved the baseline in {}", path.display());
    }
    Ok(())
}

/// Prints a per-command phase timing and size breakdown (`read`, `solve`,
/// `report` including shrinking, primary variables, gates, conflicts) for an
/// Alloy `.als` file.
pub fn bench_profile(root: &Path, file: &str) -> Outcome {
    let path = if Path::new(file).is_absolute() {
        Path::new(file).to_path_buf()
    } else {
        root.join(file)
    };
    let text = std::fs::read_to_string(&path)
        .map_err(|e| format!("bench profile: cannot read {}: {e}", path.display()))?;
    let path_str = path.to_string_lossy().into_owned();
    let t_read = Instant::now();
    let loader =
        |m: &str| std::fs::read_to_string(elinvar_als::module_file(&path_str, &text, m)).ok();
    let model = elinvar_als::read_with_loader(&path_str, &text, Default::default(), &loader)
        .map_err(|errs| format!("bench profile: {errs:?}"))?;
    let read_us = t_read.elapsed().as_micros();
    println!("file: {file} (read/parse: {read_us} us)");
    println!(
        "{:<28} {:<14} {:>8} {:>8} {:>8} {:>8} {:>10}",
        "command", "verdict", "solve_ms", "rep_ms", "vars", "gates", "conflicts"
    );
    for spec in &model.commands {
        let cmd = model.command(spec);
        let t_solve = Instant::now();
        let solved = cmd.solve().map_err(|e| format!("bench profile: {e:?}"))?;
        let solve_ms = t_solve.elapsed().as_millis();
        let t_rep = Instant::now();
        let rep = cmd.report();
        let rep_ms = t_rep.elapsed().as_millis();
        let verdict = rep
            .verdict
            .map_or_else(|| "error".to_string(), |v| v.to_string());
        println!(
            "{:<28} {:<14} {:>8} {:>8} {:>8} {:>8} {:>10}",
            spec.name,
            verdict,
            solve_ms,
            rep_ms,
            solved.stats.primary_variables,
            solved.stats.gates,
            solved.stats.conflicts
        );
    }
    // Keep `run` imported if needed for future extensions.
    let _ = run;
    Ok(())
}
