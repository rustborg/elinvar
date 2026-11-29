//! `run`, `check`, verdicts, the next instance, and the referee (LOGIC.md
//! sections 12.1, 12.6, and 12.7).

use crate::circuit::{Bool, Circuit};
use crate::sat::{Budget, Cdcl, Lit, Solved, Solver};
use crate::skolem::skolemize;
use crate::symmetry;
use crate::translate::{Primary, Translator};
use elinvar_logic::{Against, Bounds, Error, Formula, Instance, TupleSet, check_formula, evaluate};
use serde::Serialize;
use std::fmt;

/// How a search runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct Options {
    /// Break symmetries (LOGIC.md 12.5). On by default; off for counting.
    pub symmetry_breaking: bool,
    /// The budget of each solve. There is always one (AGENTS.md law 22).
    pub budget: Budget,
}

/// The default budget: generous and finite.
pub const DEFAULT_CONFLICTS: u64 = 10_000_000;

impl Default for Options {
    fn default() -> Options {
        Options {
            symmetry_breaking: true,
            budget: Budget::conflicts(DEFAULT_CONFLICTS),
        }
    }
}

impl Options {
    /// The same options with symmetry breaking on or off.
    #[must_use]
    pub fn symmetry_breaking(mut self, on: bool) -> Options {
        self.symmetry_breaking = on;
        self
    }

    /// The same options with another budget.
    #[must_use]
    pub fn budget(mut self, budget: Budget) -> Options {
        self.budget = budget;
        self
    }
}

/// What a search concluded (DESIGN.md section 7.6).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum Verdict {
    /// `run`: an instance, refereed.
    Found,
    /// `run`: no instance within the bounds.
    None,
    /// `check`: an instance that breaks the assertion, refereed.
    Counterexample,
    /// `check`: no counterexample within the bounds, and the rules allow
    /// at least one case.
    Holds,
    /// `check`: no counterexample within the bounds, because the rules
    /// allow no case within them.
    Vacuous,
    /// The budget ran out.
    Unknown,
}

impl fmt::Display for Verdict {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let s = match self {
            Verdict::Found => "found",
            Verdict::None => "none",
            Verdict::Counterexample => "counterexample",
            Verdict::Holds => "holds",
            Verdict::Vacuous => "vacuous",
            Verdict::Unknown => "unknown",
        };
        write!(f, "{s}")
    }
}

/// The size of a translation and the work of its solves.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct Stats {
    /// Primary variables.
    pub primary_variables: u32,
    /// Gates of the circuit.
    pub gates: usize,
    /// Conflicts over every solve.
    pub conflicts: u64,
}

/// The answer to `run` or `check`.
#[derive(Clone, Debug, Serialize)]
#[non_exhaustive]
#[must_use]
pub struct Outcome {
    /// The verdict.
    pub verdict: Verdict,
    /// The instance, for `found` and `counterexample`. It holds the user's
    /// relations, then the skolem relations that name witnesses.
    pub instance: Option<Instance>,
    /// For `unknown`, what is known and which budget ran out.
    pub note: Option<String>,
    /// Statistics.
    pub stats: Stats,
}

/// What the next solve gave.
#[derive(Clone, Debug)]
pub enum Next {
    /// An instance, refereed.
    Instance(Instance),
    /// No more instances.
    Done,
    /// The budget ran out.
    Unknown,
}

/// A search for the instances of one problem, one after another.
pub struct Finder {
    user_bounds: Bounds,
    bounds: Bounds,
    formula: Formula,
    circuit: Circuit,
    solver: Cdcl,
    primaries: Vec<Primary>,
    exhausted: bool,
    budget: Budget,
}

impl Finder {
    /// Translates a problem: bounds and a formula with no free variables.
    ///
    /// Errors: every error of the formula against the bounds, together.
    pub fn new(
        bounds: &Bounds,
        formula: &Formula,
        options: &Options,
    ) -> Result<Finder, Vec<Error>> {
        let errors = check_formula(formula, Against::Bounds(bounds));
        if !errors.is_empty() {
            return Err(errors);
        }
        let sk = skolemize(formula, bounds);
        let mut circuit = Circuit::new();
        let mut solver = Cdcl::new();
        let (root, primaries) = {
            let (mut tr, primaries) = Translator::new(&mut circuit, &sk.bounds);
            let mut root = tr.formula(&sk.formula);
            if options.symmetry_breaking && root != Bool::FALSE {
                let sbp = symmetry::predicate(&mut tr, &sk.bounds, &primaries);
                root = tr.circuit.and([root, sbp]);
            }
            (root, primaries)
        };
        let satisfiable = circuit.assert(&mut solver, root);
        Ok(Finder {
            user_bounds: bounds.clone(),
            bounds: sk.bounds,
            formula: formula.clone(),
            circuit,
            solver,
            primaries,
            exhausted: !satisfiable,
            budget: options.budget,
        })
    }

    /// Statistics so far.
    pub fn stats(&self) -> Stats {
        Stats {
            primary_variables: self.circuit.primary_count(),
            gates: self.circuit.gate_count(),
            conflicts: self.solver.total_conflicts,
        }
    }

    /// The next instance, after ruling out those already given (LOGIC.md
    /// 12.6).
    pub fn next_instance(&mut self) -> Next {
        if self.exhausted {
            return Next::Done;
        }
        match self.solver.solve(&[], &self.budget) {
            Solved::Unsat => {
                self.exhausted = true;
                Next::Done
            }
            Solved::Unknown => Next::Unknown,
            Solved::Sat => {
                let instance = self.read_instance();
                self.referee(&instance);
                let block: Vec<Lit> = self
                    .primaries
                    .iter()
                    .map(|p| {
                        let l = self.circuit.lit(p.value);
                        if self.solver.value(l.var()) { !l } else { l }
                    })
                    .collect();
                if block.is_empty() {
                    self.exhausted = true;
                } else {
                    self.solver.add_clause(&block);
                }
                Next::Instance(instance)
            }
        }
    }

    fn read_instance(&self) -> Instance {
        let universe = self.bounds.universe();
        let mut instance = Instance::new(universe);
        for (pos, (r, lower, _)) in self.bounds.entries().enumerate() {
            let mut set = lower.clone();
            for p in self.primaries.iter().filter(|p| p.relation == pos) {
                let l = self.circuit.lit(p.value);
                if self.solver.value(l.var()) {
                    set.insert_index(p.tuple)
                        .expect("a primary variable's tuple is in its relation's upper bound");
                }
            }
            instance
                .set(r, set)
                .expect("the bounds' relations are distinct and well formed");
        }
        instance
    }

    /// LOGIC.md 12.7: within the bounds, and the formula as the user wrote
    /// it is true. A failure is a bug in Elinvar (AGENTS.md law 13).
    fn referee(&self, instance: &Instance) {
        assert!(
            self.user_bounds.admits(instance),
            "Elinvar bug: the solver returned an instance outside the bounds \
             (the referee's check of LOGIC.md 12.7). Please report it with the model."
        );
        match evaluate(instance, &self.formula) {
            Ok(true) => {}
            other => panic!(
                "Elinvar bug: the solver returned an instance under which the formula \
                 is {other:?}, not true (the referee's check of LOGIC.md 12.7). Please \
                 report it with the model."
            ),
        }
    }
}

fn unknown_note(budget: &Budget, known: &str) -> String {
    let which = match (budget.conflicts, budget.time) {
        (Some(c), Some(t)) => format!("the budget of {c} conflicts or {} ms", t.as_millis()),
        (Some(c), None) => format!("the budget of {c} conflicts"),
        (None, Some(t)) => format!("the time budget of {} ms", t.as_millis()),
        (None, None) => "the budget".to_string(),
    };
    format!("{which} ran out; {known}")
}

/// Looks for an instance of `formula` within `bounds`.
pub fn run(bounds: &Bounds, formula: &Formula, options: &Options) -> Result<Outcome, Vec<Error>> {
    let mut finder = Finder::new(bounds, formula, options)?;
    let next = finder.next_instance();
    let stats = finder.stats();
    Ok(match next {
        Next::Instance(i) => Outcome {
            verdict: Verdict::Found,
            instance: Some(i),
            note: None,
            stats,
        },
        Next::Done => Outcome {
            verdict: Verdict::None,
            instance: None,
            note: None,
            stats,
        },
        Next::Unknown => Outcome {
            verdict: Verdict::Unknown,
            instance: None,
            note: Some(unknown_note(&options.budget, "nothing is known")),
            stats,
        },
    })
}

/// Looks for a counterexample to `assertion` under `rules` within
/// `bounds`; when there is none, tells `holds` from `vacuous` (LOGIC.md
/// 12.1).
pub fn check(
    bounds: &Bounds,
    rules: &Formula,
    assertion: &Formula,
    options: &Options,
) -> Result<Outcome, Vec<Error>> {
    let negated = rules.and(&assertion.not());
    let mut finder = Finder::new(bounds, &negated, options)?;
    let next = finder.next_instance();
    let mut stats = finder.stats();
    match next {
        Next::Instance(i) => {
            return Ok(Outcome {
                verdict: Verdict::Counterexample,
                instance: Some(i),
                note: None,
                stats,
            });
        }
        Next::Unknown => {
            return Ok(Outcome {
                verdict: Verdict::Unknown,
                instance: None,
                note: Some(unknown_note(&options.budget, "nothing is known")),
                stats,
            });
        }
        Next::Done => {}
    }
    let mut rules_only = Finder::new(bounds, rules, options)?;
    let next = rules_only.next_instance();
    stats.conflicts += rules_only.stats().conflicts;
    let (verdict, note) = match next {
        Next::Instance(_) => (Verdict::Holds, None),
        Next::Done => (Verdict::Vacuous, None),
        Next::Unknown => (
            Verdict::Unknown,
            Some(unknown_note(
                &options.budget,
                "no counterexample exists within the bounds, and whether the rules allow any case is not settled",
            )),
        ),
    };
    Ok(Outcome {
        verdict,
        instance: None,
        note,
        stats,
    })
}

/// The number of instances of `formula` within `bounds`, by the solver,
/// up to `limit`. `None` if the budget ran out first. With symmetry
/// breaking off, this is the count brute force gives (R18).
pub fn count(
    bounds: &Bounds,
    formula: &Formula,
    options: &Options,
    limit: u64,
) -> Result<Option<u64>, Vec<Error>> {
    let mut finder = Finder::new(bounds, formula, options)?;
    let mut n = 0;
    while n < limit {
        match finder.next_instance() {
            Next::Instance(_) => n += 1,
            Next::Done => return Ok(Some(n)),
            Next::Unknown => return Ok(None),
        }
    }
    Ok(Some(n))
}

/// The tuple set of a relation by name in an instance, for tests and
/// renderings.
pub fn tuples_named<'a>(instance: &'a Instance, name: &str) -> Option<&'a TupleSet> {
    instance
        .entries()
        .find(|(r, _)| r.name() == name)
        .map(|(_, t)| t)
}
