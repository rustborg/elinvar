//! The README's example in Rust (R23, R26, phase 4's exit criterion): under
//! fifty lines, and its failure reads as a short story.

#![allow(clippy::unwrap_used)] // test helpers, as clippy.toml allows in tests

use elinvar::prelude::*;

// The example starts here.
fn notes_need_access() -> (Model, Formula) {
    let mut m = Model::new();
    let person = m.set("Person");
    let item = m.set("Item");
    let owner = m.field_with("owner", &item, Multiplicity::One, &person);
    let follows = m.changing_field("follows", &person, &person); // follower -> reader
    let shared = m.changing_field("shared", &item, &person);
    let notes = m.changing_field("notes", &item, &person);

    // Who can open an item: its owner, and those it is shared with who
    // still follow the owner.
    let can_open = owner.union(&shared.intersection(&owner.join(&follows.transpose())));

    m.fact(shared.no().and(&notes.no()));
    m.action("share", [&item, &person], |step, [i, p]| {
        step.when(i.join(&owner).is_in(&p.join(&follows)));
        step.add(&shared, i.product(&p));
    });
    m.action("unfollow", [&person, &person], |step, [p, q]| {
        step.when(q.is_in(&p.join(&follows)));
        step.remove(&follows, p.product(&q));
    });
    let note = m.action("note", [&item, &person], |step, [i, p]| {
        step.when(p.is_in(&i.join(&shared))); // forgot the follow
        step.add(&notes, i.product(&p));
    });

    let promise = always(all([&item, &person], |[i, p]| {
        note.happens(&[&i, &p])
            .implies(&p.is_in(&i.join(&can_open)))
    }));
    (m, promise)
}
// The example ends here.

#[test]
#[should_panic(expected = "COUNTEREXAMPLE")]
fn the_example_fails_in_cargo_test() {
    let (m, promise) = notes_need_access();
    m.check(&promise)
        .named("NotesNeedAccess")
        .scope(3)
        .steps(6)
        .assert_holds();
}

#[test]
fn the_example_is_under_fifty_lines() {
    let source = include_str!("readme.rs");
    let start = source.find("// The example starts here.").unwrap();
    let end = source.find("// The example ends here.").unwrap();
    let lines = source[start..end].lines().count() - 1;
    assert!(lines < 50, "{lines} lines");
}

#[test]
fn the_story_is_short_and_shrunk() {
    let (m, promise) = notes_need_access();
    let report = m
        .check(&promise)
        .named("NotesNeedAccess")
        .scope(3)
        .steps(6)
        .report();
    println!("{report}");
    assert_eq!(report.verdict, Some(Verdict::Counterexample));
    // Two people, one following the other, and one item, are enough.
    let shrunk = report.shrunk_to.as_ref().unwrap();
    assert_eq!(
        shrunk.0,
        [("Person".to_string(), 2), ("Item".to_string(), 1)]
    );
    assert!(report.fully_shrunk);
    assert!(report.broken_at.is_some());
    assert!(report.story.lines().count() < 20, "{}", report.story);
}

/// LOGIC.md 14.1 and phase 4's exit criterion: the README example's result
/// is a golden file. `cargo x bless results` rewrites it, as part of an
/// intended change only (AGENTS.md law 30).
#[test]
fn the_result_is_golden() {
    let (m, promise) = notes_need_access();
    let report = m
        .check(&promise)
        .named("NotesNeedAccess")
        .scope(3)
        .steps(6)
        .report();
    let text = serde_json::to_string_pretty(&report).unwrap() + "\n";
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/golden/readme_result.json"
    );
    if std::env::var("ELINVAR_BLESS").as_deref() == Ok("results") {
        std::fs::write(path, &text).unwrap();
        return;
    }
    let want = std::fs::read_to_string(path)
        .expect("golden file missing; `cargo x bless results` writes it");
    assert_eq!(
        text, want,
        "the result changed; if intended, `cargo x bless results`"
    );
}
