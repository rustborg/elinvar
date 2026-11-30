//! Comparing two versions of a design (REQUIREMENTS.md section 8): given
//! `old` and `new` models sharing the same signatures and fields, find a
//! minimal shrunk instance or trace allowed by one and forbidden by the
//! other, or confirm they agree up to the chosen scope.

use crate::model::{Model, model_error};
use crate::report::{RESULT_VERSION, Report};
use crate::solve::{Options, Verdict};
use elinvar_logic::{
    Decl, Error, Expr, ExprKind, Formula, FormulaKind, IntExpr, IntExprKind, Quantifier, Relation,
    TemporalOp, Variable,
};
use serde::Serialize;
use std::collections::BTreeMap;
use std::fmt;

/// How `new` differs from `old` up to the searched scope.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum DiffVerdict {
    /// Every case up to the scope allowed by one is allowed by the other.
    Equivalent,
    /// `new` forbids at least one case `old` allows, and allows nothing extra.
    Tightened,
    /// `new` allows at least one case `old` forbids, and forbids nothing `old` allows.
    Loosened,
    /// Each model allows at least one case the other forbids.
    Diverged,
    /// One of the checks ran out of budget.
    Unknown,
}

impl fmt::Display for DiffVerdict {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let s = match self {
            DiffVerdict::Equivalent => "equivalent",
            DiffVerdict::Tightened => "tightened",
            DiffVerdict::Loosened => "loosened",
            DiffVerdict::Diverged => "diverged",
            DiffVerdict::Unknown => "unknown",
        };
        f.write_str(s)
    }
}

/// The result of comparing two models ([`diff_models`]).
#[derive(Clone, Debug, Serialize)]
#[non_exhaustive]
#[must_use]
pub struct DiffReport {
    /// The schema version.
    pub elinvar: u32,
    /// How `new` differs from `old`, or `None` when there are errors.
    pub verdict: Option<DiffVerdict>,
    /// A minimal case allowed by `old` and forbidden by `new`, if any.
    pub only_in_old: Option<Report>,
    /// A minimal case allowed by `new` and forbidden by `old`, if any.
    pub only_in_new: Option<Report>,
    /// Errors preventing the comparison (for example, mismatched signatures).
    pub errors: Vec<Error>,
    /// Plain-text summary made from the fields above.
    pub story: String,
}

impl fmt::Display for DiffReport {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.story)
    }
}

fn diff_error(message: String) -> Error {
    model_error("model.diff_mismatch", message)
}

fn relation_map(model: &Model) -> BTreeMap<String, Relation> {
    model
        .relations()
        .into_iter()
        .map(|r| (r.name().to_string(), r))
        .collect()
}

fn check_compatible(old: &Model, new: &Model) -> Vec<Error> {
    let old_map = relation_map(old);
    let new_map = relation_map(new);
    let mut errors = Vec::new();
    for (name, r_old) in &old_map {
        match new_map.get(name) {
            None => errors.push(diff_error(format!(
                "`{name}` is declared in the old model but missing from the new model"
            ))),
            Some(r_new) => {
                if r_old.arity() != r_new.arity() {
                    errors.push(diff_error(format!(
                        "`{name}` has arity {} in the old model and {} in the new model",
                        r_old.arity(),
                        r_new.arity()
                    )));
                }
                if r_old.is_changing() != r_new.is_changing() {
                    errors.push(diff_error(format!(
                        "`{name}` changes in one model and is fixed in the other"
                    )));
                }
            }
        }
    }
    for name in new_map.keys() {
        if !old_map.contains_key(name) {
            errors.push(diff_error(format!(
                "`{name}` is declared in the new model but missing from the old model"
            )));
        }
    }
    errors
}

fn rebind_expr(e: &Expr, target: &BTreeMap<String, Relation>) -> Expr {
    match e.kind() {
        ExprKind::Relation(r) => match target.get(r.name()) {
            Some(mapped) => Expr::relation(mapped),
            None => e.clone(),
        },
        ExprKind::Variable(_) | ExprKind::None | ExprKind::Univ | ExprKind::Iden => e.clone(),
        ExprKind::Binary(op, a, b) => {
            rebind_expr(a, target).apply_binary(*op, &rebind_expr(b, target))
        }
        ExprKind::Unary(op, a) => rebind_expr(a, target).apply_unary(*op),
        ExprKind::Prime(a) => rebind_expr(a, target).prime(),
        ExprKind::Comprehension(decls, body) => {
            let ds = decls
                .iter()
                .map(|d| Decl::with(&d.var, d.mult, &rebind_expr(&d.expr, target)))
                .collect();
            Expr::comprehension(ds, &rebind_formula(body, target))
        }
        ExprKind::IfThenElse(c, a, b) => Expr::if_then_else(
            &rebind_formula(c, target),
            &rebind_expr(a, target),
            &rebind_expr(b, target),
        ),
        ExprKind::IntToSet(v) => rebind_int(v, target).to_set(),
    }
}

fn rebind_int(v: &IntExpr, target: &BTreeMap<String, Relation>) -> IntExpr {
    match v.kind() {
        IntExprKind::Constant(_) => v.clone(),
        IntExprKind::Count(e) => rebind_expr(e, target).count(),
        IntExprKind::Sum(e) => rebind_expr(e, target).sum(),
        IntExprKind::Binary(op, a, b) => rebind_int(a, target).apply(*op, &rebind_int(b, target)),
        IntExprKind::Negate(a) => rebind_int(a, target).negate(),
        IntExprKind::IfThenElse(c, a, b) => IntExpr::if_then_else(
            &rebind_formula(c, target),
            &rebind_int(a, target),
            &rebind_int(b, target),
        ),
        IntExprKind::SumOver(decls, body) => {
            let ds = decls
                .iter()
                .map(|d| Decl::with(&d.var, d.mult, &rebind_expr(&d.expr, target)))
                .collect();
            IntExpr::sum_over(ds, &rebind_int(body, target))
        }
    }
}

fn rebind_formula(f: &Formula, target: &BTreeMap<String, Relation>) -> Formula {
    match f.kind() {
        FormulaKind::Constant(_) => f.clone(),
        FormulaKind::Subset(a, b) => rebind_expr(a, target).is_in(&rebind_expr(b, target)),
        FormulaKind::Equal(a, b) => rebind_expr(a, target).equals(&rebind_expr(b, target)),
        FormulaKind::Multiplicity(m, a) => rebind_expr(a, target).apply_multiplicity(*m),
        FormulaKind::Not(g) => rebind_formula(g, target).not(),
        FormulaKind::And(fs) => Formula::and_all(
            fs.iter()
                .map(|g| rebind_formula(g, target))
                .collect::<Vec<_>>(),
        ),
        FormulaKind::Or(fs) => Formula::or_all(
            fs.iter()
                .map(|g| rebind_formula(g, target))
                .collect::<Vec<_>>(),
        ),
        FormulaKind::Implies(a, b) => rebind_formula(a, target).implies(&rebind_formula(b, target)),
        FormulaKind::Iff(a, b) => rebind_formula(a, target).iff(&rebind_formula(b, target)),
        FormulaKind::Quantified(q, decls, body) => {
            let ds = decls
                .iter()
                .map(|d| Decl::with(&d.var, d.mult, &rebind_expr(&d.expr, target)))
                .collect();
            Formula::quantified(*q, ds, &rebind_formula(body, target))
        }
        FormulaKind::Temporal(op, g) => rebind_formula(g, target).temporal(*op),
        FormulaKind::TemporalBinary(op, a, b) => {
            rebind_formula(a, target).temporal_binary(*op, &rebind_formula(b, target))
        }
        FormulaKind::IntCompare(op, a, b) => {
            rebind_int(a, target).compare_with(*op, &rebind_int(b, target))
        }
    }
}

fn diff_story(r: &DiffReport, scope: Option<usize>, steps: Option<usize>) -> String {
    use std::fmt::Write as _;
    let mut out = String::new();
    if !r.errors.is_empty() {
        for e in &r.errors {
            let _ = writeln!(out, "error[{}]: {}", e.code, e.message);
            if !e.fix.is_empty() {
                let _ = writeln!(out, "  fix: {}", e.fix);
            }
        }
        return out;
    }
    let verdict = r.verdict.unwrap_or(DiffVerdict::Unknown);
    let _ = writeln!(out, "diff: {verdict}");
    if let Some(old_rep) = &r.only_in_old
        && old_rep.verdict == Some(Verdict::Counterexample)
    {
        let _ = writeln!(out, "\nallowed by old, forbidden by new:");
        out.push_str(&old_rep.story);
    }
    if let Some(new_rep) = &r.only_in_new
        && new_rep.verdict == Some(Verdict::Counterexample)
    {
        let _ = writeln!(out, "\nallowed by new, forbidden by old:");
        out.push_str(&new_rep.story);
    }
    if verdict == DiffVerdict::Equivalent {
        match (scope, steps) {
            (Some(sc), Some(st)) => {
                let _ = writeln!(
                    out,
                    "  both designs allow the same cases up to scope {sc}, {st} steps."
                );
            }
            (Some(sc), None) => {
                let _ = writeln!(out, "  both designs allow the same cases up to scope {sc}.");
            }
            _ => {
                let _ = writeln!(
                    out,
                    "  both designs allow the same cases up to the searched scope."
                );
            }
        }
    }
    out
}

/// Compares two models sharing the same signatures and fields, up to `scope`
/// and `options`, returning a [`DiffReport`] with shrunk witnesses for any
/// cases allowed by one model and forbidden by the other.
pub fn diff_models(old: &Model, new: &Model, scope: usize, options: &Options) -> DiffReport {
    diff_models_with_bitwidth(old, new, scope, elinvar_logic::DEFAULT_BITWIDTH, options)
}

/// Like [`diff_models`], using `bitwidth` for bounded `Int` atoms on both
/// sides (used, for example, when comparing two imported SQL schemas whose
/// integer literals need more than 4 bits).
pub fn diff_models_with_bitwidth(
    old: &Model,
    new: &Model,
    scope: usize,
    bitwidth: u32,
    options: &Options,
) -> DiffReport {
    let errors = check_compatible(old, new);
    if !errors.is_empty() {
        let mut r = DiffReport {
            elinvar: RESULT_VERSION,
            verdict: None,
            only_in_old: None,
            only_in_new: None,
            errors,
            story: String::new(),
        };
        r.story = diff_story(&r, None, None);
        return r;
    }
    let old_map = relation_map(old);
    let new_map = relation_map(new);
    let has_changing = old.relations().iter().any(Relation::is_changing)
        || new.relations().iter().any(Relation::is_changing);
    let searched_steps = has_changing.then_some(options.steps);
    let new_in_old = diff_facts_assertion(old, new, &old_map);
    let old_in_new = diff_facts_assertion(new, old, &new_map);

    let rep_old = check_diff_side(old, &new_in_old, "OnlyInOld", scope, bitwidth, options);
    let rep_new = check_diff_side(new, &old_in_new, "OnlyInNew", scope, bitwidth, options);

    let mut errors = Vec::new();
    errors.extend(rep_old.errors.iter().cloned());
    errors.extend(rep_new.errors.iter().cloned());
    if !errors.is_empty() {
        let mut r = DiffReport {
            elinvar: RESULT_VERSION,
            verdict: None,
            only_in_old: Some(rep_old),
            only_in_new: Some(rep_new),
            errors,
            story: String::new(),
        };
        r.story = diff_story(&r, Some(scope), searched_steps);
        return r;
    }

    let verdict = match (rep_old.verdict, rep_new.verdict) {
        (Some(Verdict::Unknown), _) | (_, Some(Verdict::Unknown)) => DiffVerdict::Unknown,
        (Some(Verdict::Counterexample), Some(Verdict::Counterexample)) => DiffVerdict::Diverged,
        (Some(Verdict::Counterexample), _) => DiffVerdict::Tightened,
        (_, Some(Verdict::Counterexample)) => DiffVerdict::Loosened,
        _ => DiffVerdict::Equivalent,
    };

    let mut r = DiffReport {
        elinvar: RESULT_VERSION,
        verdict: Some(verdict),
        only_in_old: Some(rep_old),
        only_in_new: Some(rep_new),
        errors: Vec::new(),
        story: String::new(),
    };
    r.story = diff_story(&r, Some(scope), searched_steps);
    r
}

/// Compares the tuples returned by a function expression `old_expr` in `old`
/// against `new_expr` in `new` over cases allowed by both models (W10).
///
/// - `Tightened`: `new_expr` drops tuples `old_expr` returns (`only_in_old`).
/// - `Loosened`: `new_expr` gains tuples `old_expr` lacks (`only_in_new`).
/// - `Diverged`: `new_expr` both loses and gains tuples.
/// - `Equivalent`: both functions return the same tuples in every shared case.
pub fn diff_functions(
    old: &Model,
    old_expr: &Expr,
    new: &Model,
    new_expr: &Expr,
    scope: usize,
    bitwidth: u32,
    options: &Options,
) -> DiffReport {
    let errors = check_compatible(old, new);
    if !errors.is_empty() {
        let mut r = DiffReport {
            elinvar: RESULT_VERSION,
            verdict: None,
            only_in_old: None,
            only_in_new: None,
            errors,
            story: String::new(),
        };
        r.story = diff_story(&r, None, None);
        return r;
    }
    let old_map = relation_map(old);
    let new_facts_in_old = rebind_formula(&new.all_facts(), &old_map);
    let new_expr_in_old = rebind_expr(new_expr, &old_map);

    let mut both = old.clone();
    both.fact_named("new_model_facts", new_facts_in_old);

    let has_changing = old.relations().iter().any(Relation::is_changing);
    let lost_prop = if has_changing {
        old_expr.is_in(&new_expr_in_old).always()
    } else {
        old_expr.is_in(&new_expr_in_old)
    };
    let gained_prop = if has_changing {
        new_expr_in_old.is_in(old_expr).always()
    } else {
        new_expr_in_old.is_in(old_expr)
    };

    let rep_old = both
        .check(&lost_prop)
        .named("LostTuples")
        .scope(scope)
        .bitwidth(bitwidth)
        .options(*options)
        .report();
    let rep_new = both
        .check(&gained_prop)
        .named("GainedTuples")
        .scope(scope)
        .bitwidth(bitwidth)
        .options(*options)
        .report();

    let mut errors = Vec::new();
    errors.extend(rep_old.errors.iter().cloned());
    errors.extend(rep_new.errors.iter().cloned());
    if !errors.is_empty() {
        let mut r = DiffReport {
            elinvar: RESULT_VERSION,
            verdict: None,
            only_in_old: Some(rep_old),
            only_in_new: Some(rep_new),
            errors,
            story: String::new(),
        };
        r.story = diff_story(&r, Some(scope), has_changing.then_some(options.steps));
        return r;
    }

    let verdict = match (rep_old.verdict, rep_new.verdict) {
        (Some(Verdict::Unknown), _) | (_, Some(Verdict::Unknown)) => DiffVerdict::Unknown,
        (Some(Verdict::Counterexample), Some(Verdict::Counterexample)) => DiffVerdict::Diverged,
        (Some(Verdict::Counterexample), _) => DiffVerdict::Tightened,
        (_, Some(Verdict::Counterexample)) => DiffVerdict::Loosened,
        _ => DiffVerdict::Equivalent,
    };

    let eval_diff = |rep: &Report, diff_e: &Expr| -> Option<String> {
        if let Some(inst) = &rep.instance {
            return elinvar_logic::evaluate_expr(inst, diff_e)
                .ok()
                .filter(|ts| !ts.is_empty())
                .map(|ts| format!("{ts}"));
        }
        if let Some(tr) = &rep.trace {
            let trace =
                elinvar_logic::Trace::new(tr.fixed.clone(), tr.states.clone(), tr.loop_to).ok()?;
            let k = rep.broken_at.unwrap_or(0);
            return elinvar_logic::evaluate_trace_expr_at(&trace, diff_e, k)
                .ok()
                .filter(|ts| !ts.is_empty())
                .map(|ts| format!("{ts}"));
        }
        None
    };

    let mut story = String::new();
    use std::fmt::Write as _;
    let _ = writeln!(story, "diff: {verdict}");
    if rep_old.verdict == Some(Verdict::Counterexample) {
        let lost = eval_diff(&rep_old, &old_expr.difference(&new_expr_in_old)).unwrap_or_default();
        let _ = writeln!(story, "\ntuples lost by new: {lost}");
        story.push_str(&rep_old.story);
    }
    if rep_new.verdict == Some(Verdict::Counterexample) {
        let gained = eval_diff(&rep_new, &new_expr_in_old.difference(old_expr)).unwrap_or_default();
        let _ = writeln!(story, "\ntuples gained by new: {gained}");
        story.push_str(&rep_new.story);
    }
    if verdict == DiffVerdict::Equivalent {
        if has_changing {
            let _ = writeln!(
                story,
                "  both functions return the same tuples up to scope {scope}, {} steps.",
                options.steps
            );
        } else {
            let _ = writeln!(
                story,
                "  both functions return the same tuples up to scope {scope}."
            );
        }
    }

    DiffReport {
        elinvar: RESULT_VERSION,
        verdict: Some(verdict),
        only_in_old: Some(rep_old),
        only_in_new: Some(rep_new),
        errors: Vec::new(),
        story,
    }
}

/// Runs one side of `diff` (`OnlyInOld` or `OnlyInNew`). When the reduced diff
/// assertion is trivially `true`, checks 1-state non-vacuity first so a pure
/// tightening on a large temporal schema does not unroll every untouched table
/// just to confirm `Holds` (B23).
fn check_diff_side(
    model: &Model,
    assertion: &Formula,
    name: &str,
    scope: usize,
    bitwidth: u32,
    options: &Options,
) -> Report {
    if matches!(assertion.kind(), FormulaKind::Constant(true)) && options.steps > 1 {
        let mut fast = *options;
        fast.steps = 1;
        let rep = model
            .check(assertion)
            .named(name)
            .scope(scope)
            .bitwidth(bitwidth)
            .options(fast)
            .report();
        if rep.verdict == Some(Verdict::Holds) {
            return rep;
        }
    }
    model
        .check(assertion)
        .named(name)
        .scope(scope)
        .bitwidth(bitwidth)
        .options(*options)
        .report()
}

/// Builds a logically equivalent assertion for checking `assumed => target`
/// (with `target` rebound into `assumed`'s relations) that omits facts and
/// untouched transition arms shared identically by both models, so
/// `coi::try_check_coi` slices away untouched tables automatically (B23).
fn diff_facts_assertion(
    assumed: &Model,
    target: &Model,
    assumed_map: &BTreeMap<String, Relation>,
) -> Formula {
    let mut assumed_conjuncts = Vec::new();
    split_and_diff(&assumed.all_facts(), &mut assumed_conjuncts);

    let target_rebound = rebind_formula(&target.all_facts(), assumed_map);
    let mut target_conjuncts = Vec::new();
    split_and_diff(&target_rebound, &mut target_conjuncts);

    // Collect `always (arm_1 or ...)` transition conjuncts from `assumed`.
    let assumed_transitions: Vec<Vec<Formula>> = assumed_conjuncts
        .iter()
        .filter_map(extract_always_or_arms)
        .collect();

    let mut diff_conjuncts = Vec::new();
    for tc in target_conjuncts {
        // Any conjunct already present identically in `assumed` is guaranteed true.
        if assumed_conjuncts
            .iter()
            .any(|ac| formula_alpha_eq(ac, &tc, &[]))
        {
            continue;
        }
        if let Some(target_arms) = extract_always_or_arms(&tc)
            && let Some(reduced) = reduce_transition_diff(&assumed_transitions, &target_arms)
        {
            if !matches!(reduced.kind(), FormulaKind::Constant(true)) {
                diff_conjuncts.push(reduced);
            }
            continue;
        }
        diff_conjuncts.push(tc);
    }

    if diff_conjuncts.is_empty() {
        Formula::truth()
    } else {
        Formula::and_all(diff_conjuncts)
    }
}

fn split_and_diff(f: &Formula, out: &mut Vec<Formula>) {
    match f.kind() {
        FormulaKind::And(fs) => {
            for sub in fs {
                split_and_diff(sub, out);
            }
        }
        FormulaKind::Constant(true) => {}
        _ => out.push(f.clone()),
    }
}

fn split_or_diff(f: &Formula, out: &mut Vec<Formula>) {
    match f.kind() {
        FormulaKind::Or(fs) => {
            for sub in fs {
                split_or_diff(sub, out);
            }
        }
        _ => out.push(f.clone()),
    }
}

fn extract_always_or_arms(f: &Formula) -> Option<Vec<Formula>> {
    let FormulaKind::Temporal(TemporalOp::Always, body) = f.kind() else {
        return None;
    };
    let mut arms = Vec::new();
    split_or_diff(body, &mut arms);
    if arms.len() >= 2 { Some(arms) } else { None }
}

/// Reduces `always (assumed_arms) => always (target_arms)` using pure
/// propositional frame stripping (B23):
/// - If `assumed_only` is empty, `assumed => target` is tautologically true.
/// - Otherwise, let `s` be a closed conjunctive arm shared by both sides (such
///   as `nothing`), `C` the conjuncts of `s` implied by every arm in
///   `assumed_only`, and `L = s \ C`. Any shared arm implying `L` is dropped,
///   and `C` is stripped from all remaining arms so only changed tables and
///   their dependencies remain in the assertion.
fn reduce_transition_diff(
    assumed_transitions: &[Vec<Formula>],
    target_arms: &[Formula],
) -> Option<Formula> {
    // Pick the assumed transition sharing the most arms with `target_arms`.
    let assumed_arms = assumed_transitions.iter().max_by_key(|a_arms| {
        a_arms
            .iter()
            .filter(|a| target_arms.iter().any(|t| formula_alpha_eq(a, t, &[])))
            .count()
    })?;

    let mut shared = Vec::new();
    let mut assumed_only = Vec::new();
    for a in assumed_arms {
        if target_arms.iter().any(|t| formula_alpha_eq(a, t, &[])) {
            shared.push(a.clone());
        } else {
            assumed_only.push(a.clone());
        }
    }
    if assumed_only.is_empty() {
        return Some(Formula::truth());
    }
    let target_only: Vec<Formula> = target_arms
        .iter()
        .filter(|t| !assumed_arms.iter().any(|a| formula_alpha_eq(a, t, &[])))
        .cloned()
        .collect();

    let assumed_only_closed: Vec<Vec<Formula>> =
        assumed_only.iter().map(arm_closed_conjuncts).collect();

    // Find a shared closed conjunctive arm (typically `nothing` / stutter) that
    // shares the most closed conjuncts with every arm in `assumed_only`.
    let mut best_stutter: Option<(usize, Vec<Formula>, Vec<Formula>)> = None;
    for (idx, s) in shared.iter().enumerate() {
        if matches!(s.kind(), FormulaKind::Quantified(Quantifier::Some, _, _)) {
            continue;
        }
        let mut s_conjs = Vec::new();
        split_and_diff(s, &mut s_conjs);
        if s_conjs.is_empty() || s_conjs.iter().any(formula_has_free_vars) {
            continue;
        }
        let mut common = Vec::new();
        let mut local = Vec::new();
        for c in s_conjs {
            let in_all = assumed_only_closed
                .iter()
                .all(|ac| ac.iter().any(|x| formula_alpha_eq(x, &c, &[])));
            if in_all {
                common.push(c);
            } else {
                local.push(c);
            }
        }
        if common.is_empty() {
            continue;
        }
        let better = match &best_stutter {
            None => true,
            Some((_, prev_common, _)) => common.len() > prev_common.len(),
        };
        if better {
            best_stutter = Some((idx, common, local));
        }
    }

    let (stutter_idx, common, local) = best_stutter?;
    if local.is_empty() {
        // Every conjunct of the shared arm `s` is already implied by every
        // `assumed_only` arm, so `assumed => target` is tautologically true.
        return Some(Formula::truth());
    }

    let mut reduced_arms = Vec::new();
    reduced_arms.push(Formula::and_all(local.clone()));

    for (idx, s) in shared.iter().enumerate() {
        if idx == stutter_idx {
            continue;
        }
        let s_closed = arm_closed_conjuncts(s);
        let implies_local = local
            .iter()
            .all(|l| s_closed.iter().any(|c| formula_alpha_eq(c, l, &[])));
        if implies_local {
            // `s => local`, so `local` already covers every transition matching `s`.
            continue;
        }
        reduced_arms.push(strip_closed_conjuncts(s, &common));
    }

    for b in &target_only {
        reduced_arms.push(strip_closed_conjuncts(b, &common));
    }

    Some(Formula::or_all(reduced_arms).always())
}

fn arm_closed_conjuncts(arm: &Formula) -> Vec<Formula> {
    fn visit(f: &Formula, bound: &mut Vec<Variable>, out: &mut Vec<Formula>) {
        match f.kind() {
            FormulaKind::And(fs) => {
                for sub in fs {
                    visit(sub, bound, out);
                }
            }
            FormulaKind::Quantified(Quantifier::Some, decls, body) => {
                let saved = bound.len();
                for d in decls {
                    bound.push(d.var.clone());
                }
                visit(body, bound, out);
                bound.truncate(saved);
            }
            FormulaKind::Constant(true) => {}
            _ => {
                if !formula_uses_any_var(f, bound) {
                    out.push(f.clone());
                }
            }
        }
    }
    let mut out = Vec::new();
    let mut bound = Vec::new();
    visit(arm, &mut bound, &mut out);
    out
}

fn strip_closed_conjuncts(arm: &Formula, to_strip: &[Formula]) -> Formula {
    fn visit(f: &Formula, bound: &mut Vec<Variable>, to_strip: &[Formula]) -> Formula {
        match f.kind() {
            FormulaKind::And(fs) => {
                let kept: Vec<Formula> = fs
                    .iter()
                    .map(|sub| visit(sub, bound, to_strip))
                    .filter(|g| !matches!(g.kind(), FormulaKind::Constant(true)))
                    .collect();
                if kept.is_empty() {
                    Formula::truth()
                } else {
                    Formula::and_all(kept)
                }
            }
            FormulaKind::Quantified(Quantifier::Some, decls, body) => {
                let saved = bound.len();
                for d in decls {
                    bound.push(d.var.clone());
                }
                let new_body = visit(body, bound, to_strip);
                bound.truncate(saved);
                Formula::quantified(Quantifier::Some, decls.clone(), &new_body)
            }
            _ => {
                if !formula_uses_any_var(f, bound)
                    && to_strip.iter().any(|s| formula_alpha_eq(f, s, &[]))
                {
                    Formula::truth()
                } else {
                    f.clone()
                }
            }
        }
    }
    let mut bound = Vec::new();
    visit(arm, &mut bound, to_strip)
}

fn formula_has_free_vars(f: &Formula) -> bool {
    fn visit_f(f: &Formula, bound: &mut Vec<Variable>) -> bool {
        match f.kind() {
            FormulaKind::Constant(_) => false,
            FormulaKind::Subset(a, b) | FormulaKind::Equal(a, b) => {
                visit_e(a, bound) || visit_e(b, bound)
            }
            FormulaKind::Multiplicity(_, e) => visit_e(e, bound),
            FormulaKind::Not(a) | FormulaKind::Temporal(_, a) => visit_f(a, bound),
            FormulaKind::And(fs) | FormulaKind::Or(fs) => fs.iter().any(|g| visit_f(g, bound)),
            FormulaKind::Implies(a, b)
            | FormulaKind::Iff(a, b)
            | FormulaKind::TemporalBinary(_, a, b) => visit_f(a, bound) || visit_f(b, bound),
            FormulaKind::Quantified(_, decls, body) => {
                let saved = bound.len();
                for d in decls {
                    if visit_e(&d.expr, bound) {
                        bound.truncate(saved);
                        return true;
                    }
                    bound.push(d.var.clone());
                }
                let res = visit_f(body, bound);
                bound.truncate(saved);
                res
            }
            FormulaKind::IntCompare(_, a, b) => visit_i(a, bound) || visit_i(b, bound),
        }
    }
    fn visit_e(e: &Expr, bound: &mut Vec<Variable>) -> bool {
        match e.kind() {
            ExprKind::Relation(_) | ExprKind::None | ExprKind::Univ | ExprKind::Iden => false,
            ExprKind::Variable(v) => !bound.contains(v),
            ExprKind::Unary(_, a) | ExprKind::Prime(a) => visit_e(a, bound),
            ExprKind::Binary(_, a, b) => visit_e(a, bound) || visit_e(b, bound),
            ExprKind::Comprehension(decls, body) => {
                let saved = bound.len();
                for d in decls {
                    if visit_e(&d.expr, bound) {
                        bound.truncate(saved);
                        return true;
                    }
                    bound.push(d.var.clone());
                }
                let res = visit_f(body, bound);
                bound.truncate(saved);
                res
            }
            ExprKind::IfThenElse(c, a, b) => {
                visit_f(c, bound) || visit_e(a, bound) || visit_e(b, bound)
            }
            ExprKind::IntToSet(i) => visit_i(i, bound),
        }
    }
    fn visit_i(i: &IntExpr, bound: &mut Vec<Variable>) -> bool {
        match i.kind() {
            IntExprKind::Constant(_) => false,
            IntExprKind::Count(e) | IntExprKind::Sum(e) => visit_e(e, bound),
            IntExprKind::Binary(_, a, b) => visit_i(a, bound) || visit_i(b, bound),
            IntExprKind::Negate(a) => visit_i(a, bound),
            IntExprKind::IfThenElse(c, a, b) => {
                visit_f(c, bound) || visit_i(a, bound) || visit_i(b, bound)
            }
            IntExprKind::SumOver(decls, body) => {
                let saved = bound.len();
                for d in decls {
                    if visit_e(&d.expr, bound) {
                        bound.truncate(saved);
                        return true;
                    }
                    bound.push(d.var.clone());
                }
                let res = visit_i(body, bound);
                bound.truncate(saved);
                res
            }
        }
    }
    visit_f(f, &mut Vec::new())
}

fn formula_uses_any_var(f: &Formula, vars: &[Variable]) -> bool {
    if vars.is_empty() {
        return false;
    }
    fn visit_f(f: &Formula, vars: &[Variable]) -> bool {
        match f.kind() {
            FormulaKind::Constant(_) => false,
            FormulaKind::Subset(a, b) | FormulaKind::Equal(a, b) => {
                visit_e(a, vars) || visit_e(b, vars)
            }
            FormulaKind::Multiplicity(_, e) => visit_e(e, vars),
            FormulaKind::Not(a) | FormulaKind::Temporal(_, a) => visit_f(a, vars),
            FormulaKind::And(fs) | FormulaKind::Or(fs) => fs.iter().any(|g| visit_f(g, vars)),
            FormulaKind::Implies(a, b)
            | FormulaKind::Iff(a, b)
            | FormulaKind::TemporalBinary(_, a, b) => visit_f(a, vars) || visit_f(b, vars),
            FormulaKind::Quantified(_, decls, body) => {
                decls.iter().any(|d| visit_e(&d.expr, vars)) || visit_f(body, vars)
            }
            FormulaKind::IntCompare(_, a, b) => visit_i(a, vars) || visit_i(b, vars),
        }
    }
    fn visit_e(e: &Expr, vars: &[Variable]) -> bool {
        match e.kind() {
            ExprKind::Relation(_) | ExprKind::None | ExprKind::Univ | ExprKind::Iden => false,
            ExprKind::Variable(v) => vars.contains(v),
            ExprKind::Unary(_, a) | ExprKind::Prime(a) => visit_e(a, vars),
            ExprKind::Binary(_, a, b) => visit_e(a, vars) || visit_e(b, vars),
            ExprKind::Comprehension(decls, body) => {
                decls.iter().any(|d| visit_e(&d.expr, vars)) || visit_f(body, vars)
            }
            ExprKind::IfThenElse(c, a, b) => {
                visit_f(c, vars) || visit_e(a, vars) || visit_e(b, vars)
            }
            ExprKind::IntToSet(i) => visit_i(i, vars),
        }
    }
    fn visit_i(i: &IntExpr, vars: &[Variable]) -> bool {
        match i.kind() {
            IntExprKind::Constant(_) => false,
            IntExprKind::Count(e) | IntExprKind::Sum(e) => visit_e(e, vars),
            IntExprKind::Binary(_, a, b) => visit_i(a, vars) || visit_i(b, vars),
            IntExprKind::Negate(a) => visit_i(a, vars),
            IntExprKind::IfThenElse(c, a, b) => {
                visit_f(c, vars) || visit_i(a, vars) || visit_i(b, vars)
            }
            IntExprKind::SumOver(decls, body) => {
                decls.iter().any(|d| visit_e(&d.expr, vars)) || visit_i(body, vars)
            }
        }
    }
    visit_f(f, vars)
}

fn formula_alpha_eq(a: &Formula, b: &Formula, env: &[(Variable, Variable)]) -> bool {
    match (a.kind(), b.kind()) {
        (FormulaKind::Constant(x), FormulaKind::Constant(y)) => x == y,
        (FormulaKind::Subset(a1, a2), FormulaKind::Subset(b1, b2))
        | (FormulaKind::Equal(a1, a2), FormulaKind::Equal(b1, b2)) => {
            expr_alpha_eq(a1, b1, env) && expr_alpha_eq(a2, b2, env)
        }
        (FormulaKind::Multiplicity(m1, e1), FormulaKind::Multiplicity(m2, e2)) => {
            m1 == m2 && expr_alpha_eq(e1, e2, env)
        }
        (FormulaKind::Not(f1), FormulaKind::Not(f2)) => formula_alpha_eq(f1, f2, env),
        (FormulaKind::And(fs1), FormulaKind::And(fs2))
        | (FormulaKind::Or(fs1), FormulaKind::Or(fs2)) => {
            fs1.len() == fs2.len()
                && fs1
                    .iter()
                    .zip(fs2.iter())
                    .all(|(x, y)| formula_alpha_eq(x, y, env))
        }
        (FormulaKind::Implies(a1, a2), FormulaKind::Implies(b1, b2))
        | (FormulaKind::Iff(a1, a2), FormulaKind::Iff(b1, b2)) => {
            formula_alpha_eq(a1, b1, env) && formula_alpha_eq(a2, b2, env)
        }
        (FormulaKind::Quantified(q1, d1, b1), FormulaKind::Quantified(q2, d2, b2)) => {
            if q1 != q2 || d1.len() != d2.len() {
                return false;
            }
            let mut next_env = env.to_vec();
            for (x, y) in d1.iter().zip(d2.iter()) {
                if x.mult != y.mult || !expr_alpha_eq(&x.expr, &y.expr, &next_env) {
                    return false;
                }
                next_env.push((x.var.clone(), y.var.clone()));
            }
            formula_alpha_eq(b1, b2, &next_env)
        }
        (FormulaKind::Temporal(op1, f1), FormulaKind::Temporal(op2, f2)) => {
            op1 == op2 && formula_alpha_eq(f1, f2, env)
        }
        (FormulaKind::TemporalBinary(op1, a1, a2), FormulaKind::TemporalBinary(op2, b1, b2)) => {
            op1 == op2 && formula_alpha_eq(a1, b1, env) && formula_alpha_eq(a2, b2, env)
        }
        (FormulaKind::IntCompare(op1, a1, a2), FormulaKind::IntCompare(op2, b1, b2)) => {
            op1 == op2 && int_alpha_eq(a1, b1, env) && int_alpha_eq(a2, b2, env)
        }
        _ => false,
    }
}

fn expr_alpha_eq(a: &Expr, b: &Expr, env: &[(Variable, Variable)]) -> bool {
    match (a.kind(), b.kind()) {
        (ExprKind::Relation(r1), ExprKind::Relation(r2)) => r1 == r2,
        (ExprKind::Variable(v1), ExprKind::Variable(v2)) => {
            for (x, y) in env.iter().rev() {
                if x == v1 || y == v2 {
                    return x == v1 && y == v2;
                }
            }
            v1 == v2
        }
        (ExprKind::None, ExprKind::None)
        | (ExprKind::Univ, ExprKind::Univ)
        | (ExprKind::Iden, ExprKind::Iden) => true,
        (ExprKind::Unary(op1, e1), ExprKind::Unary(op2, e2)) => {
            op1 == op2 && expr_alpha_eq(e1, e2, env)
        }
        (ExprKind::Binary(op1, a1, a2), ExprKind::Binary(op2, b1, b2)) => {
            op1 == op2 && expr_alpha_eq(a1, b1, env) && expr_alpha_eq(a2, b2, env)
        }
        (ExprKind::Prime(e1), ExprKind::Prime(e2)) => expr_alpha_eq(e1, e2, env),
        (ExprKind::Comprehension(d1, b1), ExprKind::Comprehension(d2, b2)) => {
            if d1.len() != d2.len() {
                return false;
            }
            let mut next_env = env.to_vec();
            for (x, y) in d1.iter().zip(d2.iter()) {
                if x.mult != y.mult || !expr_alpha_eq(&x.expr, &y.expr, &next_env) {
                    return false;
                }
                next_env.push((x.var.clone(), y.var.clone()));
            }
            formula_alpha_eq(b1, b2, &next_env)
        }
        (ExprKind::IfThenElse(c1, t1, e1), ExprKind::IfThenElse(c2, t2, e2)) => {
            formula_alpha_eq(c1, c2, env)
                && expr_alpha_eq(t1, t2, env)
                && expr_alpha_eq(e1, e2, env)
        }
        (ExprKind::IntToSet(i1), ExprKind::IntToSet(i2)) => int_alpha_eq(i1, i2, env),
        _ => false,
    }
}

fn int_alpha_eq(a: &IntExpr, b: &IntExpr, env: &[(Variable, Variable)]) -> bool {
    match (a.kind(), b.kind()) {
        (IntExprKind::Constant(x), IntExprKind::Constant(y)) => x == y,
        (IntExprKind::Count(e1), IntExprKind::Count(e2))
        | (IntExprKind::Sum(e1), IntExprKind::Sum(e2)) => expr_alpha_eq(e1, e2, env),
        (IntExprKind::Binary(op1, a1, a2), IntExprKind::Binary(op2, b1, b2)) => {
            op1 == op2 && int_alpha_eq(a1, b1, env) && int_alpha_eq(a2, b2, env)
        }
        (IntExprKind::Negate(i1), IntExprKind::Negate(i2)) => int_alpha_eq(i1, i2, env),
        (IntExprKind::IfThenElse(c1, t1, e1), IntExprKind::IfThenElse(c2, t2, e2)) => {
            formula_alpha_eq(c1, c2, env) && int_alpha_eq(t1, t2, env) && int_alpha_eq(e1, e2, env)
        }
        (IntExprKind::SumOver(d1, b1), IntExprKind::SumOver(d2, b2)) => {
            if d1.len() != d2.len() {
                return false;
            }
            let mut next_env = env.to_vec();
            for (x, y) in d1.iter().zip(d2.iter()) {
                if x.mult != y.mult || !expr_alpha_eq(&x.expr, &y.expr, &next_env) {
                    return false;
                }
                next_env.push((x.var.clone(), y.var.clone()));
            }
            int_alpha_eq(b1, b2, &next_env)
        }
        _ => false,
    }
}
