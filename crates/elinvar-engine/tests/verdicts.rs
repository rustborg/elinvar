//! LOGIC.md 12.1, 12.2, 12.5: verdicts, witnesses, budgets, symmetry.

#![allow(clippy::unwrap_used)] // test helpers, as clippy.toml allows in tests

use elinvar_engine::logic::{
    Bounds, Decl, Expr, Formula, Quantifier, Relation, TupleSet, Universe, Variable,
};
use elinvar_engine::sat::Budget;
use elinvar_engine::{Options, Verdict, check, count, run, tuples_named};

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
    use elinvar_engine::logic::DeclMult;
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
    use elinvar_engine::logic::DeclMult;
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

/// R9, DESIGN.md section 7.4: an independent tiny DPLL solver plugs into
/// `run_with_solver`, `check_with_solver`, `count_with_solver`,
/// `Finder::with_solver`, and `Command::solve_with`, and every instance it
/// returns is still refereed by `elinvar-logic`.
#[test]
fn pluggable_solver_runs_checks_and_counts() {
    use elinvar_engine::sat::{Lit, Solved, Solver, Var};
    use elinvar_engine::{
        Finder, Model, Next, check_with_solver, count_with_solver, run_with_solver,
    };

    #[derive(Default)]
    struct TinyDpll {
        vars: u32,
        clauses: Vec<Vec<Lit>>,
        model: Vec<bool>,
        conflicts: u64,
    }

    impl TinyDpll {
        fn eval_lit(assign: &[Option<bool>], l: Lit) -> Option<bool> {
            assign[l.var().0 as usize].map(|v| v != l.is_negative())
        }

        fn dpll(&mut self, assign: &mut Vec<Option<bool>>, limit: Option<u64>) -> Solved {
            let mut trail = Vec::new();
            loop {
                let mut unit: Option<Lit> = None;
                for clause in &self.clauses {
                    let mut sat = false;
                    let mut unset = None;
                    let mut unset_count = 0usize;
                    for &l in clause {
                        match Self::eval_lit(assign, l) {
                            Some(true) => {
                                sat = true;
                                break;
                            }
                            Some(false) => {}
                            None => {
                                unset = Some(l);
                                unset_count += 1;
                            }
                        }
                    }
                    if sat {
                        continue;
                    }
                    if unset_count == 0 {
                        self.conflicts += 1;
                        for v in trail {
                            assign[v] = None;
                        }
                        if limit.is_some_and(|c| self.conflicts >= c) {
                            return Solved::Unknown;
                        }
                        return Solved::Unsat;
                    }
                    if unset_count == 1 {
                        unit = unset;
                        break;
                    }
                }
                if let Some(u) = unit {
                    let idx = u.var().0 as usize;
                    assign[idx] = Some(!u.is_negative());
                    trail.push(idx);
                } else {
                    break;
                }
            }
            let Some(var) = assign.iter().position(Option::is_none) else {
                self.model = assign.iter().map(|v| v.unwrap_or(false)).collect();
                return Solved::Sat;
            };
            for val in [false, true] {
                assign[var] = Some(val);
                match self.dpll(assign, limit) {
                    Solved::Sat => return Solved::Sat,
                    Solved::Unknown => {
                        assign[var] = None;
                        for v in trail {
                            assign[v] = None;
                        }
                        return Solved::Unknown;
                    }
                    Solved::Unsat => {}
                }
            }
            assign[var] = None;
            for v in trail {
                assign[v] = None;
            }
            Solved::Unsat
        }
    }

    impl Solver for TinyDpll {
        fn new_var(&mut self) -> Var {
            let v = Var(self.vars);
            self.vars += 1;
            v
        }

        fn add_clause(&mut self, clause: &[Lit]) {
            self.clauses.push(clause.to_vec());
        }

        fn solve(&mut self, assumptions: &[Lit], budget: &Budget) -> Solved {
            let mut assign = vec![None; self.vars as usize];
            for &a in assumptions {
                let want = !a.is_negative();
                let slot = &mut assign[a.var().0 as usize];
                if let Some(prev) = *slot
                    && prev != want
                {
                    return Solved::Unsat;
                }
                *slot = Some(want);
            }
            let limit = budget.conflicts.map(|c| self.conflicts.saturating_add(c));
            self.dpll(&mut assign, limit)
        }

        fn value(&self, var: Var) -> bool {
            self.model.get(var.0 as usize).copied().unwrap_or(false)
        }

        fn conflicts(&self) -> u64 {
            self.conflicts
        }
    }

    let (b, person, knows) = people(2);
    let rules = knows.is_in(&person.product(&person));
    let no_self = knows.intersection(&Expr::iden()).no();
    let within = knows.join(&Expr::univ()).is_in(&person);

    let mut created = 0usize;
    let out = run_with_solver(&b, &rules.and(&knows.some()), &Options::default(), || {
        created += 1;
        TinyDpll::default()
    })
    .unwrap();
    assert_eq!(out.verdict, Verdict::Found);
    assert_eq!(created, 1);

    let mut check_solvers = 0usize;
    let out = check_with_solver(&b, &rules, &within, &Options::default(), || {
        check_solvers += 1;
        TinyDpll::default()
    })
    .unwrap();
    assert_eq!(out.verdict, Verdict::Holds);
    // One solver for the negation, a second for vacuity.
    assert_eq!(check_solvers, 2);

    let out =
        check_with_solver(&b, &rules, &no_self, &Options::default(), TinyDpll::default).unwrap();
    assert_eq!(out.verdict, Verdict::Counterexample);

    let off = Options::default().symmetry_breaking(false);
    let n_default = count(&b, &rules, &off, 1000).unwrap();
    let n_custom = count_with_solver(&b, &rules, &off, 1000, TinyDpll::default).unwrap();
    assert_eq!(n_custom, n_default);

    let mut finder =
        Finder::with_solver(&b, &rules.and(&knows.some()), &off, TinyDpll::default).unwrap();
    assert!(matches!(finder.next_instance(), Next::Instance(_)));

    let mut m = Model::new();
    let p = m.set("Person");
    let k = m.field("knows", &p, &p);
    let no_self_model = k.intersection(&Expr::iden()).no();
    let out = m
        .check(&no_self_model)
        .scope(2)
        .solve_with(TinyDpll::default)
        .unwrap();
    assert_eq!(out.verdict, Verdict::Counterexample);

    let report = m
        .check(&no_self_model)
        .named("NoSelf")
        .scope(3)
        .report_with(TinyDpll::default);
    assert_eq!(report.verdict, Some(Verdict::Counterexample));
    assert!(report.fully_shrunk);
    assert_eq!(
        report.shrunk_to.as_ref().unwrap().0,
        vec![("Person".to_string(), 1)]
    );
    assert!(report.story.contains("COUNTEREXAMPLE"));
}

/// REQUIREMENTS.md section 8: unsat-core explanations identify the minimal set
/// of named rules that establish a `holds` or `vacuous` verdict, leaving
/// unrelated rules in `unused`.
#[test]
fn unsat_core_explains_holds_and_vacuous() {
    use elinvar_engine::{Model, explain_core};

    let mut m = Model::new();
    let person = m.set("Person");
    let knows = m.field("knows", &person, &person);
    let likes = m.field("likes", &person, &person);

    let irreflexive = knows.intersection(&Expr::iden()).no();
    let symmetric = knows.equals(&knows.transpose());
    let unrelated = likes.intersection(&Expr::iden()).no();

    m.fact_named("Irreflexive", irreflexive.clone());
    m.fact_named("Symmetric", symmetric);
    m.fact_named("Unrelated", unrelated);

    // Asserting `no (knows & iden)` needs only `Irreflexive` (not `Symmetric`
    // or `Unrelated`).
    let report = m
        .check(&irreflexive)
        .named("NoSelfKnows")
        .scope(3)
        .report_explained();
    assert_eq!(report.verdict, Some(Verdict::Holds));
    let core = report.core.as_ref().expect("explained holds has core");
    assert_eq!(core.used, vec!["Irreflexive".to_string()]);
    assert!(core.unused.contains(&"Symmetric".to_string()));
    assert!(core.unused.contains(&"Unrelated".to_string()));
    assert!(report.story.contains("used rules: Irreflexive"));

    // Lower-level `explain_core` directly on Bounds: verify minimality.
    let (b, p, k) = people(3);
    let r_sub = k.is_in(&p.product(&p));
    let r_irref = k.intersection(&Expr::iden()).no();
    let r_sym = k.equals(&k.transpose());
    let rules = vec![
        ("typed".to_string(), r_sub),
        ("irref".to_string(), r_irref.clone()),
        ("sym".to_string(), r_sym),
    ];
    let core = explain_core(&b, &rules, &r_irref, &Options::default())
        .unwrap()
        .unwrap();
    assert_eq!(core.used, vec!["irref".to_string()]);
    assert_eq!(core.unused, vec!["typed".to_string(), "sym".to_string()]);

    // REQUIREMENTS.md section 8: a run with no instance names the rules
    // that, with its constraint, allow none: `likes` would be fine, but a
    // person who knows itself breaks `Irreflexive` alone.
    let report = m
        .run(&knows.intersection(&Expr::iden()).some())
        .named("SelfKnows")
        .scope(3)
        .report_explained();
    assert_eq!(report.verdict, Some(Verdict::None));
    let core = report
        .core
        .as_ref()
        .expect("explained run with no instance has core");
    assert_eq!(core.used, vec!["Irreflexive".to_string()]);
    assert!(report.note.is_none());
    assert!(report.story.contains("used rules: Irreflexive"));
    // A run that finds an instance has no core.
    let found = m.run(&knows.some()).scope(3).report_explained();
    assert_eq!(found.verdict, Some(Verdict::Found));
    assert!(found.core.is_none());

    // Vacuous model: conflicting rules appear in `used`.
    let mut vac = Model::new();
    let s = vac.set("S");
    vac.fact_named("NonEmpty", s.some());
    vac.fact_named("Empty", s.no());
    vac.fact_named("Extra", s.is_in(&s));
    let vac_report = vac
        .check(&s.one())
        .named("VacuousCheck")
        .scope(2)
        .report_explained();
    assert_eq!(vac_report.verdict, Some(Verdict::Vacuous));
    // A run under rules that allow no case says so, with the conflict.
    let vac_run = vac.run(&s.some()).scope(2).report_explained();
    assert_eq!(vac_run.verdict, Some(Verdict::None));
    assert_eq!(
        vac_run.core.as_ref().map(|c| c.used.clone()),
        Some(vec!["NonEmpty".to_string(), "Empty".to_string()])
    );
    assert!(
        vac_run
            .note
            .as_deref()
            .is_some_and(|n| n.contains("no case at all"))
    );
    let vac_core = vac_report
        .core
        .as_ref()
        .expect("explained vacuous has core");
    assert_eq!(
        vac_core.used,
        vec!["NonEmpty".to_string(), "Empty".to_string()]
    );
    assert!(
        vac_report
            .story
            .contains("conflicting rules: NonEmpty, Empty")
    );

    // Vacuous model where `!assertion` implies `NonEmpty`: the vacuous core
    // must still include `NonEmpty`, not drop it via `!assertion`.
    let mut vac2 = Model::new();
    let task = vac2.set("Task");
    let deps = vac2.field("depends", &task, &task);
    let t = Variable::new("t");
    let te = Expr::variable(&t);
    vac2.fact_named("NonEmpty", task.some());
    vac2.fact_named(
        "EveryTaskDepends",
        Formula::all(vec![Decl::new(&t, &task)], &te.join(&deps).some()),
    );
    vac2.fact_named(
        "Acyclic",
        Formula::no(
            vec![Decl::new(&t, &task)],
            &te.is_in(&te.join(&deps.closure())),
        ),
    );
    let one_dep = Formula::all(vec![Decl::new(&t, &task)], &te.join(&deps).one());
    let vac2_report = vac2
        .check(&one_dep)
        .named("OneDep")
        .scope(3)
        .report_explained();
    assert_eq!(vac2_report.verdict, Some(Verdict::Vacuous));
    let vac2_core = vac2_report.core.as_ref().expect("vacuous core");
    assert!(
        vac2_core.used.contains(&"NonEmpty".to_string()),
        "NonEmpty must be in conflicting rules: {:?}",
        vac2_core.used
    );
    assert!(vac2_core.used.contains(&"EveryTaskDepends".to_string()));
    assert!(vac2_core.used.contains(&"Acyclic".to_string()));
}

#[test]
fn render_dot_newline_and_mermaid_n_underscore_names() {
    use elinvar_engine::logic::Instance;
    use elinvar_engine::{DiagramFormat, render_instance, render_states};

    let u = Universe::new(["person_1", "in_stock"]).unwrap();
    let p = Relation::unary("person_set");
    let rel = Relation::binary("in_stock");
    let mut inst = Instance::new(&u);
    inst.set(&p, u.tuple_set(1, &[&["person_1"]]).unwrap())
        .unwrap();
    inst.set(&rel, u.tuple_set(2, &[&["person_1", "in_stock"]]).unwrap())
        .unwrap();

    // DOT label newline must be `\n`, not double-escaped `\\n`.
    let dot = render_instance(&inst, DiagramFormat::Dot);
    assert!(dot.contains("person_1\\n(person_set)"), "{dot}");
    assert!(!dot.contains("person_1\\\\n"), "{dot}");

    // Mermaid trace rendering must not corrupt `n_` inside atom or relation names.
    let mmd = render_states(&inst, &[inst.clone()], None, DiagramFormat::Mermaid);
    assert!(mmd.contains("person_1"), "{mmd}");
    assert!(mmd.contains("in_stock"), "{mmd}");
    assert!(!mmd.contains("persos0_1"), "{mmd}");
    assert!(!mmd.contains("is0_stock"), "{mmd}");
}

#[test]
fn audit_batch1_coi_and_induction_soundness() {
    use elinvar_engine::Model;
    // 1. `partition_coi` must NOT drop a non-stutter transition arm that leaves
    //    a COI changing relation unframed (havoc).
    let mut m1 = Model::new();
    let r = m1.changing_set("R");
    let s = m1.changing_set("S");
    let t = m1.set("T");
    let a = m1.subset("A", &t);
    let _ = a;
    let s_elem = m1.changing_set("S_elem");
    m1.fact(s_elem.is_in(&s).always());
    m1.fact(t.one());
    m1.fact(r.no());
    let stutter = r
        .prime()
        .equals(&r)
        .and(&s.prime().equals(&s))
        .and(&s_elem.prime().equals(&s_elem));
    let unframed = s.prime().equals(&s).and(&s_elem.prime().equals(&s)); // R' is unconstrained!
    m1.fact(stutter.or(&unframed).always());
    let rep1 = m1
        .check(&r.no().always())
        .named("RStaysEmpty")
        .scope(2)
        .steps(3)
        .report();
    assert_eq!(
        rep1.verdict,
        Some(Verdict::Counterexample),
        "COI must not drop unframed transition arm: {}",
        rep1.story
    );

    // 2. `try_inductive` must return `Vacuous` on a deadlocking initial state
    //    (0 infinite lasso traces), never `Proved`.
    let mut m2 = Model::new();
    let x = m2.changing_set("X");
    m2.fact(x.no());
    m2.fact(x.some().and(&x.prime().equals(&x)).always()); // unsatisfiable from X = empty
    let rep2 = m2
        .check(&x.no().always())
        .named("DeadlockVacuous")
        .scope(2)
        .steps(2)
        .by_induction(1)
        .report();
    assert_eq!(
        rep2.verdict,
        Some(Verdict::Vacuous),
        "deadlocking model must be Vacuous, not Proved: {}",
        rep2.story
    );

    // 3. `try_inductive` on `A implies always P` where `full_facts` is satisfiable
    //    but `A` is unsatisfiable must return `Proved` (or `Holds`), NOT `Vacuous`.
    let mut m3 = Model::new();
    let y = m3.changing_set("Y");
    m3.fact(y.no());
    m3.fact(y.prime().equals(&y).always());
    let rep3 = m3
        .check(&y.some().implies(&y.some().always()))
        .named("UnsatPremiseNotVacuous")
        .scope(2)
        .steps(2)
        .by_induction(1)
        .report();
    assert!(
        matches!(rep3.verdict, Some(Verdict::Proved | Verdict::Holds)),
        "unsatisfiable assertion premise must not report Vacuous: {}",
        rep3.story
    );
}

/// LOGIC.md 12.9 and 13.5: mistakes in building a model are collected with
/// their codes, never panics, and the command reports them.
#[test]
fn model_building_mistakes_have_codes() {
    use elinvar_engine::Model;
    let codes = |m: &Model, scope_set: Option<&Expr>| -> Vec<&'static str> {
        let mut cmd = m.run(&Formula::truth()).scope(2);
        if let Some(s) = scope_set {
            cmd = cmd.scope_of(s, 2);
        }
        cmd.report().errors.iter().map(|e| e.code).collect()
    };

    // A changing relation declared after an action: the action's frame,
    // built when it was declared, would miss it.
    let mut m = Model::new();
    let a = m.changing_set("A");
    m.action("grow", [&a], |s, [x]| s.add(&a, x));
    m.changing_set("B");
    assert_eq!(codes(&m, None), ["model.changing_after_action"]);

    // An action that changes a fixed set.
    let mut m = Model::new();
    let fixed = m.set("F");
    m.changing_set("C");
    m.action("bad", [&fixed], |s, [x]| s.add(&fixed, x));
    assert_eq!(codes(&m, None), ["model.not_changing"]);

    // A scope on a set declared `in` another. LOGIC.md 12.9: an ordering
    // on one is read, and on one that changes over time is not.
    let mut m = Model::new();
    let top = m.set("T");
    let inner = m.subset("S", &top);
    assert_eq!(codes(&m, Some(&inner)), ["model.not_a_set"]);
    m.ordering(&inner);
    assert!(codes(&m, None).is_empty());
    let moving = m.changing_subset("M", &top);
    m.ordering(&moving);
    assert_eq!(codes(&m, None), ["model.not_a_set"]);
}
