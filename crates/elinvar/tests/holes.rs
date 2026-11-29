//! Planted holes (CORPUS.md section 5, R17): models with a known way to
//! break their promise, each translated from `corpus/holes/`, with a
//! sibling where the hole is fixed. Reporting no counterexample for a hole
//! is a bug in Elinvar; reporting one for a sibling is too.

#![allow(clippy::unwrap_used)] // test helpers, as clippy.toml allows in tests

use elinvar::logic::{Decl, Expr, Formula, Multiplicity, Variable};
use elinvar::{Model, Verdict};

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
