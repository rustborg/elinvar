//! LOGIC.md section 9: the worked examples, each a test (AGENTS.md law 29).
//!
//! The universe is (A, B, C) and the instance is
//! s = {A, B}, t = {B, C}, r = {(A,B), (B,C)}, q = {(A,C)}.

#![allow(clippy::unwrap_used)] // test helpers, as clippy.toml allows in tests

use elinvar_logic::{
    Decl, Expr, Formula, Instance, Relation, TupleSet, Universe, Variable, evaluate, evaluate_expr,
};

struct Fixture {
    u: Universe,
    i: Instance,
    s: Expr,
    t: Expr,
    r: Expr,
    q: Expr,
}

fn fixture() -> Fixture {
    let u = Universe::new(["A", "B", "C"]).unwrap();
    let (s, t) = (Relation::unary("s"), Relation::unary("t"));
    let (r, q) = (Relation::binary("r"), Relation::binary("q"));
    let mut i = Instance::new(&u);
    i.set(&s, u.tuple_set(1, &[&["A"], &["B"]]).unwrap())
        .unwrap();
    i.set(&t, u.tuple_set(1, &[&["B"], &["C"]]).unwrap())
        .unwrap();
    i.set(&r, u.tuple_set(2, &[&["A", "B"], &["B", "C"]]).unwrap())
        .unwrap();
    i.set(&q, u.tuple_set(2, &[&["A", "C"]]).unwrap()).unwrap();
    Fixture {
        u,
        i,
        s: Expr::relation(&s),
        t: Expr::relation(&t),
        r: Expr::relation(&r),
        q: Expr::relation(&q),
    }
}

fn set(u: &Universe, arity: usize, tuples: &[&[&str]]) -> TupleSet {
    u.tuple_set(arity, tuples).unwrap()
}

#[track_caller]
fn expect_expr(f: &Fixture, e: &Expr, arity: usize, tuples: &[&[&str]]) {
    let got = evaluate_expr(&f.i, e).unwrap();
    assert_eq!(got, set(&f.u, arity, tuples), "{e}");
}

#[track_caller]
fn expect_formula(f: &Fixture, formula: &Formula, value: bool) {
    assert_eq!(evaluate(&f.i, formula), Ok(value), "{formula}");
}

#[test]
fn expressions() {
    let f = fixture();
    let (s, t, r, q) = (&f.s, &f.t, &f.r, &f.q);
    expect_expr(&f, &Expr::none(), 1, &[]);
    expect_expr(&f, &Expr::univ(), 1, &[&["A"], &["B"], &["C"]]);
    expect_expr(
        &f,
        &Expr::iden(),
        2,
        &[&["A", "A"], &["B", "B"], &["C", "C"]],
    );
    expect_expr(&f, &s.union(t), 1, &[&["A"], &["B"], &["C"]]);
    expect_expr(&f, &s.intersection(t), 1, &[&["B"]]);
    expect_expr(&f, &s.difference(t), 1, &[&["A"]]);
    expect_expr(
        &f,
        &s.product(t),
        2,
        &[&["A", "B"], &["A", "C"], &["B", "B"], &["B", "C"]],
    );
    expect_expr(&f, &s.join(r), 1, &[&["B"], &["C"]]);
    expect_expr(&f, &r.join(t), 1, &[&["A"], &["B"]]);
    expect_expr(&f, &r.join(r), 2, &[&["A", "C"]]);
    expect_expr(&f, &r.join(&Expr::univ()), 1, &[&["A"], &["B"]]);
    expect_expr(&f, &Expr::univ().join(r), 1, &[&["B"], &["C"]]);
    expect_expr(&f, &r.transpose(), 2, &[&["B", "A"], &["C", "B"]]);
    expect_expr(
        &f,
        &r.closure(),
        2,
        &[&["A", "B"], &["A", "C"], &["B", "C"]],
    );
    expect_expr(
        &f,
        &r.reflexive_closure(),
        2,
        &[
            &["A", "A"],
            &["A", "B"],
            &["A", "C"],
            &["B", "B"],
            &["B", "C"],
            &["C", "C"],
        ],
    );
    expect_expr(&f, &r.override_with(q), 2, &[&["A", "C"], &["B", "C"]]);
    expect_expr(&f, &s.override_with(t), 1, &[&["A"], &["B"], &["C"]]);
    expect_expr(&f, &t.domain_restriction(r), 2, &[&["B", "C"]]);
    expect_expr(&f, &r.range_restriction(s), 2, &[&["A", "B"]]);

    // {x: univ | some x.r}
    let x = Variable::new("x");
    let xe = Expr::variable(&x);
    expect_expr(
        &f,
        &Expr::comprehension(vec![Decl::new(&x, &Expr::univ())], &xe.join(r).some()),
        1,
        &[&["A"], &["B"]],
    );

    // {x: s, y: x.r | y in t}
    let y = Variable::new("y");
    let ye = Expr::variable(&y);
    expect_expr(
        &f,
        &Expr::comprehension(
            vec![Decl::new(&x, s), Decl::new(&y, &xe.join(r))],
            &ye.is_in(t),
        ),
        2,
        &[&["A", "B"], &["B", "C"]],
    );

    // {x: s, y: t | x->y in r}
    expect_expr(
        &f,
        &Expr::comprehension(
            vec![Decl::new(&x, s), Decl::new(&y, t)],
            &xe.product(&ye).is_in(r),
        ),
        2,
        &[&["A", "B"], &["B", "C"]],
    );

    // (some s - t) => s else t
    expect_expr(
        &f,
        &Expr::if_then_else(&s.difference(t).some(), s, t),
        1,
        &[&["A"], &["B"]],
    );
    // (no s) => s else t
    expect_expr(&f, &Expr::if_then_else(&s.no(), s, t), 1, &[&["B"], &["C"]]);
}

#[test]
fn formulas() {
    let f = fixture();
    let (s, t, r) = (&f.s, &f.t, &f.r);
    let univ = Expr::univ();
    let none = Expr::none();
    let x = Variable::new("x");
    let y = Variable::new("y");
    let (xe, ye) = (Expr::variable(&x), Expr::variable(&y));
    let over = |v: &Variable, e: &Expr| vec![Decl::new(v, e)];

    expect_formula(&f, &r.is_in(&s.product(t)), true);
    expect_formula(&f, &s.equals(t), false);
    expect_formula(&f, &s.union(t).equals(&univ), true);
    expect_formula(&f, &s.intersection(t).some(), true);
    expect_formula(&f, &s.difference(&univ).no(), true);
    expect_formula(&f, &s.one(), false);
    expect_formula(&f, &s.intersection(t).one(), true);
    expect_formula(&f, &s.lone(), false);
    expect_formula(&f, &s.difference(&univ).lone(), true);
    expect_formula(&f, &Formula::all(over(&x, s), &xe.join(r).some()), true);
    expect_formula(
        &f,
        &Formula::all(over(&x, &univ), &xe.join(r).some()),
        false,
    );
    expect_formula(
        &f,
        &Formula::all(over(&x, &none), &Formula::falsity()),
        true,
    );
    expect_formula(&f, &Formula::some(over(&x, &univ), &xe.join(r).no()), true);
    expect_formula(
        &f,
        &Formula::some(over(&x, &none), &Formula::truth()),
        false,
    );
    expect_formula(&f, &Formula::one(over(&x, &univ), &xe.join(r).no()), true);
    expect_formula(
        &f,
        &Formula::lone(over(&x, &univ), &xe.join(r).some()),
        false,
    );
    expect_formula(
        &f,
        &Formula::no(over(&x, &univ), &xe.is_in(&xe.join(r))),
        true,
    );
    expect_formula(
        &f,
        &Formula::one(
            vec![Decl::new(&x, s), Decl::new(&y, t)],
            &xe.product(&ye).is_in(r),
        ),
        false,
    );
    expect_formula(
        &f,
        &Formula::some(
            vec![Decl::new(&x, &univ), Decl::new(&y, &xe.join(r))],
            &ye.join(r).no(),
        ),
        true,
    );
    expect_formula(&f, &r.join(r).is_in(r), false);
    let rc = r.closure();
    expect_formula(&f, &rc.join(&rc).is_in(&rc), true);
}

#[track_caller]
fn codes_of_build(e: &Expr, f: &Fixture) -> Vec<&'static str> {
    evaluate_expr(&f.i, e)
        .unwrap_err()
        .iter()
        .map(|e| e.code)
        .collect()
}

#[test]
fn build_errors() {
    let f = fixture();
    let (s, t, r) = (&f.s, &f.t, &f.r);
    assert_eq!(codes_of_build(&s.union(r), &f), ["arity.mismatch"]);
    assert_eq!(codes_of_build(&s.join(t), &f), ["arity.join"]);
    assert_eq!(codes_of_build(&s.transpose(), &f), ["arity.not_binary"]);
    assert_eq!(
        codes_of_build(&r.domain_restriction(r), &f),
        ["arity.not_a_set"]
    );

    let x = Variable::new("x");
    let all = Formula::all(vec![Decl::new(&x, r)], &Expr::variable(&x).some());
    let codes: Vec<_> = evaluate(&f.i, &all)
        .unwrap_err()
        .iter()
        .map(|e| e.code)
        .collect();
    assert_eq!(codes, ["arity.not_a_set"]);

    // An ill-formed node keeps its parts' errors and adds none.
    assert_eq!(codes_of_build(&s.union(r).join(r), &f), ["arity.mismatch"]);
    assert_eq!(
        codes_of_build(&s.union(r).union(&r.domain_restriction(r)), &f),
        ["arity.mismatch", "arity.not_a_set"]
    );
}

#[test]
fn build_errors_carry_the_place_of_the_call() {
    let f = fixture();
    let line = line!() + 1;
    let bad = f.s.union(&f.r);
    let errors = evaluate_expr(&f.i, &bad).unwrap_err();
    let place = errors[0].place.as_ref().unwrap();
    assert_eq!(place.line, line);
    assert!(place.file.ends_with("worked_examples.rs"));
}

#[test]
fn checked_before_evaluation() {
    let f = fixture();
    let (s, t) = (&f.s, &f.t);
    let x = Variable::new("x");
    let y = Variable::new("y");
    let (xe, ye) = (Expr::variable(&x), Expr::variable(&y));
    let codes = |formula: &Formula| -> Vec<&'static str> {
        evaluate(&f.i, formula)
            .unwrap_err()
            .iter()
            .map(|e| e.code)
            .collect()
    };

    assert_eq!(codes(&xe.is_in(s)), ["logic.free_variable"]);
    assert_eq!(
        codes(&Formula::falsity().and(&xe.is_in(s))),
        ["logic.free_variable"]
    );
    assert_eq!(
        codes(&Formula::all(
            vec![Decl::new(&x, &Expr::none())],
            &ye.is_in(s)
        )),
        ["logic.free_variable"]
    );
    assert_eq!(
        codes(&Formula::all(
            vec![Decl::new(&x, s), Decl::new(&x, t)],
            &xe.is_in(s)
        )),
        ["logic.rebound_variable"]
    );
    assert_eq!(
        codes(&Formula::all(
            vec![Decl::new(&x, s)],
            &Formula::some(vec![Decl::new(&x, t)], &xe.is_in(s))
        )),
        ["logic.rebound_variable"]
    );

    let siblings = Formula::all(vec![Decl::new(&x, s)], &xe.is_in(s))
        .and(&Formula::all(vec![Decl::new(&x, t)], &xe.is_in(t)));
    assert_eq!(evaluate(&f.i, &siblings), Ok(true));

    let inner = Expr::comprehension(vec![Decl::new(&x, s)], &xe.is_in(t));
    let own_expr = Formula::all(vec![Decl::new(&x, &inner)], &xe.is_in(s));
    assert_eq!(evaluate(&f.i, &own_expr), Ok(true));
}
