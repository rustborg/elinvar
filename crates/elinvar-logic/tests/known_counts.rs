//! LOGIC.md section 8: brute-force counts that are known, the test that the
//! evaluator and the enumeration are right together.

#![allow(clippy::unwrap_used)] // test helpers, as clippy.toml allows in tests

use elinvar_logic::{Bounds, Decl, Expr, Formula, Relation, TupleSet, Universe, Variable, count};

const NAMES: [&str; 4] = ["A", "B", "C", "D"];

/// Counts the binary relations `r` over `n` atoms that satisfy the formula
/// `make(r)` builds.
fn count_for(n: usize, make: &dyn Fn(&Expr) -> Formula) -> u64 {
    let u = Universe::new(NAMES[..n].iter().copied()).unwrap();
    let r = Relation::binary("r");
    let mut b = Bounds::new(&u);
    b.bound(&r, TupleSet::empty(&u, 2).unwrap(), u.all(2).unwrap())
        .unwrap();
    count(&b, &make(&Expr::relation(&r)), 16).unwrap()
}

#[track_caller]
fn expect_counts(make: &dyn Fn(&Expr) -> Formula, known: [u64; 4]) {
    for (n, want) in (1..=4).zip(known) {
        assert_eq!(count_for(n, make), want, "n = {n}");
    }
}

fn reflexive(r: &Expr) -> Formula {
    Expr::iden().is_in(r)
}

fn symmetric(r: &Expr) -> Formula {
    r.transpose().is_in(r)
}

fn transitive(r: &Expr) -> Formula {
    r.join(r).is_in(r)
}

fn function(r: &Expr) -> Formula {
    let x = Variable::new("x");
    Formula::all(
        vec![Decl::new(&x, &Expr::univ())],
        &Expr::variable(&x).join(r).one(),
    )
}

fn injective(r: &Expr) -> Formula {
    let x = Variable::new("x");
    Formula::all(
        vec![Decl::new(&x, &Expr::univ())],
        &r.join(&Expr::variable(&x)).one(),
    )
}

fn strict_partial_order(r: &Expr) -> Formula {
    Expr::iden().intersection(r).no().and(&transitive(r))
}

#[test]
fn anything() {
    expect_counts(&|_| Formula::truth(), [2, 16, 512, 65536]);
}

#[test]
fn reflexive_relations() {
    expect_counts(&reflexive, [1, 4, 64, 4096]);
}

#[test]
fn symmetric_relations() {
    expect_counts(&symmetric, [2, 8, 64, 1024]);
}

#[test]
fn functions() {
    expect_counts(&function, [1, 4, 27, 256]);
}

#[test]
fn bijections() {
    expect_counts(&|r| function(r).and(&injective(r)), [1, 2, 6, 24]);
}

#[test]
fn transitive_relations() {
    // OEIS A006905.
    expect_counts(&transitive, [2, 13, 171, 3994]);
}

#[test]
fn equivalences() {
    // OEIS A000110, the Bell numbers.
    expect_counts(
        &|r| Formula::and_all([reflexive(r), symmetric(r), transitive(r)]),
        [1, 2, 5, 15],
    );
}

#[test]
fn strict_partial_orders() {
    // OEIS A001035.
    expect_counts(&strict_partial_order, [1, 3, 19, 219]);
}

#[test]
fn strict_total_orders() {
    expect_counts(
        &|r| {
            let x = Variable::new("x");
            let y = Variable::new("y");
            let (xe, ye) = (Expr::variable(&x), Expr::variable(&y));
            let total = Formula::all(
                vec![Decl::new(&x, &Expr::univ()), Decl::new(&y, &Expr::univ())],
                &Formula::or_all([
                    xe.equals(&ye),
                    xe.product(&ye).is_in(r),
                    ye.product(&xe).is_in(r),
                ]),
            );
            strict_partial_order(r).and(&total)
        },
        [1, 2, 6, 24],
    );
}

#[test]
fn acyclic_relations() {
    // OEIS A003024.
    expect_counts(
        &|r| r.closure().intersection(&Expr::iden()).no(),
        [1, 3, 25, 543],
    );
}
