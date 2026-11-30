//! Comparing two versions of a design (REQUIREMENTS.md section 8): given
//! `old` and `new` models sharing the same signatures and fields, find a
//! minimal shrunk instance or trace allowed by one and forbidden by the
//! other, or confirm they agree up to the chosen scope.

use crate::model::{Model, model_error};
use crate::report::{RESULT_VERSION, Report};
use crate::solve::{Options, Verdict};
use elinvar_logic::{
    Decl, Error, Expr, ExprKind, Formula, FormulaKind, IntExpr, IntExprKind, Relation,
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

fn diff_story(r: &DiffReport) -> String {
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
        let _ = writeln!(
            out,
            "  both designs allow the same cases up to the searched scope."
        );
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
        r.story = diff_story(&r);
        return r;
    }
    let old_map = relation_map(old);
    let new_map = relation_map(new);
    let new_in_old = rebind_formula(&new.all_facts(), &old_map);
    let old_in_new = rebind_formula(&old.all_facts(), &new_map);

    let rep_old = old
        .check(&new_in_old)
        .named("OnlyInOld")
        .scope(scope)
        .bitwidth(bitwidth)
        .options(*options)
        .report();
    let rep_new = new
        .check(&old_in_new)
        .named("OnlyInNew")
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
        r.story = diff_story(&r);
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
    r.story = diff_story(&r);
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
        r.story = diff_story(&r);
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
        r.story = diff_story(&r);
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
        let _ = writeln!(
            story,
            "  both functions return the same tuples up to the searched scope."
        );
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
