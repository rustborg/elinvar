//! Cone of influence reduction for `check` commands (N15).
//!
//! When a model has many tables or components and a `check` promise only
//! touches a subset of them, relations and transition arms that cannot affect
//! what the promise reads are dropped before translating to SAT. Soundness is
//! preserved strictly:
//! - `Holds` is returned only after verifying that the dropped component admits
//!   a 1-state stuttering witness (so `full_facts` is satisfiable, never
//!   silently hiding `Vacuous`).
//! - `Counterexample` is merged with a 1-state stuttering witness of the
//!   dropped component and refereed by `elinvar-logic` against the full
//!   model's facts and negated assertion (AGENTS.md law 13).
//! - Any edge case (such as `univ`/`iden` or a non-stuttering dropped
//!   component) falls back transparently to solving the full model.

use std::collections::{BTreeMap, BTreeSet};

use elinvar_logic::{
    BinaryOp, Bounds, Expr, ExprKind, Formula, FormulaKind, Instance, IntExpr, IntExprKind,
    Quantifier, Relation, TemporalOp, Trace, TupleSet, Universe, evaluate, evaluate_trace,
};

use crate::solve::{Options, Outcome, Verdict, check_with_solver, run_with_solver};

fn rel_idx(all_rels: &[Relation], r: &Relation) -> Option<usize> {
    all_rels.iter().position(|x| x == r)
}

/// A sound cone-of-influence partition of a model into kept (`coi_*`) and
/// dropped (`dropped_*`) components (N15, W25).
pub(crate) struct CoiPartition {
    pub(crate) all_rels: Vec<Relation>,
    pub(crate) coi_var_rels: BTreeSet<usize>,
    pub(crate) dropped_var_rels: BTreeSet<usize>,
    pub(crate) fixed_const_rels: BTreeSet<usize>,
    int_rel_idx: Option<usize>,
    pub(crate) coi_bounds: Bounds,
    pub(crate) coi_facts: Formula,
    pub(crate) dropped_bounds: Bounds,
    pub(crate) dropped_facts: Formula,
    /// Dropped non-transition conjuncts `(formula, rel_indices, uses_int)` used
    /// to split `dropped_var_rels` into independent connected components (W25).
    dropped_items: Vec<(Formula, BTreeSet<usize>, bool)>,
}

/// Computes a cone-of-influence partition of `(full_bounds, full_facts)` with
/// respect to `seed` (typically the assertion or induction formula).
/// Returns `None` when no variable relations can be dropped or when `univ`/`iden`
/// or shared non-constant atoms prevent sound splitting.
pub(crate) fn partition_coi(
    full_bounds: &Bounds,
    full_facts: &Formula,
    seed: &Formula,
) -> Option<CoiPartition> {
    let all_rels: Vec<Relation> = full_bounds.relations().cloned().collect();
    // Skip tiny models where COI overhead is not worthwhile.
    if all_rels.len() < 4 {
        return None;
    }

    let mut has_univ_or_iden = false;
    let mut seed_rels = BTreeSet::new();
    let mut seed_uses_int = false;
    collect_formula_rels(
        seed,
        &all_rels,
        &mut seed_rels,
        &mut has_univ_or_iden,
        &mut seed_uses_int,
    );
    if has_univ_or_iden || seed_rels.is_empty() {
        return None;
    }

    let mut raw_conjuncts = Vec::new();
    split_and(full_facts, &mut raw_conjuncts);

    enum FactItem {
        /// `always (arm_1 or arm_2 or ...)` where at least one arm is a pure stutter step.
        Transition(Vec<Formula>),
        /// Any other conjunct (invariant, typing, uniqueness, initial state, etc.).
        Other {
            formula: Formula,
            rels: BTreeSet<usize>,
            uses_int: bool,
        },
    }

    let mut items = Vec::with_capacity(raw_conjuncts.len());
    for c in raw_conjuncts {
        let mut c_rels = BTreeSet::new();
        let mut c_int = false;
        collect_formula_rels(
            &c,
            &all_rels,
            &mut c_rels,
            &mut has_univ_or_iden,
            &mut c_int,
        );
        if has_univ_or_iden {
            return None;
        }
        if let Some(arms) = extract_stutter_transition(&c, &all_rels) {
            items.push(FactItem::Transition(arms));
        } else {
            items.push(FactItem::Other {
                formula: c,
                rels: c_rels,
                uses_int: c_int,
            });
        }
    }

    struct ArmInfo {
        written: BTreeSet<usize>,
        read: BTreeSet<usize>,
        uses_int: bool,
        is_stutter: bool,
    }

    let mut trans_info: Vec<Vec<ArmInfo>> = Vec::new();
    for item in &items {
        if let FactItem::Transition(arms) = item {
            let info = arms
                .iter()
                .map(|arm| {
                    let is_stutter = is_pure_stutter_arm(arm, &all_rels);
                    let (written, read, uses_int) = arm_written_and_read(arm, &all_rels);
                    ArmInfo {
                        written,
                        read,
                        uses_int,
                        is_stutter,
                    }
                })
                .collect();
            trans_info.push(info);
        }
    }

    // Exact static relations (`lower == upper`, such as `Int`, `SqlTrue`,
    // `SqlFalse`, `SqlBool`, `time_ord`) have zero solver variables and can
    // never couple otherwise independent tables (B23).
    let fixed_const_rels: BTreeSet<usize> = all_rels
        .iter()
        .enumerate()
        .filter(|(_, r)| {
            !r.is_changing()
                && full_bounds.lower(r).is_some()
                && full_bounds.lower(r) == full_bounds.upper(r)
        })
        .map(|(i, _)| i)
        .collect();
    let int_rel_idx = all_rels.iter().position(|r| r.name() == "Int");

    let mut coi_var_rels: BTreeSet<usize> = seed_rels
        .iter()
        .copied()
        .filter(|r| !fixed_const_rels.contains(r))
        .collect();
    let mut coi_all_rels: BTreeSet<usize> = seed_rels;
    let mut coi_uses_int = seed_uses_int;

    loop {
        let prev_len = coi_var_rels.len();
        let prev_all = coi_all_rels.len();
        let prev_int = coi_uses_int;
        let mut t_idx = 0usize;
        for item in &items {
            match item {
                FactItem::Other { rels, uses_int, .. } => {
                    if rels.iter().any(|r| coi_var_rels.contains(r)) {
                        for &r in rels {
                            coi_all_rels.insert(r);
                            if !fixed_const_rels.contains(&r) {
                                coi_var_rels.insert(r);
                            }
                        }
                        coi_uses_int |= *uses_int;
                    }
                }
                FactItem::Transition(_) => {
                    for info in &trans_info[t_idx] {
                        if info.written.iter().any(|r| coi_var_rels.contains(r)) {
                            for &r in info.written.iter().chain(info.read.iter()) {
                                coi_all_rels.insert(r);
                                if !fixed_const_rels.contains(&r) {
                                    coi_var_rels.insert(r);
                                }
                            }
                            coi_uses_int |= info.uses_int;
                        }
                    }
                    t_idx += 1;
                }
            }
        }
        if coi_var_rels.len() == prev_len
            && coi_all_rels.len() == prev_all
            && coi_uses_int == prev_int
        {
            break;
        }
    }

    let dropped_var_rels: BTreeSet<usize> = (0..all_rels.len())
        .filter(|i| !coi_var_rels.contains(i) && !fixed_const_rels.contains(i))
        .collect();
    if dropped_var_rels.is_empty() {
        return None;
    }

    // Verify that kept and dropped variable relations do not share any
    // non-constant atoms in their upper bounds.
    let mut const_atoms: BTreeSet<u64> = full_bounds
        .universe()
        .int_atoms()
        .map(|(idx, _)| idx as u64)
        .collect();
    let full_n = full_bounds.universe().size() as u64;
    for &ri in &fixed_const_rels {
        let rel = &all_rels[ri];
        if let Some(up) = full_bounds.upper(rel) {
            let arity = rel.arity();
            for mut idx in up.indices() {
                for _ in 0..arity {
                    const_atoms.insert(idx % full_n);
                    idx /= full_n;
                }
            }
        }
    }
    let coi_atoms = upper_atoms_for(full_bounds, &all_rels, &coi_var_rels, &const_atoms);
    let dropped_atoms = upper_atoms_for(full_bounds, &all_rels, &dropped_var_rels, &const_atoms);
    if !coi_atoms.is_disjoint(&dropped_atoms) {
        return None;
    }

    let mut coi_conjuncts = Vec::new();
    let mut dropped_conjuncts = Vec::new();
    let mut dropped_items = Vec::new();
    let mut dropped_all_rels: BTreeSet<usize> = dropped_var_rels.clone();
    let mut dropped_uses_int = false;
    let mut t_idx = 0usize;
    for item in &items {
        match item {
            FactItem::Other {
                formula,
                rels,
                uses_int,
            } => {
                let is_const_only = rels.iter().all(|r| fixed_const_rels.contains(r));
                if is_const_only || rels.iter().any(|r| coi_var_rels.contains(r)) {
                    coi_conjuncts.push(formula.clone());
                    coi_all_rels.extend(rels.iter().copied());
                    coi_uses_int |= *uses_int;
                } else {
                    dropped_conjuncts.push(formula.clone());
                    dropped_items.push((formula.clone(), rels.clone(), *uses_int));
                    dropped_all_rels.extend(rels.iter().copied());
                    dropped_uses_int |= *uses_int;
                }
            }
            FactItem::Transition(arms) => {
                let mut coi_arms = Vec::new();
                let mut drop_stutter = Vec::new();
                let mut drop_stutter_rels = BTreeSet::new();
                let mut drop_stutter_int = false;
                for (arm, info) in arms.iter().zip(&trans_info[t_idx]) {
                    if info.is_stutter {
                        let c_arm = strip_frames_outside(arm, &all_rels, &coi_var_rels);
                        let d_arm = strip_frames_outside(arm, &all_rels, &dropped_var_rels);
                        let mut dummy = false;
                        collect_formula_rels(
                            &c_arm,
                            &all_rels,
                            &mut coi_all_rels,
                            &mut dummy,
                            &mut coi_uses_int,
                        );
                        collect_formula_rels(
                            &d_arm,
                            &all_rels,
                            &mut drop_stutter_rels,
                            &mut dummy,
                            &mut drop_stutter_int,
                        );
                        dropped_all_rels.extend(drop_stutter_rels.iter().copied());
                        dropped_uses_int |= drop_stutter_int;
                        coi_arms.push(c_arm);
                        drop_stutter.push(d_arm);
                    } else if info.written.iter().any(|r| coi_var_rels.contains(r)) {
                        let c_arm = strip_frames_outside(arm, &all_rels, &coi_var_rels);
                        let mut dummy = false;
                        collect_formula_rels(
                            &c_arm,
                            &all_rels,
                            &mut coi_all_rels,
                            &mut dummy,
                            &mut coi_uses_int,
                        );
                        coi_arms.push(c_arm);
                    }
                }
                if !coi_arms.is_empty() {
                    coi_conjuncts.push(Formula::or_all(coi_arms).always());
                }
                if !drop_stutter.is_empty() {
                    dropped_conjuncts.push(Formula::or_all(drop_stutter).always());
                }
                t_idx += 1;
            }
        }
    }

    if coi_uses_int && let Some(ir) = int_rel_idx {
        coi_all_rels.insert(ir);
    }
    if dropped_uses_int && let Some(ir) = int_rel_idx {
        dropped_all_rels.insert(ir);
    }

    let coi_bounds = project_bounds(full_bounds, &all_rels, &coi_all_rels, coi_uses_int)?;
    let dropped_bounds =
        project_bounds(full_bounds, &all_rels, &dropped_all_rels, dropped_uses_int)?;

    Some(CoiPartition {
        all_rels,
        coi_var_rels,
        dropped_var_rels,
        fixed_const_rels,
        int_rel_idx,
        coi_bounds,
        coi_facts: Formula::and_all(coi_conjuncts),
        dropped_bounds,
        dropped_facts: Formula::and_all(dropped_conjuncts),
        dropped_items,
    })
}

/// Builds the trivial lower-bound 1-state instance on `bounds` (every relation
/// set to its lower bound: exact for constants, empty for variable tables).
fn lower_bound_instance(bounds: &Bounds) -> Option<Instance> {
    let mut inst = Instance::new(bounds.universe());
    for rel in bounds.relations() {
        let lo = bounds.lower(rel)?.clone();
        inst.set(rel, lo).ok()?;
    }
    Some(inst)
}

type DroppedWitness = (Option<Instance>, Option<Trace>);

impl CoiPartition {
    /// Finds a 1-state stuttering witness for `self.dropped_facts` on
    /// `self.dropped_bounds` (confirming the dropped component is non-vacuous
    /// and providing concrete values for merging counterexamples).
    ///
    /// Fast paths (W25):
    /// 1. Evaluates the trivial lower-bound instance directly via `elinvar-logic`
    ///    (zero SAT calls, ~0.01 ms when dropped tables admit empty rows).
    /// 2. Splits `dropped_var_rels` into connected components so independent
    ///    dropped tables resolve without SAT while any non-trivial component
    ///    (such as `SqlDateFn`) solves in isolation.
    /// 3. Falls back to `run_with_solver` on `self.dropped_bounds`.
    pub(crate) fn find_dropped_stutter_witness<S, F>(
        &self,
        full_bounds: &Bounds,
        opts: &Options,
        make_solver: &mut F,
    ) -> Result<Option<DroppedWitness>, Vec<elinvar_logic::Error>>
    where
        S: crate::sat::Solver + 'static,
        F: FnMut() -> S,
    {
        // Fast path 1: trivial lower-bound instance refereed by `elinvar-logic`.
        if let Some(lo_inst) = lower_bound_instance(&self.dropped_bounds) {
            let tr = Trace::of_instance(&lo_inst);
            if evaluate_trace(&tr, &self.dropped_facts) == Ok(true) {
                return Ok(Some((Some(lo_inst), Some(tr))));
            }
        }

        // Fast path 2: split `dropped_var_rels` into connected components via
        // `dropped_items` and solve each tiny component independently.
        let mut parent: BTreeMap<usize, usize> =
            self.dropped_var_rels.iter().map(|&r| (r, r)).collect();
        fn uf_find(p: &mut BTreeMap<usize, usize>, mut x: usize) -> usize {
            while let Some(&px) = p.get(&x) {
                if px == x {
                    break;
                }
                x = px;
            }
            x
        }
        for (_, rels, _) in &self.dropped_items {
            let mut first: Option<usize> = None;
            for &r in rels {
                if !self.dropped_var_rels.contains(&r) {
                    continue;
                }
                if let Some(f) = first {
                    let rf = uf_find(&mut parent, f);
                    let rr = uf_find(&mut parent, r);
                    if rf != rr {
                        let (lo, hi) = if rf < rr { (rf, rr) } else { (rr, rf) };
                        parent.insert(hi, lo);
                    }
                } else {
                    first = Some(r);
                }
            }
        }
        let mut comps: BTreeMap<usize, BTreeSet<usize>> = BTreeMap::new();
        for &r in &self.dropped_var_rels {
            let root = uf_find(&mut parent, r);
            comps.entry(root).or_default().insert(r);
        }

        if comps.len() >= 2 {
            let drop_u = self.dropped_bounds.universe();
            let drop_n = drop_u.size() as u64;
            let mut merged = lower_bound_instance(&self.dropped_bounds);
            let mut all_ok = merged.is_some();

            if all_ok {
                let mut drop_opts = *opts;
                drop_opts.steps = 1;
                for comp_vars in comps.values() {
                    let mut comp_all_rels: BTreeSet<usize> = comp_vars.clone();
                    let mut comp_conjuncts = Vec::new();
                    let mut comp_uses_int = false;
                    for (f, rels, uses_int) in &self.dropped_items {
                        if rels.iter().any(|r| comp_vars.contains(r)) {
                            comp_conjuncts.push(f.clone());
                            comp_all_rels.extend(rels.iter().copied());
                            comp_uses_int |= *uses_int;
                        }
                    }
                    if comp_uses_int && let Some(ir) = self.int_rel_idx {
                        comp_all_rels.insert(ir);
                    }
                    let Some(comp_bounds) =
                        project_bounds(full_bounds, &self.all_rels, &comp_all_rels, comp_uses_int)
                    else {
                        all_ok = false;
                        break;
                    };
                    let comp_facts = Formula::and_all(comp_conjuncts);
                    let comp_inst = if let Some(lo_i) = lower_bound_instance(&comp_bounds)
                        && evaluate_trace(&Trace::of_instance(&lo_i), &comp_facts) == Ok(true)
                    {
                        Some(lo_i)
                    } else {
                        let out = run_with_solver(
                            &comp_bounds,
                            &comp_facts,
                            &drop_opts,
                            &mut *make_solver,
                        )?;
                        if out.verdict == Verdict::Found {
                            out.instance.or_else(|| {
                                out.trace.as_ref().map(|tr| {
                                    let mut inst = tr.fixed().clone();
                                    if let Some(st) = tr.states().first() {
                                        for r in comp_bounds.relations() {
                                            if r.is_changing()
                                                && let Some(ts) = st.get(r)
                                            {
                                                let _ = inst.set(r, ts.clone());
                                            }
                                        }
                                    }
                                    inst
                                })
                            })
                        } else {
                            None
                        }
                    };
                    let Some(ci) = comp_inst else {
                        all_ok = false;
                        break;
                    };
                    let comp_u = ci.universe();
                    let comp_n = comp_u.size() as u64;
                    let amap = atom_name_map(comp_u, drop_u);
                    if let Some(m) = merged.as_mut() {
                        for &ri in comp_vars {
                            let rel = &self.all_rels[ri];
                            if let Some(src) = ci.get(rel)
                                && let Some(ts) = map_tupleset(src, comp_n, drop_u, drop_n, &amap)
                            {
                                let _ = m.set(rel, ts);
                            }
                        }
                    }
                }
            }

            if all_ok && let Some(m) = merged {
                let tr = Trace::of_instance(&m);
                if evaluate_trace(&tr, &self.dropped_facts) == Ok(true) {
                    return Ok(Some((Some(m), Some(tr))));
                }
            }
        }

        // Fallback: solve the full dropped component in 1 step.
        let mut drop_opts = *opts;
        drop_opts.steps = 1;
        let drop_out = run_with_solver(
            &self.dropped_bounds,
            &self.dropped_facts,
            &drop_opts,
            make_solver,
        )?;
        if drop_out.verdict == Verdict::Found {
            Ok(Some((drop_out.instance, drop_out.trace)))
        } else {
            Ok(None)
        }
    }

    /// Projects named rules onto `self.coi_var_rels` for `explain_holds` (W25).
    pub(crate) fn project_named_rules(
        &self,
        rules: &[(String, Formula)],
    ) -> Vec<(String, Formula)> {
        let mut out = Vec::new();
        for (name, f) in rules {
            let mut conjs = Vec::new();
            split_and(f, &mut conjs);
            let mut kept = Vec::new();
            for c in conjs {
                if let Some(arms) = extract_stutter_transition(&c, &self.all_rels) {
                    let mut coi_arms = Vec::new();
                    for arm in arms {
                        if let Some(a) = self.strip_arm_to_coi(&arm) {
                            coi_arms.push(a);
                        }
                    }
                    if !coi_arms.is_empty() {
                        kept.push(Formula::or_all(coi_arms).always());
                    }
                } else {
                    let mut rels = BTreeSet::new();
                    let mut dummy_u = false;
                    let mut dummy_i = false;
                    collect_formula_rels(&c, &self.all_rels, &mut rels, &mut dummy_u, &mut dummy_i);
                    let is_const_only = rels.iter().all(|r| self.fixed_const_rels.contains(r));
                    if is_const_only || rels.iter().any(|r| self.coi_var_rels.contains(r)) {
                        kept.push(c);
                    }
                }
            }
            if !kept.is_empty() {
                out.push((name.clone(), Formula::and_all(kept)));
            }
        }
        out
    }

    /// Strips a single transition arm onto `self.coi_var_rels`, returning
    /// `None` if the arm belongs exclusively to dropped tables.
    pub(crate) fn strip_arm_to_coi(&self, arm: &Formula) -> Option<Formula> {
        if is_pure_stutter_arm(arm, &self.all_rels) {
            return Some(strip_frames_outside(
                arm,
                &self.all_rels,
                &self.coi_var_rels,
            ));
        }
        let (written, _, _) = arm_written_and_read(arm, &self.all_rels);
        if written.iter().any(|r| self.coi_var_rels.contains(r)) {
            Some(strip_frames_outside(
                arm,
                &self.all_rels,
                &self.coi_var_rels,
            ))
        } else {
            None
        }
    }
}

/// Attempts to solve a `check` command using cone-of-influence reduction.
/// Returns `Ok(Some(outcome))` when COI reduced the problem and produced a
/// verified answer, or `Ok(None)` when no reduction applied or fallback to
/// the full solve is needed.
pub(crate) fn try_check_coi<S, F>(
    full_bounds: &Bounds,
    full_facts: &Formula,
    assertion: &Formula,
    opts: &Options,
    mut make_solver: F,
) -> Result<Option<Outcome>, Vec<elinvar_logic::Error>>
where
    S: crate::sat::Solver + 'static,
    F: FnMut() -> S,
{
    let Some(part) = partition_coi(full_bounds, full_facts, assertion) else {
        return Ok(None);
    };

    // Solve the reduced `check` problem first.
    let mut reduced = check_with_solver(
        &part.coi_bounds,
        &part.coi_facts,
        assertion,
        opts,
        &mut make_solver,
    )?;
    match reduced.verdict {
        Verdict::Unknown => Ok(Some(reduced)),
        Verdict::Vacuous => {
            // `coi_facts` is a strict relaxation of `full_facts`, so UNSAT here
            // guarantees `full_facts` is UNSAT.
            Ok(Some(reduced))
        }
        Verdict::Holds => {
            // Verify the dropped component has a 1-state stuttering witness so
            // we never mask a vacuous dropped component as `Holds`.
            if part
                .find_dropped_stutter_witness(full_bounds, opts, &mut make_solver)?
                .is_some()
            {
                Ok(Some(reduced))
            } else {
                Ok(None)
            }
        }
        Verdict::Counterexample => {
            let Some((drop_inst_opt, drop_trace_opt)) =
                part.find_dropped_stutter_witness(full_bounds, opts, &mut make_solver)?
            else {
                return Ok(None);
            };
            let ref_formula = full_facts.and(&assertion.not());
            let full_is_temporal = part.all_rels.iter().any(Relation::is_changing)
                || full_facts.is_temporal()
                || assertion.is_temporal();
            if full_is_temporal {
                let coi_trace = match (&reduced.trace, &reduced.instance) {
                    (Some(t), _) => t.clone(),
                    (None, Some(i)) => Trace::of_instance(i),
                    _ => return Ok(None),
                };
                let drop_trace = match (&drop_trace_opt, &drop_inst_opt) {
                    (Some(t), _) => t.clone(),
                    (None, Some(i)) => Trace::of_instance(i),
                    _ => return Ok(None),
                };
                let Some(full_trace) =
                    merge_traces(full_bounds, &part.all_rels, &coi_trace, &drop_trace)
                else {
                    return Ok(None);
                };
                // Law 13: referee the merged counterexample against the FULL model.
                if evaluate_trace(&full_trace, &ref_formula) == Ok(true) {
                    reduced.instance = None;
                    reduced.trace = Some(full_trace);
                    Ok(Some(reduced))
                } else {
                    Ok(None)
                }
            } else {
                let (Some(coi_inst), Some(drop_inst)) = (&reduced.instance, &drop_inst_opt) else {
                    return Ok(None);
                };
                let Some(full_inst) =
                    merge_instances(full_bounds, &part.all_rels, coi_inst, drop_inst)
                else {
                    return Ok(None);
                };
                if evaluate(&full_inst, &ref_formula) == Ok(true) {
                    reduced.instance = Some(full_inst);
                    reduced.trace = None;
                    Ok(Some(reduced))
                } else {
                    Ok(None)
                }
            }
        }
        Verdict::Found | Verdict::None | Verdict::Proved => Ok(None),
    }
}

fn split_and(f: &Formula, out: &mut Vec<Formula>) {
    match f.kind() {
        FormulaKind::And(fs) => {
            for sub in fs {
                split_and(sub, out);
            }
        }
        _ => out.push(f.clone()),
    }
}

fn split_or(f: &Formula, out: &mut Vec<Formula>) {
    match f.kind() {
        FormulaKind::Or(fs) => {
            for sub in fs {
                split_or(sub, out);
            }
        }
        _ => out.push(f.clone()),
    }
}

fn extract_stutter_transition(f: &Formula, all_rels: &[Relation]) -> Option<Vec<Formula>> {
    let FormulaKind::Temporal(TemporalOp::Always, inner) = f.kind() else {
        return None;
    };
    let mut arms = Vec::new();
    split_or(inner, &mut arms);
    if arms.len() >= 2 && arms.iter().any(|a| is_pure_stutter_arm(a, all_rels)) {
        Some(arms)
    } else {
        None
    }
}

fn is_prime_eq_expr(a: &Expr, b: &Expr) -> Option<Relation> {
    fn check(primed: &Expr, plain: &Expr) -> Option<Relation> {
        match (primed.kind(), plain.kind()) {
            (ExprKind::Prime(inner), _) => {
                if expr_struct_eq(inner, plain) {
                    single_relation_in_expr(plain)
                } else {
                    None
                }
            }
            (
                ExprKind::Binary(BinaryOp::Join, v1, r1),
                ExprKind::Binary(BinaryOp::Join, v2, r2),
            ) => {
                if let (
                    ExprKind::Variable(x1),
                    ExprKind::Variable(x2),
                    ExprKind::Prime(inner),
                    ExprKind::Relation(rel),
                ) = (v1.kind(), v2.kind(), r1.kind(), r2.kind())
                    && x1 == x2
                    && matches!(inner.kind(), ExprKind::Relation(r) if r == rel)
                {
                    Some(rel.clone())
                } else {
                    None
                }
            }
            _ => None,
        }
    }
    check(a, b).or_else(|| check(b, a))
}

fn expr_struct_eq(a: &Expr, b: &Expr) -> bool {
    match (a.kind(), b.kind()) {
        (ExprKind::Relation(r1), ExprKind::Relation(r2)) => r1 == r2,
        (ExprKind::Variable(v1), ExprKind::Variable(v2)) => v1 == v2,
        (ExprKind::Binary(op1, l1, r1), ExprKind::Binary(op2, l2, r2)) => {
            op1 == op2 && expr_struct_eq(l1, l2) && expr_struct_eq(r1, r2)
        }
        _ => false,
    }
}

fn single_relation_in_expr(e: &Expr) -> Option<Relation> {
    match e.kind() {
        ExprKind::Relation(r) => Some(r.clone()),
        ExprKind::Binary(BinaryOp::Join, l, r) if matches!(l.kind(), ExprKind::Variable(_)) => {
            if let ExprKind::Relation(rel) = r.kind() {
                Some(rel.clone())
            } else {
                None
            }
        }
        _ => None,
    }
}

/// Returns `Some(framed_relation_indices)` when `f` is a pure frame conjunct
/// asserting only that certain relations stay equal to their pre-state value.
fn frame_relations_of(f: &Formula, all_rels: &[Relation]) -> Option<BTreeSet<usize>> {
    match f.kind() {
        FormulaKind::Constant(true) => Some(BTreeSet::new()),
        FormulaKind::Equal(a, b) => {
            let rel = is_prime_eq_expr(a, b)?;
            let idx = rel_idx(all_rels, &rel)?;
            let mut s = BTreeSet::new();
            s.insert(idx);
            Some(s)
        }
        FormulaKind::And(fs) => {
            let mut s = BTreeSet::new();
            for sub in fs {
                s.extend(frame_relations_of(sub, all_rels)?);
            }
            Some(s)
        }
        FormulaKind::Quantified(Quantifier::All, decls, body) => {
            if decls.len() != 1 || !matches!(decls[0].expr.kind(), ExprKind::Relation(_)) {
                return None;
            }
            let bound = &decls[0].var;
            let mut parts = Vec::new();
            split_and(body, &mut parts);
            let mut s = BTreeSet::new();
            for p in &parts {
                let FormulaKind::Equal(a, b) = p.kind() else {
                    return None;
                };
                let rel = is_prime_eq_expr(a, b)?;
                if !expr_uses_only_var(a, bound) && !expr_uses_only_var(b, bound) {
                    return None;
                }
                s.insert(rel_idx(all_rels, &rel)?);
            }
            if let ExprKind::Relation(dom) = decls[0].expr.kind() {
                s.insert(rel_idx(all_rels, dom)?);
            }
            Some(s)
        }
        _ => None,
    }
}

fn expr_uses_only_var(e: &Expr, var: &elinvar_logic::Variable) -> bool {
    match e.kind() {
        ExprKind::Relation(_) => true,
        ExprKind::Variable(v) => v == var,
        ExprKind::Prime(inner) => expr_uses_only_var(inner, var),
        ExprKind::Binary(BinaryOp::Join, l, r) => {
            expr_uses_only_var(l, var) && expr_uses_only_var(r, var)
        }
        _ => false,
    }
}

fn is_pure_stutter_arm(arm: &Formula, all_rels: &[Relation]) -> bool {
    frame_relations_of(arm, all_rels).is_some()
}

/// Computes `(written, read, uses_int)` for a transition arm, ignoring pure
/// frame conjuncts (`same_U` / `U' = U`).
fn arm_written_and_read(
    arm: &Formula,
    all_rels: &[Relation],
) -> (BTreeSet<usize>, BTreeSet<usize>, bool) {
    let mut written = BTreeSet::new();
    let mut read = BTreeSet::new();
    let mut uses_int = false;
    let mut dummy_univ = false;

    fn visit_arm(
        f: &Formula,
        all_rels: &[Relation],
        written: &mut BTreeSet<usize>,
        read: &mut BTreeSet<usize>,
        uses_int: &mut bool,
        dummy_univ: &mut bool,
    ) {
        if frame_relations_of(f, all_rels).is_some() {
            return;
        }
        match f.kind() {
            FormulaKind::And(fs) => {
                for sub in fs {
                    visit_arm(sub, all_rels, written, read, uses_int, dummy_univ);
                }
            }
            FormulaKind::Quantified(Quantifier::Some, decls, body) => {
                for d in decls {
                    collect_expr_rels(&d.expr, all_rels, read, dummy_univ, uses_int);
                }
                visit_arm(body, all_rels, written, read, uses_int, dummy_univ);
            }
            _ => {
                collect_formula_rels(f, all_rels, read, dummy_univ, uses_int);
                collect_primed_formula_rels(f, all_rels, written);
            }
        }
    }

    visit_arm(
        arm,
        all_rels,
        &mut written,
        &mut read,
        &mut uses_int,
        &mut dummy_univ,
    );
    (written, read, uses_int)
}

/// Strips pure frame conjuncts whose framed relations are completely outside
/// `keep` from a transition arm (recursing through top-level `And` and `Some`).
fn strip_frames_outside(arm: &Formula, all_rels: &[Relation], keep: &BTreeSet<usize>) -> Formula {
    if let Some(frels) = frame_relations_of(arm, all_rels) {
        if frels.iter().all(|r| !keep.contains(r)) {
            return Formula::truth();
        }
        if let FormulaKind::And(fs) = arm.kind() {
            let kept: Vec<Formula> = fs
                .iter()
                .map(|sub| strip_frames_outside(sub, all_rels, keep))
                .filter(|f| !matches!(f.kind(), FormulaKind::Constant(true)))
                .collect();
            return Formula::and_all(kept);
        }
        return arm.clone();
    }
    match arm.kind() {
        FormulaKind::And(fs) => {
            let kept: Vec<Formula> = fs
                .iter()
                .map(|sub| strip_frames_outside(sub, all_rels, keep))
                .filter(|f| !matches!(f.kind(), FormulaKind::Constant(true)))
                .collect();
            Formula::and_all(kept)
        }
        FormulaKind::Quantified(Quantifier::Some, decls, body) => {
            Formula::some(decls.clone(), &strip_frames_outside(body, all_rels, keep))
        }
        _ => arm.clone(),
    }
}

fn collect_primed_formula_rels(f: &Formula, all_rels: &[Relation], out: &mut BTreeSet<usize>) {
    match f.kind() {
        FormulaKind::Constant(_) => {}
        FormulaKind::Subset(a, b) | FormulaKind::Equal(a, b) => {
            collect_primed_expr_rels(a, false, all_rels, out);
            collect_primed_expr_rels(b, false, all_rels, out);
        }
        FormulaKind::Multiplicity(_, e) => collect_primed_expr_rels(e, false, all_rels, out),
        FormulaKind::Not(a) | FormulaKind::Temporal(_, a) => {
            collect_primed_formula_rels(a, all_rels, out);
        }
        FormulaKind::And(fs) | FormulaKind::Or(fs) => {
            for sub in fs {
                collect_primed_formula_rels(sub, all_rels, out);
            }
        }
        FormulaKind::Implies(a, b)
        | FormulaKind::Iff(a, b)
        | FormulaKind::TemporalBinary(_, a, b) => {
            collect_primed_formula_rels(a, all_rels, out);
            collect_primed_formula_rels(b, all_rels, out);
        }
        FormulaKind::Quantified(_, decls, body) => {
            for d in decls {
                collect_primed_expr_rels(&d.expr, false, all_rels, out);
            }
            collect_primed_formula_rels(body, all_rels, out);
        }
        FormulaKind::IntCompare(_, a, b) => {
            collect_primed_int_rels(a, all_rels, out);
            collect_primed_int_rels(b, all_rels, out);
        }
    }
}

fn collect_primed_expr_rels(
    e: &Expr,
    in_prime: bool,
    all_rels: &[Relation],
    out: &mut BTreeSet<usize>,
) {
    match e.kind() {
        ExprKind::Relation(r) => {
            if in_prime && let Some(i) = rel_idx(all_rels, r) {
                out.insert(i);
            }
        }
        ExprKind::Variable(_) | ExprKind::None | ExprKind::Univ | ExprKind::Iden => {}
        ExprKind::Prime(inner) => collect_primed_expr_rels(inner, true, all_rels, out),
        ExprKind::Unary(_, a) => collect_primed_expr_rels(a, in_prime, all_rels, out),
        ExprKind::Binary(_, a, b) => {
            collect_primed_expr_rels(a, in_prime, all_rels, out);
            collect_primed_expr_rels(b, in_prime, all_rels, out);
        }
        ExprKind::Comprehension(decls, body) => {
            for d in decls {
                collect_primed_expr_rels(&d.expr, in_prime, all_rels, out);
            }
            collect_primed_formula_rels(body, all_rels, out);
        }
        ExprKind::IfThenElse(c, a, b) => {
            collect_primed_formula_rels(c, all_rels, out);
            collect_primed_expr_rels(a, in_prime, all_rels, out);
            collect_primed_expr_rels(b, in_prime, all_rels, out);
        }
        ExprKind::IntToSet(i) => collect_primed_int_rels(i, all_rels, out),
    }
}

fn collect_primed_int_rels(i: &IntExpr, all_rels: &[Relation], out: &mut BTreeSet<usize>) {
    match i.kind() {
        IntExprKind::Constant(_) => {}
        IntExprKind::Count(e) | IntExprKind::Sum(e) => {
            collect_primed_expr_rels(e, false, all_rels, out);
        }
        IntExprKind::Binary(_, a, b) => {
            collect_primed_int_rels(a, all_rels, out);
            collect_primed_int_rels(b, all_rels, out);
        }
        IntExprKind::Negate(a) => collect_primed_int_rels(a, all_rels, out),
        IntExprKind::IfThenElse(c, a, b) => {
            collect_primed_formula_rels(c, all_rels, out);
            collect_primed_int_rels(a, all_rels, out);
            collect_primed_int_rels(b, all_rels, out);
        }
        IntExprKind::SumOver(decls, body) => {
            for d in decls {
                collect_primed_expr_rels(&d.expr, false, all_rels, out);
            }
            collect_primed_int_rels(body, all_rels, out);
        }
    }
}

fn collect_formula_rels(
    f: &Formula,
    all_rels: &[Relation],
    out: &mut BTreeSet<usize>,
    has_univ_or_iden: &mut bool,
    uses_int: &mut bool,
) {
    match f.kind() {
        FormulaKind::Constant(_) => {}
        FormulaKind::Subset(a, b) | FormulaKind::Equal(a, b) => {
            collect_expr_rels(a, all_rels, out, has_univ_or_iden, uses_int);
            collect_expr_rels(b, all_rels, out, has_univ_or_iden, uses_int);
        }
        FormulaKind::Multiplicity(_, e) => {
            collect_expr_rels(e, all_rels, out, has_univ_or_iden, uses_int);
        }
        FormulaKind::Not(a) | FormulaKind::Temporal(_, a) => {
            collect_formula_rels(a, all_rels, out, has_univ_or_iden, uses_int);
        }
        FormulaKind::And(fs) | FormulaKind::Or(fs) => {
            for sub in fs {
                collect_formula_rels(sub, all_rels, out, has_univ_or_iden, uses_int);
            }
        }
        FormulaKind::Implies(a, b)
        | FormulaKind::Iff(a, b)
        | FormulaKind::TemporalBinary(_, a, b) => {
            collect_formula_rels(a, all_rels, out, has_univ_or_iden, uses_int);
            collect_formula_rels(b, all_rels, out, has_univ_or_iden, uses_int);
        }
        FormulaKind::Quantified(_, decls, body) => {
            for d in decls {
                collect_expr_rels(&d.expr, all_rels, out, has_univ_or_iden, uses_int);
            }
            collect_formula_rels(body, all_rels, out, has_univ_or_iden, uses_int);
        }
        FormulaKind::IntCompare(_, a, b) => {
            *uses_int = true;
            collect_int_rels(a, all_rels, out, has_univ_or_iden, uses_int);
            collect_int_rels(b, all_rels, out, has_univ_or_iden, uses_int);
        }
    }
}

fn collect_expr_rels(
    e: &Expr,
    all_rels: &[Relation],
    out: &mut BTreeSet<usize>,
    has_univ_or_iden: &mut bool,
    uses_int: &mut bool,
) {
    match e.kind() {
        ExprKind::Relation(r) => {
            if r.name() == "Int" {
                *uses_int = true;
            }
            if let Some(i) = rel_idx(all_rels, r) {
                out.insert(i);
            }
        }
        ExprKind::Variable(_) | ExprKind::None => {}
        ExprKind::Univ | ExprKind::Iden => *has_univ_or_iden = true,
        ExprKind::Unary(_, a) | ExprKind::Prime(a) => {
            collect_expr_rels(a, all_rels, out, has_univ_or_iden, uses_int);
        }
        ExprKind::Binary(_, a, b) => {
            collect_expr_rels(a, all_rels, out, has_univ_or_iden, uses_int);
            collect_expr_rels(b, all_rels, out, has_univ_or_iden, uses_int);
        }
        ExprKind::Comprehension(decls, body) => {
            for d in decls {
                collect_expr_rels(&d.expr, all_rels, out, has_univ_or_iden, uses_int);
            }
            collect_formula_rels(body, all_rels, out, has_univ_or_iden, uses_int);
        }
        ExprKind::IfThenElse(c, a, b) => {
            collect_formula_rels(c, all_rels, out, has_univ_or_iden, uses_int);
            collect_expr_rels(a, all_rels, out, has_univ_or_iden, uses_int);
            collect_expr_rels(b, all_rels, out, has_univ_or_iden, uses_int);
        }
        ExprKind::IntToSet(i) => {
            *uses_int = true;
            collect_int_rels(i, all_rels, out, has_univ_or_iden, uses_int);
        }
    }
}

fn collect_int_rels(
    i: &IntExpr,
    all_rels: &[Relation],
    out: &mut BTreeSet<usize>,
    has_univ_or_iden: &mut bool,
    uses_int: &mut bool,
) {
    match i.kind() {
        IntExprKind::Constant(_) => {}
        IntExprKind::Count(e) | IntExprKind::Sum(e) => {
            collect_expr_rels(e, all_rels, out, has_univ_or_iden, uses_int);
        }
        IntExprKind::Binary(_, a, b) => {
            collect_int_rels(a, all_rels, out, has_univ_or_iden, uses_int);
            collect_int_rels(b, all_rels, out, has_univ_or_iden, uses_int);
        }
        IntExprKind::Negate(a) => {
            collect_int_rels(a, all_rels, out, has_univ_or_iden, uses_int);
        }
        IntExprKind::IfThenElse(c, a, b) => {
            collect_formula_rels(c, all_rels, out, has_univ_or_iden, uses_int);
            collect_int_rels(a, all_rels, out, has_univ_or_iden, uses_int);
            collect_int_rels(b, all_rels, out, has_univ_or_iden, uses_int);
        }
        IntExprKind::SumOver(decls, body) => {
            for d in decls {
                collect_expr_rels(&d.expr, all_rels, out, has_univ_or_iden, uses_int);
            }
            collect_int_rels(body, all_rels, out, has_univ_or_iden, uses_int);
        }
    }
}

fn upper_atoms_for(
    bounds: &Bounds,
    all_rels: &[Relation],
    rel_indices: &BTreeSet<usize>,
    exclude: &BTreeSet<u64>,
) -> BTreeSet<u64> {
    let n = bounds.universe().size() as u64;
    let mut atoms = BTreeSet::new();
    for &ri in rel_indices {
        let rel = &all_rels[ri];
        let Some(up) = bounds.upper(rel) else {
            continue;
        };
        let arity = rel.arity();
        for mut idx in up.indices() {
            for _ in 0..arity {
                let a = idx % n;
                if !exclude.contains(&a) {
                    atoms.insert(a);
                }
                idx /= n;
            }
        }
    }
    atoms
}

fn project_bounds(
    full: &Bounds,
    all_rels: &[Relation],
    keep: &BTreeSet<usize>,
    keep_ints: bool,
) -> Option<Bounds> {
    let full_u = full.universe();
    let full_n = full_u.size() as u64;
    let mut kept_atoms = BTreeSet::new();
    let int_pairs: Vec<(usize, i64)> = full_u.int_atoms().collect();
    if keep_ints {
        for &(idx, _) in &int_pairs {
            kept_atoms.insert(idx as u64);
        }
    }
    for &ri in keep {
        let rel = &all_rels[ri];
        let up = full.upper(rel)?;
        let arity = rel.arity();
        for mut idx in up.indices() {
            for _ in 0..arity {
                kept_atoms.insert(idx % full_n);
                idx /= full_n;
            }
        }
    }
    let mut names = Vec::new();
    let mut old_to_new: BTreeMap<u64, u64> = BTreeMap::new();
    for &old in &kept_atoms {
        let new = names.len() as u64;
        old_to_new.insert(old, new);
        names.push(full_u.atom(old as usize)?.to_string());
    }
    if names.is_empty() {
        names.push("unused".to_string());
    }
    let sub_u = Universe::new(names).ok()?;
    let sub_u = if keep_ints && !int_pairs.is_empty() {
        let bw = full_u.bitwidth();
        let pairs: Vec<(String, i64)> = int_pairs
            .iter()
            .filter_map(|&(idx, val)| Some((full_u.atom(idx)?.to_string(), val)))
            .collect();
        let refs: Vec<(&str, i64)> = pairs.iter().map(|(n, v)| (n.as_str(), *v)).collect();
        sub_u.with_ints(bw, &refs).ok()?
    } else {
        sub_u
    };
    let sub_n = sub_u.size() as u64;
    let mut b = Bounds::new(&sub_u);
    for &ri in keep {
        let rel = &all_rels[ri];
        let lo = full.lower(rel)?;
        let up = full.upper(rel)?;
        let sub_lo = map_tupleset(lo, full_n, &sub_u, sub_n, &old_to_new)?;
        let sub_up = map_tupleset(up, full_n, &sub_u, sub_n, &old_to_new)?;
        b.bound(rel, sub_lo, sub_up).ok()?;
    }
    Some(b)
}

fn map_tupleset(
    src: &TupleSet,
    src_n: u64,
    dst_u: &Universe,
    dst_n: u64,
    atom_map: &BTreeMap<u64, u64>,
) -> Option<TupleSet> {
    let arity = src.arity();
    let mut out = TupleSet::empty(dst_u, arity).ok()?;
    let mut buf = vec![0u64; arity];
    for mut idx in src.indices() {
        for slot in buf.iter_mut().rev() {
            *slot = *atom_map.get(&(idx % src_n))?;
            idx /= src_n;
        }
        let mut flat = 0u64;
        for &a in &buf {
            flat = flat * dst_n + a;
        }
        out.insert_index(flat).ok()?;
    }
    Some(out)
}

fn atom_name_map(src_u: &Universe, dst_u: &Universe) -> BTreeMap<u64, u64> {
    (0..src_u.size())
        .filter_map(|i| {
            let name = src_u.atom(i)?;
            let full_i = dst_u.index_of(name)?;
            Some((i as u64, full_i as u64))
        })
        .collect()
}

fn merge_instances(
    full_bounds: &Bounds,
    all_rels: &[Relation],
    coi: &Instance,
    dropped: &Instance,
) -> Option<Instance> {
    let full_u = full_bounds.universe();
    let full_n = full_u.size() as u64;
    let coi_u = coi.universe();
    let coi_n = coi_u.size() as u64;
    let drop_u = dropped.universe();
    let drop_n = drop_u.size() as u64;
    let coi_map = atom_name_map(coi_u, full_u);
    let drop_map = atom_name_map(drop_u, full_u);

    let mut inst = Instance::new(full_u);
    for rel in all_rels {
        let ts = if let Some(src) = coi.get(rel) {
            map_tupleset(src, coi_n, full_u, full_n, &coi_map)?
        } else if let Some(src) = dropped.get(rel) {
            map_tupleset(src, drop_n, full_u, full_n, &drop_map)?
        } else {
            TupleSet::empty(full_u, rel.arity()).ok()?
        };
        inst.set(rel, ts).ok()?;
    }
    Some(inst)
}

fn merge_traces(
    full_bounds: &Bounds,
    all_rels: &[Relation],
    coi: &Trace,
    dropped: &Trace,
) -> Option<Trace> {
    let full_u = full_bounds.universe();
    let full_n = full_u.size() as u64;
    let coi_u = coi.universe();
    let coi_n = coi_u.size() as u64;
    let drop_u = dropped.universe();
    let drop_n = drop_u.size() as u64;
    let coi_map = atom_name_map(coi_u, full_u);
    let drop_map = atom_name_map(drop_u, full_u);

    let mut fixed = Instance::new(full_u);
    for rel in all_rels.iter().filter(|r| !r.is_changing()) {
        let ts = if let Some(src) = coi.fixed().get(rel) {
            map_tupleset(src, coi_n, full_u, full_n, &coi_map)?
        } else if let Some(src) = dropped.fixed().get(rel) {
            map_tupleset(src, drop_n, full_u, full_n, &drop_map)?
        } else {
            TupleSet::empty(full_u, rel.arity()).ok()?
        };
        fixed.set(rel, ts).ok()?;
    }

    let drop_state = dropped.states().first()?;
    let mut states = Vec::with_capacity(coi.states().len());
    for coi_state in coi.states() {
        let mut st = Instance::new(full_u);
        for rel in all_rels.iter().filter(|r| r.is_changing()) {
            let ts = if let Some(src) = coi_state.get(rel) {
                map_tupleset(src, coi_n, full_u, full_n, &coi_map)?
            } else if let Some(src) = drop_state.get(rel) {
                map_tupleset(src, drop_n, full_u, full_n, &drop_map)?
            } else {
                TupleSet::empty(full_u, rel.arity()).ok()?
            };
            st.set(rel, ts).ok()?;
        }
        states.push(st);
    }
    Trace::new(fixed, states, coi.loop_to()).ok()
}
