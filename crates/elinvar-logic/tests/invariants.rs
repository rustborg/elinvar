//! Invariant and boundary tests for the independent referee (`elinvar-logic`).
//! Targets arithmetic wrapping, tuple index bijectivity, set algebra laws, and
//! lasso trace periodicity (DESIGN.md section 10).

#![allow(clippy::unwrap_used)] // test helpers, as clippy.toml allows in tests

use elinvar_logic::{
    Expr, Formula, Instance, IntExpr, IntOp, Relation, Trace, TupleSet, Universe, evaluate,
    evaluate_int, evaluate_trace_at,
};

#[test]
fn tuple_index_roundtrip_is_bijective_across_arities() {
    let u = Universe::new(["A", "B", "C"]).unwrap();
    for arity in 1..=4 {
        let all = u.all(arity).unwrap();
        let expected_len = 3usize.pow(arity as u32);
        assert_eq!(all.len(), expected_len);
        let mut rebuilt = TupleSet::empty(&u, arity).unwrap();
        for (pos, (idx, tuple)) in all.indices().zip(all.iter()).enumerate() {
            assert_eq!(idx, pos as u64, "arity {arity} index order");
            let t = u.tuple(&tuple.names()).unwrap();
            assert_eq!(t.atoms(), tuple.atoms());
            rebuilt.insert(&t).unwrap();
        }
        assert_eq!(rebuilt.len(), expected_len);
        assert_eq!(
            rebuilt.indices().collect::<Vec<_>>(),
            all.indices().collect::<Vec<_>>()
        );
    }
}

#[test]
fn tuple_set_operations_satisfy_boolean_algebra_laws() {
    let u = Universe::new(["A", "B", "C"]).unwrap();
    let mut a = TupleSet::empty(&u, 2).unwrap();
    let mut b = TupleSet::empty(&u, 2).unwrap();
    a.insert_index(0).unwrap();
    a.insert_index(4).unwrap();
    a.insert_index(8).unwrap();
    b.insert_index(4).unwrap();
    b.insert_index(5).unwrap();

    let ra = Relation::binary("a");
    let rb = Relation::binary("b");
    let mut inst = Instance::new(&u);
    inst.set(&ra, a).unwrap();
    inst.set(&rb, b).unwrap();

    let ea = Expr::relation(&ra);
    let eb = Expr::relation(&rb);
    // Commutativity, absorption, De Morgan / difference identities.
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
}

#[test]
fn bitwidth_wrapping_and_division_edge_cases() {
    // Bitwidth 4: range [-8, 7].
    let names = [
        "-8", "-7", "-6", "-5", "-4", "-3", "-2", "-1", "0", "1", "2", "3", "4", "5", "6", "7",
    ];
    let pairs: Vec<(&str, i64)> = names
        .iter()
        .map(|&s| (s, s.parse::<i64>().unwrap()))
        .collect();
    let u = Universe::new(names).unwrap().with_ints(4, &pairs).unwrap();
    let inst = Instance::new(&u);

    // 7 + 1 wraps to -8; -8 - 1 wraps to 7; -(-8) wraps to -8.
    let c = IntExpr::constant;
    assert_eq!(evaluate_int(&inst, &c(7).apply(IntOp::Plus, &c(1))), Ok(-8));
    assert_eq!(
        evaluate_int(&inst, &c(-8).apply(IntOp::Minus, &c(1))),
        Ok(7)
    );
    assert_eq!(evaluate_int(&inst, &c(-8).negate()), Ok(-8));
    // -8 / -1 wraps to -8 in 4-bit two's complement; -8 % -1 is 0.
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
fn lasso_trace_temporal_operators_respect_loop_periodicity() {
    // 3 states: s0 = {}, s1 = {A}, s2 = {}, looping back to state 1 (so {A}, {}, {A}, {} ...).
    let u = Universe::new(["A"]).unwrap();
    let flag = Relation::changing("flag", 1);
    let fixed = Instance::new(&u);
    let empty = {
        let mut i = Instance::new(&u);
        i.set(&flag, TupleSet::empty(&u, 1).unwrap()).unwrap();
        i
    };
    let set_a = {
        let mut i = Instance::new(&u);
        i.set(&flag, u.all(1).unwrap()).unwrap();
        i
    };
    let trace = Trace::new(fixed, vec![empty.clone(), set_a, empty], 1).unwrap();
    let on = Expr::relation(&flag).some();

    // `always eventually on` holds because the loop visits state 1 forever.
    assert_eq!(
        evaluate_trace_at(&trace, &on.eventually().always(), 0, &[]),
        Ok(true)
    );
    // `eventually always on` is false because the loop also visits state 2 forever.
    assert_eq!(
        evaluate_trace_at(&trace, &on.always().eventually(), 0, &[]),
        Ok(false)
    );
    // Past operators: at state 0 `once on` is false, at state 1 and 2 it is true.
    assert_eq!(evaluate_trace_at(&trace, &on.once(), 0, &[]), Ok(false));
    assert_eq!(evaluate_trace_at(&trace, &on.once(), 1, &[]), Ok(true));
    assert_eq!(evaluate_trace_at(&trace, &on.once(), 2, &[]), Ok(true));
    // `before on` is false at state 0, false at state 1 (prev was s0=empty), true at state 2.
    assert_eq!(evaluate_trace_at(&trace, &on.before(), 0, &[]), Ok(false));
    assert_eq!(evaluate_trace_at(&trace, &on.before(), 1, &[]), Ok(false));
    assert_eq!(evaluate_trace_at(&trace, &on.before(), 2, &[]), Ok(true));
    // `historically !on` holds only at state 0.
    assert_eq!(
        evaluate_trace_at(&trace, &on.not().historically(), 0, &[]),
        Ok(true)
    );
    assert_eq!(
        evaluate_trace_at(&trace, &on.not().historically(), 1, &[]),
        Ok(false)
    );
    // `Formula::truth()` and `Formula::falsity()` hold/fail at every state.
    assert_eq!(
        evaluate_trace_at(&trace, &Formula::truth(), 2, &[]),
        Ok(true)
    );
    assert_eq!(
        evaluate_trace_at(&trace, &Formula::falsity(), 2, &[]),
        Ok(false)
    );
}
