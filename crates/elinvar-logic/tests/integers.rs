//! LOGIC.md section 16: integers, each row with hand-worked values (AGENTS.md
//! law 29).
//!
//! The universe is (A, B, -1, 0, 1, 2) at bitwidth 3, the integers -4 to 3;
//! the atoms -1, 0, 1, and 2 stand for those integers. s = {A, B, 2},
//! t = {-1, 2}, r = {(A, B), (B, A), (A, 1)}.

#![allow(clippy::unwrap_used)] // test helpers, as clippy.toml allows in tests

use elinvar_logic::{
    Decl, Expr, Formula, Instance, IntExpr, Relation, Universe, Variable, evaluate, evaluate_expr,
    evaluate_int,
};

struct Fixture {
    i: Instance,
    s: Expr,
    t: Expr,
    r: Expr,
}

fn fixture() -> Fixture {
    let u = Universe::new(["A", "B", "-1", "0", "1", "2"])
        .unwrap()
        .with_ints(3, &[("-1", -1), ("0", 0), ("1", 1), ("2", 2)])
        .unwrap();
    let (s, t, r) = (
        Relation::unary("s"),
        Relation::unary("t"),
        Relation::binary("r"),
    );
    let mut i = Instance::new(&u);
    i.set(&s, u.tuple_set(1, &[&["A"], &["B"], &["2"]]).unwrap())
        .unwrap();
    i.set(&t, u.tuple_set(1, &[&["-1"], &["2"]]).unwrap())
        .unwrap();
    i.set(
        &r,
        u.tuple_set(2, &[&["A", "B"], &["B", "A"], &["A", "1"]])
            .unwrap(),
    )
    .unwrap();
    Fixture {
        i,
        s: Expr::relation(&s),
        t: Expr::relation(&t),
        r: Expr::relation(&r),
    }
}

fn k(v: i64) -> IntExpr {
    IntExpr::constant(v)
}

fn value(n: &IntExpr) -> i64 {
    evaluate_int(&fixture().i, n).unwrap()
}

/// The value in the fixture `f`, for expressions over its relations.
fn value_in(f: &Fixture, n: &IntExpr) -> i64 {
    evaluate_int(&f.i, n).unwrap()
}

#[test]
fn numbers_wrap_at_the_bitwidth() {
    // LOGIC.md 16.1: at bitwidth 3, 4 wraps to -4 and -5 to 3.
    assert_eq!(value(&k(3)), 3);
    assert_eq!(value(&k(4)), -4);
    assert_eq!(value(&k(-5)), 3);
    assert_eq!(value(&k(3).plus(&k(1))), -4);
    assert_eq!(value(&k(-4).minus(&k(1))), 3);
    assert_eq!(value(&k(3).times(&k(3))), 1); // 9 is 1 mod 8
}

#[test]
fn counts_and_sums() {
    let f = fixture();
    // LOGIC.md 16.2: #r is 3; sum s adds 2, the one integer atom of s;
    // sum t is -1 + 2.
    assert_eq!(value_in(&f, &f.r.count()), 3);
    assert_eq!(value_in(&f, &f.s.sum()), 2);
    assert_eq!(value_in(&f, &f.t.sum()), 1);
    assert_eq!(value_in(&f, &f.s.intersection(&f.t).sum()), 2);
    assert_eq!(value_in(&f, &Expr::none().sum()), 0);
    // #(r + r . r) is 3 + 2 = 5 tuples: (A,B),(B,A),(A,1),(A,A),(B,B),
    // (B,1), six, which wraps to -2.
    let rr = f.r.union(&f.r.join(&f.r));
    assert_eq!(value_in(&f, &rr.count()), -2);
}

#[test]
fn division_rounds_toward_zero() {
    // LOGIC.md 16.2: -3 / 2 is -1, -3 % 2 is -1, 3 / -2 is -1, 3 % -2 is 1.
    assert_eq!(value(&k(-3).divide(&k(2))), -1);
    assert_eq!(value(&k(-3).remainder(&k(2))), -1);
    assert_eq!(value(&k(3).divide(&k(-2))), -1);
    assert_eq!(value(&k(3).remainder(&k(-2))), 1);
    // -4 / -1 is 4, which wraps to -4 at bitwidth 3.
    assert_eq!(value(&k(-4).divide(&k(-1))), -4);
    assert_eq!(value(&k(-4).remainder(&k(-1))), 0);
}

#[test]
fn division_by_zero_follows_kodkod() {
    // LOGIC.md 16.2: x / 0 is minus the sign of x, x % 0 is x.
    assert_eq!(value(&k(3).divide(&k(0))), -1);
    assert_eq!(value(&k(-2).divide(&k(0))), 1);
    assert_eq!(value(&k(0).divide(&k(0))), 0);
    assert_eq!(value(&k(-3).remainder(&k(0))), -3);
}

#[test]
fn shifts_read_the_low_bits_of_the_amount() {
    // LOGIC.md 16.2 at bitwidth 3: m is 2, so the amount is b's 2 low bits.
    assert_eq!(value(&k(1).shift_left(&k(1))), 2);
    assert_eq!(value(&k(1).shift_left(&k(2))), -4); // 4 wraps to -4
    // 3 is at least w: every bit is shifted out.
    assert_eq!(value(&k(1).shift_left(&k(3))), 0);
    // -4's low bits are 00: no shift.
    assert_eq!(value(&k(1).shift_left(&k(-4))), 1);
    assert_eq!(value(&k(-4).shift_right(&k(1))), -2);
    assert_eq!(value(&k(-4).shift_right(&k(3))), -1);
    assert_eq!(value(&k(3).shift_right(&k(3))), 0);
    // -4 is 100, 4 unsigned: 4 >>> 1 is 2.
    assert_eq!(value(&k(-4).unsigned_shift_right(&k(1))), 2);
    assert_eq!(value(&k(-1).unsigned_shift_right(&k(3))), 0);
    // -1 is 111, 7 unsigned: 7 >>> 2 is 1; and -1 as an amount is 3.
    assert_eq!(value(&k(-1).unsigned_shift_right(&k(2))), 1);
    assert_eq!(value(&k(-1).unsigned_shift_right(&k(-1))), 0);
}

#[test]
fn negation_conditionals_and_sums_over_bindings() {
    let f = fixture();
    assert_eq!(value_in(&f, &k(2).negate()), -2);
    assert_eq!(value_in(&f, &k(-4).negate()), -4); // 4 wraps to -4
    let c = IntExpr::if_then_else(&f.s.some(), &k(1), &k(2));
    assert_eq!(value_in(&f, &c), 1);
    // sum x: s | #(x . r) is #{B, 1} + #{A} + #{} = 3.
    let x = Variable::new("x");
    let per = IntExpr::sum_over(
        vec![Decl::new(&x, &f.s)],
        &Expr::variable(&x).join(&f.r).count(),
    );
    assert_eq!(value_in(&f, &per), 3);
}

#[test]
fn comparisons_and_the_set_of_an_integer() {
    let f = fixture();
    let i = &f.i;
    assert!(evaluate(i, &k(-1).lt(&k(0))).unwrap());
    assert!(evaluate(i, &k(3).plus(&k(1)).lt(&k(0))).unwrap()); // -4 < 0
    assert!(evaluate(i, &k(2).lte(&k(2))).unwrap());
    assert!(!evaluate(i, &k(2).gt(&k(2))).unwrap());
    assert!(evaluate(i, &f.r.count().gte(&k(3))).unwrap());
    assert!(evaluate(i, &f.t.sum().equals(&k(1))).unwrap());
    // LOGIC.md 16.3: Int[1] is the atom 1; Int[-3] has no atom.
    let one = evaluate_expr(i, &k(1).to_set()).unwrap();
    assert_eq!(one, i.universe().tuple_set(1, &[&["1"]]).unwrap());
    assert!(evaluate_expr(i, &k(-3).to_set()).unwrap().is_empty());
    assert!(evaluate(i, &k(2).to_set().is_in(&f.s)).unwrap());
    let _ = Formula::truth();
}

#[test]
fn ill_formed_integers_are_errors() {
    let f = fixture();
    // LOGIC.md 16.2: `sum` of a relation, and a sum over sets.
    let e = evaluate_int(&f.i, &f.r.sum()).unwrap_err();
    assert_eq!(e[0].code, "arity.not_a_set");
    let x = Variable::new("x");
    let decl = Decl::with(&x, elinvar_logic::DeclMult::Set, &f.s);
    let e = evaluate_int(&f.i, &IntExpr::sum_over(vec![decl], &k(1))).unwrap_err();
    assert_eq!(e[0].code, "logic.higher_order");
}

#[test]
fn universes_check_their_integers() {
    // LOGIC.md 16.1.
    let u = Universe::new(["a", "b"]).unwrap();
    assert_eq!(u.bitwidth(), 4);
    assert_eq!(u.with_ints(0, &[]).unwrap_err().code, "universe.bitwidth");
    assert_eq!(u.with_ints(33, &[]).unwrap_err().code, "universe.bitwidth");
    assert_eq!(
        u.with_ints(2, &[("a", 2)]).unwrap_err().code,
        "universe.int"
    );
    assert_eq!(
        u.with_ints(3, &[("a", 1), ("a", 2)]).unwrap_err().code,
        "universe.int"
    );
    assert_eq!(
        u.with_ints(3, &[("a", 1), ("b", 1)]).unwrap_err().code,
        "universe.int"
    );
    assert_eq!(
        u.with_ints(3, &[("c", 1)]).unwrap_err().code,
        "universe.unknown_atom"
    );
    let w = u.with_ints(2, &[("a", -2), ("b", 1)]).unwrap();
    assert_eq!(w.int_of(0), Some(-2));
    assert_eq!(w.atom_of_int(1), Some(1));
    assert_ne!(u, w);
}
