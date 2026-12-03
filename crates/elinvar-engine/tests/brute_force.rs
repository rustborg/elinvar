//! R18 and DESIGN.md section 10: the solver against brute force. With
//! symmetry breaking off, the set of instances the solver enumerates is the
//! set brute force finds; with it on, both agree on whether there is any.
//! Formulas come from LOGIC.md section 8 and from a seeded generator, so a
//! failure is reproduced from its seed.

#![allow(clippy::unwrap_used)] // test helpers, as clippy.toml allows in tests

use elinvar_engine::logic::{
    BinaryOp, Bounds, Decl, Expr, Formula, Instance, Multiplicity, Quantifier, Relation, TupleSet,
    UnaryOp, Universe, Variable, count as brute_count, instances,
};
use elinvar_engine::{Finder, Next, Options, count};
use std::collections::BTreeSet;

fn key(i: &Instance) -> String {
    serde_json::to_string(i).unwrap()
}

/// Every instance the solver gives, as text, with symmetry breaking off.
fn solver_set(b: &Bounds, f: &Formula) -> BTreeSet<String> {
    let opts = Options::default().symmetry_breaking(false);
    let mut finder = Finder::new(b, f, &opts).unwrap();
    let mut out = BTreeSet::new();
    loop {
        match finder.next_instance() {
            Next::Instance(i) => {
                // Only the user's relations: there are no skolems to drop
                // when the formula has no top-level `some`, and with one
                // the witness makes instances distinct, so compare after
                // dropping it.
                let mut user = Instance::new(b.universe());
                for r in b.relations() {
                    user.set(r, i.get(r).unwrap().clone()).unwrap();
                }
                out.insert(key(&user));
            }
            Next::Done => return out,
            Next::Trace(_) => panic!("these problems have no changing relation"),
            Next::Unknown => panic!("unlimited budget ran out"),
            other => panic!("unexpected result: {other:?}"),
        }
    }
}

fn brute_set(b: &Bounds, f: &Formula) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    for i in instances(b, 20).unwrap() {
        if elinvar_engine::logic::evaluate(&i, f).unwrap() {
            out.insert(key(&i));
        }
    }
    out
}

#[test]
fn known_counts_through_the_solver() {
    // LOGIC.md 8, n = 3: the solver with symmetry breaking off gives the
    // same counts as brute force.
    let u = Universe::new(["A", "B", "C"]).unwrap();
    let r = Relation::binary("r");
    let mut b = Bounds::new(&u);
    b.bound_upper(&r, u.all(2).unwrap()).unwrap();
    let re = Expr::relation(&r);
    let x = Variable::new("x");
    let xe = Expr::variable(&x);
    let univ = Expr::univ();
    let function = Formula::all(vec![Decl::new(&x, &univ)], &xe.join(&re).one());
    let cases: Vec<(Formula, u64)> = vec![
        (Formula::truth(), 512),
        (Expr::iden().is_in(&re), 64),
        (re.transpose().is_in(&re), 64),
        (function, 27),
        (re.join(&re).is_in(&re), 171),
        (re.closure().intersection(&Expr::iden()).no(), 25),
    ];
    let off = Options::default().symmetry_breaking(false);
    for (f, want) in cases {
        assert_eq!(brute_count(&b, &f, 20).unwrap(), want, "{f}");
        assert_eq!(count(&b, &f, &off, 10_000).unwrap(), Some(want), "{f}");
    }
}

/// splitmix64: the seeded generator the spec names for random formulas.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }

    fn pick<'a, T>(&mut self, xs: &'a [T]) -> &'a T {
        &xs[self.below(xs.len() as u64) as usize]
    }
}

struct Gen<'a> {
    rng: &'a mut Rng,
    sets: Vec<Expr>,
    rels: Vec<Expr>,
    vars: Vec<Expr>,
    fresh: u32,
}

impl Gen<'_> {
    fn set(&mut self, depth: u32) -> Expr {
        let leaf = depth == 0 || self.rng.below(3) == 0;
        if leaf {
            let mut options = self.sets.clone();
            options.extend(self.vars.iter().cloned());
            options.push(Expr::univ());
            options.push(Expr::none());
            return self.rng.pick(&options).clone();
        }
        match self.rng.below(5) {
            0 => {
                let op = *self.rng.pick(&[
                    BinaryOp::Union,
                    BinaryOp::Intersection,
                    BinaryOp::Difference,
                    BinaryOp::Override,
                ]);
                self.set(depth - 1).apply_binary(op, &self.set(depth - 1))
            }
            1 => self.set(depth - 1).join(&self.rel(depth - 1)),
            2 => self.rel(depth - 1).join(&self.set(depth - 1)),
            3 => {
                let f = self.formula(depth - 1);
                Expr::if_then_else(&f, &self.set(depth - 1), &self.set(depth - 1))
            }
            _ => {
                let v = self.new_var();
                let d = Decl::new(&v, &self.set(depth - 1));
                self.vars.push(Expr::variable(&v));
                let body = self.formula(depth - 1);
                self.vars.pop();
                Expr::comprehension(vec![d], &body)
            }
        }
    }

    fn rel(&mut self, depth: u32) -> Expr {
        if depth == 0 || self.rng.below(3) == 0 {
            let mut options = self.rels.clone();
            options.push(Expr::iden());
            return self.rng.pick(&options).clone();
        }
        match self.rng.below(6) {
            0 => {
                let op = *self.rng.pick(&[
                    BinaryOp::Union,
                    BinaryOp::Intersection,
                    BinaryOp::Difference,
                    BinaryOp::Override,
                    BinaryOp::Join,
                ]);
                self.rel(depth - 1).apply_binary(op, &self.rel(depth - 1))
            }
            1 => {
                let op = *self.rng.pick(&[
                    UnaryOp::Transpose,
                    UnaryOp::Closure,
                    UnaryOp::ReflexiveClosure,
                ]);
                self.rel(depth - 1).apply_unary(op)
            }
            2 => self.set(depth - 1).product(&self.set(depth - 1)),
            3 => self.set(depth - 1).domain_restriction(&self.rel(depth - 1)),
            4 => self.rel(depth - 1).range_restriction(&self.set(depth - 1)),
            _ => {
                let f = self.formula(depth - 1);
                Expr::if_then_else(&f, &self.rel(depth - 1), &self.rel(depth - 1))
            }
        }
    }

    fn new_var(&mut self) -> Variable {
        self.fresh += 1;
        Variable::new(format!("v{}", self.fresh))
    }

    fn formula(&mut self, depth: u32) -> Formula {
        if depth == 0 {
            return match self.rng.below(3) {
                0 => self.set(0).is_in(&self.set(0)),
                1 => self.rel(0).is_in(&self.rel(0)),
                _ => self.set(0).some(),
            };
        }
        match self.rng.below(9) {
            0 => self.formula(depth - 1).not(),
            1 => self.formula(depth - 1).and(&self.formula(depth - 1)),
            2 => self.formula(depth - 1).or(&self.formula(depth - 1)),
            3 => self.formula(depth - 1).implies(&self.formula(depth - 1)),
            4 => self.formula(depth - 1).iff(&self.formula(depth - 1)),
            5 => {
                if self.rng.below(2) == 0 {
                    self.set(depth - 1).equals(&self.set(depth - 1))
                } else {
                    self.rel(depth - 1).is_in(&self.rel(depth - 1))
                }
            }
            6 => {
                let m = *self.rng.pick(&[
                    Multiplicity::Some,
                    Multiplicity::No,
                    Multiplicity::One,
                    Multiplicity::Lone,
                ]);
                if self.rng.below(2) == 0 {
                    self.set(depth - 1).apply_multiplicity(m)
                } else {
                    self.rel(depth - 1).apply_multiplicity(m)
                }
            }
            _ => {
                let q = *self.rng.pick(&[
                    Quantifier::All,
                    Quantifier::Some,
                    Quantifier::No,
                    Quantifier::One,
                    Quantifier::Lone,
                ]);
                let mut decls = Vec::new();
                let count = 1 + self.rng.below(2);
                let before = self.vars.len();
                for _ in 0..count {
                    let v = self.new_var();
                    decls.push(Decl::new(&v, &self.set(depth - 1)));
                    self.vars.push(Expr::variable(&v));
                }
                let body = self.formula(depth - 1);
                self.vars.truncate(before);
                Formula::quantified(q, decls, &body)
            }
        }
    }
}

/// One random problem: two or three atoms, a set `s`, a set `t`, and a
/// relation `r`, with random bounds.
fn problem(seed: u64) -> (Bounds, Formula) {
    let mut rng = Rng(seed);
    let n = 2 + rng.below(2) as usize;
    let u = Universe::new(["A", "B", "C"][..n].iter().copied()).unwrap();
    let mut b = Bounds::new(&u);
    let mut sets = Vec::new();
    for name in ["s", "t"] {
        let r = Relation::unary(name);
        let mut lower = TupleSet::empty(&u, 1).unwrap();
        let upper = u.all(1).unwrap();
        for i in upper.indices() {
            if rng.below(4) == 0 {
                lower.insert_index(i).unwrap();
            }
        }
        b.bound(&r, lower, upper).unwrap();
        sets.push(Expr::relation(&r));
    }
    let r = Relation::binary("r");
    let mut upper = TupleSet::empty(&u, 2).unwrap();
    for i in u.all(2).unwrap().indices() {
        if rng.below(3) != 0 {
            upper.insert_index(i).unwrap();
        }
    }
    b.bound_upper(&r, upper).unwrap();
    let mut g = Gen {
        rng: &mut rng,
        sets,
        rels: vec![Expr::relation(&r)],
        vars: Vec::new(),
        fresh: 0,
    };
    let f = g.formula(3);
    (b, f)
}

#[test]
fn random_formulas_agree_with_brute_force() {
    let (mut sat, mut unsat) = (0, 0);
    for seed in 0..400u64 {
        let (b, f) = problem(seed);
        let brute = brute_set(&b, &f);
        let solved = solver_set(&b, &f);
        assert_eq!(solved, brute, "seed {seed}: {f}");
        // With symmetry breaking on: the same answer to "is there one?".
        let on = Options::default();
        let mut finder = Finder::new(&b, &f, &on).unwrap();
        let any = matches!(finder.next_instance(), Next::Instance(_));
        assert_eq!(
            any,
            !brute.is_empty(),
            "seed {seed} with symmetry breaking: {f}"
        );
        if brute.is_empty() {
            unsat += 1;
        } else {
            sat += 1;
        }
    }
    // The generator must give both kinds, or the comparison proves little.
    assert!(sat >= 100 && unsat >= 40, "{sat} satisfiable, {unsat} not");
}

/// The bit-sliced counter (DESIGN.md section 10) against the plain one:
/// the same count on the known counts of LOGIC.md section 8, at four atoms,
/// and on every random problem.
#[cfg(feature = "bitslice")]
#[test]
fn bitsliced_counts_agree_with_the_plain_counter() {
    use elinvar_engine::count_bitsliced;
    let u = Universe::new(["A", "B", "C", "D"]).unwrap();
    let r = Relation::binary("r");
    let mut b = Bounds::new(&u);
    b.bound_upper(&r, u.all(2).unwrap()).unwrap();
    let re = Expr::relation(&r);
    let x = Variable::new("x");
    let xe = Expr::variable(&x);
    let function = Formula::all(vec![Decl::new(&x, &Expr::univ())], &xe.join(&re).one());
    let known: Vec<(Formula, u64)> = vec![
        (Formula::truth(), 65536),
        (Expr::iden().is_in(&re), 4096),
        (re.transpose().is_in(&re), 1024),
        (function, 256),
        (re.join(&re).is_in(&re), 3994),
        (re.closure().intersection(&Expr::iden()).no(), 543),
    ];
    let (mut plain_ms, mut sliced_ms) = (0u128, 0u128);
    for (f, want) in known {
        let t = std::time::Instant::now();
        assert_eq!(brute_count(&b, &f, 20).unwrap(), want, "{f}");
        plain_ms += t.elapsed().as_millis();
        let t = std::time::Instant::now();
        assert_eq!(count_bitsliced(&b, &f, 20).unwrap(), want, "{f}");
        sliced_ms += t.elapsed().as_millis();
    }
    println!("known counts at four atoms: plain {plain_ms} ms, bit-sliced {sliced_ms} ms");
    for seed in 0..400u64 {
        let (b, f) = problem(seed);
        assert_eq!(
            count_bitsliced(&b, &f, 20).unwrap(),
            brute_count(&b, &f, 20).unwrap(),
            "seed {seed}: {f}"
        );
    }
}

/// R18 at five atoms, 2^25 instances of one binary relation, which only
/// the bit-sliced counter enumerates in reasonable time: the solver, with
/// symmetry breaking off, and brute force agree with the known counts.
#[cfg(feature = "bitslice")]
#[test]
fn five_atoms_against_known_counts() {
    use elinvar_engine::count_bitsliced;
    let u = Universe::new(["A", "B", "C", "D", "E"]).unwrap();
    let r = Relation::binary("r");
    let mut b = Bounds::new(&u);
    b.bound_upper(&r, u.all(2).unwrap()).unwrap();
    let re = Expr::relation(&r);
    let x = Variable::new("x");
    let y = Variable::new("y");
    let (xe, ye) = (Expr::variable(&x), Expr::variable(&y));
    let univ = Expr::univ();
    let function = Formula::all(vec![Decl::new(&x, &univ)], &xe.join(&re).one());
    let injective = Formula::all(vec![Decl::new(&x, &univ)], &re.join(&xe).one());
    let reflexive = Expr::iden().is_in(&re);
    let symmetric = re.transpose().is_in(&re);
    let transitive = re.join(&re).is_in(&re);
    let antisymmetric = Formula::all(
        vec![Decl::new(&x, &univ), Decl::new(&y, &univ)],
        &xe.product(&ye)
            .is_in(&re)
            .and(&ye.product(&xe).is_in(&re))
            .implies(&xe.equals(&ye)),
    );
    let cases: Vec<(&str, Formula, u64)> = vec![
        ("functions, 5^5", function.clone(), 3125),
        ("bijections, 5!", function.and(&injective), 120),
        (
            "equivalences, Bell number B5 (A000110)",
            Formula::and_all([reflexive.clone(), symmetric, transitive.clone()]),
            52,
        ),
        (
            "partial orders (A001035)",
            Formula::and_all([reflexive, antisymmetric, transitive]),
            4231,
        ),
    ];
    let off = Options::default().symmetry_breaking(false);
    for (name, f, want) in cases {
        assert_eq!(
            count_bitsliced(&b, &f, 25).unwrap(),
            want,
            "brute force: {name}"
        );
        assert_eq!(
            count(&b, &f, &off, 10_000).unwrap(),
            Some(want),
            "solver: {name}"
        );
    }
}
