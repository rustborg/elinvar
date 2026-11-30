//! Model-based test generation (N11): step reachability and per-guard refusal
//! tests derived from a model's [`StepSpec`]s.

use std::collections::BTreeMap;

use serde::Serialize;

use crate::model::{Model, StepSpec};
use crate::render::{render_refused_sql_with_values, render_report_sql_with_values};
use crate::report::TraceReport;
use crate::sat::Budget;
use crate::solve::Verdict;
use elinvar_logic::{Error, Formula, FormulaKind, TemporalOp};

/// Outcome kind of one generated test case (N11).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum TestKind {
    /// Shortest trace in which the step fires.
    Allowed,
    /// Shortest trace reaching a state/attempt where only the named guard refuses the step.
    Refused,
    /// No trace within the scope lets the step fire.
    DeadStep,
    /// No trace within the scope makes this guard decide on its own.
    UnreachableGuard,
    /// The solver budget ran out before deciding.
    Unknown,
}

/// One generated test case from [`Model::generate_tests`] (N11).
#[derive(Clone, Debug, Serialize)]
#[non_exhaustive]
pub struct TestCase {
    /// Allowed flow, refused guard test, dead step, unreachable guard, or unknown.
    pub kind: TestKind,
    /// The step predicate tested.
    pub step: String,
    /// For `Refused` and `UnreachableGuard`, the guard condition or trigger name.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rule: Option<String>,
    /// The witness trace, for `Allowed` and `Refused`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub trace: Option<TraceReport>,
    /// Executable SQL replay script (when requested with `with_sql = true`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sql: Option<String>,
    /// Additional note (for `DeadStep`, `UnreachableGuard`, or `Unknown`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

impl Model {
    /// Generates step reachability tests and per-guard refusal tests from the
    /// model's registered [`StepSpec`]s (N11).
    ///
    /// - For each step: finds the shortest trace in which it fires, or flags it
    ///   as [`TestKind::DeadStep`].
    /// - For each guard condition of each step: finds the shortest trace to a
    ///   state/attempt where that guard alone refuses the step, or flags it as
    ///   [`TestKind::UnreachableGuard`].
    pub fn generate_tests(
        &self,
        scope: usize,
        steps: usize,
        budget: Budget,
        with_sql: bool,
    ) -> Result<Vec<TestCase>, Vec<Error>> {
        self.generate_tests_with(scope, steps, budget, with_sql, &BTreeMap::new(), |_| {})
    }

    /// Streaming, sample-aware variant of [`Self::generate_tests`] (B16, N21):
    /// invokes `on_case` immediately as each test finishes, uses `sample_values`
    /// (`"table.col"` -> valid sample strings) when rendering SQL, and executes
    /// the refused step in a relaxed-guard trace so every SQL refusal script
    /// includes the concrete statement under test.
    pub fn generate_tests_with(
        &self,
        scope: usize,
        steps: usize,
        budget: Budget,
        with_sql: bool,
        sample_values: &BTreeMap<String, Vec<String>>,
        mut on_case: impl FnMut(&TestCase),
    ) -> Result<Vec<TestCase>, Vec<Error>> {
        let specs = self.step_specs();
        let mut cases = Vec::new();
        let mut emit = |case: TestCase| {
            on_case(&case);
            cases.push(case);
        };

        for (si, spec) in specs.iter().enumerate() {
            // 1. Shortest trace where this step happens.
            let reach_goal = spec.full_arm().eventually();
            let rep = self
                .run(&reach_goal)
                .named(&format!("allow_{}", spec.name))
                .scope(scope)
                .steps(steps)
                .budget(budget)
                .report();
            if !rep.errors.is_empty() {
                return Err(rep.errors);
            }
            match rep.verdict {
                Some(Verdict::Found) => {
                    let sql = if with_sql {
                        render_report_sql_with_values(&rep, None, sample_values)
                            .ok()
                            .map(|s| format!("{s}\n-- expect: ALLOWED ({})\n", spec.name))
                    } else {
                        None
                    };
                    emit(TestCase {
                        kind: TestKind::Allowed,
                        step: spec.name.clone(),
                        rule: None,
                        trace: rep.trace,
                        sql,
                        note: None,
                    });
                }
                Some(Verdict::None) => {
                    emit(TestCase {
                        kind: TestKind::DeadStep,
                        step: spec.name.clone(),
                        rule: None,
                        trace: None,
                        sql: None,
                        note: Some(format!(
                            "step `{}` can never fire within scope {scope} and {steps} steps",
                            spec.name
                        )),
                    });
                }
                _ => {
                    emit(TestCase {
                        kind: TestKind::Unknown,
                        step: spec.name.clone(),
                        rule: None,
                        trace: None,
                        sql: None,
                        note: rep.note,
                    });
                }
            }

            // 2. For each guard condition: shortest trace where that guard alone refuses the step.
            for (gi, guard) in spec.guards.iter().enumerate() {
                // B16: when rendering SQL (or when the guard is temporal),
                // relax ONLY this guard in the transition fact and run the
                // step's effect so the witness trace actually executes the
                // refused INSERT/UPDATE/DELETE statement!
                let use_relaxed = with_sql || guard.formula.is_temporal();
                let mut rep = if !use_relaxed {
                    let mut parts: Vec<Formula> = spec
                        .guards
                        .iter()
                        .enumerate()
                        .filter(|&(j, g)| j != gi && !g.formula.is_temporal())
                        .map(|(_, g)| g.formula.clone())
                        .collect();
                    parts.push(guard.formula.not());
                    let goal = spec.quantify(Formula::and_all(parts)).eventually();
                    self.run(&goal)
                        .named(&format!("refuse_{}_{gi}", spec.name))
                        .scope(scope)
                        .steps(steps)
                        .budget(budget)
                        .report()
                } else {
                    let relaxed = self.with_relaxed_guard(si, gi, specs);
                    let mut parts: Vec<Formula> = spec
                        .guards
                        .iter()
                        .enumerate()
                        .filter(|&(j, _)| j != gi)
                        .map(|(_, g)| g.formula.clone())
                        .collect();
                    parts.push(guard.formula.not());
                    parts.push(spec.effect.clone());
                    let goal = spec.quantify(Formula::and_all(parts)).eventually();
                    relaxed
                        .run(&goal)
                        .named(&format!("refuse_{}_{gi}", spec.name))
                        .scope(scope)
                        .steps(steps)
                        .budget(budget)
                        .report()
                };
                // B16: if a non-temporal guard (such as a RESTRICT foreign-key
                // check on `delete_T`) could not execute `spec.effect` because
                // doing so would violate a table invariant in the next state,
                // fall back to reaching the pre-state where the guard refuses
                // and synthesize the refused SQL statement from that state.
                if use_relaxed && !guard.formula.is_temporal() && rep.verdict == Some(Verdict::None)
                {
                    let mut parts: Vec<Formula> = spec
                        .guards
                        .iter()
                        .enumerate()
                        .filter(|&(j, g)| j != gi && !g.formula.is_temporal())
                        .map(|(_, g)| g.formula.clone())
                        .collect();
                    parts.push(guard.formula.not());
                    let goal = spec.quantify(Formula::and_all(parts)).eventually();
                    rep = self
                        .run(&goal)
                        .named(&format!("refuse_{}_{gi}", spec.name))
                        .scope(scope)
                        .steps(steps)
                        .budget(budget)
                        .report();
                }
                if !rep.errors.is_empty() {
                    return Err(rep.errors);
                }
                match rep.verdict {
                    Some(Verdict::Found) => {
                        let sql = if with_sql {
                            render_refused_sql_with_values(
                                &rep,
                                &spec.name,
                                &guard.label,
                                sample_values,
                            )
                            .ok()
                        } else {
                            None
                        };
                        emit(TestCase {
                            kind: TestKind::Refused,
                            step: spec.name.clone(),
                            rule: Some(guard.label.clone()),
                            trace: rep.trace,
                            sql,
                            note: None,
                        });
                    }
                    Some(Verdict::None) => {
                        emit(TestCase {
                            kind: TestKind::UnreachableGuard,
                            step: spec.name.clone(),
                            rule: Some(guard.label.clone()),
                            trace: None,
                            sql: None,
                            note: Some(format!(
                                "guard `{}` of `{}` never decides on its own within scope {scope} and {steps} steps",
                                guard.label, spec.name
                            )),
                        });
                    }
                    _ => {
                        emit(TestCase {
                            kind: TestKind::Unknown,
                            step: spec.name.clone(),
                            rule: Some(guard.label.clone()),
                            trace: None,
                            sql: None,
                            note: rep.note,
                        });
                    }
                }
            }
        }
        Ok(cases)
    }

    /// Clones this model with guard `(step_idx, guard_idx)` relaxed in its
    /// transition fact so a guard violation can be witnessed as a step,
    /// preserving any initial-state conjuncts in the same fact.
    fn with_relaxed_guard(&self, step_idx: usize, guard_idx: usize, specs: &[StepSpec]) -> Model {
        fn extract_init(f: &Formula, out: &mut Vec<Formula>) {
            match f.kind() {
                FormulaKind::And(fs) => {
                    for g in fs {
                        extract_init(g, out);
                    }
                }
                FormulaKind::Temporal(TemporalOp::Always, _) => {}
                _ => out.push(f.clone()),
            }
        }
        let mut cloned = self.clone();
        let target_fact = &specs[step_idx].fact_name;
        let mut init_parts = Vec::new();
        for (name, f) in self.all_facts_named() {
            if name == *target_fact {
                extract_init(&f, &mut init_parts);
            }
        }
        let mut arms = cloned.transition_extras_for(target_fact).to_vec();
        for (i, sp) in specs.iter().enumerate() {
            if &sp.fact_name != target_fact {
                continue;
            }
            let mut active = vec![true; sp.guards.len()];
            if i == step_idx && guard_idx < active.len() {
                active[guard_idx] = false;
            }
            arms.push(sp.with_active_guards(&active));
        }
        if !arms.is_empty() {
            let trans = Formula::or_all(arms).always();
            let replacement = if init_parts.is_empty() {
                trans
            } else {
                init_parts.push(trans);
                Formula::and_all(init_parts)
            };
            cloned.replace_fact(target_fact, replacement);
        }
        cloned
    }
}
