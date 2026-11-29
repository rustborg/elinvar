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
