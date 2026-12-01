//! Model-based test generation (N11): step reachability and per-guard refusal
//! tests derived from a model's [`StepSpec`]s.

use std::collections::BTreeMap;

use serde::Serialize;

use crate::model::{Model, StepSpec};
use crate::render::{render_allowed_sql_with_values, render_refused_sql_with_values};
use crate::report::{Report, TraceReport};
use crate::sat::Budget;
use crate::solve::Verdict;
use elinvar_logic::{
    Error, Formula, FormulaKind, TemporalOp, Trace, Variable, evaluate_trace_at,
    evaluate_trace_expr_at,
};

/// Outcome kind of one generated test case (N11, B22).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum TestKind {
    /// Shortest trace in which the step fires.
    Allowed,
    /// Shortest trace reaching a state/attempt where only the named guard refuses the step.
    Refused,
    /// Proved impossible within the scope even from any valid state (not just bounded non-reach).
    DeadStep,
    /// Proved unable to decide on its own within the scope even from any valid state.
    UnreachableGuard,
    /// Not reached from the initial state within `--steps`, though reachable from a valid state (B22).
    NotReached,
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
    /// Concrete witness argument atoms bound to the step under test (B40).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub args: Vec<String>,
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
        on_case: impl FnMut(&TestCase),
    ) -> Result<Vec<TestCase>, Vec<Error>> {
        self.generate_tests_for_tables(
            scope,
            steps,
            budget,
            with_sql,
            sample_values,
            &[],
            &BTreeMap::new(),
            on_case,
        )
    }

    /// Table-filtered, trigger-aware variant of [`Self::generate_tests_with`]
    /// (B24, B25, B40):
    /// - When `only_tables` is non-empty, only generates cases for steps
    ///   (`insert_<t>`, `update_<t>`, `delete_<t>`) belonging to those tables,
    ///   while keeping all other imported tables and rules active in the model.
    /// - Uses `trigger_targets` (`source_table -> [target_table]`) when
    ///   rendering SQL so rows written automatically by `AFTER` triggers are
    ///   not emitted as duplicate `INSERT` statements.
    #[allow(clippy::too_many_arguments)]
    pub fn generate_tests_for_tables(
        &self,
        scope: usize,
        steps: usize,
        budget: Budget,
        with_sql: bool,
        sample_values: &BTreeMap<String, Vec<String>>,
        only_tables: &[String],
        trigger_targets: &BTreeMap<String, Vec<String>>,
        mut on_case: impl FnMut(&TestCase),
    ) -> Result<Vec<TestCase>, Vec<Error>> {
        let specs = self.step_specs();
        let mut cases = Vec::new();
        let mut emit = |case: TestCase| {
            on_case(&case);
            cases.push(case);
        };
        // B69: share one wall-clock deadline across every solver call in `tests`
        // so `--timeout` bounds the entire command instead of resetting per case.
        let deadline = budget.time.map(|d| std::time::Instant::now() + d);
        let rem_budget = || -> Option<Budget> {
            match deadline {
                Some(d) => {
                    let rem = d.checked_duration_since(std::time::Instant::now())?;
                    if rem.is_zero() {
                        return None;
                    }
                    Some(Budget {
                        conflicts: budget.conflicts,
                        time: Some(rem),
                    })
                }
                None => Some(budget),
            }
        };

        'specs: for (si, spec) in specs.iter().enumerate() {
            if !only_tables.is_empty() {
                let s_low = spec.name.to_ascii_lowercase();
                let target_table = s_low
                    .strip_prefix("insert_")
                    .or_else(|| s_low.strip_prefix("update_"))
                    .or_else(|| s_low.strip_prefix("delete_"));
                let keep = target_table.is_some_and(|t| {
                    let t_clean = t.strip_suffix("_sql").unwrap_or(t);
                    only_tables
                        .iter()
                        .any(|req| req.eq_ignore_ascii_case(t) || req.eq_ignore_ascii_case(t_clean))
                });
                if !keep {
                    continue;
                }
            }
            // 1. Shortest trace where this step happens.
            let Some(cur_budget) = rem_budget() else {
                emit(TestCase {
                    kind: TestKind::Unknown,
                    step: spec.name.clone(),
                    rule: None,
                    args: Vec::new(),
                    trace: None,
                    sql: None,
                    note: Some("time limit reached".to_string()),
                });
                break 'specs;
            };
            let allow_body = {
                let mut parts: Vec<Formula> =
                    spec.guards.iter().map(|g| g.formula.clone()).collect();
                parts.push(spec.effect.clone());
                Formula::and_all(parts)
            };
            let reach_goal = spec.full_arm().eventually();
            let rep = self
                .run(&reach_goal)
                .named(&format!("allow_{}", spec.name))
                .scope(scope)
                .steps(steps)
                .budget(cur_budget)
                .report();
            if !rep.errors.is_empty() {
                return Err(rep.errors);
            }
            match rep.verdict {
                Some(Verdict::Found) => {
                    let witness = find_step_witness(&rep, spec, &allow_body);
                    let target_step = witness.as_ref().map(|(k, _)| *k);
                    let args = witness.map(|(_, a)| a).unwrap_or_default();
                    let sql = if with_sql {
                        render_allowed_sql_with_values(
                            &rep,
                            &spec.name,
                            target_step,
                            sample_values,
                            trigger_targets,
                        )
                        .ok()
                    } else {
                        None
                    };
                    emit(TestCase {
                        kind: TestKind::Allowed,
                        step: spec.name.clone(),
                        rule: None,
                        args,
                        trace: rep.trace,
                        sql,
                        note: None,
                    });
                }
                Some(Verdict::None) => {
                    // B22: probe from any valid state (without initial-state
                    // constraints such as StartEmpty) in 2 steps. Only report
                    // `DeadStep` if it cannot fire even from any valid state;
                    // otherwise report `NotReached` within `steps`.
                    let Some(probe_budget) = rem_budget() else {
                        emit(TestCase {
                            kind: TestKind::Unknown,
                            step: spec.name.clone(),
                            rule: None,
                            args: Vec::new(),
                            trace: None,
                            sql: None,
                            note: Some("time limit reached".to_string()),
                        });
                        break;
                    };
                    let probe = self
                        .without_initial_constraints()
                        .run(&reach_goal)
                        .named(&format!("probe_allow_{}", spec.name))
                        .scope(scope)
                        .steps(2)
                        .budget(probe_budget)
                        .report();
                    match probe.verdict {
                        Some(Verdict::None) => {
                            emit(TestCase {
                                kind: TestKind::DeadStep,
                                step: spec.name.clone(),
                                rule: None,
                                args: Vec::new(),
                                trace: None,
                                sql: None,
                                note: Some(format!(
                                    "step `{}` cannot fire from any valid state within scope {scope}",
                                    spec.name
                                )),
                            });
                        }
                        Some(Verdict::Found) => {
                            emit(TestCase {
                                kind: TestKind::NotReached,
                                step: spec.name.clone(),
                                rule: None,
                                args: Vec::new(),
                                trace: None,
                                sql: None,
                                note: Some(format!(
                                    "step `{}` was not reached within {steps} steps (raise --steps)",
                                    spec.name
                                )),
                            });
                        }
                        _ => {
                            emit(TestCase {
                                kind: TestKind::Unknown,
                                step: spec.name.clone(),
                                rule: None,
                                args: Vec::new(),
                                trace: None,
                                sql: None,
                                note: probe
                                    .note
                                    .or_else(|| Some("budget or time limit reached".to_string())),
                            });
                            if rem_budget().is_none() {
                                break 'specs;
                            }
                        }
                    }
                }
                _ => {
                    emit(TestCase {
                        kind: TestKind::Unknown,
                        step: spec.name.clone(),
                        rule: None,
                        args: Vec::new(),
                        trace: None,
                        sql: None,
                        note: rep.note,
                    });
                }
            }

            // 2. For each guard condition: shortest trace where that guard alone refuses the step.
            for (gi, guard) in spec.guards.iter().enumerate() {
                let Some(guard_budget) = rem_budget() else {
                    emit(TestCase {
                        kind: TestKind::Unknown,
                        step: spec.name.clone(),
                        rule: Some(guard.label.clone()),
                        args: Vec::new(),
                        trace: None,
                        sql: None,
                        note: Some("time limit reached".to_string()),
                    });
                    break 'specs;
                };
                // B16: when rendering SQL (or when the guard is temporal),
                // relax ONLY this guard in the transition fact and run the
                // step's effect so the witness trace actually executes the
                // refused INSERT/UPDATE/DELETE statement!
                let use_relaxed = with_sql || guard.formula.is_temporal();
                let pre_state_body = {
                    let mut parts: Vec<Formula> = spec
                        .guards
                        .iter()
                        .enumerate()
                        .filter(|&(j, g)| j != gi && !g.formula.is_temporal())
                        .map(|(_, g)| g.formula.clone())
                        .collect();
                    parts.push(guard.formula.not());
                    Formula::and_all(parts)
                };
                let relaxed_body = {
                    let mut parts: Vec<Formula> = spec
                        .guards
                        .iter()
                        .enumerate()
                        .filter(|&(j, _)| j != gi)
                        .map(|(_, g)| g.formula.clone())
                        .collect();
                    parts.push(guard.formula.not());
                    parts.push(spec.effect.clone());
                    Formula::and_all(parts)
                };
                let relaxed_model = if use_relaxed {
                    Some(self.with_relaxed_guard(si, gi, specs))
                } else {
                    None
                };
                let mut pre_state_only = !use_relaxed;
                let mut rep = if !use_relaxed {
                    let goal = spec.quantify(pre_state_body.clone()).eventually();
                    self.run(&goal)
                        .named(&format!("refuse_{}_{gi}", spec.name))
                        .scope(scope)
                        .steps(steps)
                        .budget(guard_budget)
                        .report()
                } else {
                    let goal = spec.quantify(relaxed_body.clone()).eventually();
                    relaxed_model
                        .as_ref()
                        .expect("relaxed model built when use_relaxed")
                        .run(&goal)
                        .named(&format!("refuse_{}_{gi}", spec.name))
                        .scope(scope)
                        .steps(steps)
                        .budget(guard_budget)
                        .report()
                };
                // B16: if a non-temporal guard (such as a RESTRICT foreign-key
                // check on `delete_T`) could not execute `spec.effect` because
                // doing so would violate a table invariant in the next state,
                // fall back to reaching the pre-state where the guard refuses
                // and synthesize the refused SQL statement from that state.
                if use_relaxed
                    && !guard.formula.is_temporal()
                    && rep.verdict == Some(Verdict::None)
                    && let Some(fb_budget) = rem_budget()
                {
                    let goal = spec.quantify(pre_state_body.clone()).eventually();
                    let fallback = self
                        .run(&goal)
                        .named(&format!("refuse_{}_{gi}", spec.name))
                        .scope(scope)
                        .steps(steps)
                        .budget(fb_budget)
                        .report();
                    if fallback.verdict == Some(Verdict::Found) {
                        pre_state_only = true;
                        rep = fallback;
                    }
                }
                if !rep.errors.is_empty() {
                    return Err(rep.errors);
                }
                match rep.verdict {
                    Some(Verdict::Found) => {
                        let active_body = if pre_state_only {
                            &pre_state_body
                        } else {
                            &relaxed_body
                        };
                        let witness = find_step_witness(&rep, spec, active_body);
                        let target_step = witness.as_ref().map(|(k, _)| *k);
                        let args = witness.as_ref().map(|(_, a)| a.clone()).unwrap_or_default();
                        let witness_row = args.first().map(String::as_str);
                        let sql = if with_sql {
                            render_refused_sql_with_values(
                                &rep,
                                &spec.name,
                                &guard.label,
                                target_step,
                                pre_state_only,
                                witness_row,
                                sample_values,
                                trigger_targets,
                            )
                            .ok()
                        } else {
                            None
                        };
                        emit(TestCase {
                            kind: TestKind::Refused,
                            step: spec.name.clone(),
                            rule: Some(guard.label.clone()),
                            args,
                            trace: rep.trace,
                            sql,
                            note: None,
                        });
                    }
                    Some(Verdict::None) => {
                        // B22/Law 14: probe from any valid state in 2 steps before
                        // claiming `UnreachableGuard`; never misclassify `Unknown`
                        // or timeout as `UnreachableGuard` or `NotReached`.
                        let Some(pb1) = rem_budget() else {
                            emit(TestCase {
                                kind: TestKind::Unknown,
                                step: spec.name.clone(),
                                rule: Some(guard.label.clone()),
                                args: Vec::new(),
                                trace: None,
                                sql: None,
                                note: Some("time limit reached".to_string()),
                            });
                            break 'specs;
                        };
                        let probe_verdict: Option<Verdict> = if let Some(rel) = &relaxed_model {
                            let goal = spec.quantify(relaxed_body.clone()).eventually();
                            let p1 = rel
                                .without_initial_constraints()
                                .run(&goal)
                                .named(&format!("probe_refuse_{}_{gi}", spec.name))
                                .scope(scope)
                                .steps(2)
                                .budget(pb1)
                                .report();
                            if p1.verdict == Some(Verdict::None) && !guard.formula.is_temporal() {
                                if let Some(pb2) = rem_budget() {
                                    let p2_goal =
                                        spec.quantify(pre_state_body.clone()).eventually();
                                    let p2 = self
                                        .without_initial_constraints()
                                        .run(&p2_goal)
                                        .named(&format!("probe_pre_{}_{gi}", spec.name))
                                        .scope(scope)
                                        .steps(2)
                                        .budget(pb2)
                                        .report();
                                    p2.verdict
                                } else {
                                    Some(Verdict::Unknown)
                                }
                            } else {
                                p1.verdict
                            }
                        } else {
                            let goal = spec.quantify(pre_state_body.clone()).eventually();
                            let p = self
                                .without_initial_constraints()
                                .run(&goal)
                                .named(&format!("probe_refuse_{}_{gi}", spec.name))
                                .scope(scope)
                                .steps(2)
                                .budget(pb1)
                                .report();
                            p.verdict
                        };
                        match probe_verdict {
                            Some(Verdict::None) => {
                                emit(TestCase {
                                    kind: TestKind::UnreachableGuard,
                                    step: spec.name.clone(),
                                    rule: Some(guard.label.clone()),
                                    args: Vec::new(),
                                    trace: None,
                                    sql: None,
                                    note: Some(format!(
                                        "guard `{}` of `{}` cannot decide from any valid state within scope {scope}",
                                        guard.label, spec.name
                                    )),
                                });
                            }
                            Some(Verdict::Found) => {
                                emit(TestCase {
                                    kind: TestKind::NotReached,
                                    step: spec.name.clone(),
                                    rule: Some(guard.label.clone()),
                                    args: Vec::new(),
                                    trace: None,
                                    sql: None,
                                    note: Some(format!(
                                        "guard `{}` of `{}` was not reached within {steps} steps (raise --steps)",
                                        guard.label, spec.name
                                    )),
                                });
                            }
                            _ => {
                                emit(TestCase {
                                    kind: TestKind::Unknown,
                                    step: spec.name.clone(),
                                    rule: Some(guard.label.clone()),
                                    args: Vec::new(),
                                    trace: None,
                                    sql: None,
                                    note: Some("budget or time limit reached".to_string()),
                                });
                                if rem_budget().is_none() {
                                    break 'specs;
                                }
                            }
                        }
                    }
                    _ => {
                        emit(TestCase {
                            kind: TestKind::Unknown,
                            step: spec.name.clone(),
                            rule: Some(guard.label.clone()),
                            args: Vec::new(),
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

/// Finds the earliest state/step `k` and concrete atom bindings for `spec.vars`
/// where `body` evaluates to `true` on `rep.trace` (B20, B21).
fn find_step_witness(
    rep: &Report,
    spec: &StepSpec,
    body: &Formula,
) -> Option<(usize, Vec<String>)> {
    let tr = rep.trace.as_ref()?;
    let trace = Trace::new(tr.fixed.clone(), tr.states.clone(), tr.loop_to).ok()?;
    let u = trace.fixed().universe();
    for k in 0..trace.states().len() {
        if spec.vars.is_empty() {
            if evaluate_trace_at(&trace, body, k, &[]) == Ok(true) {
                return Some((k, Vec::new()));
            }
            continue;
        }
        let mut domains: Vec<Vec<usize>> = Vec::with_capacity(spec.vars.len());
        let mut empty = false;
        for r in &spec.ranges {
            let atoms: Vec<usize> = match evaluate_trace_expr_at(&trace, r, k) {
                Ok(ts) => ts.indices().map(|i| i as usize).collect(),
                Err(_) => Vec::new(),
            };
            if atoms.is_empty() {
                empty = true;
                break;
            }
            domains.push(atoms);
        }
        if empty {
            continue;
        }
        let total: usize = domains
            .iter()
            .try_fold(1usize, |acc, d| acc.checked_mul(d.len()))
            .unwrap_or(0);
        if total == 0 || total > 1024 {
            continue;
        }
        for code in 0..total {
            let mut atoms = vec![0usize; domains.len()];
            let mut c = code;
            for (slot, dom) in atoms.iter_mut().zip(&domains).rev() {
                *slot = dom[c % dom.len()];
                c /= dom.len();
            }
            let bindings: Vec<(Variable, usize)> = spec
                .vars
                .iter()
                .cloned()
                .zip(atoms.iter().copied())
                .collect();
            if evaluate_trace_at(&trace, body, k, &bindings) == Ok(true) {
                let names: Vec<String> = atoms
                    .iter()
                    .filter_map(|&idx| u.atom(idx).map(str::to_string))
                    .collect();
                return Some((k, names));
            }
        }
    }
    None
}
