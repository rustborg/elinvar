//! Microbenchmarks for temporal unrolling and counterexample shrinking
//! (`cargo x bench micro`).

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

fn sharing_model(fixed: bool) -> (Model, Formula) {
    let mut m = Model::new();
    let person = m.set("Person");
    let item = m.set("Item");
    let owner = m.field_with("owner", &item, Multiplicity::One, &person);
    let follows = m.changing_field("follows", &person, &person);
    let shared = m.changing_field("shared", &item, &person);
    let notes = m.changing_field("notes", &item, &person);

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
        if fixed {
            step.when(p.is_in(&i.join(&can_open)));
        } else {
            step.when(p.is_in(&i.join(&shared)));
        }
        step.add(&notes, i.product(&p));
    });

    let promise = always(all([&item, &person], |[i, p]| {
        note.happens(&[&i, &p])
            .implies(&p.is_in(&i.join(&can_open)))
    }));
    (m, promise)
}

fn main() {
    bench("temporal/sharing_hole_solve_and_shrink", 5, || {
        let (m, promise) = sharing_model(false);
        let r = m.check(&promise).scope(3).steps(6).report();
        assert_eq!(black_box(r.verdict), Some(Verdict::Counterexample));
    });
    bench("temporal/sharing_fixed_holds_6steps", 5, || {
        let (m, promise) = sharing_model(true);
        let r = m.check(&promise).scope(3).steps(6).report();
        assert_eq!(black_box(r.verdict), Some(Verdict::Holds));
    });
}
