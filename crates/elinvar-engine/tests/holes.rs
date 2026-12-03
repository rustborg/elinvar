//! Planted holes (CORPUS.md section 5, R17): models with a known way to
//! break their promise, each translated from `corpus/holes/`, with a
//! sibling where the hole is fixed. Reporting no counterexample for a hole
//! is a bug in Elinvar; reporting one for a sibling is too.

#![allow(clippy::unwrap_used)] // test helpers, as clippy.toml allows in tests

use elinvar_engine::logic::{Decl, Expr, Formula, Multiplicity, Variable};
use elinvar_engine::{Model, Verdict};

fn var(name: &str) -> (Variable, Expr) {
    let v = Variable::new(name);
    let e = Expr::variable(&v);
    (v, e)
}

#[test]
fn hierarchy() {
    // corpus/holes/hierarchy.als
    let mut m = Model::new();
    let employee = m.set("Employee");
    let manager = m.field_with("manager", &employee, Multiplicity::Lone, &employee);
    let (e, ee) = var("e");
    let (t, te) = var("t");
    m.fact(Formula::no(
        vec![Decl::new(&e, &employee)],
        &ee.join(&manager).equals(&ee),
    ));
    let acyclic = Formula::no(
        vec![Decl::new(&e, &employee)],
        &ee.is_in(&ee.join(&manager.closure())),
    );
    let has_top = Formula::all(
        vec![Decl::new(&e, &employee)],
        &Formula::some(
            vec![Decl::new(&t, &ee.join(&manager.reflexive_closure()))],
            &te.join(&manager).no(),
        ),
    );
    let out = m.check(&has_top).scope(3).solve().unwrap();
    assert_eq!(out.verdict, Verdict::Counterexample);
    let out = m
        .check(&acyclic.implies(&has_top))
        .scope(3)
        .solve()
        .unwrap();
    assert_eq!(out.verdict, Verdict::Holds);
}

#[test]
fn access() {
    // corpus/holes/access.als
    let mut m = Model::new();
    let group = m.set("Group");
    let user = m.set("User");
    let doc = m.set("Doc");
    let grants = m.field("grants", &group, &doc);
    let member = m.field("member", &user, &group);
    let access = m.field("access", &user, &doc);
    let (u, ue) = var("u");
    let (d, de) = var("d");
    let decls = || vec![Decl::new(&u, &user), Decl::new(&d, &ue.join(&access))];
    let granted = Formula::all(decls(), &grants.join(&de).some());
    let granted_to_member = Formula::all(
        decls(),
        &ue.join(&member).intersection(&grants.join(&de)).some(),
    );
    let only_through_groups = access.is_in(&member.join(&grants));
    let out = m
        .check(&granted.implies(&only_through_groups))
        .scope(3)
        .solve()
        .unwrap();
    assert_eq!(out.verdict, Verdict::Counterexample);
    let out = m
        .check(&granted_to_member.implies(&only_through_groups))
        .scope(3)
        .solve()
        .unwrap();
    assert_eq!(out.verdict, Verdict::Holds);
}

/// The sharing model of corpus/holes/sharing.als, with rule 3 as given.
fn sharing(note_needs_access: bool) -> (Model, Expr, Expr, Expr, elinvar_engine::Action) {
    let mut m = Model::new();
    let person = m.set("Person");
    let item = m.set("Item");
    let owner = m.field_with("owner", &item, Multiplicity::One, &person);
    let follows = m.changing_field("follows", &person, &person);
    let shared = m.changing_field("shared", &item, &person);
    let notes = m.changing_field("notes", &item, &person);
    // canOpen: owner + (shared & owner.~follows)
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
        if note_needs_access {
            step.when(p.is_in(&i.join(&can_open)));
        } else {
            step.when(p.is_in(&i.join(&shared))); // rule 3 forgot the follow
        }
        step.add(&notes, i.product(&p));
    });
    (m, item, person, can_open, note)
}

fn notes_need_access(
    item: &Expr,
    person: &Expr,
    can_open: &Expr,
    note: &elinvar_engine::Action,
) -> Formula {
    let (i, ie) = var("i");
    let (p, pe) = var("p");
    Formula::all(
        vec![Decl::new(&i, item), Decl::new(&p, person)],
        &note
            .happens(&[&ie, &pe])
            .implies(&pe.is_in(&ie.join(can_open))),
    )
    .always()
}

#[test]
fn sharing_hole_is_a_three_step_trace() {
    // corpus/holes/sharing.als: check NotesNeedAccess for 3 but 6 steps.
    let (m, item, person, can_open, note) = sharing(false);
    let promise = notes_need_access(&item, &person, &can_open, &note);
    let out = m.check(&promise).scope(3).steps(6).solve().unwrap();
    assert_eq!(out.verdict, Verdict::Counterexample);
    // The shortest trace has four states: nothing can break the promise
    // before an item is shared, a follow ended, and a note left. Which
    // order of steps comes first is the solver's; the README's order, with
    // the promise broken at the earliest step, is shrinking's to find
    // (DESIGN.md section 9.6).
    assert_eq!(out.trace.unwrap().states().len(), 4);
    let actions: Vec<Option<&str>> = out.labels.iter().map(|l| l.action.as_deref()).collect();
    assert_eq!(actions[0], Some("share"), "{:?}", out.labels);
    let unfollow = actions.iter().position(|a| *a == Some("unfollow"));
    let last_note = actions.iter().rposition(|a| *a == Some("note"));
    assert!(
        matches!((unfollow, last_note), (Some(u), Some(n)) if u < n),
        "{:?}",
        out.labels
    );
}

#[test]
fn sharing_sibling_holds() {
    let (m, item, person, can_open, note) = sharing(true);
    let promise = notes_need_access(&item, &person, &can_open, &note);
    let out = m.check(&promise).scope(3).steps(6).solve().unwrap();
    assert_eq!(out.verdict, Verdict::Holds);
}
