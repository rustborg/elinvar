//! `cargo x oracle` (CORPUS.md section 4): runs the pinned Alloy release on
//! every model of the corpus and records its answers in
//! `corpus/expected.txt`. The one place Java runs (AGENTS.md law 2); CI
//! does not run it.

use crate::Outcome;
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

const ALLOY_URL: &str = "https://github.com/AlloyTools/org.alloytools.alloy/releases/download/v6.2.0/org.alloytools.alloy.dist.jar";
/// SHA-256 of the Alloy 6.2.0 release jar, pinned on 2026-11-28.
const ALLOY_SHA256: &str = "6b8c1cb5bc93bedfc7c61435c4e1ab6e688a242dc702a394628d9a9801edb78d";
const MODELS: &str = "target/upstream/alloy/org.alloytools.alloy.extra/extra/models";
const LIMIT: Duration = Duration::from_secs(300);

/// Java from `$JAVA`, a JDK unpacked under `target/oracle/jdk`, or `PATH`.
fn java(root: &Path) -> Option<PathBuf> {
    if let Some(j) = std::env::var_os("JAVA") {
        return Some(PathBuf::from(j));
    }
    for rel in [
        "target/oracle/jdk/Contents/Home/bin/java",
        "target/oracle/jdk/bin/java",
    ] {
        let p = root.join(rel);
        if p.exists() {
            return Some(p);
        }
    }
    Command::new("java")
        .arg("-version")
        .output()
        .ok()
        .map(|_| PathBuf::from("java"))
}

fn alloy_jar(root: &Path) -> Result<PathBuf, String> {
    let jar = root.join("target/oracle/alloy-6.2.0.jar");
    if !jar.exists() {
        std::fs::create_dir_all(root.join("target/oracle")).map_err(|e| format!("oracle: {e}"))?;
        crate::run(
            "oracle",
            Command::new("curl")
                .args(["-sSL", "-o"])
                .arg(&jar)
                .arg(ALLOY_URL),
        )?;
    }
    let bytes = std::fs::read(&jar).map_err(|e| format!("oracle: {e}"))?;
    let hash = sha256_hex(&bytes);
    if hash != ALLOY_SHA256 {
        return Err(format!(
            "oracle: {} has SHA-256 {hash}, not the pinned {ALLOY_SHA256}",
            jar.display()
        ));
    }
    Ok(jar)
}

/// Every model: Alloy's examples, the planted holes, and the language
/// cases, in path order.
fn models(root: &Path) -> Result<Vec<PathBuf>, String> {
    fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        for e in entries.flatten() {
            let p = e.path();
            if p.is_dir() {
                walk(&p, out);
            } else if p.extension().is_some_and(|x| x == "als") {
                out.push(p);
            }
        }
    }
    let upstream = root.join(MODELS);
    if !upstream.exists() {
        return Err("oracle: run `cargo x fetch` first".to_string());
    }
    let mut out = Vec::new();
    walk(&upstream, &mut out);
    walk(&root.join("corpus/holes"), &mut out);
    walk(&root.join("corpus/language"), &mut out);
    out.sort();
    Ok(out)
}

/// One command of a model, by index: its label and answer, `SAT` or
/// `UNSAT`, or `ERROR` or `TIMEOUT`; `None` past the last command, which
/// Alloy says on stderr. A command after the first that leaves no receipt,
/// such as one with unbounded steps and no unbounded solver, is an `ERROR`
/// of its own: the commands after it are still run.
fn run_alloy(
    java: &Path,
    jar: &Path,
    model: &Path,
    index: usize,
    out: &Path,
) -> Option<(String, String, u128)> {
    let _ = std::fs::remove_dir_all(out);
    let start = Instant::now();
    let child = Command::new(java)
        .arg("-jar")
        .arg(jar)
        .args(["exec", "-f", "-q", "-t", "json", "-c"])
        .arg(index.to_string())
        .arg("-o")
        .arg(out)
        .arg(model)
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn();
    let Ok(mut child) = child else {
        return Some(("*".to_string(), "ERROR".to_string(), 0));
    };
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) if start.elapsed() > LIMIT => {
                let _ = child.kill();
                let _ = child.wait();
                return Some(("?".to_string(), "TIMEOUT".to_string(), LIMIT.as_millis()));
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(20)),
            Err(_) => return Some(("*".to_string(), "ERROR".to_string(), 0)),
        }
    }
    let ms = start.elapsed().as_millis();
    let stderr = child
        .wait_with_output()
        .map(|o| String::from_utf8_lossy(&o.stderr).into_owned())
        .unwrap_or_default();
    if stderr.contains("is more than available commands") {
        return None;
    }
    let receipt: Option<Value> = std::fs::read_to_string(out.join("receipt.json"))
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok());
    let commands = receipt.as_ref().and_then(|r| r["commands"].as_object());
    match commands.and_then(|c| c.iter().next()) {
        Some((label, c)) => {
            let sat = c["solution"].as_array().is_some_and(|s| !s.is_empty());
            Some((
                label.clone(),
                if sat { "SAT" } else { "UNSAT" }.to_string(),
                ms,
            ))
        }
        // No receipt: Alloy's first words say why, so the author of a
        // model can see it (AGENTS.md law 20).
        None => {
            if let Some(why) = stderr.lines().map(str::trim).find(|l| !l.is_empty()) {
                println!("    alloy: {why}");
            }
            // No receipt for the first command: the file does not compile.
            let label = if index == 0 { "*" } else { "?" };
            Some((label.to_string(), "ERROR".to_string(), ms))
        }
    }
}

/// Runs Alloy on every model, or with `only`, on that one model alone,
/// keeping every other model's answers as `corpus/expected.txt` has them.
pub fn oracle(root: &Path, only: Option<&str>) -> Outcome {
    let Some(java) = java(root) else {
        eprintln!(
            "oracle: needs Java: set JAVA, put a JDK in target/oracle/jdk, or put java on PATH"
        );
        return Err("oracle".to_string());
    };
    let jar = alloy_jar(root)?;
    let mut lines = vec![
        "# Expected answers from Alloy 6.2.0 (`cargo x oracle`): file, command index,".to_string(),
        "# label, answer, and milliseconds, tab-separated.".to_string(),
        "# SAT is an instance or a counterexample; UNSAT is none. Rewritten only by the oracle"
            .to_string(),
        "# (AGENTS.md law 30).".to_string(),
    ];
    let path = root.join("corpus/expected.txt");
    let before = std::fs::read_to_string(&path).unwrap_or_default();
    let mut found = false;
    for model in models(root)? {
        let rel = model
            .strip_prefix(root.join(MODELS))
            .or_else(|_| model.strip_prefix(root))
            .unwrap_or(&model)
            .to_string_lossy()
            .replace('\\', "/");
        if only.is_some_and(|o| o != rel) {
            let prefix = format!("{rel}\t");
            lines.extend(
                before
                    .lines()
                    .filter(|l| l.starts_with(&prefix))
                    .map(String::from),
            );
            continue;
        }
        found = true;
        let out = root.join("target/oracle/out");
        println!("$ java -jar alloy-6.2.0.jar exec -c N {rel}");
        let mut index = 0;
        while let Some((label, answer, ms)) = run_alloy(&java, &jar, &model, index, &out) {
            println!("  {index} {label}: {answer}");
            lines.push(format!("{rel}\t{index}\t{label}\t{answer}\t{ms}"));
            // A file that does not compile has no commands to go on to.
            if answer == "ERROR" && label == "*" {
                break;
            }
            index += 1;
        }
    }
    if let (Some(o), false) = (only, found) {
        eprintln!("oracle: `{o}` is not a corpus model; name it as corpus/expected.txt does");
        return Err("oracle".to_string());
    }
    std::fs::write(&path, lines.join("\n") + "\n").map_err(|e| format!("oracle: {e}"))?;
    println!("wrote {}", path.display());
    Ok(())
}

/// SHA-256 (FIPS 180-4), to check the jar without another tool.
pub(crate) fn sha256_hex(data: &[u8]) -> String {
    const K: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4,
        0xab1c5ed5, 0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe,
        0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f,
        0x4a7484aa, 0x5cb0a9dc, 0x76f988da, 0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7,
        0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc,
        0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b,
        0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070, 0x19a4c116,
        0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
        0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7,
        0xc67178f2,
    ];
    let mut h: [u32; 8] = [
        0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab,
        0x5be0cd19,
    ];
    let mut msg = data.to_vec();
    let bits = (data.len() as u64).wrapping_mul(8);
    msg.push(0x80);
    while msg.len() % 64 != 56 {
        msg.push(0);
    }
    msg.extend_from_slice(&bits.to_be_bytes());
    for chunk in msg.chunks(64) {
        let mut w = [0u32; 64];
        for (i, word) in chunk.chunks(4).enumerate() {
            w[i] = u32::from_be_bytes([word[0], word[1], word[2], word[3]]);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }
        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut hh] = h;
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ (!e & g);
            let t1 = hh
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(K[i])
                .wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let t2 = s0.wrapping_add(maj);
            hh = g;
            g = f;
            f = e;
            e = d.wrapping_add(t1);
            d = c;
            c = b;
            b = a;
            a = t1.wrapping_add(t2);
        }
        for (x, y) in h.iter_mut().zip([a, b, c, d, e, f, g, hh]) {
            *x = x.wrapping_add(y);
        }
    }
    h.iter().map(|x| format!("{x:08x}")).collect()
}

#[cfg(test)]
mod tests {
    #[test]
    fn sha256_known_values() {
        assert_eq!(
            super::sha256_hex(b""),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        assert_eq!(
            super::sha256_hex(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }
}
