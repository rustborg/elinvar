//! `cargo x crap`: Change Risk Anti-Patterns score per function.
//!
//! Combines per-function cyclomatic complexity over `crates/*/src/**/*.rs`
//! with LCOV line coverage from `target/coverage/lcov.info`:
//! `CRAP(m) = comp(m)^2 * (1 - cov(m))^3 + comp(m)`.

use crate::{Outcome, coverage};
use std::collections::BTreeMap;
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

/// One function's complexity, coverage, and CRAP score.
#[derive(Clone, Debug)]
struct Entry {
    file: String,
    name: String,
    start_line: usize,
    complexity: u32,
    covered: usize,
    instrumented: usize,
    crap: f64,
}

/// Computes the CRAP metric for complexity `comp` and coverage fraction `cov`
/// in `[0.0, 1.0]`.
fn crap_score(comp: u32, cov: f64) -> f64 {
    let c = f64::from(comp);
    let uncovered = (1.0 - cov).clamp(0.0, 1.0);
    c * c * uncovered * uncovered * uncovered + c
}

/// Runs `cargo x crap [--max N]`: prints the highest-CRAP functions and fails
/// if any exceeds `max_crap` when specified.
pub fn run_crap(root: &Path, max_crap: Option<f64>) -> Outcome {
    let lcov_path = root.join("target/coverage/lcov.info");
    if !lcov_path.exists() {
        coverage::coverage(root, false, None)?;
    }
    let lcov_text = fs::read_to_string(&lcov_path)
        .map_err(|e| format!("crap: cannot read {}: {e}", lcov_path.display()))?;
    let cov_map = parse_lcov(&lcov_text);

    let mut files = Vec::new();
    collect_rs(&root.join("crates"), &mut files);
    files.sort();

    let mut entries = Vec::new();
    for path in files {
        let Ok(src) = fs::read_to_string(&path) else {
            continue;
        };
        let canon = path.canonicalize().unwrap_or_else(|_| path.clone());
        let rel = path
            .strip_prefix(root)
            .unwrap_or(&path)
            .to_string_lossy()
            .replace('\\', "/");
        let file_cov = cov_map
            .get(&canon)
            .or_else(|| cov_map.get(&path))
            .or_else(|| {
                cov_map
                    .iter()
                    .find(|(k, _)| k.to_string_lossy().replace('\\', "/").ends_with(&rel))
                    .map(|(_, v)| v)
            });
        for func in scan_functions(&src) {
            let (covered, instrumented) = match file_cov {
                Some(lines) => {
                    let mut cov = 0usize;
                    let mut total = 0usize;
                    for (&line, &hits) in lines {
                        if line >= func.start_line && line <= func.end_line {
                            total += 1;
                            if hits > 0 {
                                cov += 1;
                            }
                        }
                    }
                    (cov, total)
                }
                None => (0, 0),
            };
            let ratio = if instrumented == 0 {
                1.0
            } else {
                covered as f64 / instrumented as f64
            };
            let crap = crap_score(func.complexity, ratio);
            entries.push(Entry {
                file: rel.clone(),
                name: func.name,
                start_line: func.start_line,
                complexity: func.complexity,
                covered,
                instrumented,
                crap,
            });
        }
    }

    entries.sort_by(|a, b| {
        b.crap
            .total_cmp(&a.crap)
            .then_with(|| a.file.cmp(&b.file))
            .then_with(|| a.start_line.cmp(&b.start_line))
    });

    let mut out = io::stdout().lock();
    let _ = write_table(&mut out, &entries);

    if let Some(limit) = max_crap {
        let over: Vec<&Entry> = entries.iter().filter(|e| e.crap > limit).collect();
        if !over.is_empty() {
            eprintln!(
                "crap: {} function(s) exceed threshold {:.1} (worst: {}:{} `{}` = {:.1})",
                over.len(),
                limit,
                over[0].file,
                over[0].start_line,
                over[0].name,
                over[0].crap
            );
            return Err("crap".to_string());
        }
    }
    Ok(())
}

/// Writes the top 25 CRAP entries to `out`, returning early on `BrokenPipe`.
fn write_table(out: &mut impl Write, entries: &[Entry]) -> io::Result<()> {
    writeln!(out, "{:>7} {:>5} {:>7}  location", "crap", "comp", "cov%")?;
    for e in entries.iter().take(25) {
        let pct = if e.instrumented == 0 {
            100.0
        } else {
            100.0 * e.covered as f64 / e.instrumented as f64
        };
        writeln!(
            out,
            "{:>7.1} {:>5} {:>6.1}%  {}:{} `{}` ({}/{})",
            e.crap, e.complexity, pct, e.file, e.start_line, e.name, e.covered, e.instrumented
        )?;
    }
    Ok(())
}

/// Parses LCOV `SF:` and `DA:line,hits` records into a map of file -> (line -> hits).
fn parse_lcov(text: &str) -> BTreeMap<PathBuf, BTreeMap<usize, u64>> {
    let mut out: BTreeMap<PathBuf, BTreeMap<usize, u64>> = BTreeMap::new();
    let mut cur: Option<PathBuf> = None;
    for line in text.lines() {
        if let Some(sf) = line.strip_prefix("SF:") {
            let p = PathBuf::from(sf.trim());
            cur = Some(p.canonicalize().unwrap_or(p));
        } else if line == "end_of_record" {
            cur = None;
        } else if let Some(da) = line.strip_prefix("DA:")
            && let Some(path) = &cur
            && let Some((ln, hits)) = da.split_once(',')
            && let (Ok(ln), Ok(hits)) = (ln.parse::<usize>(), hits.parse::<u64>())
        {
            let entry = out.entry(path.clone()).or_default().entry(ln).or_insert(0);
            *entry = (*entry).max(hits);
        }
    }
    out
}

/// Collects `src/**/*.rs` files under `crates/`.
fn collect_rs(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if path.is_dir() {
            if name != "tests" && name != "benches" && name != "target" {
                collect_rs(&path, out);
            }
        } else if name.ends_with(".rs") {
            out.push(path);
        }
    }
}

/// One scanned Rust function and its approximate cyclomatic complexity.
#[derive(Debug, PartialEq, Eq)]
struct FuncSpan {
    name: String,
    start_line: usize,
    end_line: usize,
    complexity: u32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Tok {
    Ident(String),
    LBrace,
    RBrace,
    LParen,
    RParen,
    Semi,
    AndAnd,
    OrOr,
    FatArrow,
    Question,
    Other,
}

/// Minimal Rust lexer that skips comments, string/raw-string/byte literals,
/// and char literals so branch counting is not fooled by strings or comments.
fn lex(src: &str) -> Vec<(usize, Tok)> {
    let b = src.as_bytes();
    let mut i = 0;
    let mut line = 1usize;
    let mut out = Vec::new();
    while i < b.len() {
        match b[i] {
            b'\n' => {
                line += 1;
                i += 1;
            }
            c if c.is_ascii_whitespace() => i += 1,
            b'/' if i + 1 < b.len() && b[i + 1] == b'/' => {
                i += 2;
                while i < b.len() && b[i] != b'\n' {
                    i += 1;
                }
            }
            b'/' if i + 1 < b.len() && b[i + 1] == b'*' => {
                i += 2;
                let mut depth = 1usize;
                while i + 1 < b.len() && depth > 0 {
                    if b[i] == b'\n' {
                        line += 1;
                    }
                    if b[i] == b'/' && b[i + 1] == b'*' {
                        depth += 1;
                        i += 2;
                    } else if b[i] == b'*' && b[i + 1] == b'/' {
                        depth -= 1;
                        i += 2;
                    } else {
                        i += 1;
                    }
                }
            }
            b'r' if is_raw_string(b, i) => {
                i += 1;
                let mut hashes = 0usize;
                while i < b.len() && b[i] == b'#' {
                    hashes += 1;
                    i += 1;
                }
                i += 1; // opening '"'
                while i < b.len() {
                    if b[i] == b'\n' {
                        line += 1;
                    }
                    if b[i] == b'"' {
                        let mut k = 0;
                        while k < hashes && i + 1 + k < b.len() && b[i + 1 + k] == b'#' {
                            k += 1;
                        }
                        if k == hashes {
                            i += 1 + hashes;
                            break;
                        }
                    }
                    i += 1;
                }
                out.push((line, Tok::Other));
            }
            b'"' => {
                i += 1;
                while i < b.len() {
                    if b[i] == b'\n' {
                        line += 1;
                    }
                    if b[i] == b'\\' {
                        i += 2;
                        continue;
                    }
                    if b[i] == b'"' {
                        i += 1;
                        break;
                    }
                    i += 1;
                }
                out.push((line, Tok::Other));
            }
            b'\'' => {
                // Distinguish char literals `'a'`, `'\n'` from lifetimes `'a`.
                if i + 2 < b.len() && b[i + 1] == b'\\' {
                    i += 2;
                    while i < b.len() && b[i] != b'\'' {
                        i += 1;
                    }
                    if i < b.len() {
                        i += 1;
                    }
                } else if i + 2 < b.len() && b[i + 2] == b'\'' {
                    i += 3;
                } else {
                    i += 1;
                }
                out.push((line, Tok::Other));
            }
            b'{' => {
                out.push((line, Tok::LBrace));
                i += 1;
            }
            b'}' => {
                out.push((line, Tok::RBrace));
                i += 1;
            }
            b'(' => {
                out.push((line, Tok::LParen));
                i += 1;
            }
            b')' => {
                out.push((line, Tok::RParen));
                i += 1;
            }
            b';' => {
                out.push((line, Tok::Semi));
                i += 1;
            }
            b'?' => {
                out.push((line, Tok::Question));
                i += 1;
            }
            b'&' if i + 1 < b.len() && b[i + 1] == b'&' => {
                out.push((line, Tok::AndAnd));
                i += 2;
            }
            b'|' if i + 1 < b.len() && b[i + 1] == b'|' => {
                out.push((line, Tok::OrOr));
                i += 2;
            }
            b'=' if i + 1 < b.len() && b[i + 1] == b'>' => {
                out.push((line, Tok::FatArrow));
                i += 2;
            }
            c if c.is_ascii_alphabetic() || c == b'_' => {
                let start = i;
                while i < b.len() && (b[i].is_ascii_alphanumeric() || b[i] == b'_') {
                    i += 1;
                }
                out.push((line, Tok::Ident(src[start..i].to_string())));
            }
            _ => {
                out.push((line, Tok::Other));
                i += 1;
            }
        }
    }
    out
}

fn is_raw_string(b: &[u8], i: usize) -> bool {
    let mut j = i + 1;
    while j < b.len() && b[j] == b'#' {
        j += 1;
    }
    j < b.len() && b[j] == b'"'
}

/// Scans `src` for Rust `fn` definitions (skipping `#[cfg(test)]` blocks) and
/// counts decision points inside each function body.
fn scan_functions(src: &str) -> Vec<FuncSpan> {
    let toks = lex(src);
    let mut out = Vec::new();
    let mut i = 0;
    while i < toks.len() {
        // Skip `mod tests { ... }` blocks so test helpers do not pollute CRAP.
        if let Tok::Ident(kw) = &toks[i].1
            && kw == "mod"
            && let Some((_, Tok::Ident(mname))) = toks.get(i + 1)
            && mname == "tests"
            && let Some((_, Tok::LBrace)) = toks.get(i + 2)
        {
            i = skip_braced(&toks, i + 2);
            continue;
        }
        if let Tok::Ident(kw) = &toks[i].1
            && kw == "fn"
            && let Some((start_line, Tok::Ident(name))) = toks.get(i + 1)
        {
            // Advance past signature until `{` or `;` at paren depth 0.
            let mut j = i + 2;
            let mut paren = 0usize;
            while j < toks.len() {
                match toks[j].1 {
                    Tok::LParen => paren += 1,
                    Tok::RParen => paren = paren.saturating_sub(1),
                    Tok::LBrace if paren == 0 => break,
                    Tok::Semi if paren == 0 => break,
                    _ => {}
                }
                j += 1;
            }
            if j < toks.len() && toks[j].1 == Tok::LBrace {
                let end_idx = skip_braced(&toks, j);
                let end_line = toks
                    .get(end_idx.saturating_sub(1))
                    .map_or(*start_line, |(l, _)| *l);
                let complexity = body_complexity(&toks[j..end_idx]);
                out.push(FuncSpan {
                    name: name.clone(),
                    start_line: *start_line,
                    end_line,
                    complexity,
                });
                i = end_idx;
                continue;
            }
        }
        i += 1;
    }
    out
}

fn skip_braced(toks: &[(usize, Tok)], open_idx: usize) -> usize {
    let mut depth = 0usize;
    let mut j = open_idx;
    while j < toks.len() {
        match toks[j].1 {
            Tok::LBrace => depth += 1,
            Tok::RBrace => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return j + 1;
                }
            }
            _ => {}
        }
        j += 1;
    }
    toks.len()
}

fn body_complexity(body: &[(usize, Tok)]) -> u32 {
    let mut comp = 1u32;
    for (_, tok) in body {
        match tok {
            Tok::Ident(w) if matches!(w.as_str(), "if" | "while" | "for" | "loop") => comp += 1,
            Tok::AndAnd | Tok::OrOr | Tok::FatArrow | Tok::Question => comp += 1,
            _ => {}
        }
    }
    comp
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crap_formula_matches_definition() {
        assert!((crap_score(10, 1.0) - 10.0).abs() < 1e-9);
        assert!((crap_score(10, 0.0) - 110.0).abs() < 1e-9);
        assert!((crap_score(4, 0.5) - 6.0).abs() < 1e-9);
    }

    #[test]
    fn scans_complexity_and_ignores_strings_comments_and_tests() {
        let src = r#"
fn simple(x: i32) -> i32 {
    // if while for && || ?
    let _s = "if while for && || => ?";
    if x > 0 && x < 10 { x } else { 0 }
}

mod tests {
    fn helper() { if true {} }
}
"#;
        let funcs = scan_functions(src);
        assert_eq!(funcs.len(), 1);
        assert_eq!(funcs[0].name, "simple");
        // base 1 + `if` + `&&` = 3
        assert_eq!(funcs[0].complexity, 3);
    }
}
