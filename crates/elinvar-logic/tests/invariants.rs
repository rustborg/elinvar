//! Invariant, boundary, and mutant-killing tests for the independent referee
//! (`elinvar-logic`). Covers LOGIC.md sections 1-9, 13, and 16.

#![allow(clippy::unwrap_used)] // test helpers, as clippy.toml allows in tests

use elinvar_logic::{
    Against, BinaryOp, Bounds, Decl, DeclMult, Expr, Formula, Instance, IntComparison, IntExpr,
    IntOp, Multiplicity, Quantifier, Relation, TemporalBinaryOp, TemporalOp, Trace, TupleSet,
    UnaryOp, Universe, Variable, check_formula_bound, evaluate, evaluate_int, evaluate_trace_at,
    evaluate_trace_expr_at, evaluate_trace_int_at,
};

#[test]
fn tuple_index_roundtrip_is_bijective_across_arities() {
    let u = Universe::new(["A", "B", "C"]).unwrap();
    assert_eq!(u.atom(0), Some("A"));
    assert_eq!(u.atom(2), Some("C"));
    assert_eq!(u.atom(3), None);
    assert_eq!(u.atoms().collect::<Vec<_>>(), vec!["A", "B", "C"]);

    for arity in 1..=4 {
        let all = u.all(arity).unwrap();
        let expected_len = 3usize.pow(arity as u32);
        assert_eq!(all.len(), expected_len);
        assert!(!all.is_empty());
        let mut rebuilt = TupleSet::empty(&u, arity).unwrap();
        assert!(rebuilt.is_empty());
        for (pos, (idx, tuple)) in all.indices().zip(all.iter()).enumerate() {
            assert_eq!(idx, pos as u64, "arity {arity} index order");
            let t = u.tuple(&tuple.names()).unwrap();
            assert_eq!(t.atoms(), tuple.atoms());
            assert!(rebuilt.insert_index(idx).unwrap());
            assert!(!rebuilt.insert_index(idx).unwrap());
            assert!(rebuilt.contains_index(idx));
        }
        assert!(!rebuilt.contains_index(expected_len as u64));
        assert!(rebuilt.insert_index(expected_len as u64).is_err());
        assert_eq!(rebuilt.len(), expected_len);
        assert_eq!(
            rebuilt.indices().collect::<Vec<_>>(),
            all.indices().collect::<Vec<_>>()
        );
    }
}

#[test]
fn tuple_set_subset_and_boolean_algebra_laws() {
    let u = Universe::new(["A", "B", "C"]).unwrap();
    let u2 = Universe::new(["A", "B"]).unwrap();
    let mut a = TupleSet::empty(&u, 2).unwrap();
    let mut b = TupleSet::empty(&u, 2).unwrap();
    let mut sub = TupleSet::empty(&u, 2).unwrap();
    a.insert_index(0).unwrap();
    a.insert_index(4).unwrap();
    a.insert_index(8).unwrap();
    sub.insert_index(0).unwrap();
    sub.insert_index(4).unwrap();
    b.insert_index(4).unwrap();
    b.insert_index(5).unwrap();

    // TupleSet::is_subset across equal, strict subset, non-subset, wrong arity, wrong universe.
    assert!(sub.is_subset(&a));
    assert!(a.is_subset(&a));
    assert!(!a.is_subset(&sub));
    assert!(!b.is_subset(&a));
    let unary_u = TupleSet::empty(&u, 1).unwrap();
    assert!(!unary_u.is_subset(&a));
    let other_u = TupleSet::empty(&u2, 2).unwrap();
    assert!(!other_u.is_subset(&a));

    let ra = Relation::binary("a");
    let rb = Relation::binary("b");
    let mut inst = Instance::new(&u);
    inst.set(&ra, a).unwrap();
    inst.set(&rb, b).unwrap();

    let ea = Expr::relation(&ra);
    let eb = Expr::relation(&rb);
    assert_eq!(
        evaluate(&inst, &ea.union(&eb).equals(&eb.union(&ea))),
        Ok(true)
    );
    assert_eq!(
        evaluate(&inst, &ea.intersection(&eb).equals(&eb.intersection(&ea))),
        Ok(true)
    );
    assert_eq!(
        evaluate(&inst, &ea.union(&ea.intersection(&eb)).equals(&ea)),
        Ok(true)
    );
    assert_eq!(
        evaluate(
            &inst,
            &ea.difference(&eb).union(&ea.intersection(&eb)).equals(&ea)
        ),
        Ok(true)
    );
    assert_eq!(
        evaluate(&inst, &ea.transpose().transpose().equals(&ea)),
        Ok(true)
    );
    assert_eq!(
        evaluate(&inst, &ea.closure().closure().equals(&ea.closure())),
        Ok(true)
    );

    // Truth table of `iff`: all four combinations distinguish `==` from `!=`.
    let t = Formula::truth();
    let f = Formula::falsity();
    assert_eq!(evaluate(&inst, &t.iff(&t)), Ok(true));
    assert_eq!(evaluate(&inst, &t.iff(&f)), Ok(false));
    assert_eq!(evaluate(&inst, &f.iff(&t)), Ok(false));
    assert_eq!(evaluate(&inst, &f.iff(&f)), Ok(true));

    // Multi-declaration quantifier bindings (2 and 3 variables).
    let x = Variable::new("x");
    let y = Variable::new("y");
    let z = Variable::new("z");
    let (xe, ye, ze) = (Expr::variable(&x), Expr::variable(&y), Expr::variable(&z));
    let triple = Formula::all(
        vec![
            Decl::new(&x, &Expr::univ()),
            Decl::new(&y, &Expr::univ()),
            Decl::new(&z, &Expr::univ()),
        ],
        &xe.union(&ye).union(&ze).is_in(&Expr::univ()),
    );
    assert_eq!(evaluate(&inst, &triple), Ok(true));
}

#[test]
fn bounds_accessors_and_admits_check_lower_upper_and_universe() {
    let u = Universe::new(["A", "B"]).unwrap();
    let u2 = Universe::new(["A"]).unwrap();
    let r = Relation::unary("r");
    let s = Relation::unary("s");
    let lo = u.tuple_set(1, &[&["A"]]).unwrap();
    let hi = u.all(1).unwrap();

    let mut b = Bounds::new(&u);
    b.bound(&r, lo.clone(), hi.clone()).unwrap();
    b.bound_exactly(&s, lo.clone()).unwrap();
    assert_eq!(b.relations().count(), 2);
    assert_eq!(b.lower(&r).unwrap().len(), 1);
    assert_eq!(b.upper(&r).unwrap().len(), 2);
    assert_eq!(b.lower(&s).unwrap().len(), 1);
    assert_eq!(b.upper(&s).unwrap().len(), 1);
    assert!(b.lower(&Relation::unary("missing")).is_none());
    assert!(b.upper(&Relation::unary("missing")).is_none());

    // Admitted instance.
    let mut good = Instance::new(&u);
    good.set(&r, hi.clone()).unwrap();
    good.set(&s, lo.clone()).unwrap();
    assert!(b.admits(&good));

    // Missing lower-bound tuple in r -> not admitted.
    let mut low_fail = Instance::new(&u);
    low_fail.set(&r, TupleSet::empty(&u, 1).unwrap()).unwrap();
    low_fail.set(&s, lo.clone()).unwrap();
    assert!(!b.admits(&low_fail));

    // Extra upper-bound tuple in exact s -> not admitted.
    let mut hi_fail = Instance::new(&u);
    hi_fail.set(&r, lo.clone()).unwrap();
    hi_fail.set(&s, hi).unwrap();
    assert!(!b.admits(&hi_fail));

    // Missing relation -> not admitted.
    let mut missing_rel = Instance::new(&u);
    missing_rel.set(&r, lo).unwrap();
    assert!(!b.admits(&missing_rel));

    // Different universe -> not admitted.
    let other_inst = Instance::new(&u2);
    assert!(!b.admits(&other_inst));

    // check_formula_bound catches unbound variables and passes bound ones.
    let x = Variable::new("x");
    let unbound = Expr::variable(&x).some();
    assert!(!check_formula_bound(&unbound, Against::Bounds(&b), &[]).is_empty());
    assert!(check_formula_bound(&unbound, Against::Bounds(&b), &[x]).is_empty());
}

#[test]
fn bitwidth_wrapping_int_bounds_and_division_edge_cases() {
    // Bitwidth 4: range [-8, 7].
    let names = [
        "-8", "-7", "-6", "-5", "-4", "-3", "-2", "-1", "0", "1", "2", "3", "4", "5", "6", "7",
    ];
    let pairs: Vec<(&str, i64)> = names
        .iter()
        .map(|&s| (s, s.parse::<i64>().unwrap()))
        .collect();
    let u = Universe::new(names).unwrap().with_ints(4, &pairs).unwrap();
    assert_eq!(u.int_atoms().count(), 16);

    // Exact out-of-range boundaries: hi + 1 (8) and lo - 1 (-9) must be rejected.
    let u_bad = Universe::new(["x"]).unwrap();
    assert!(u_bad.with_ints(4, &[("x", 7)]).is_ok());
    assert!(u_bad.with_ints(4, &[("x", -8)]).is_ok());
    assert!(u_bad.with_ints(4, &[("x", 8)]).is_err());
    assert!(u_bad.with_ints(4, &[("x", -9)]).is_err());

    let inst = Instance::new(&u);
    let c = IntExpr::constant;
    assert_eq!(evaluate_int(&inst, &c(7).apply(IntOp::Plus, &c(1))), Ok(-8));
    assert_eq!(
        evaluate_int(&inst, &c(-8).apply(IntOp::Minus, &c(1))),
        Ok(7)
    );
    assert_eq!(evaluate_int(&inst, &c(-8).negate()), Ok(-8));
    assert_eq!(
        evaluate_int(&inst, &c(-8).apply(IntOp::Divide, &c(-1))),
        Ok(-8)
    );
    assert_eq!(
        evaluate_int(&inst, &c(-8).apply(IntOp::Remainder, &c(-1))),
        Ok(0)
    );
    // LOGIC.md 16.2: x / 0 is minus the sign of x, x % 0 is x.
    assert_eq!(
        evaluate_int(&inst, &c(5).apply(IntOp::Divide, &c(0))),
        Ok(-1)
    );
    assert_eq!(
        evaluate_int(&inst, &c(5).apply(IntOp::Remainder, &c(0))),
        Ok(5)
    );
    assert_eq!(
        evaluate_int(&inst, &c(-5).apply(IntOp::Divide, &c(0))),
        Ok(1)
    );
    assert_eq!(
        evaluate_int(&inst, &c(0).apply(IntOp::Divide, &c(0))),
        Ok(0)
    );
}

#[test]
fn lasso_trace_temporal_operators_and_trace_methods() {
    // 4 states with non-zero prefix and period 3:
    // s0 = {A}, s1 = {}, s2 = {A}, s3 = {}, loop_to = 1.
    // Infinite sequence: s0={A}, s1={}, s2={A}, s3={}, s1={}, s2={A}, s3={}, ...
    let u = Universe::new(["A", "0", "1"])
        .unwrap()
        .with_ints(4, &[("0", 0), ("1", 1)])
        .unwrap();
    let flag = Relation::changing("flag", 1);
    let fixed_rel = Relation::unary("fixed");
    let mut fixed = Instance::new(&u);
    fixed
        .set(&fixed_rel, u.tuple_set(1, &[&["A"]]).unwrap())
        .unwrap();

    let mk = |atoms: &[&[&str]]| {
        let mut i = Instance::new(&u);
        i.set(&flag, u.tuple_set(1, atoms).unwrap()).unwrap();
        i
    };
    let s0 = mk(&[&["A"]]);
    let s1 = mk(&[]);
    let s2 = mk(&[&["A"]]);
    let s3 = mk(&[]);
    let trace = Trace::new(fixed.clone(), vec![s0, s1, s2, s3], 1).unwrap();

    // Trace accessors: loop_to, state_at (prefix and wrapped), get, contains, within.
    assert_eq!(trace.loop_to(), 1);
    assert_eq!(trace.state_at(0), 0);
    assert_eq!(trace.state_at(1), 1);
    assert_eq!(trace.state_at(2), 2);
    assert_eq!(trace.state_at(3), 3);
    assert_eq!(trace.state_at(4), 1);
    assert_eq!(trace.state_at(5), 2);
    assert_eq!(trace.state_at(6), 3);
    assert_eq!(trace.state_at(7), 1);
    assert_eq!(trace.get(&flag, 0).unwrap().len(), 1);
    assert_eq!(trace.get(&flag, 1).unwrap().len(), 0);
    assert_eq!(trace.get(&flag, 5).unwrap().len(), 1);
    assert_eq!(trace.get(&fixed_rel, 2).unwrap().len(), 1);
    assert!(trace.get(&Relation::unary("nope"), 0).is_none());
    assert!(trace.contains(&flag));
    assert!(trace.contains(&fixed_rel));
    assert!(!trace.contains(&Relation::unary("nope")));

    let mut b = Bounds::new(&u);
    b.bound_upper(&fixed_rel, u.all(1).unwrap()).unwrap();
    b.bound_upper(&flag, u.all(1).unwrap()).unwrap();
    assert!(trace.within(&b));

    let mut b_bad_state = Bounds::new(&u);
    b_bad_state
        .bound_upper(&fixed_rel, u.all(1).unwrap())
        .unwrap();
    b_bad_state
        .bound_upper(&flag, TupleSet::empty(&u, 1).unwrap())
        .unwrap();
    assert!(!trace.within(&b_bad_state));

    let mut b_bad_fixed = Bounds::new(&u);
    b_bad_fixed
        .bound_upper(&fixed_rel, TupleSet::empty(&u, 1).unwrap())
        .unwrap();
    b_bad_fixed.bound_upper(&flag, u.all(1).unwrap()).unwrap();
    assert!(!trace.within(&b_bad_fixed));

    let u_other = Universe::new(["A"]).unwrap();
    assert!(!trace.within(&Bounds::new(&u_other)));

    let on = Expr::relation(&flag).some();
    let off = on.not();

    // `before on` at state 1: prev is s0={A} (true), next is s2={A}, while at
    // state 2 prev is s1={} (false) and next is s3={} (false), and at state 3
    // prev is s2={A} (true) and next is s1={} (false) -> distinguishes p-1 vs p+1.
    assert_eq!(evaluate_trace_at(&trace, &on.before(), 0, &[]), Ok(false));
    assert_eq!(evaluate_trace_at(&trace, &on.before(), 1, &[]), Ok(true));
    assert_eq!(evaluate_trace_at(&trace, &on.before(), 2, &[]), Ok(false));
    assert_eq!(evaluate_trace_at(&trace, &on.before(), 3, &[]), Ok(true));
    // Wrapped positions beyond `ev.positions` exercise `on_trace`, `next`, `state_at`.
    assert_eq!(evaluate_trace_at(&trace, &on.before(), 5, &[]), Ok(false));
    assert_eq!(evaluate_trace_at(&trace, &on.before(), 6, &[]), Ok(true));
    assert_eq!(evaluate_trace_at(&trace, &on.before(), 9, &[]), Ok(true));
    // At pos 3: after -> pos 4 (s1), before -> pos 3 (s3), before -> pos 2 (s2={A}) => true.
    assert_eq!(
        evaluate_trace_at(&trace, &on.before().before().after(), 3, &[]),
        Ok(true)
    );
    // At pos 4: after -> pos 5 (s2), before -> pos 4 (s1), before -> pos 3 (s3={}) => false.
    assert_eq!(
        evaluate_trace_at(&trace, &on.before().before().after(), 4, &[]),
        Ok(false)
    );

    // `releases` and `since` distinguish negation on `f` and `g`.
    // At s1 (off), `on releases on` is false because `g=on` is false immediately.
    assert_eq!(
        evaluate_trace_at(&trace, &on.releases(&on), 1, &[]),
        Ok(false)
    );
    // At s0 (on), `on releases on` is true because both `f` and `g` hold at s0.
    assert_eq!(
        evaluate_trace_at(&trace, &on.releases(&on), 0, &[]),
        Ok(true)
    );
    // At s3 (off), `off since on`: s3 is off, s2 is on -> true.
    assert_eq!(evaluate_trace_at(&trace, &off.since(&on), 3, &[]), Ok(true));
    // At s3 (off), `on since on`: s3 is not `on` -> false (kills `delete !` on `f`).
    assert_eq!(evaluate_trace_at(&trace, &on.since(&on), 3, &[]), Ok(false));

    // `always eventually on` holds, `eventually always on` does not.
    assert_eq!(
        evaluate_trace_at(&trace, &on.eventually().always(), 0, &[]),
        Ok(true)
    );
    assert_eq!(
        evaluate_trace_at(&trace, &on.always().eventually(), 0, &[]),
        Ok(false)
    );

    // `evaluate_trace_int_at` and `evaluate_trace_expr_at` (valid and error paths).
    let cnt = Expr::relation(&flag).count();
    assert_eq!(evaluate_trace_int_at(&trace, &cnt, 0), Ok(1));
    assert_eq!(evaluate_trace_int_at(&trace, &cnt, 1), Ok(0));
    assert_eq!(evaluate_trace_int_at(&trace, &cnt, 5), Ok(1));
    let bad_expr = Expr::relation(&flag).union(&Expr::iden());
    assert!(evaluate_trace_expr_at(&trace, &bad_expr, 0).is_err());
    assert!(evaluate_trace_int_at(&trace, &bad_expr.count(), 0).is_err());
    assert_eq!(
        evaluate_trace_expr_at(&trace, &Expr::relation(&flag), 2)
            .unwrap()
            .len(),
        1
    );
}

#[test]
fn ast_comparisons_multiplicities_well_formedness_temporal_and_display() {
    // IntComparison::holds for all 5 ops on <, ==, >.
    assert!(IntComparison::Equal.holds(2, 2));
    assert!(!IntComparison::Equal.holds(1, 2));
    assert!(IntComparison::Less.holds(1, 2));
    assert!(!IntComparison::Less.holds(2, 2));
    assert!(!IntComparison::Less.holds(3, 2));
    assert!(IntComparison::LessOrEqual.holds(1, 2));
    assert!(IntComparison::LessOrEqual.holds(2, 2));
    assert!(!IntComparison::LessOrEqual.holds(3, 2));
    assert!(IntComparison::Greater.holds(3, 2));
    assert!(!IntComparison::Greater.holds(2, 2));
    assert!(!IntComparison::Greater.holds(1, 2));
    assert!(IntComparison::GreaterOrEqual.holds(3, 2));
    assert!(IntComparison::GreaterOrEqual.holds(2, 2));
    assert!(!IntComparison::GreaterOrEqual.holds(1, 2));

    // DeclMult::allows for all 4 multiplicities across 0, 1, 2.
    assert!(!DeclMult::One.allows(0));
    assert!(DeclMult::One.allows(1));
    assert!(!DeclMult::One.allows(2));
    assert!(DeclMult::Lone.allows(0));
    assert!(DeclMult::Lone.allows(1));
    assert!(!DeclMult::Lone.allows(2));
    assert!(!DeclMult::Some.allows(0));
    assert!(DeclMult::Some.allows(1));
    assert!(DeclMult::Some.allows(2));
    assert!(DeclMult::Set.allows(0));
    assert!(DeclMult::Set.allows(1));
    assert!(DeclMult::Set.allows(2));

    // is_well_formed with one good and one bad operand.
    let s = Expr::relation(&Relation::unary("s"));
    let r = Expr::relation(&Relation::binary("r"));
    let bad_e = s.union(&r);
    assert!(bad_e.arity().is_none());
    let good_i = IntExpr::constant(1);
    let bad_i = bad_e.count();
    assert!(!bad_i.is_well_formed());
    assert!(!good_i.plus(&bad_i).is_well_formed());
    assert!(!bad_i.plus(&good_i).is_well_formed());
    assert!(!good_i.equals(&bad_i).is_well_formed());
    assert!(!bad_i.equals(&good_i).is_well_formed());
    let good_f = s.some();
    let bad_f = bad_e.some();
    assert!(!bad_f.is_well_formed());
    assert!(!IntExpr::if_then_else(&bad_f, &good_i, &good_i).is_well_formed());
    assert!(!IntExpr::if_then_else(&good_f, &bad_i, &good_i).is_well_formed());
    assert!(!IntExpr::if_then_else(&good_f, &good_i, &bad_i).is_well_formed());
    let v = Variable::new("v");
    assert!(!IntExpr::sum_over(vec![Decl::new(&v, &s)], &bad_i).is_well_formed());
    assert!(!IntExpr::sum_over(vec![Decl::new(&v, &bad_e)], &good_i).is_well_formed());
    assert!(!good_f.implies(&bad_f).is_well_formed());
    assert!(!bad_f.implies(&good_f).is_well_formed());
    assert!(!good_f.iff(&bad_f).is_well_formed());
    assert!(!bad_f.iff(&good_f).is_well_formed());
    assert!(!Formula::all(vec![Decl::new(&v, &s)], &bad_f).is_well_formed());
    assert!(!Formula::all(vec![Decl::new(&v, &bad_e)], &good_f).is_well_formed());
    assert!(!good_f.until(&bad_f).is_well_formed());
    assert!(!bad_f.until(&good_f).is_well_formed());

    // Node identity helpers.
    let s2 = s.clone();
    assert!(s.same_node(&s2));
    assert!(!s.same_node(&r));
    assert!(good_f.same_node(&good_f.clone()));
    assert!(!good_f.same_node(&Formula::truth()));

    // Temporal classification, past_depth, and operator metadata.
    assert!(!good_f.is_temporal());
    assert_eq!(good_f.past_depth(), 0);
    assert!(good_f.always().is_temporal());
    assert_eq!(good_f.always().past_depth(), 0);
    assert!(good_f.before().is_temporal());
    assert_eq!(good_f.before().past_depth(), 1);
    assert_eq!(good_f.before().once().past_depth(), 2);
    assert!(s.prime().some().is_temporal());
    assert!(
        s.prime()
            .count()
            .plus(&IntExpr::constant(1))
            .equals(&IntExpr::constant(2))
            .is_temporal()
    );
    assert!(
        IntExpr::if_then_else(&good_f.always(), &good_i, &good_i)
            .equals(&good_i)
            .is_temporal()
    );
    assert!(
        Expr::if_then_else(&good_f.eventually(), &s, &s)
            .some()
            .is_temporal()
    );
    assert!(TemporalOp::Before.is_past());
    assert!(TemporalOp::Once.is_past());
    assert!(TemporalOp::Historically.is_past());
    assert!(!TemporalOp::Always.is_past());
    assert!(!TemporalOp::Eventually.is_past());
    assert!(!TemporalOp::After.is_past());
    assert!(TemporalBinaryOp::Since.is_past());
    assert!(TemporalBinaryOp::Triggered.is_past());
    assert!(!TemporalBinaryOp::Until.is_past());
    assert!(!TemporalBinaryOp::Releases.is_past());

    // Operator symbols, keywords, and Display formatting for Expr, Formula, IntExpr.
    assert_eq!(BinaryOp::Union.symbol(), "+");
    assert_eq!(UnaryOp::Closure.symbol(), "^");
    assert_eq!(Multiplicity::Lone.keyword(), "lone");
    assert_eq!(Quantifier::All.keyword(), "all");
    assert_eq!(TemporalOp::Always.keyword(), "always");
    assert_eq!(TemporalBinaryOp::Until.keyword(), "until");
    assert_eq!(DeclMult::One.keyword(), "one");
    assert_eq!(IntOp::Plus.symbol(), "+");
    assert_eq!(IntComparison::Less.symbol(), "<");

    let comp = Expr::comprehension(vec![Decl::new(&v, &s)], &Expr::variable(&v).is_in(&s));
    let ite_e = Expr::if_then_else(&good_f, &s, &Expr::none());
    let sum_i = IntExpr::sum_over(vec![Decl::new(&v, &s)], &Expr::variable(&v).count());
    let ite_i = IntExpr::if_then_else(&good_f, &good_i, &good_i.negate());
    let q_f = Formula::all(
        vec![Decl::new(&v, &s)],
        &Expr::variable(&v)
            .is_in(&s)
            .implies(&sum_i.plus(&ite_i).lt(&good_i)),
    )
    .always()
    .until(&good_f.iff(&Formula::falsity()).not());
    assert!(format!("{comp}").contains('{'));
    assert!(format!("{ite_e}").contains("=>"));
    assert!(format!("{}", s.prime()).contains('\''));
    assert!(format!("{sum_i}").contains("sum"));
    assert!(format!("{q_f}").contains("until"));
    assert!(format!("{}", good_i.to_set()).contains("Int["));
}
