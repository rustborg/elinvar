//! Microbenchmarks for relational translation, transitive closure, and
//! integer arithmetic (`cargo x bench micro`).

use elinvar_engine::logic::IntExpr;
use elinvar_engine::prelude::*;
use std::hint::black_box;
use std::time::Instant;

fn bench<F: FnMut()>(name: &str, iters: u32, mut f: F) {
    f();
    let start = Instant::now();
    for _ in 0..iters {
        f();
    }
    let avg_us = start.elapsed().as_micros() / u128::from(iters);
    println!("bench {name}: {avg_us} us ({iters} iters)");
}

fn acyclic_hierarchy(scope: usize) -> Verdict {
    let mut m = Model::new();
    let emp = m.set("Employee");
    let mgr = m.field_with("manager", &emp, Multiplicity::Lone, &emp);
    m.fact(all([&emp], |[e]| e.is_in(&e.join(&mgr.closure())).not()));
    let has_top = all([&emp], |[e]| {
        some([&emp], |[top]| {
            top.is_in(&e.join(&mgr.reflexive_closure()))
                .and(&top.join(&mgr).no())
        })
    });
    m.check(&has_top)
        .scope(scope)
        .solve()
        .expect("hierarchy check solves")
        .verdict
}

fn integer_sum_check(scope: usize) -> Verdict {
    let mut m = Model::new();
    let item = m.set("Item");
    let ints = m.ints();
    let weight = m.field_with("weight", &item, Multiplicity::One, &ints);
    let i = Variable::new("i");
    let total = IntExpr::sum_over(
        vec![Decl::new(&i, &item)],
        &Expr::variable(&i).join(&weight).sum(),
    );
    let positive = all([&item], |[i]| {
        i.join(&weight).sum().gte(&IntExpr::constant(1))
    });
    m.fact(positive);
    let bound = item.some().implies(&total.gte(&IntExpr::constant(1)));
    m.check(&bound)
        .scope(scope)
        .bitwidth(5)
        .solve()
        .expect("integer sum check solves")
        .verdict
}

fn main() {
    bench("translate/acyclic_hierarchy_scope5", 5, || {
        assert_eq!(black_box(acyclic_hierarchy(5)), Verdict::Holds);
    });
    bench("translate/acyclic_hierarchy_scope6", 3, || {
        assert_eq!(black_box(acyclic_hierarchy(6)), Verdict::Holds);
    });
    bench("translate/int_sum_scope4_bw5", 5, || {
        let _ = black_box(integer_sum_check(4));
    });
}
