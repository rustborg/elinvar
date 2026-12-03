//! Microbenchmarks for `elinvar_engine::sat::Cdcl` (`cargo x bench micro`).

use elinvar_engine::sat::{Budget, Cdcl, Lit, Solved, Solver, Var};
use std::hint::black_box;
use std::time::Instant;

fn bench<F: FnMut()>(name: &str, iters: u32, mut f: F) {
    // Warmup
    f();
    let start = Instant::now();
    for _ in 0..iters {
        f();
    }
    let avg_us = start.elapsed().as_micros() / u128::from(iters);
    println!("bench {name}: {avg_us} us ({iters} iters)");
}

/// Pigeonhole principle: `pigeons` pigeons into `holes` holes (UNSAT when pigeons > holes).
fn solve_pigeonhole(pigeons: usize, holes: usize) -> Solved {
    let mut s = Cdcl::new();
    let mut vars: Vec<Vec<Var>> = Vec::with_capacity(pigeons);
    for _ in 0..pigeons {
        let mut row = Vec::with_capacity(holes);
        for _ in 0..holes {
            row.push(s.new_var());
        }
        vars.push(row);
    }
    for row in &vars {
        let clause: Vec<Lit> = row.iter().map(|&v| Lit::positive(v)).collect();
        s.add_clause(&clause);
    }
    for h in 0..holes {
        for (p1, row1) in vars.iter().enumerate() {
            for row2 in &vars[(p1 + 1)..] {
                s.add_clause(&[Lit::negative(row1[h]), Lit::negative(row2[h])]);
            }
        }
    }
    s.solve(&[], &Budget::conflicts(1_000_000))
}

/// Deterministic pseudo-random 3-SAT near the phase-transition ratio (4.26).
fn solve_random_3sat(n_vars: usize, n_clauses: usize, mut seed: u64) -> Solved {
    let mut next = || {
        seed = seed.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = seed;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    };
    let mut s = Cdcl::new();
    let vars: Vec<Var> = (0..n_vars).map(|_| s.new_var()).collect();
    for _ in 0..n_clauses {
        let mut lits = [Lit::positive(vars[0]); 3];
        for slot in &mut lits {
            let v = vars[(next() as usize) % n_vars];
            *slot = Lit::new(v, (next() & 1) == 0);
        }
        s.add_clause(&lits);
    }
    s.solve(&[], &Budget::conflicts(1_000_000))
}

fn main() {
    bench("sat/pigeonhole_7_6", 10, || {
        assert_eq!(black_box(solve_pigeonhole(7, 6)), Solved::Unsat);
    });
    bench("sat/pigeonhole_8_7", 3, || {
        assert_eq!(black_box(solve_pigeonhole(8, 7)), Solved::Unsat);
    });
    bench("sat/random_3sat_100v", 10, || {
        let _ = black_box(solve_random_3sat(100, 426, 42));
    });
}
