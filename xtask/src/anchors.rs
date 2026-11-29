//! Checks that every relative link in the workspace's Markdown resolves: the
//! file exists, and the `#anchor`, if any, names a heading in it (AGENTS.md law 1).

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

/// Returns the number of broken links, each already reported on stderr.
pub fn check(root: &Path) -> Result<(), usize> {
    let mut files = Vec::new();
    collect(root, &mut files);
    files.sort();
    let mut broken = 0;
    let mut texts = Vec::new();
    for file in files {
        match fs::read_to_string(&file) {
            Ok(text) => texts.push((file, text)),
            Err(e) => {
                eprintln!("{}: {e}", file.display());
                broken += 1;
            }
        }
    }
    let slugs: BTreeMap<_, _> = texts
        .iter()
        .map(|(file, text)| (canonical(file), heading_slugs(text)))
        .collect();
    for (file, text) in &texts {
        let dir = file
            .parent()
            .expect("a Markdown file has a parent directory");
        for (line, target) in links(text) {
            if target.contains("://") || target.starts_with("mailto:") {
                continue;
            }
            let (path, anchor) = target.split_once('#').unwrap_or((target.as_str(), ""));
            let dest = if path.is_empty() {
                file.clone()
            } else {
                dir.join(path)
            };
            let error = if !dest.exists() {
                Some("no such file")
            } else if !path.is_empty() && !exact_case_exists(dir, Path::new(path)) {
                Some("file casing does not match on disk")
            } else if anchor.is_empty() {
                None
            } else {
                match slugs.get(&canonical(&dest)) {
                    Some(s) if s.iter().any(|s| s == anchor) => None,
                    Some(_) => Some("no such heading"),
                    None => Some("anchor into a file that is not Markdown"),
                }
            };
            if let Some(error) = error {
                let shown = file.strip_prefix(root).unwrap_or(file);
                eprintln!("{}:{line}: {target}: {error}", shown.display());
                broken += 1;
            }
        }
    }
    if broken == 0 { Ok(()) } else { Err(broken) }
}

fn canonical(path: &Path) -> PathBuf {
    path.canonicalize().unwrap_or_else(|_| path.to_path_buf())
}

/// Checks each component of `rel` under `dir` against the actual directory
/// entries on disk, so case-insensitive filesystems (macOS, Windows) still
/// catch casing mistakes that fail on Linux.
fn exact_case_exists(dir: &Path, rel: &Path) -> bool {
    use std::path::Component;
    let mut cur = canonical(dir);
    for comp in rel.components() {
        match comp {
            Component::CurDir => {}
            Component::ParentDir => {
                if !cur.pop() {
                    return false;
                }
            }
            Component::Normal(name) => {
                let Ok(entries) = fs::read_dir(&cur) else {
                    return false;
                };
                if !entries.flatten().any(|e| e.file_name() == name) {
                    return false;
                }
                cur.push(name);
            }
            Component::RootDir | Component::Prefix(_) => return false,
        }
    }
    true
}

/// Markdown files under `dir`, skipping build output and hidden directories.
fn collect(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if path.is_dir() {
            if !name.starts_with('.') && name != "target" {
                collect(&path, out);
            }
        } else if name.ends_with(".md") {
            out.push(path);
        }
    }
}

/// Lines outside fenced code blocks, with their 1-based numbers.
fn prose(text: &str) -> impl Iterator<Item = (usize, &str)> {
    let mut fenced = false;
    text.lines().enumerate().filter_map(move |(i, line)| {
        let trimmed = line.trim_start();
        if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
            fenced = !fenced;
            return None;
        }
        (!fenced).then_some((i + 1, line))
    })
}

/// GitHub's heading anchors: lowercase, keep letters, digits, `-` and `_`,
/// spaces become `-`, and a repeated slug gets `-1`, `-2`, and so on.
fn heading_slugs(text: &str) -> Vec<String> {
    let mut seen = BTreeMap::<String, usize>::new();
    let mut slugs = Vec::new();
    for (_, line) in prose(text) {
        let hashes = line.bytes().take_while(|&b| b == b'#').count();
        if !(1..=6).contains(&hashes) || !line[hashes..].starts_with(' ') {
            continue;
        }
        let mut slug = String::new();
        for c in line[hashes..].trim().chars().flat_map(char::to_lowercase) {
            if c.is_alphanumeric() || c == '-' || c == '_' {
                slug.push(c);
            } else if c == ' ' {
                slug.push('-');
            }
        }
        let n = seen.entry(slug.clone()).or_insert(0);
        slugs.push(if *n == 0 { slug } else { format!("{slug}-{n}") });
        *n += 1;
    }
    slugs
}

/// Targets of inline links `[text](target)` outside code, with line numbers.
fn links(text: &str) -> Vec<(usize, String)> {
    let mut out = Vec::new();
    for (number, line) in prose(text) {
        let mut code = false;
        let bytes = line.as_bytes();
        let mut i = 0;
        while i < bytes.len() {
            match bytes[i] {
                b'`' => code = !code,
                b']' if !code && bytes.get(i + 1) == Some(&b'(') => {
                    let rest = &line[i + 2..];
                    if let Some(end) = rest.find(')') {
                        let target = rest[..end].split_whitespace().next().unwrap_or("");
                        let target = target.trim_start_matches('<').trim_end_matches('>');
                        out.push((number, target.to_string()));
                        i += 2 + end;
                    }
                }
                _ => {}
            }
            i += 1;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slugs_follow_github() {
        let text = "# Elinvar: design\n\
                    ## 7. Symmetry breaking (`SymmetryBreaker.java`, `generateSBP`)\n\
                    ```\n# not a heading\n```\n\
                    ### 7.10 Determinism\n\
                    ### 7.10 Determinism\n";
        assert_eq!(
            heading_slugs(text),
            [
                "elinvar-design",
                "7-symmetry-breaking-symmetrybreakerjava-generatesbp",
                "710-determinism",
                "710-determinism-1",
            ]
        );
    }

    #[test]
    fn links_skip_code() {
        let text = "see [a](x.md#b) and `[c](y.md)`\n```\n[d](z.md)\n```\n[e](<w.md> \"t\")";
        assert_eq!(
            links(text),
            [(1, "x.md#b".to_string()), (5, "w.md".to_string())]
        );
    }

    #[test]
    fn rejects_mismatched_filename_casing() {
        let dir =
            std::env::temp_dir().join(format!("elinvar-anchors-case-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("create temp test dir");
        fs::write(dir.join("Target.md"), "# Heading\n").expect("write target");
        fs::write(dir.join("ok.md"), "[good](Target.md#heading)\n").expect("write ok");
        assert_eq!(check(&dir), Ok(()));

        fs::write(dir.join("bad.md"), "[wrong](target.md#heading)\n").expect("write bad");
        assert_eq!(check(&dir), Err(1));
        let _ = fs::remove_dir_all(&dir);
    }
}
