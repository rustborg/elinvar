//! LOGIC.md section 13.6: the temporal worked examples, each a test, and
//! the trace errors of section 13.3.

#![allow(clippy::unwrap_used)] // test helpers, as clippy.toml allows in tests

use elinvar_logic::{Expr, Formula, Instance, Relation, Trace, Universe, evaluate_trace};

fn fixture() -> (Trace, Expr) {
    let u = Universe::new(["A"]).unwrap();
    let s = Relation::changing("s", 1);
    let state = |names: &[&[&str]]| {
        let mut i = Instance::new(&u);
        i.set(&s, u.tuple_set(1, names).unwrap()).unwrap();
        i
    };
    let states = vec![state(&[]), state(&[&["A"]]), state(&[])];
    let t = Trace::new(Instance::new(&u), states, 1).unwrap();
    (t, Expr::relation(&s))
}

#[test]
fn worked_examples() {
    let (t, s) = fixture();
    let some = s.some();
    let none = s.no();
    let cases: Vec<(Formula, bool)> = vec![
        (some.clone(), false),
        (some.after(), true),
        (some.eventually(), true),
        (some.always(), false),
        (some.eventually().always(), true),
        (some.always().eventually(), false),
        (none.until(&some), true),
        (some.releases(&none), false),
        (some.once(), false),
        (some.once().after(), true),
        (some.before().after().after(), true),
        (none.historically().eventually(), true),
        (some.implies(&none.before()).always(), true),
        (none.since(&some).after(), true),
        (some.triggered(&none), true),
        (s.prime().equals(&s), false),
        (s.prime().equals(&s).not().always(), true),
    ];
    for (f, want) in cases {
        assert_eq!(evaluate_trace(&t, &f), Ok(want), "{f}");
    }
}

#[test]
fn trace_errors() {
    let u = Universe::new(["A"]).unwrap();
    let fixed = Instance::new(&u);
    assert_eq!(
        Trace::new(fixed.clone(), vec![], 0).unwrap_err().code,
        "trace.no_states"
    );
    assert_eq!(
        Trace::new(fixed.clone(), vec![Instance::new(&u)], 1)
            .unwrap_err()
            .code,
        "trace.loop"
    );
    let s = Relation::changing("s", 1);
    let mut with_s = Instance::new(&u);
    with_s.set(&s, u.all(1).unwrap()).unwrap();
    assert_eq!(
        Trace::new(fixed, vec![with_s, Instance::new(&u)], 0)
            .unwrap_err()
            .code,
        "trace.relations"
    );
}

/// LOGIC.md section 5: declarations over sets and relations.
#[test]
fn declarations_over_sets() {
    use elinvar_logic::{Decl, DeclMult, Variable, evaluate};
    let u = Universe::new(["A", "B"]).unwrap();
    let s = Relation::unary("s");
    let mut i = Instance::new(&u);
    i.set(&s, u.tuple_set(1, &[&["A"]]).unwrap()).unwrap();
    let se = Expr::relation(&s);
    let x = Variable::with_arity("x", 1);
    let xe = Expr::variable(&x);
    let univ = Expr::univ();
    // some x: set univ | no x, and every subset of univ is inside it.
    let some_empty = Formula::some(vec![Decl::with(&x, DeclMult::Set, &univ)], &xe.no());
    assert_eq!(evaluate(&i, &some_empty), Ok(true));
    let all_inside = Formula::all(vec![Decl::with(&x, DeclMult::Set, &univ)], &xe.is_in(&univ));
    assert_eq!(evaluate(&i, &all_inside), Ok(true));
    // one x: some univ | x = s: exactly one nonempty subset is {A}.
    let one = Formula::one(vec![Decl::with(&x, DeclMult::Some, &univ)], &xe.equals(&se));
    assert_eq!(evaluate(&i, &one), Ok(true));
    // lone x: some univ | x in s: of the nonempty subsets, only {A}.
    let lone = Formula::lone(vec![Decl::with(&x, DeclMult::Some, &univ)], &xe.is_in(&se));
    assert_eq!(evaluate(&i, &lone), Ok(true));
    // A relation variable: all r: univ -> univ | r.r in univ -> univ.
    let r = Variable::with_arity("r", 2);
    let re = Expr::variable(&r);
    let rel = Formula::all(
        vec![Decl::with(&r, DeclMult::Set, &univ.product(&univ))],
        &re.join(&re).is_in(&univ.product(&univ)),
    );
    assert_eq!(evaluate(&i, &rel), Ok(true));
    // Over a comprehension's declarations, atoms only.
    let bad = Expr::comprehension(
        vec![Decl::with(&x, DeclMult::Set, &univ)],
        &Formula::truth(),
    );
    let errors = elinvar_logic::evaluate_expr(&i, &bad).unwrap_err();
    assert_eq!(errors[0].code, "logic.higher_order");
}

/// LOGIC.md 13.3: an expression or integer evaluated at a position past the
/// loop is unrolled by its own past depth, as a formula is. The trace is
/// `{A}, {}` looping to state 1; at position 2, `before some s` looks at
/// position 1, where `s` is empty.
#[test]
fn past_operators_inside_expressions_use_their_past_depth() {
    use elinvar_logic::{
        IntExpr, evaluate_trace_at, evaluate_trace_expr_at, evaluate_trace_int_at,
    };
    let u = Universe::new(["A"]).unwrap();
    let s = Relation::changing("s", 1);
    let state = |names: &[&[&str]]| {
        let mut i = Instance::new(&u);
        i.set(&s, u.tuple_set(1, names).unwrap()).unwrap();
        i
    };
    let t = Trace::new(Instance::new(&u), vec![state(&[&["A"]]), state(&[])], 1).unwrap();
    let cond = Expr::relation(&s).some().before();
    let as_set = Expr::if_then_else(&cond, &Expr::univ(), &Expr::none());
    let as_int = IntExpr::if_then_else(&cond, &IntExpr::constant(1), &IntExpr::constant(0));
    for (p, want) in [(1, true), (2, false), (3, false)] {
        assert_eq!(
            evaluate_trace_at(&t, &cond, p, &[]),
            Ok(want),
            "formula at {p}"
        );
        assert_eq!(
            evaluate_trace_expr_at(&t, &as_set, p).unwrap().len(),
            usize::from(want),
            "expression at {p}"
        );
        assert_eq!(
            evaluate_trace_int_at(&t, &as_int, p),
            Ok(i64::from(want)),
            "integer at {p}"
        );
    }
}
