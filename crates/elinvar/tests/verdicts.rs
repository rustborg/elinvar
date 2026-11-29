//! LOGIC.md 12.1, 12.2, 12.5: verdicts, witnesses, budgets, symmetry.

#![allow(clippy::unwrap_used)] // test helpers, as clippy.toml allows in tests

use elinvar::logic::{
    Bounds, Decl, Expr, Formula, Quantifier, Relation, TupleSet, Universe, Variable,
};
use elinvar::sat::Budget;
use elinvar::{Options, Verdict, check, count, run, tuples_named};

fn people(n: usize) -> (Bounds, Expr, Expr) {
    let names: Vec<String> = (0..n).map(|i| format!("P{i}")).collect();
    let u = Universe::new(names).unwrap();
    let person = Relation::unary("Person");
    let knows = Relation::binary("knows");
    let mut b = Bounds::new(&u);
    b.bound_upper(&person, u.all(1).unwrap()).unwrap();
    b.bound_upper(&knows, u.all(2).unwrap()).unwrap();
    (b, Expr::relation(&person), Expr::relation(&knows))
}

#[test]
fn found_and_none() {
    let (b, person, knows) = people(3);
    let typed = knows.is_in(&person.product(&person));
    let out = run(&b, &typed.and(&knows.some()), &Options::default()).unwrap();
    assert_eq!(out.verdict, Verdict::Found);
    assert!(
        !tuples_named(out.instance.as_ref().unwrap(), "knows")
            .unwrap()
            .is_empty()
    );

    let out = run(&b, &person.some().and(&person.no()), &Options::default()).unwrap();
    assert_eq!(out.verdict, Verdict::None);
    assert!(out.instance.is_none());
}

#[test]
fn counterexample_holds_and_vacuous() {
    let (b, person, knows) = people(3);
    let rules = knows.is_in(&person.product(&person));
    // Nobody knows themselves: broken by any self-loop.
    let no_self = knows.intersection(&Expr::iden()).no();
    let out = check(&b, &rules, &no_self, &Options::default()).unwrap();
    assert_eq!(out.verdict, Verdict::Counterexample);

    // Knowing is within people: holds, and the rules allow cases.
    let within = knows.join(&Expr::univ()).is_in(&person);
    let out = check(&b, &rules, &within, &Options::default()).unwrap();
    assert_eq!(out.verdict, Verdict::Holds);

    // Rules that contradict each other: vacuous, not holds.
    let contradiction = rules.and(&person.some()).and(&person.no());
    let out = check(&b, &contradiction, &no_self, &Options::default()).unwrap();
    assert_eq!(out.verdict, Verdict::Vacuous);
}

#[test]
fn a_counterexample_names_its_witness() {
    // check: all p: Person | some p.knows. The negation is skolemized, so
    // the person with no one to know is the relation `$p`.
    let (b, person, knows) = people(3);
    let p = Variable::new("p");
    let assertion = Formula::all(
        vec![Decl::new(&p, &person)],
        &Expr::variable(&p).join(&knows).some(),
    );
    let rules = knows.is_in(&person.product(&person)).and(&person.some());
    let out = check(&b, &rules, &assertion, &Options::default()).unwrap();
    assert_eq!(out.verdict, Verdict::Counterexample);
    let i = out.instance.unwrap();
    let witness = tuples_named(&i, "$p").unwrap();
    assert_eq!(witness.len(), 1);
    let w = witness.iter().next().unwrap();
    assert!(tuples_named(&i, "Person").unwrap().contains(&w));
}

#[test]
fn errors_come_back_together() {
    let (b, person, knows) = people(2);
    let stray = Relation::unary("stray");
    let f = person
        .union(&knows)
        .some()
        .and(&Expr::relation(&stray).some());
    let errors = run(&b, &f, &Options::default()).unwrap_err();
    let codes: Vec<_> = errors.iter().map(|e| e.code).collect();
    assert_eq!(codes, ["arity.mismatch", "logic.unbound_relation"]);
}

#[test]
fn a_spent_budget_is_unknown() {
    // Six pigeons, five holes, at most one pigeon a hole: no instance, and
    // proving it takes the solver more than five conflicts.
    let names: Vec<String> = (0..11).map(|i| format!("A{i}")).collect();
    let u = Universe::new(names).unwrap();
    let set_of = |range: std::ops::Range<u64>| {
        let mut s = TupleSet::empty(&u, 1).unwrap();
        for i in range {
            s.insert_index(i).unwrap();
        }
        s
    };
    let (pigeons, holes) = (set_of(0..6), set_of(6..11));
    let p = Relation::unary("Pigeon");
    let h = Relation::unary("Hole");
    let at = Relation::binary("at");
    let mut b = Bounds::new(&u);
    b.bound_exactly(&p, pigeons.clone()).unwrap();
    b.bound_exactly(&h, holes.clone()).unwrap();
    let mut upper = TupleSet::empty(&u, 2).unwrap();
    for x in pigeons.indices() {
        for y in holes.indices() {
            upper.insert_index(x * 11 + y).unwrap();
        }
    }
    b.bound_upper(&at, upper).unwrap();
    let x = Variable::new("x");
    let (pe, he, ate) = (Expr::relation(&p), Expr::relation(&h), Expr::relation(&at));
    let xe = Expr::variable(&x);
    let f = Formula::all(vec![Decl::new(&x, &pe)], &xe.join(&ate).one()).and(&Formula::all(
        vec![Decl::new(&x, &he)],
        &ate.join(&xe).lone(),
    ));
    let tight = Options::default()
        .symmetry_breaking(false)
        .budget(Budget::conflicts(5));
    let out = run(&b, &f, &tight).unwrap();
    assert_eq!(out.verdict, Verdict::Unknown);
    assert!(out.note.unwrap().contains("5 conflicts"));
    let out = run(&b, &f, &Options::default()).unwrap();
    assert_eq!(out.verdict, Verdict::None);
}

#[test]
fn symmetry_breaking_removes_renamed_copies() {
    // The subsets of 3 interchangeable atoms: 8 without breaking, and one
    // per size with it, 4.
    let u = Universe::new(["A", "B", "C"]).unwrap();
    let s = Relation::unary("s");
    let mut b = Bounds::new(&u);
    b.bound_upper(&s, u.all(1).unwrap()).unwrap();
    let off = Options::default().symmetry_breaking(false);
    assert_eq!(count(&b, &Formula::truth(), &off, 100).unwrap(), Some(8));
    let on = Options::default();
    assert_eq!(count(&b, &Formula::truth(), &on, 100).unwrap(), Some(4));
}

#[test]
fn the_same_problem_gives_the_same_instance() {
    let (b, person, knows) = people(4);
    let f = knows
        .is_in(&person.product(&person))
        .and(&knows.closure().intersection(&Expr::iden()).some());
    let a = run(&b, &f, &Options::default()).unwrap();
    let c = run(&b, &f, &Options::default()).unwrap();
    let ja = serde_json::to_string(&a.instance).unwrap();
    let jc = serde_json::to_string(&c.instance).unwrap();
    assert_eq!(ja, jc);
}

#[test]
fn declarations_over_relations_are_skolemized() {
    use elinvar::logic::DeclMult;
    // check: all r: Person -> Person | r.r in r. Not every relation is
    // transitive, and the counterexample names the relation `$r`.
    let (b, person, knows) = people(3);
    let rules = knows.is_in(&person.product(&person));
    let r = Variable::with_arity("r", 2);
    let re = Expr::variable(&r);
    let transitive = Formula::all(
        vec![Decl::with(&r, DeclMult::Set, &person.product(&person))],
        &re.join(&re).is_in(&re),
    );
    let out = check(&b, &rules, &transitive, &Options::default()).unwrap();
    assert_eq!(out.verdict, Verdict::Counterexample);
    let witness = tuples_named(out.instance.as_ref().unwrap(), "$r").unwrap();
    assert!(!witness.is_empty());

    // Under a universal, it cannot become a relation.
    let x = Variable::new("x");
    let nested = Formula::all(
        vec![Decl::new(&x, &person)],
        &Formula::some(
            vec![Decl::with(&r, DeclMult::Set, &person.product(&person))],
            &Expr::variable(&x).join(&re).some(),
        ),
    );
    let errors = run(&b, &nested, &Options::default()).unwrap_err();
    assert_eq!(errors[0].code, "logic.higher_order");
}

/// LOGIC.md 12.2: a `no` under an odd number of `not`s is an existential,
/// as Alloy has it (`no x | F` is `all x | not F`), so it is skolemized.
/// check: no r: Person -> Person | not (r.r in r). A relation that is not
/// transitive breaks it, named `$r`; without skolemizing, the declaration
/// over relations could not be solved at all.
#[test]
fn a_negated_no_is_skolemized() {
    use elinvar::logic::DeclMult;
    let (b, person, knows) = people(3);
    let rules = knows.is_in(&person.product(&person));
    let r = Variable::with_arity("r", 2);
    let re = Expr::variable(&r);
    let all_transitive = Formula::quantified(
        Quantifier::No,
        vec![Decl::with(&r, DeclMult::Set, &person.product(&person))],
        &re.join(&re).is_in(&re).not(),
    );
    let out = check(&b, &rules, &all_transitive, &Options::default()).unwrap();
    assert_eq!(out.verdict, Verdict::Counterexample);
    assert!(
        !tuples_named(out.instance.as_ref().unwrap(), "$r")
            .unwrap()
            .is_empty()
    );
}
