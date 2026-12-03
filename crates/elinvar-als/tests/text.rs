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

fn in_workspace() -> bool {
    root().join("Cargo.toml").exists()
}

#[test]
fn planted_holes_as_text() {
    if !in_workspace() {
        return;
    }
    for file in [
        "hierarchy.als",
        "access.als",
        "sharing.als",
        "frame-subset.als",
        "frame-row.als",
        "frame-var.als",
        "frame-full.als",
    ] {
        let results = run_all(&root().join("corpus/holes").join(file));
        assert!(!results.is_empty(), "{file}");
        for (name, v, expect) in results {
            let expect = expect.unwrap_or_else(|| panic!("{file} {name} has no expect"));
            assert!(agrees(v, expect), "{file} {name}: {v:?}, expected {expect}");
        }
    }
}

/// An upstream model's path, or `None` before `cargo x fetch`. Under
/// `cargo x corpus`, which sets `ELINVAR_UPSTREAM=required`, a missing model
/// fails instead, so the corpus cannot pass on the planted holes alone
/// (CORPUS.md section 3).
fn upstream(rel: &str) -> Option<std::path::PathBuf> {
    let p = root()
        .join("target/upstream/alloy/org.alloytools.alloy.extra/extra/models")
        .join(rel);
    if p.exists() {
        Some(p)
    } else if std::env::var("ELINVAR_UPSTREAM").as_deref() == Ok("required") {
        panic!("{} is missing: run `cargo x fetch` first", p.display());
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
        // LOGIC.md 15.1: `disj[...]` needs two arguments, and a macro may
        // not call itself.
        ("sig A {}\nfact { disj[A] }", "als.arguments", 2),
        (
            "sig A {}\nlet loop[x] { loop[x] }\nfact { loop[A] }",
            "als.unsupported",
            2,
        ),
        (
            "open util/sequence[A]\nopen util/seqrel[A]\nsig A {}",
            "als.unsupported",
            2,
        ),
        // LOGIC.md 15.2: a growing scope is reported, never read as its
        // first number (which once gave a wrong `none`).
        ("sig A {}\nrun { #A = 3 } for 1..3 A", "als.unsupported", 2),
        ("sig A {}\nrun {} for 3 but 1..9:2 A", "als.unsupported", 2),
        // LOGIC.md 15.1: a scope on `String` is exact, as Alloy's
        // ScopeComputer requires. LOGIC.md 15.2: an ordering on a subset
        // of a union is refused as unsupported.
        (
            "sig A {}\nrun { \"x\" = \"x\" } for 3 but 2 String",
            "als.syntax",
            2,
        ),
        ("sig String {}\nrun {}", "als.syntax", 1),
        (
            "open util/ordering[C]\nsig A {}\nsig B {}\nsig C in A + B {}",
            "als.unsupported",
            1,
        ),
        (
            "sig A { f: set A }\nfact { A + f in A }\nrun {}",
            "arity.mismatch",
            2,
        ),
        ("sig A {}\nfact { some A\n  A }", "als.sort", 3),
        ("sig A {\n", "als.syntax", 2),
        ("sig A {}\nsig A {}", "als.duplicate", 2),
        // LOGIC.md 15.1: overloads the arguments' types do not settle.
        (
            "sig A {}\nsig B {}\npred p[x: A + B] {}\npred p[x: A] {}\nrun { some a: A | p[a] }",
            "als.arguments",
            5,
        ),
        // CompModule.java at 59ba203: a subset signature is not extended.
        (
            "sig A {}\nsig B in A {}\nsig C extends B {}",
            "als.syntax",
            3,
        ),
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
    if !in_workspace() {
        return;
    }
    let spec = std::fs::read_to_string(root().join("docs/LOGIC.md")).unwrap();
    let mut in_spec: Vec<&str> = spec
        .lines()
        .filter_map(|l| l.strip_prefix("| `"))
        .filter_map(|l| l.split('`').next())
        .filter(|c| c.starts_with("als.") || c.starts_with("eval.") || c.starts_with("sql."))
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

/// CORPUS.md section 4 (R16): every command of every model Elinvar reads,
/// against Alloy 6.2.0's answer in `corpus/expected.txt`. Alloy's SAT is
/// `found` or `counterexample`; its UNSAT is `none`, `holds`, or `vacuous`.
/// Models Elinvar does not read are listed, not failed: each is an error
/// with its line. Slow; `cargo x corpus` runs it.
#[test]
#[ignore = "slow: every readable corpus model; run by `cargo x corpus`"]
fn agrees_with_alloy() {
    let expected = std::fs::read_to_string(root().join("corpus/expected.txt")).unwrap();
    // Per file: each command's index, label, and Alloy's answer.
    type Answers = Vec<(usize, String, String)>;
    let mut by_file: Vec<(String, Answers)> = Vec::new();
    for line in expected.lines().filter(|l| !l.starts_with('#')) {
        let f: Vec<&str> = line.split('\t').collect();
        let (file, index, label, answer) = (f[0], f[1], f[2], f[3]);
        let entry = (
            index.parse().unwrap_or(0),
            label.to_string(),
            answer.to_string(),
        );
        match by_file.iter_mut().find(|(n, _)| n == file) {
            Some((_, v)) => v.push(entry),
            None => by_file.push((file.to_string(), vec![entry])),
        }
    }
    // `ELINVAR_CORPUS_FILE=<path>` compares that file alone.
    let only = std::env::var("ELINVAR_CORPUS_FILE").ok();
    // Files are read, and commands run, on as many threads as there are
    // cores; each command's outcome depends on it alone, and the outcomes
    // are reported in the order of the file (AGENTS.md law 16).
    use rayon::prelude::*;
    let read: Vec<(&String, &Answers, Option<elinvar_als::AlsModel>)> = by_file
        .par_iter()
        .filter(|(file, _)| only.as_ref().is_none_or(|o| o == file))
        .filter_map(|(file, commands)| {
            let path = if file.starts_with("corpus/") {
                root().join(file)
            } else {
                upstream(file)?
            };
            let text = std::fs::read_to_string(&path).unwrap();
            // Alloy's 16 integer atoms are in every universe (LOGIC.md 10),
            // and a model's own modules are found beside it.
            let options = elinvar_als::ReadOptions::default().alloy_int_atoms(true);
            let path_str = path.to_string_lossy().into_owned();
            let loader = |m: &str| {
                std::fs::read_to_string(elinvar_als::module_file(&path_str, &text, m)).ok()
            };
            let model = elinvar_als::read_with_loader(file, &text, options, &loader).ok();
            Some((file, commands, model))
        })
        .collect();
    enum Outcome {
        Agree(String),
        Disagree(String),
        Unsettled(String),
        Unread(String),
        Skipped,
    }
    let jobs: Vec<(&String, &elinvar_als::AlsModel, &(usize, String, String))> = read
        .iter()
        .filter_map(|(file, commands, model)| model.as_ref().map(|m| (file, commands, m)))
        .flat_map(|(file, commands, m)| commands.iter().map(move |c| (*file, m, c)))
        .collect();
    // Every command of a model that is read has an answer from Alloy: a
    // command missing from `expected.txt` was never compared, and the
    // oracle must be run again (CORPUS.md section 4). A file Alloy itself
    // does not compile (an `ERROR` labelled `*`) has no answers to give.
    let uncompared: Vec<String> = read
        .iter()
        .filter(|(_, commands, _)| !commands.iter().any(|(_, l, a)| l == "*" && a == "ERROR"))
        .filter_map(|(file, commands, model)| model.as_ref().map(|m| (file, commands, m)))
        .flat_map(|(file, commands, m)| {
            (0..m.commands.len())
                .filter(|i| !commands.iter().any(|(j, _, _)| j == i))
                .map(move |i| format!("{file} {i} {}", m.commands[i].name))
        })
        .collect();
    assert!(
        uncompared.is_empty(),
        "commands with no answer from Alloy; run `cargo x oracle`: {uncompared:#?}"
    );
    let outcomes: Vec<Outcome> = jobs
        .par_iter()
        .map(|&(file, model, (index, label, answer))| {
            let Some(spec) = model.commands.get(*index) else {
                return Outcome::Disagree(format!("{file} {index} {label}: no such command"));
            };
            if answer != "SAT" && answer != "UNSAT" {
                return Outcome::Skipped;
            }
            // A budget per command: one that runs out is listed as
            // unsettled, not as agreeing or disagreeing.
            let r = model
                .command(spec)
                .budget(elinvar::sat::Budget::conflicts(2_000_000))
                .report();
            if r.verdict == Some(Verdict::Unknown) {
                return Outcome::Unsettled(format!("{file} {index} {label}"));
            }
            // A command the reader cannot run, such as one with unbounded
            // steps, is listed with the files not read.
            if !r.errors.is_empty() && r.errors.iter().all(|e| e.code == "als.unsupported") {
                return Outcome::Unread(format!("{file} {index} {label}"));
            }
            let sat = match r.verdict {
                Some(Verdict::Found | Verdict::Counterexample) => Some(true),
                Some(Verdict::None | Verdict::Holds | Verdict::Vacuous) => Some(false),
                _ => None,
            };
            let line = format!(
                "{file} {index} {label}: Alloy {answer}, Elinvar {:?}",
                r.verdict
            );
            if sat == Some(answer == "SAT") {
                Outcome::Agree(line)
            } else {
                Outcome::Disagree(line)
            }
        })
        .collect();
    let (mut agree, mut unread, mut disagree, mut unsettled) =
        (0, Vec::new(), Vec::new(), Vec::new());
    for (file, _, model) in &read {
        if model.is_none() {
            unread.push((*file).clone());
        }
    }
    for o in outcomes {
        match o {
            Outcome::Agree(line) => {
                println!("{line}");
                agree += 1;
            }
            Outcome::Disagree(line) => {
                println!("{line}");
                disagree.push(line);
            }
            Outcome::Unsettled(c) => unsettled.push(c),
            Outcome::Unread(c) => unread.push(c),
            Outcome::Skipped => {}
        }
    }
    println!(
        "{agree} commands agree; {} unsettled within the budget: {unsettled:?}; {} files not read: {unread:?}",
        unsettled.len(),
        unread.len()
    );
    assert!(disagree.is_empty(), "{disagree:#?}");
}

/// A wrong "holds" found by the oracle on examples/systems/file_system.als
/// (AGENTS.md law 28): in a signature's fact, a field of an ancestor is
/// `this.f` too. Read as the whole relation, `no parent` in `Root`'s fact
/// said no directory has a parent, and hid the counterexample.
#[test]
fn inherited_fields_in_signature_facts() {
    let text = "abstract sig Node { parent: lone Node }
                one sig Root extends Node {} { no parent }
                sig Leaf extends Node {}
                check { no parent } for 3";
    let model = elinvar_als::read("t.als", text).unwrap();
    let r = model.command(&model.commands[0]).report();
    assert_eq!(r.verdict, Some(Verdict::Counterexample), "{}", r.story);
}

/// LOGIC.md 15.1: with two orderings open, `first` alone means the one of
/// the type it meets: `Time` beside `t`, `Key` as `init`'s argument.
#[test]
fn first_with_two_orderings_open() {
    let text = "open util/ordering[Time] as to
                open util/ordering[Key] as ko
                sig Time {}
                sig Key { at: set Time }
                pred init [k: Key] { first in k.at }
                fact { init [first] }
                check { ko/first.at = to/first } for exactly 2 Time, exactly 2 Key
                check { first in ko/first.at } for exactly 2 Time, exactly 2 Key";
    let model = elinvar_als::read("t.als", text).unwrap();
    let verdicts: Vec<_> = model
        .commands
        .iter()
        .map(|c| model.command(c).report().verdict)
        .collect();
    assert_eq!(
        verdicts,
        vec![Some(Verdict::Counterexample), Some(Verdict::Holds)]
    );
}

/// LOGIC.md 15.1: a field over a union of signatures ranges over both, and
/// a field named in two signatures is the one the type picks out, on
/// either side of a join.
#[test]
fn union_columns_and_fields_of_one_name() {
    let text = "sig A { f: set A + B }
                sig B { f: set A }
                run { some a: A | some a.f & B } for 2
                check { all b: B | b.f in A } for 2
                check { no f.B } for 2";
    let model = elinvar_als::read("t.als", text).unwrap();
    let verdicts: Vec<_> = model
        .commands
        .iter()
        .map(|c| model.command(c).report().verdict)
        .collect();
    assert_eq!(
        verdicts,
        vec![
            Some(Verdict::Found),
            Some(Verdict::Holds),
            Some(Verdict::Counterexample)
        ]
    );
}

/// A fix that starts with a failing test (AGENTS.md law 28): util/graph
/// opened over two sets is two modules, as in Alloy, which makes one
/// instance for each list of arguments. Read as one, `vg/ring[next]` said
/// every `P` has one `next`, and the run had no instance
/// (examples/algorithms/stable_mutex_ring.als at 59ba203; Alloy: SAT).
#[test]
fn a_library_module_opened_twice_is_two_modules() {
    let text = "open util/graph[P] as pg
                open util/graph[V] as vg
                sig P { right: P }
                sig V { next: V }
                fact { pg/ring[right] vg/ring[next] }
                run { some P and some V } for 2 P, 3 V";
    let model = elinvar_als::read("t.als", text).unwrap();
    let r = model.command(&model.commands[0]).report();
    assert_eq!(r.verdict, Some(Verdict::Found), "{}", r.story);
}

/// LOGIC.md 15.1: integers in model text, with answers worked by hand.
#[test]
fn integers_in_model_text() {
    let verdicts = |text: &str| -> Vec<Option<Verdict>> {
        let m = elinvar_als::read("t.als", text).unwrap();
        m.commands
            .iter()
            .map(|c| m.command(c).report().verdict)
            .collect()
    };
    // `#`, numbers, and comparisons; `plus` adds.
    assert_eq!(
        verdicts(
            "sig A {} sig B {}
             check { #A > 2 => some A } for 3
             check { #A < 3 } for 3
             check { plus[#A, #B] = #(A + B) } for 3
             run { #A = 3 and #B = 2 } for 3"
        ),
        vec![
            Some(Verdict::Holds),
            Some(Verdict::Counterexample),
            Some(Verdict::Holds),
            Some(Verdict::Found),
        ]
    );
    // `+` is union, also of integers, as in Alloy: `#A = #B + 1` says the
    // set {#A} is the set {#B, 1}, so #B = #A = 1. With #B = 0 and #A = 1
    // it is false, though 1 = 0 + 1.
    assert_eq!(
        verdicts(
            "sig A {} sig B {}
             run { #A = #B + 1 and no B } for 3
             run { #A = #B + 1 and one B } for 3"
        ),
        vec![Some(Verdict::None), Some(Verdict::Found)]
    );
    // `for 3 Int` wraps at 3 bits: 3 + 1 is -4.
    assert_eq!(
        verdicts(
            "sig A {}
             check { plus[3, 1] = -4 } for 3 but 3 Int
             check { plus[3, 1] = 4 } for 3"
        ),
        vec![Some(Verdict::Holds), Some(Verdict::Holds)]
    );
    // An integer field, `sum`, and `int`.
    assert_eq!(
        verdicts(
            "sig A { w: one Int }
             check { (sum a: A | a.w) = sum a: A | int a.w } for 3
             run { some a: A | a.w > 2 } for 3"
        ),
        vec![Some(Verdict::Holds), Some(Verdict::Found)]
    );
}

/// LOGIC.md 12.9: scopes on signatures that extend others, as Alloy's
/// ScopeComputer and BoundsComputer give them.
#[test]
fn scopes_on_extensions() {
    let verdicts = |text: &str| -> Vec<Option<Verdict>> {
        let m = elinvar_als::read("t.als", text).unwrap();
        m.commands
            .iter()
            .map(|c| m.command(c).report().verdict)
            .collect()
    };
    assert_eq!(
        verdicts(
            "abstract sig T {} sig A extends T {} sig B extends T {}
             -- at most 1 A, though T has room for 3
             check { lone A } for 3 but 1 A
             -- exactly 2 A: there are two
             run { #A = 2 } for 3 but exactly 2 A
             check { #A = 2 } for 3 but exactly 2 A
             -- T has no scope, so it holds A's and B's: 1 + 2
             check { #T =< 3 } for 1 A, 2 B
             run { #T = 3 } for 1 A, 2 B
             -- T has 2 and A has 2, so B has none
             check { no B } for 2 T, 2 A"
        ),
        vec![
            Some(Verdict::Holds),
            Some(Verdict::Found),
            Some(Verdict::Holds),
            Some(Verdict::Holds),
            Some(Verdict::Found),
            Some(Verdict::Holds),
        ]
    );
}

/// LOGIC.md 12.9: a scope of at least the atoms of the set's upper bound
/// adds nothing. With `exactly 2 B` taking two of `A`'s four atoms, `C`'s
/// upper bound has two, so `2 C` builds the same circuit as `4 C`.
#[test]
fn a_scope_that_covers_the_upper_bound_adds_nothing() {
    let m = elinvar_als::read(
        "t.als",
        "abstract sig A {} sig B extends A {} sig C extends A {}
         run { some C } for 4 A, exactly 2 B, 2 C
         run { some C } for 4 A, exactly 2 B, 4 C",
    )
    .unwrap();
    let [two, four] = [0, 1].map(|i| m.command(&m.commands[i]).report());
    assert_eq!(two.verdict, Some(Verdict::Found));
    assert_eq!(four.verdict, Some(Verdict::Found));
    assert_eq!(two.stats.gates, four.stats.gates);
    assert_eq!(two.stats.primary_variables, four.stats.primary_variables);
}

/// LOGIC.md 15.1: which function a call means. A qualified `seq/` or
/// `int/` name is the builtin, called as `f[a, b]` or `a.f[b]` alike; `add`
/// on integers is util/integer's, not the sequence's; with util/ordering
/// open, `last` of a sequence is the sequence's and `max` of integers is
/// util/integer's; and a model's own function means the same called either
/// way.
#[test]
fn calls_resolve_to_the_right_function() {
    let text = "open util/ordering[Elem]
        sig Elem {}
        one sig Box { items: seq Elem }
        fun pair[a, b: Elem]: set Elem { a + b }
        check QualifiedSeq {
            all e: Elem | #Box.items < 3 =>
                seq/add[Box.items, e] = Box.items.add[e] and
                Box.items.seq/add[e] = add[Box.items, e]
        } for 3 Elem, 3 seq
        check QualifiedInt {
            int[int/plus[1, 2]] = 3 and int[integer/plus[1, 2]] = 3
        } for 1 Elem, 4 Int
        check IntegerAdd { int[add[1, 2]] = 3 and int[1.add[2]] = 3 } for 1 Elem, 4 Int
        check SequenceLast {
            #Box.items = 1 => last[Box.items] = Box.items[0]
        } for 3 Elem, 3 seq
        check IntegerMax { int[max[Int[1] + Int[3]]] = 3 } for 1 Elem, 4 Int
        check OwnFunction { all x, y: Elem | x.pair[y] = pair[x, y] } for 3 Elem";
    let m = elinvar_als::read("calls.als", text).unwrap();
    for c in &m.commands {
        let r = m.command(c).report();
        assert_eq!(r.verdict, Some(Verdict::Holds), "{}: {}", c.name, r.story);
    }
    assert_eq!(m.commands.len(), 6);
}

/// LOGIC.md 15.1: `int2elem` and `elem2int` of `util/integer.als` at
/// `59ba203`, `{e: s | #^next.e = int i}` and `Int[#^next.e]`. Hand-worked on
/// the order A0, A1, A2: the element at 1 is A1, `last` is at 2, and nothing
/// is at 3.
#[test]
fn int2elem_and_elem2int_place_elements_of_an_order() {
    let text = "open util/ordering[A]
        sig A {}
        check Places {
            int2elem[0, next, A] = first and int2elem[1, next, A] = first.next
            and elem2int[last, next] = 2 and no int2elem[3, next, A]
        } for exactly 3 A
        check RoundTrip { all a: A | int2elem[elem2int[a, next], next, A] = a } for exactly 5 A
        run LastAtOne { elem2int[last, next] = 1 } for exactly 3 A";
    let m = elinvar_als::read("int2elem.als", text).unwrap();
    let verdicts: Vec<Option<Verdict>> = m
        .commands
        .iter()
        .map(|c| {
            let r = m.command(c).report();
            // The order and its set are not integers, and are no type mistake.
            assert!(
                !r.warnings.iter().any(|w| w.code == "als.empty_by_type"),
                "{}: {:?}",
                c.name,
                r.warnings
            );
            r.verdict
        })
        .collect();
    assert_eq!(
        verdicts,
        [
            Some(Verdict::Holds),
            Some(Verdict::Holds),
            Some(Verdict::None)
        ]
    );
}

/// LOGIC.md 15.1: sequences (`seq T`, `seq/Int`, `for N seq`, `util/sequniv`)
/// and the remaining `util/integer` helpers (`max`, `min`, `next`, `prev`,
/// `prevs`, `nexts`).
#[test]
fn sequences_and_int_helpers() {
    let text = "sig Elem {}
        one sig Box { items: seq Elem }
        -- Sequence indices are contiguous from 0 and capped by `for 3 seq`.
        check SeqCap { #Box.items =< 3 } for 3 Elem, 3 seq
        -- Adding an element when under capacity grows length by 1 and sets last.
        check AddLast {
            all e: Elem | #Box.items < 3 =>
                (let s2 = Box.items.add[e] |
                    #s2 = plus[#Box.items, 1] and s2.last = e and s2.butlast = Box.items)
        } for 3 Elem, 3 seq
        -- Deleting index 0 equals rest.
        check DeleteZeroIsRest {
            !Box.items.isEmpty => Box.items.delete[0] = Box.items.rest
        } for 3 Elem, 3 seq
        -- Inserting at 0 puts e first and shifts old items to rest (when under cap).
        check InsertAtZero {
            all e: Elem | #Box.items < 3 =>
                (let s2 = Box.items.insert[0, e] |
                    s2.first = e and s2.rest = Box.items)
        } for 3 Elem, 3 seq
        -- hasDups is satisfiable (same element twice).
        run HasDups { Box.items.hasDups } for 2 Elem, 3 seq
        -- subseq[0, 1] of a 3-element sequence has length 2.
        check SubseqLen {
            #Box.items = 3 => #Box.items.subseq[0, 1] = 2
        } for 3 Elem, 3 seq
        -- append of two 1-element sequences has length 2.
        check AppendLen {
            #Box.items = 1 => #Box.items.append[Box.items] = 2
        } for 2 Elem, 3 seq
        -- util/integer max, min, next, prev, prevs, nexts on bitwidth 4 (-8..7).
        check IntHelpers {
            int[int/max] = 7 and
            int[int/min] = -8 and
            int[0.(int/next)] = 1 and
            int[1.(int/prev)] = 0 and
            int[max[Int[1] + Int[3] + Int[2]]] = 3 and
            int[min[Int[1] + Int[3] + Int[2]]] = 1 and
            Int[0] in prevs[Int[2]] and
            Int[3] in nexts[Int[2]]
        } for 1 Elem, 4 Int";
    let m = elinvar_als::read("seq.als", text).unwrap();
    let verdicts: Vec<(String, Option<Verdict>)> = m
        .commands
        .iter()
        .map(|c| {
            let r = m.command(c).report();
            (c.name.clone(), r.verdict)
        })
        .collect();
    assert_eq!(
        verdicts,
        vec![
            ("SeqCap".to_string(), Some(Verdict::Holds)),
            ("AddLast".to_string(), Some(Verdict::Holds)),
            ("DeleteZeroIsRest".to_string(), Some(Verdict::Holds)),
            ("InsertAtZero".to_string(), Some(Verdict::Holds)),
            ("HasDups".to_string(), Some(Verdict::Found)),
            ("SubseqLen".to_string(), Some(Verdict::Holds)),
            ("AppendLen".to_string(), Some(Verdict::Holds)),
            ("IntHelpers".to_string(), Some(Verdict::Holds)),
        ]
    );
}

#[test]
fn module_file_supports_windows_and_unix_paths() {
    assert_eq!(
        elinvar_als::module_file("a/b/main.als", "sig A {}", "helper"),
        "a/b/helper.als"
    );
    assert_eq!(
        elinvar_als::module_file("a/b/main.als", "module b/main\nsig A {}", "sub/helper"),
        "a/sub/helper.als"
    );
    assert_eq!(
        elinvar_als::module_file(r"C:\work\dir\main.als", "sig A {}", "helper"),
        r"C:\work\dir\helper.als"
    );
    assert_eq!(
        elinvar_als::module_file(
            r"C:\work\b\main.als",
            "module b/main\nsig A {}",
            "sub/helper"
        ),
        r"C:\work\sub\helper.als"
    );
}

#[test]
fn field_sharing_sig_name_and_implication_broken_at_and_run_scope_wording() {
    // B5: a field with the same name as a signature works, including inside a sig fact.
    let als = r#"
sig tags {}
sig posts {
  tags: one Int
} {
  int[tags] > 0
}
run Show { some posts and some tags } for 3
"#;
    let m = elinvar_als::read("b5.als", als).unwrap();
    let r = m.command(m.find("Show").unwrap()).report();
    assert_eq!(r.verdict, Some(Verdict::Found), "{}", r.story);
    // W7: unshrunk `run` uses "in scope", not "with".
    assert!(
        r.story.starts_with("run Show: found in scope "),
        "{}",
        r.story
    );

    // B6: bounds errors from Model::bounds never point into Elinvar's own Rust source.
    let mut dup = elinvar::Model::new();
    let a = dup.set("A");
    let r = dup.relation("A", &[&a, &a]);
    dup.set_place(&r, elinvar::logic::Place::new("dup.als", 2, 5));
    let rep = dup.run(&a.some()).scope(2).report();
    assert_eq!(rep.errors.len(), 1);
    assert_eq!(rep.errors[0].code, "bounds.duplicate_name");
    assert_eq!(
        rep.errors[0].place,
        Some(elinvar::logic::Place::new("dup.als", 2, 5))
    );

    // W6: `broken_at` works when the assertion is written as `A implies always P`.
    let lamp = r#"
sig Lamp { var on: lone Lamp }
pred init { no on }
pred light[l: Lamp] { no l.on and on' = on + l->l }
pred nothing { on' = on }
assert A { (init and always (nothing or some l: Lamp | light[l])) implies always no on }
check A for 2 but 4 steps
"#;
    let m = elinvar_als::read("lamp.als", lamp).unwrap();
    let r = m.command(m.find("A").unwrap()).report();
    assert_eq!(r.verdict, Some(Verdict::Counterexample), "{}", r.story);
    assert_eq!(r.broken_at, Some(1), "{}", r.story);
    assert!(
        r.story.contains("broken at state 1, as step 2 begins"),
        "{}",
        r.story
    );
    // W1: step label `light(Lamp0)` is named in the Alloy-text trace story.
    assert!(r.story.contains("light(Lamp0)"), "{}", r.story);
}

#[test]
fn warnings_for_wrapped_int_and_unframed_var_and_brief_story() {
    // B4 warning: integer literal 18 wraps at 4-bit Int.
    let wrap_als = r#"
sig Person { age: one Int } { int[age] >= 18 }
run Adult { some Person } for 3
run Adult6 { some Person } for 3 but 6 Int
"#;
    let m = elinvar_als::read("wrap.als", wrap_als).unwrap();
    let r4 = m.command(m.find("Adult").unwrap()).report();
    assert!(
        r4.warnings.iter().any(|w| w.code == "als.int_wrap"),
        "{:?}",
        r4.warnings
    );
    assert!(r4.story.contains("warning[als.int_wrap]"), "{}", r4.story);
    let r6 = m.command(m.find("Adult6").unwrap()).report();
    assert!(
        r6.warnings.iter().all(|w| w.code != "als.int_wrap"),
        "{:?}",
        r6.warnings
    );

    // W4 warning: step predicate updates `a` while leaving `b` completely unconstrained.
    let unframed_als = r#"
sig Node {
  var a: lone Node,
  var b: lone Node
}
pred step_a[n: Node] { a' = a + n->n }
pred nothing { a' = a and b' = b }
fact { always (nothing or some n: Node | step_a[n]) }
run Show { some Node } for 2 but 3 steps
"#;
    let m = elinvar_als::read("unframed.als", unframed_als).unwrap();
    let r = m.command(m.find("Show").unwrap()).report();
    assert!(
        r.warnings
            .iter()
            .any(|w| w.code == "als.unframed_var" && w.message.contains('b')),
        "{:?}",
        r.warnings
    );

    // W5: ordering relations grouped and empty relations collapsed; brief omits both.
    let ord_als = r#"
open util/ordering[Tick] as T
sig Tick {}
sig Empty {}
sig Full {}
run Show { some Full and no Empty } for 2
"#;
    let m = elinvar_als::read("ord.als", ord_als).unwrap();
    let r = m.command(m.find("Show").unwrap()).report();
    assert!(r.story.contains("empty: Empty"), "{}", r.story);
    assert!(r.story.contains("order: "), "{}", r.story);
    let brief = elinvar::story_brief(&r);
    assert!(!brief.contains("empty:"), "{brief}");
    assert!(!brief.contains("order:"), "{brief}");
    assert!(brief.contains("Full = {"), "{brief}");
}

#[test]
fn b8_single_state_b10_enum_aliases_b11_type_warnings_and_w9_witness() {
    // B8: a check free of temporal ops/primes on a model with `var` fields uses 1 state.
    let static_var = r#"
sig Person { var follows: set Person }
sig Item { owner: one Person, var shared: set Person }
Static10: check { shared & owner.~follows in owner.~follows } for 5
Static1:  check { shared & owner.~follows in owner.~follows } for 5 but 1 steps
"#;
    let m = elinvar_als::read("b8.als", static_var).unwrap();
    let r10 = m.command(m.find("Static10").unwrap()).report();
    let r1 = m.command(m.find("Static1").unwrap()).report();
    assert_eq!(r10.verdict, Some(Verdict::Holds));
    assert_eq!(r10.stats.primary_variables, r1.stats.primary_variables);

    // B10: enum values appear by name (`Learner`, `Pupil`) in stories, not `Role0`.
    let enum_als = r#"
enum Role { Learner, Pupil }
sig Account { var role: one Role }
pred promote[a: Account] { a.role = Pupil and role' = role ++ a->Learner }
pred nothing { role' = role }
fact { some Account and (all a: Account | a.role = Pupil) and always (nothing or some a: Account | promote[a]) }
assert AlwaysPupil { always all a: Account | a.role = Pupil }
check AlwaysPupil for 2 but 3 steps
"#;
    let m = elinvar_als::read("b10.als", enum_als).unwrap();
    let r = m.command(m.find("AlwaysPupil").unwrap()).report();
    assert_eq!(r.verdict, Some(Verdict::Counterexample), "{}", r.story);
    assert!(r.story.contains("Learner"), "{}", r.story);
    assert!(r.story.contains("Pupil"), "{}", r.story);
    assert!(!r.story.contains("Role0"), "{}", r.story);
    // W9: broken_witness identifies the failing `a = Account0`.
    assert_eq!(r.broken_witness.len(), 1, "{:?}", r.broken_witness);
    assert!(r.story.contains("(for a = Account0)"), "{}", r.story);

    // B11: empty-by-type join and disjoint comparison emit `als.empty_by_type` warnings.
    let b11_als = r#"
sig A { f: lone A }
sig B { g: lone A }
check X { all b: B | no b.f } for 3
check Y { all b: B | b.g != b } for 3
"#;
    let m = elinvar_als::read("b11.als", b11_als).unwrap();
    let rx = m.command(m.find("X").unwrap()).report();
    assert!(
        rx.warnings.iter().any(|w| w.code == "als.empty_by_type"),
        "{:?}",
        rx.warnings
    );
}

#[test]
fn n9_induction_using_and_k_induction() {
    // 1-induction, non-inductive fallback, `using Q`, bogus `using` soundness,
    // and broken invariant counterexample.
    let als = r#"
sig Item {}
var sig Active in Item {}
var sig Seen in Item {}

pred add[x: Item] {
    x not in Active
    Active' = Active + x
    Seen' = Seen + x
}
pred drop[x: Item] {
    x in Active
    Active' = Active - x
    Seen' = Seen
}
pred noop { Active' = Active and Seen' = Seen }

fact Init { no Active and no Seen }
fact Steps { always (noop or (some x: Item | add[x]) or (some x: Item | drop[x])) }

-- Directly 1-inductive: Active is always a subset of Seen.
assert ActiveInSeen { always (Active in Seen) }
check ActiveInSeen for 4 by induction expect 0

-- Needs `using ActiveInSeen` to close by 1-induction if a second predicate
-- depends on it, or test a non-inductive property with an extra `var` flag:
var sig Clean in Item {}
fact InitClean { no Clean }
fact CleanStep {
    always (
        (Clean' = Clean and (all x: Clean | x in Active implies x in Seen))
        or (some x: Item | x in Active and Clean' = Clean + x)
    )
}
-- Clean in Seen is true in all reachable states, but not 1-inductive alone
-- (an unreachable state could have x in Active - Seen and add x to Clean).
assert CleanInSeen { always (Clean in Seen) }
CleanInSeenNoHelp: check CleanInSeen for 3 but 4 steps by induction
CleanInSeenWithHelp: check CleanInSeen for 4 by induction using ActiveInSeen expect 0

-- A false invariant still produces a counterexample, even with `by induction`.
assert NeverActive { always no Active }
check NeverActive for 2 but 3 steps by induction expect 1
"#;
    let m = elinvar_als::read("n9.als", als).unwrap();

    let r1 = m.command(m.find("ActiveInSeen").unwrap()).report();
    assert_eq!(r1.verdict, Some(Verdict::Proved), "{}", r1.story);
    assert_eq!(r1.expect_met, Some(true));
    assert!(r1.story.contains("PROVED"), "{}", r1.story);

    // Without helper, inductive step fails from an unreachable state and falls back to traces.
    let r2 = m.command(m.find("CleanInSeenNoHelp").unwrap()).report();
    assert_eq!(r2.verdict, Some(Verdict::Holds), "{}", r2.story);
    assert!(
        r2.note
            .as_deref()
            .is_some_and(|n| n.contains("possibly unreachable state")),
        "note: {:?}\nstory:\n{}",
        r2.note,
        r2.story
    );

    // With `using ActiveInSeen`, joint 1-induction closes as Proved!
    let r3 = m.command(m.find("CleanInSeenWithHelp").unwrap()).report();
    assert_eq!(r3.verdict, Some(Verdict::Proved), "{}", r3.story);
    assert_eq!(r3.expect_met, Some(true));

    // False invariant falls back and reports a real counterexample.
    let r4 = m.command(m.find("NeverActive").unwrap()).report();
    assert_eq!(r4.verdict, Some(Verdict::Counterexample), "{}", r4.story);
    assert_eq!(r4.expect_met, Some(true));

    // 2-induction (`by induction 2`): 3-state cycle A -> B -> A, never C.
    // From arbitrary state: S=C -> S'=C is forbidden only if transitions disallow it;
    // here: A -> B, B -> A, X -> C (only from unreachable X, and nothing enters X!).
    // 1-induction fails (start at X, step to C), while 2-induction succeeds (nothing steps into X)!
    let kind_als = r#"
enum Phase { A, B, X, C }
one sig Machine { var p: one Phase }
fact Init { Machine.p = A }
fact Step {
    always (
        (Machine.p = A and Machine.p' = B)
        or (Machine.p = B and Machine.p' = A)
        or (Machine.p = X and Machine.p' = C)
        or (Machine.p = C and Machine.p' = C)
    )
}
assert NeverC { always (Machine.p != C) }
K1: check NeverC for 4 but 4 steps by induction
K2: check NeverC for 4 by induction 2
"#;
    let m2 = elinvar_als::read("kind.als", kind_als).unwrap();
    let rk1 = m2.command(m2.find("K1").unwrap()).report();
    assert_eq!(rk1.verdict, Some(Verdict::Holds), "{}", rk1.story);
    let rk2 = m2.command(m2.find("K2").unwrap()).report();
    assert_eq!(rk2.verdict, Some(Verdict::Proved), "{}", rk2.story);
    assert!(rk2.story.contains("2-induction"), "{}", rk2.story);
}

#[test]
fn n13_holds_warnings_and_n14_fine_guard_cores() {
    // N13.1: rule-free holds emits `model.trivial_holds` unconditionally (without --explain).
    let triv = r#"
sig A { f: lone A }
check Taut { all a: A | a in A } for 3
"#;
    let m = elinvar_als::read("triv.als", triv).unwrap();
    let rt = m.command(m.find("Taut").unwrap()).report();
    assert_eq!(rt.verdict, Some(Verdict::Holds), "{}", rt.story);
    assert!(
        rt.warnings.iter().any(|w| w.code == "model.trivial_holds"),
        "expected model.trivial_holds warning: {:?}",
        rt.warnings
    );

    // N13.3: vacuous premise emits `model.vacuous_premise` when the premise can never hold.
    let vac_prem = r#"
sig Item {}
var sig Locked in Item {}
fact NeverLocked { always no Locked }
assert LockedImpliesAll { always (all x: Item | x in Locked implies x not in Item) }
check LockedImpliesAll for 3 but 3 steps
"#;
    let m = elinvar_als::read("vac.als", vac_prem).unwrap();
    let rv = m.command(m.find("LockedImpliesAll").unwrap()).report();
    assert_eq!(rv.verdict, Some(Verdict::Holds), "{}", rv.story);
    assert!(
        rv.warnings
            .iter()
            .any(|w| w.code == "model.vacuous_premise"),
        "expected model.vacuous_premise warning: {:?}",
        rv.warnings
    );

    // N14: per-step / per-guard unsat core identifies only the guard that holds the promise.
    let guard_als = r#"
enum Role { School, Family }
sig Account { role: one Role }
var sig Released in Account {}

pred release[a: Account] {
    a.role != School
    a not in Released
    Released' = Released + a
}
pred noop { Released' = Released }

fact Init { no Released }
fact Steps { always (noop or (some a: Account | release[a])) }

assert NoSchoolReleased { always (all a: Released | a.role != School) }
check NoSchoolReleased for 2 but 3 steps
"#;
    let m = elinvar_als::read("n14.als", guard_als).unwrap();
    let r = m
        .command(m.find("NoSchoolReleased").unwrap())
        .report_explained();
    assert_eq!(r.verdict, Some(Verdict::Holds), "{}", r.story);
    let core = r.core.as_ref().expect("expected unsat core");
    assert!(
        core.used
            .iter()
            .any(|u| u.starts_with("release:") && u.contains("a.role != School")),
        "expected guard `release: a.role != School` in core.used: {:?}",
        core.used
    );
    assert!(
        core.unused
            .iter()
            .any(|u| u.starts_with("release:") && u.contains("not in Released")),
        "expected redundant guard in core.unused: {:?}",
        core.unused
    );

    // N14 on SQL temporal import: core names the SQL triggers themselves!
    let sql = r#"
CREATE TABLE items (
    id INT PRIMARY KEY,
    kind TEXT NOT NULL CHECK (kind IN ('free', 'paid')),
    closed INT NOT NULL CHECK (closed IN (0, 1))
);
CREATE TRIGGER tr_no_insert_closed_paid BEFORE INSERT ON items
WHEN NEW.kind = 'paid' AND NEW.closed = 1
BEGIN
    SELECT RAISE(ABORT, 'paid must start open');
END;
CREATE TRIGGER tr_no_close_paid BEFORE UPDATE ON items
WHEN NEW.kind = 'paid' AND NEW.closed = 1
BEGIN
    SELECT RAISE(ABORT, 'paid cannot close');
END;
"#;
    let imp = elinvar_als::import_sql_with(
        "n14.sql",
        sql,
        &elinvar_als::SqlImportOptions::new().temporal(true),
    )
    .unwrap();
    let mut full = imp.model.clone();
    full.push_str(
        "\nfact StartEmpty { no items }\n\
         assert PaidStaysOpen { always (all x: items | x.kind = items_kind_paid implies int[x.closed] = 0) }\n\
         check PaidStaysOpen for 2 but 3 steps\n",
    );
    let m_sql = elinvar_als::read("n14_sql.als", &full).unwrap();
    let rs = m_sql
        .command(m_sql.find("PaidStaysOpen").unwrap())
        .report_explained();
    assert_eq!(rs.verdict, Some(Verdict::Holds), "{}", rs.story);
    let score = rs.core.as_ref().expect("expected SQL trigger core");
    assert!(
        score
            .used
            .iter()
            .any(|u| u.contains("tr_no_insert_closed_paid")),
        "expected SQL trigger name in core.used: {:?}",
        score.used
    );
    assert!(
        score.used.iter().any(|u| u.contains("tr_no_close_paid")),
        "expected SQL trigger name in core.used: {:?}",
        score.used
    );
}

#[test]
fn util_history_module_and_function_reader() {
    // W15: `open util/history[Tick]` provides timestamped append-only history
    // helpers and catches the same-tick boundary between `latest` and `latest_strict`.
    let hist_model = "
open util/history[Tick]

sig Tick {}
sig Policy { at: one Tick }

assert LatestMatchesStrict {
    all t: Tick | latest[Policy, at, t] = latest_strict[Policy, at, t]
}
check LatestMatchesStrict for 3

assert SameTickExplainsDifference {
    all t: Tick |
        (no p: Policy | same_tick[p.at, t]) implies
        latest[Policy, at, t] = latest_strict[Policy, at, t]
}
check SameTickExplainsDifference for 3
";
    let m = elinvar_als::read("history.als", hist_model).unwrap();
    let r_fail = m.command(m.find("LatestMatchesStrict").unwrap()).report();
    assert_eq!(
        r_fail.verdict,
        Some(Verdict::Counterexample),
        "{}",
        r_fail.story
    );
    let r_ok = m
        .command(m.find("SameTickExplainsDifference").unwrap())
        .report();
    assert_eq!(r_ok.verdict, Some(Verdict::Holds), "{}", r_ok.story);

    // W10: `read_with_function` resolves 0-arg and parameterized functions.
    let f_model = "
sig Item { tag: lone Tag }
sig Tag {}
fun tagged: set Item { { x: Item | some x.tag } }
fun by_tag[t: Tag]: set Item { { x: Item | x.tag = t } }
";
    let (_m0, e0) = elinvar_als::read_with_function("f.als", f_model, "tagged").unwrap();
    assert_eq!(e0.arity(), Some(1));
    let (_m1, e1) = elinvar_als::read_with_function("f.als", f_model, "by_tag").unwrap();
    assert_eq!(e1.arity(), Some(2));
}

#[test]
fn b12_step_naming_and_b17_per_check_warnings() {
    // B12 case 1 & 3: a non-step predicate (`shaped`, no prime) never names a step,
    // and an idempotent write (`add_item` adding an already-present item) is labeled
    // `nothing changes` when no changing relation actually changed.
    let m1 = "
sig Item {}
var sig Active in Item {}

pred shaped { Active in Item }
pred add_item[i: Item] { Active' = Active + i }
pred nothing { Active' = Active }

fact {
    no Active
    always shaped
    always (nothing or (some i: Item | add_item[i]))
}

assert NeverActive { always no Active }
check NeverActive for 2 but 3 steps
";
    let parsed1 = elinvar_als::read("b12_a.als", m1).unwrap();
    let rep1 = parsed1
        .command(parsed1.find("NeverActive").unwrap())
        .report();
    assert_eq!(
        rep1.verdict,
        Some(Verdict::Counterexample),
        "{}",
        rep1.story
    );
    assert!(
        !rep1.story.contains("shaped"),
        "prime-less predicate `shaped` must not name a step:\n{}",
        rep1.story
    );
    // On the self-loop where Active does not change, the step must say `nothing changes`
    // rather than `add_item(Item0)` (even though `add_item` is idempotent there).
    assert!(
        rep1.story.contains("nothing changes"),
        "expected `nothing changes` on no-change loop step:\n{}",
        rep1.story
    );

    // B12 case 2: two designs (`uploadOld` and `uploadNew`) in one file, one check
    // for each: the check using `uploadNew` must name its step `uploadNew`, never `uploadOld`.
    let m2 = "
sig Read {}
var sig Uploaded in Read {}

pred uploadOld[r: Read] { Uploaded' = Uploaded + r }
pred uploadNew[r: Read] { Uploaded' = Uploaded + r }
pred nothing { Uploaded' = Uploaded }

pred traceOld { no Uploaded and always (nothing or (some r: Read | uploadOld[r])) }
pred traceNew { no Uploaded and always (nothing or (some r: Read | uploadNew[r])) }

assert CheckOld { traceOld implies always no Uploaded }
assert CheckNew { traceNew implies always no Uploaded }

check CheckOld for 2 but 3 steps
check CheckNew for 2 but 3 steps
";
    let parsed2 = elinvar_als::read("b12_b.als", m2).unwrap();
    let r_old = parsed2.command(parsed2.find("CheckOld").unwrap()).report();
    let r_new = parsed2.command(parsed2.find("CheckNew").unwrap()).report();
    assert!(r_old.story.contains("uploadOld("), "{}", r_old.story);
    assert!(!r_old.story.contains("uploadNew("), "{}", r_old.story);
    assert!(r_new.story.contains("uploadNew("), "{}", r_new.story);
    assert!(
        !r_new.story.contains("uploadOld("),
        "CheckNew must not steal step name from CheckOld:\n{}",
        r_new.story
    );

    // B17: per-check warnings stay attached only to the check that owns them.
    let m3 = "
sig A {}
sig B {}
sig C {}

assert X { no (A & B) }
assert Y { no (B & C) }

check X for 2
check Y for 2
";
    let parsed3 = elinvar_als::read("b17.als", m3).unwrap();
    let rx = parsed3.command(parsed3.find("X").unwrap()).report();
    let ry = parsed3.command(parsed3.find("Y").unwrap()).report();
    let wx: Vec<_> = rx
        .warnings
        .iter()
        .filter(|w| w.code == "als.empty_by_type")
        .collect();
    let wy: Vec<_> = ry
        .warnings
        .iter()
        .filter(|w| w.code == "als.empty_by_type")
        .collect();
    assert_eq!(wx.len(), 1, "X type warnings: {wx:?}");
    assert_eq!(wy.len(), 1, "Y type warnings: {wy:?}");
    assert_ne!(
        wx[0].place, wy[0].place,
        "X and Y must each carry only their own warning"
    );
}

#[test]
fn b13_minimal_core_and_b14_fast_budgeted_explain() {
    // B13 exact repro: `InsideTheFence` needs ONLY `sig Open`, NOT `fact Steps`.
    let b13 = "
sig Person {}
sig Item { owner: one Person, var shared: set Person, var seen: set Person }
var sig Open in Item {}

fun canOpen: Item -> Person {
  { i: Open, p: Person | p = i.owner or (p in i.shared and p in i.seen) }
}
fun fence: Item -> Person { { i: Item, p: Person | p = i.owner or p in i.shared } }

pred share[i: Item, p: Person] { shared' = shared + i->p and seen' = seen and Open' = Open }
pred see[i: Item, p: Person] { p in i.shared and seen' = seen + i->p and shared' = shared and Open' = Open }
pred unlock[i: Item] { Open' = Open + i and shared' = shared and seen' = seen }
pred nothing { shared' = shared and seen' = seen and Open' = Open }

fact Steps {
  no shared and no seen and no Open
  always (nothing or (some i: Item | unlock[i]) or (some i: Item, p: Person | share[i, p] or see[i, p]))
}

assert InsideTheFence { always canOpen in fence }
check InsideTheFence for 4 but 8 steps

assert SeenRequiresShared { always seen in shared }
check SeenRequiresShared for 3 but 5 steps
";
    let m = elinvar_als::read("b13.als", b13).unwrap();

    // 1. B13: `InsideTheFence` must have ONLY `sig Open` in `used`, NOT `fact Steps`!
    let r1 = m
        .command(m.find("InsideTheFence").unwrap())
        .report_explained();
    assert_eq!(r1.verdict, Some(Verdict::Holds), "{}", r1.story);
    let c1 = r1.core.as_ref().expect("expected core");
    assert_eq!(
        c1.used,
        vec!["sig Open".to_string()],
        "B13: fact Steps must NOT appear in minimal core:\n{}",
        r1.story
    );
    assert!(
        c1.unused.contains(&"fact Steps".to_string()),
        "fact Steps should be unused: {:?}",
        c1.unused
    );

    // 2. B13 / N14: `SeenRequiresShared` genuinely needs `see`'s guard `p in i.shared`
    //    AND `fact Steps` has an init clause (`no shared and no seen and no Open`).
    //    Guard refinement must preserve init and report `see: `p in i.shared`` in `used`!
    let r2 = m
        .command(m.find("SeenRequiresShared").unwrap())
        .report_explained();
    assert_eq!(r2.verdict, Some(Verdict::Holds), "{}", r2.story);
    let c2 = r2.core.as_ref().expect("expected core");
    assert!(
        c2.used
            .iter()
            .any(|u| u.starts_with("see:") && u.contains("p in i.shared")),
        "expected `see: p in i.shared` in used rules:\n{}",
        r2.story
    );
    assert!(
        !c2.used.contains(&"fact Steps".to_string()),
        "fact Steps should be replaced by its specific guard + init:\n{}",
        r2.story
    );

    // 3. B14: cheap 0-rule answer (holds by definition) finishes instantly even
    //    at large scope/steps (`for 7 but 12 steps`), and tight `--budget` bounds
    //    `--explain` cleanly without turning `Holds` into `Unknown`.
    let r1_big = m
        .command(m.find("InsideTheFence").unwrap())
        .scope(7)
        .steps(12)
        .report_explained();
    assert_eq!(r1_big.verdict, Some(Verdict::Holds), "{}", r1_big.story);
    assert_eq!(
        r1_big.core.as_ref().unwrap().used,
        vec!["sig Open".to_string()]
    );

    // When budget is tiny (exhausted during explain), verdict stays `Holds` with a note.
    let r2_tight = m
        .command(m.find("SeenRequiresShared").unwrap())
        .budget(elinvar::sat::Budget::conflicts(50))
        .report_explained();
    if r2_tight.verdict == Some(Verdict::Holds) {
        assert!(
            r2_tight.core.is_some() || r2_tight.note.is_some(),
            "tight budget explain must either finish core or attach note:\n{}",
            r2_tight.story
        );
    }
}

/// LOGIC.md 14.1: the rules of an explained core carry the names the model
/// text gives them. Each check below follows from one rule alone: a field's
/// multiplicity, a scope's count, and an abstract signature's children.
#[test]
fn explained_cores_name_declarations_scopes_and_facts() {
    let text = "abstract sig Animal {}
sig Cat, Dog extends Animal {}
sig Person { pet: one Animal }
fact Owners { some Person }
fact { some Dog }
check OnePet { all p: Person | one p.pet } for 3
check OneCat { lone Cat } for 3 but 1 Cat
check Covered { Animal in Cat + Dog } for 3
";
    let m = elinvar_als::read("labels.als", text).unwrap();
    for (check, used) in [
        ("OnePet", "field pet"),
        ("OneCat", "scope Cat"),
        ("Covered", "sig Animal"),
    ] {
        let r = m.command(m.find(check).unwrap()).report_explained();
        assert_eq!(r.verdict, Some(Verdict::Holds), "{check}: {}", r.story);
        let core = r.core.as_ref().expect("an explained holds has a core");
        assert_eq!(core.used, vec![used.to_string()], "{check}");
        for unused in ["fact Owners", "fact 2"] {
            assert!(core.unused.iter().any(|u| u == unused), "{check}: {core:?}");
        }
    }
}

/// LOGIC.md sections 10 and 15.1 / B26, B27, B28, B36:
/// - `*r` is restricted to `^r + iden` over `univ` (never includes `unused`);
/// - `enum` opens `util/ordering` in declaration order (`Red.next = Green`,
///   `lt[Red, Green]`, `first = Red`, `last = Blue`);
/// - a signature fact mentioning a changing relation holds `always`;
/// - `but 0 steps` returns `model.invalid_steps` instead of `holds`.
#[test]
fn alloy_soundness_rclosure_enum_ordering_temporal_sig_fact_and_zero_steps_b26_b27_b28_b36() {
    // B26: `*r in ^r + iden` holds even when signature `A` is empty.
    let m26 = elinvar_als::read(
        "b26.als",
        "sig A { r: set A }\n\
         check RClosureMatchesIden { *r in ^r + iden } for 3\n\
         run NoExtraRClosure { some *r - (^r + iden) } for 3\n",
    )
    .unwrap();
    let r26 = m26
        .command(m26.find("RClosureMatchesIden").unwrap())
        .report();
    assert_eq!(r26.verdict, Some(Verdict::Holds), "{}", r26.story);
    let r26_run = m26.command(m26.find("NoExtraRClosure").unwrap()).report();
    assert_eq!(r26_run.verdict, Some(Verdict::None), "{}", r26_run.story);

    // B27: `enum` is ordered in declaration order (`CompModule.java`, `addEnum`).
    let m27 = elinvar_als::read(
        "b27.als",
        "enum Color { Red, Green, Blue }\n\
         check N { Red.next = Green } for 3\n\
         check L { lt[Red, Green] } for 3\n\
         check F { first = Red } for 3\n\
         check Last { last = Blue } for 3\n\
         check NotWrap { no Blue.next } for 3\n",
    )
    .unwrap();
    for name in ["N", "L", "F", "Last", "NotWrap"] {
        let rep = m27.command(m27.find(name).unwrap()).report();
        assert_eq!(rep.verdict, Some(Verdict::Holds), "{name}: {}", rep.story);
    }

    // B27 + explicit `util/ordering`: bare `first` still picks explicit ordering,
    // while `Red.next` and `lt[Red, Green]` use `Color`'s ordering.
    let m27_both = elinvar_als::read(
        "b27_both.als",
        "open util/ordering[Tick]\n\
         sig Tick {}\n\
         enum Color { Red, Green, Blue }\n\
         check Both { some first and first in Tick and Red.next = Green and lt[Red, Green] } for 3\n",
    )
    .unwrap();
    let r27_both = m27_both.command(m27_both.find("Both").unwrap()).report();
    assert_eq!(r27_both.verdict, Some(Verdict::Holds), "{}", r27_both.story);

    // B28: signature fact over a changing relation holds in every state (`always`).
    let m28 = elinvar_als::read(
        "b28.als",
        "sig N { var on: lone N } { no on }\n\
         run Reach { eventually some on } for 3 but 4 steps\n\
         check AlwaysOff { always all n: N | no n.on } for 3 but 4 steps\n",
    )
    .unwrap();
    let r28_run = m28.command(m28.find("Reach").unwrap()).report();
    assert_eq!(r28_run.verdict, Some(Verdict::None), "{}", r28_run.story);
    let r28_chk = m28.command(m28.find("AlwaysOff").unwrap()).report();
    assert_eq!(r28_chk.verdict, Some(Verdict::Holds), "{}", r28_chk.story);

    // B36: `but 0 steps` returns `model.invalid_steps` error instead of `holds`.
    let m36 = elinvar_als::read(
        "b36.als",
        "sig A { var r: set A }\n\
         check Zero { always r = r } for 2 but 0 steps\n",
    )
    .unwrap();
    let r36 = m36.command(m36.find("Zero").unwrap()).report();
    assert_eq!(r36.verdict, None, "{}", r36.story);
    assert!(
        r36.errors.iter().any(|e| e.code == "model.invalid_steps"),
        "expected model.invalid_steps: {:?}",
        r36.errors
    );
}
