//! LOGIC.md section 15: model text. The planted holes of `corpus/holes/`,
//! and Alloy's own models read unmodified from `target/upstream/` after
//! `cargo x fetch`, agree with their `expect` lines and with the Rust
//! translations of `crates/elinvar/tests/corpus.rs`.

#![allow(clippy::unwrap_used)] // test helpers, as clippy.toml allows in tests

use elinvar::Verdict;
use std::path::Path;

fn root() -> &'static Path {
    Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../.."))
}

/// Runs every command of a file and returns (name, verdict, expect).
fn run_all(path: &Path) -> Vec<(String, Verdict, Option<u64>)> {
    let text = std::fs::read_to_string(path).unwrap();
    let name = path.file_name().unwrap().to_string_lossy();
    let model = match elinvar_als::read(&name, &text) {
        Ok(m) => m,
        Err(errors) => panic!("{name}: {errors:#?}"),
    };
    model
        .commands
        .iter()
        .map(|c| {
            let r = model.command(c).report();
            println!("{name} {}: {:?}", c.name, r.verdict);
            assert!(r.errors.is_empty(), "{name} {}: {:#?}", c.name, r.errors);
            (c.name.clone(), r.verdict.unwrap(), c.expect)
        })
        .collect()
}

/// `expect 1` is a counterexample or an instance; `expect 0` is none,
/// which Elinvar says as holds, vacuous, or none (CORPUS.md section 4).
fn agrees(v: Verdict, expect: u64) -> bool {
    match expect {
        1 => matches!(v, Verdict::Counterexample | Verdict::Found),
        _ => matches!(v, Verdict::Holds | Verdict::Vacuous | Verdict::None),
    }
}

#[test]
fn planted_holes_as_text() {
    for file in ["hierarchy.als", "access.als", "sharing.als"] {
        let results = run_all(&root().join("corpus/holes").join(file));
        assert!(!results.is_empty(), "{file}");
        for (name, v, expect) in results {
            let expect = expect.unwrap_or_else(|| panic!("{file} {name} has no expect"));
            assert!(agrees(v, expect), "{file} {name}: {v:?}, expected {expect}");
        }
    }
}

fn upstream(rel: &str) -> Option<std::path::PathBuf> {
    let p = root()
        .join("target/upstream/alloy/org.alloytools.alloy.extra/extra/models")
        .join(rel);
    if p.exists() {
        Some(p)
    } else {
        println!("skipped {rel}: run `cargo x fetch` first");
        None
    }
}

/// Alloy's models, unmodified, against the answers the Rust translations
/// in `crates/elinvar/tests/corpus.rs` record.
#[test]
fn alloy_models_unmodified() {
    let cases: &[(&str, &[Verdict])] = &[
        (
            "book/chapter4/grandpa1.als",
            &[Verdict::Holds, Verdict::None, Verdict::Holds],
        ),
        (
            "book/chapter4/grandpa2.als",
            &[Verdict::Holds, Verdict::Found],
        ),
        (
            "book/chapter4/grandpa3.als",
            &[Verdict::Holds, Verdict::Found, Verdict::Holds],
        ),
        (
            "book/chapter4/filesystem.als",
            &[Verdict::Holds, Verdict::Counterexample, Verdict::Holds],
        ),
        ("book/chapter5/sets1.als", &[Verdict::Counterexample]),
        ("book/chapter5/lists.als", &[Verdict::Vacuous]),
        ("book/chapter2/addressBook1a.als", &[Verdict::Found]),
        (
            "examples/systems/marksweepgc.als",
            &[Verdict::Holds, Verdict::Holds, Verdict::Holds],
        ),
        // util/ordering: `expect 1` for the run, `expect 0` for the check.
        (
            "examples/tutorial/farmer.als",
            &[Verdict::Found, Verdict::Holds],
        ),
        // `expect 1`, `expect 0`. Its `run ShowDijkstra ... expect 1`
        // disagrees with Elinvar's `none`; see CORPUS.md section 6.
        (
            "examples/algorithms/dijkstra.als",
            &[Verdict::Found, Verdict::None, Verdict::Holds],
        ),
    ];
    for (rel, want) in cases {
        let Some(path) = upstream(rel) else { continue };
        let got: Vec<Verdict> = run_all(&path).into_iter().map(|(_, v, _)| v).collect();
        assert_eq!(&got, want, "{rel}");
    }
}

#[test]
fn errors_have_codes_and_places_in_the_text() {
    let cases = [
        ("sig A { f: set A }\nfact { no B }", "als.unknown_name", 2),
        ("sig A {}\nfact { #A = 2 }", "als.unsupported", 2),
        ("open util/boolean\nsig A {}", "als.unsupported", 1),
        (
            "sig A { f: set A }\nfact { A + f in A }\nrun {}",
            "arity.mismatch",
            2,
        ),
        ("sig A {}\nfact { some A\n  A }", "als.sort", 3),
        ("sig A {\n", "als.syntax", 2),
        ("sig A {}\nsig A {}", "als.duplicate", 2),
        (
            "sig A {}\npred p[x: A] { some x }\nrun { p[A, A] }",
            "als.arguments",
            3,
        ),
    ];
    for (text, code, line) in cases {
        let errors = match elinvar_als::read("t.als", text) {
            Err(e) => e,
            Ok(m) => {
                // Arity errors are found when the command runs.
                let r = m.command(&m.commands[0]).report();
                r.errors
            }
        };
        let e = errors
            .iter()
            .find(|e| e.code == code)
            .unwrap_or_else(|| panic!("{text:?}: {errors:#?}"));
        let place = e.place.as_ref().unwrap();
        assert_eq!(
            (place.file.as_str(), place.line),
            ("t.als", line),
            "{text:?}: {e:?}"
        );
    }
}

/// LOGIC.md 15.3: the reader's codes are those of the spec's table.
#[test]
fn codes_match_the_spec() {
    let spec = std::fs::read_to_string(root().join("docs/LOGIC.md")).unwrap();
    let mut in_spec: Vec<&str> = spec
        .lines()
        .filter_map(|l| l.strip_prefix("| `"))
        .filter_map(|l| l.split('`').next())
        .filter(|c| c.starts_with("als.") || c.starts_with("eval."))
        .collect();
    let mut in_code: Vec<&str> = elinvar_als::ALS_CODES.iter().map(|c| c.code).collect();
    in_spec.sort_unstable();
    in_code.sort_unstable();
    assert_eq!(in_spec, in_code);
}

/// examples/temporal/leader.als and leader_events.als, which open
/// util/ordering. Reasoning: `safety` holds; leader.als's `liveness`, with
/// its fairness assumption commented out, fails, and leader_events.als's,
/// with fairness and some node, holds. A few seconds each in a release
/// build; `cargo x corpus` runs them.
#[test]
#[ignore = "slow: a few seconds in a release build; run by `cargo x corpus`"]
fn leader_models() {
    let cases: &[(&str, &[Verdict])] = &[
        (
            "examples/temporal/leader.als",
            &[
                Verdict::Found,
                Verdict::Found,
                Verdict::Holds,
                Verdict::Counterexample,
            ],
        ),
        (
            "examples/temporal/leader_events.als",
            &[
                Verdict::Found,
                Verdict::Found,
                Verdict::Holds,
                Verdict::Holds,
            ],
        ),
    ];
    for (rel, want) in cases {
        let Some(path) = upstream(rel) else { continue };
        let got: Vec<Verdict> = run_all(&path).into_iter().map(|(_, v, _)| v).collect();
        assert_eq!(&got, want, "{rel}");
    }
}
