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
    typed: TypedDomains,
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
    opts: &Options,
) -> Option<CoiPartition> {
    if !opts.slicing {
        return None;
    }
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

    let typed = typed_domains(full_facts, &all_rels);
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
        framed: BTreeSet<usize>,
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
                    let (written, read, framed, uses_int) =
                        arm_written_and_read(arm, &all_rels, &typed);
                    ArmInfo {
                        written,
                        read,
                        framed,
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
    // Exact relations (`lower == upper`) have zero solver variables. A changing
    // relation whose lower and upper bounds are identical (e.g. empty because
    // a target sig was shrunk to scope 0) is also fixed across every state (W27).
    let fixed_const_rels: BTreeSet<usize> = all_rels
        .iter()
        .enumerate()
        .filter(|(_, r)| {
            full_bounds.lower(r).is_some() && full_bounds.lower(r) == full_bounds.upper(r)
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
                        // A non-stutter arm affects `coi_var_rels` if it writes any
                        // COI relation OR leaves any changing COI relation unframed
                        // (omitting `R' = R` in Alloy/TLA+ allows arbitrary havoc on `R'`).
                        let affects_coi = info.written.iter().any(|r| coi_var_rels.contains(r))
                            || (!info.is_stutter
                                && coi_var_rels.iter().any(|&r| {
                                    all_rels[r].is_changing() && !info.framed.contains(&r)
                                }));
                        if affects_coi {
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
                    } else if info.written.iter().any(|r| coi_var_rels.contains(r))
                        || coi_var_rels
                            .iter()
                            .any(|&r| all_rels[r].is_changing() && !info.framed.contains(&r))
                    {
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
        typed,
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
        let (written, _, _, _) = arm_written_and_read(arm, &self.all_rels, &self.typed);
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

/// W27: Prepares tighter `(bounds, formula)` for `shrink_tuples` when shrinking
/// a 1-state stuttering trace or a model containing fixed-cardinality static
/// `SqlDateFn` helper fields:
/// - On a 1-state stuttering trace (`states == 1 && loop_to == 0`), strips
///   stutter-admitting transition disjunctions (which hold automatically on any
///   1-state loop) and unwraps `always inner` invariants.
/// - Locks any static `SqlDateFn` helper field (arity 3 or 4 with first atom
///   `SqlDateFn0`) to its exact tuples from `best`, and drops facts that only
///   mention locked/constant relations (such as `SqlDateFn_monotone`).
///
/// The caller always referees the shrunk result against the FULL unmodified
/// `full_formula` via `elinvar-logic` (AGENTS.md law 13).
#[allow(clippy::too_many_arguments)]
pub(crate) fn prepare_tuple_shrink(
    bounds: &Bounds,
    full_facts: &Formula,
    assertion: &Formula,
    is_check: bool,
    states: usize,
    loop_to: usize,
    best_inst: Option<&Instance>,
    best_trace: Option<&Trace>,
) -> Option<(Bounds, Formula)> {
    let all_rels: Vec<Relation> = bounds.relations().cloned().collect();
    let best_fixed = best_trace.map(Trace::fixed).or(best_inst)?;
    let u = bounds.universe();
    let n = u.size() as u64;
    let best_u = best_fixed.universe();
    let best_n = best_u.size() as u64;
    let best_to_cur = atom_name_map(best_u, u);

    let mut locked_date_rels: BTreeSet<usize> = BTreeSet::new();
    let mut new_bounds = bounds.clone();
    for (ri, rel) in all_rels.iter().enumerate() {
        if !rel.is_changing() && (rel.arity() == 3 || rel.arity() == 4) {
            let first_atoms = first_col_atoms(bounds, rel);
            if first_atoms.len() == 1
                && let Some(&f0) = first_atoms.iter().next()
                && u.atom(f0 as usize) == Some("SqlDateFn0")
                && let Some(src) = best_fixed.get(rel)
                && let Some(ts) = map_tupleset(src, best_n, u, n, &best_to_cur)
                && new_bounds.bound(rel, ts.clone(), ts).is_ok()
            {
                locked_date_rels.insert(ri);
            }
        }
    }

    let can_strip_transitions = states == 1 && loop_to == 0;
    if locked_date_rels.is_empty() && !can_strip_transitions {
        return None;
    }

    let fixed_or_locked: BTreeSet<usize> = all_rels
        .iter()
        .enumerate()
        .filter(|(i, r)| {
            locked_date_rels.contains(i)
                || (!r.is_changing()
                    && new_bounds.lower(r).is_some()
                    && new_bounds.lower(r) == new_bounds.upper(r))
        })
        .map(|(i, _)| i)
        .collect();

    let mut raw_conjuncts = Vec::new();
    split_and(full_facts, &mut raw_conjuncts);
    let mut kept = Vec::new();
    let mut changed = !locked_date_rels.is_empty();
    for c in raw_conjuncts {
        if can_strip_transitions && extract_stutter_transition(&c, &all_rels).is_some() {
            changed = true;
            continue;
        }
        let mut c_rels = BTreeSet::new();
        let mut dummy_u = false;
        let mut dummy_i = false;
        collect_formula_rels(&c, &all_rels, &mut c_rels, &mut dummy_u, &mut dummy_i);
        // Drop pure `SqlDateFn` facts once `SqlDateFn` is locked to its valid
        // tuples from `best` (saving 64-Int monotone clauses during shrinking).
        if !locked_date_rels.is_empty()
            && !dummy_u
            && c_rels.iter().any(|r| locked_date_rels.contains(r))
            && c_rels.iter().all(|r| fixed_or_locked.contains(r))
        {
            changed = true;
            continue;
        }
        kept.push(c);
    }

    if !changed {
        return None;
    }

    let tail = if is_check {
        assertion.not()
    } else {
        assertion.clone()
    };
    kept.push(tail);
    Some((new_bounds, Formula::and_all(kept)))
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
    if !opts.slicing {
        return Ok(None);
    }
    // W27: for single-state or `always P` (non-temporal P) checks, drop unread
    // tables, unread columns of kept tables, and stutter-admitting transition
    // arms first, verifying non-vacuity for `Holds` and full extension + Law 13
    // refereeing for `Counterexample`.
    if let Some(relaxed_out) =
        try_check_single_state_relaxed(full_bounds, full_facts, assertion, opts, &mut make_solver)?
    {
        return Ok(Some(relaxed_out));
    }

    let Some(part) = partition_coi(full_bounds, full_facts, assertion, opts) else {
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
                // Law 13: referee the merged counterexample against the FULL model and bounds.
                if full_trace.within(full_bounds)
                    && evaluate_trace(&full_trace, &ref_formula) == Ok(true)
                {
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
                if full_bounds.admits(&full_inst) && evaluate(&full_inst, &ref_formula) == Ok(true)
                {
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

/// Splits conjunctions, distributing through `always (...)` and universal
/// quantifiers (`all x: D | A and B` <=> `(all x: D | A) and (all x: D | B)`),
/// so bundled per-table column constraints (`*_domain`, `*_checks`) separate
/// into per-column conjuncts (W27).
/// W27: Decomposes a single-state check assertion (`A = B`, `A in B`, `P iff Q`,
/// `all x | (P1 or P2) implies Q`) into logically equivalent smaller obligations
/// so negated set equalities over `Comprehension`s (such as SQL views compared
/// against written-out queries) are Skolemized per arm instead of building an
/// N^k disjunction grid.
pub(crate) fn decompose_check_obligations(f: &Formula) -> Vec<Formula> {
    use elinvar_logic::{Decl, DeclMult, Variable};

    const MAX_OBLIGATIONS: usize = 32;

    fn tuple_in_expr(vars: &[Variable], target: &Expr) -> Formula {
        match target.kind() {
            ExprKind::Binary(BinaryOp::Union, a, b) => {
                tuple_in_expr(vars, a).or(&tuple_in_expr(vars, b))
            }
            ExprKind::Binary(BinaryOp::Intersection, a, b) => {
                tuple_in_expr(vars, a).and(&tuple_in_expr(vars, b))
            }
            ExprKind::Binary(BinaryOp::Difference, a, b) => {
                tuple_in_expr(vars, a).and(&tuple_in_expr(vars, b).not())
            }
            ExprKind::Comprehension(decls, body)
                if decls.len() == vars.len() && decls.iter().all(|d| d.mult == DeclMult::One) =>
            {
                let mut guards = Vec::with_capacity(decls.len() + 1);
                let mut map = Vec::with_capacity(decls.len());
                for (d, v) in decls.iter().zip(vars.iter()) {
                    let ve = Expr::variable(v);
                    // Substitute earlier comprehension variables into dependent decls (`{x: A, y: x.r | ...}`).
                    let dom = if map.is_empty() {
                        d.expr.clone()
                    } else {
                        let mut em = BTreeMap::new();
                        crate::skolem::substitute_expr(&d.expr, &map, &mut em)
                    };
                    guards.push(ve.is_in(&dom));
                    map.push((d.var.clone(), ve));
                }
                let mut memo = BTreeMap::new();
                let inst_body = crate::skolem::substitute_formula(body, &map, &mut memo);
                guards.push(inst_body);
                Formula::and_all(guards)
            }
            _ => {
                let mut iter = vars.iter().map(Expr::variable);
                let first = iter.next().expect("non-empty vars");
                let tup = iter.fold(first, |acc, v| acc.product(&v));
                tup.is_in(target)
            }
        }
    }

    fn has_comprehension(e: &Expr) -> bool {
        match e.kind() {
            ExprKind::Comprehension(_, _) => true,
            ExprKind::Binary(
                BinaryOp::Union | BinaryOp::Intersection | BinaryOp::Difference,
                a,
                b,
            ) => has_comprehension(a) || has_comprehension(b),
            _ => false,
        }
    }

    fn unfold_subset(lhs: &Expr, rhs: &Expr, out: &mut Vec<Formula>) {
        if out.len() >= MAX_OBLIGATIONS {
            out.push(lhs.is_in(rhs));
            return;
        }
        match lhs.kind() {
            ExprKind::Binary(BinaryOp::Union, a, b) => {
                unfold_subset(a, rhs, out);
                unfold_subset(b, rhs, out);
            }
            ExprKind::Binary(BinaryOp::Difference, a, b) if has_comprehension(a) => {
                // `a - b in rhs` <=> `a in rhs + b`
                unfold_subset(a, &rhs.union(b), out);
            }
            ExprKind::Comprehension(decls, body)
                if !decls.is_empty() && decls.iter().all(|d| d.mult == DeclMult::One) =>
            {
                let fresh_vars: Vec<Variable> = decls
                    .iter()
                    .enumerate()
                    .map(|(i, d)| Variable::new(format!("__eq{i}_{}", d.var.name())))
                    .collect();
                let mut map = Vec::with_capacity(decls.len());
                let mut fresh_decls = Vec::with_capacity(decls.len());
                let mut sub_one_vars: Vec<Variable> = Vec::with_capacity(decls.len());
                for (d, fv) in decls.iter().zip(fresh_vars.iter()) {
                    let dom = if map.is_empty() {
                        d.expr.clone()
                    } else {
                        let mut em = BTreeMap::new();
                        crate::skolem::substitute_expr(&d.expr, &map, &mut em)
                    };
                    map.push((d.var.clone(), Expr::variable(fv)));
                    fresh_decls.push(Decl::new(fv, &dom));
                    sub_one_vars.push(fv.clone());
                }
                let mut memo = BTreeMap::new();
                let lhs_body = crate::skolem::substitute_formula(body, &map, &mut memo);
                let rhs_mem = tuple_in_expr(&fresh_vars, rhs);
                let imp = Formula::all(fresh_decls, &lhs_body.implies(&rhs_mem));
                decompose_inner(&imp, &sub_one_vars, out);
            }
            _ => out.push(lhs.is_in(rhs)),
        }
    }

    fn extract_var_tuple(e: &Expr, out: &mut Vec<Variable>) -> bool {
        match e.kind() {
            ExprKind::Variable(v) => {
                out.push(v.clone());
                true
            }
            ExprKind::Binary(BinaryOp::Product, a, b) => {
                extract_var_tuple(a, out) && extract_var_tuple(b, out)
            }
            _ => false,
        }
    }

    fn unfold_membership(f: &Formula, one_vars: &[Variable]) -> Formula {
        if let FormulaKind::Subset(lhs, rhs) = f.kind()
            && has_comprehension(rhs)
        {
            let mut vars = Vec::new();
            // Only distribute `v in (A + B)` / `v in (A - B)` when every
            // variable is bound with `DeclMult::One` (a singleton atom).
            if extract_var_tuple(lhs, &mut vars)
                && !vars.is_empty()
                && vars.iter().all(|v| one_vars.contains(v))
            {
                return tuple_in_expr(&vars, rhs);
            }
        }
        f.clone()
    }

    fn decompose_inner(f: &Formula, one_vars: &[Variable], out: &mut Vec<Formula>) {
        if out.len() >= MAX_OBLIGATIONS {
            out.push(f.clone());
            return;
        }
        match f.kind() {
            FormulaKind::And(parts) => {
                for p in parts {
                    decompose_inner(p, one_vars, out);
                }
            }
            FormulaKind::Iff(a, b) => {
                let ua = unfold_membership(a, one_vars);
                let ub = unfold_membership(b, one_vars);
                decompose_inner(&ua.implies(&ub), one_vars, out);
                decompose_inner(&ub.implies(&ua), one_vars, out);
            }
            FormulaKind::Equal(a, b) if has_comprehension(a) || has_comprehension(b) => {
                unfold_subset(a, b, out);
                unfold_subset(b, a, out);
            }
            FormulaKind::Subset(a, b) if has_comprehension(a) => {
                unfold_subset(a, b, out);
            }
            FormulaKind::Implies(a, b) => {
                let ua = unfold_membership(a, one_vars);
                let ub = unfold_membership(b, one_vars);
                let mut lhs_arms = Vec::new();
                split_or(&ua, &mut lhs_arms);
                if lhs_arms.len() > 1 && out.len() + lhs_arms.len() <= MAX_OBLIGATIONS {
                    for arm in lhs_arms {
                        decompose_inner(&arm.implies(&ub), one_vars, out);
                    }
                } else if let FormulaKind::Quantified(Quantifier::Some, decls, body) = ua.kind() {
                    let mut body_arms = Vec::new();
                    split_or(body, &mut body_arms);
                    if body_arms.len() > 1 && out.len() + body_arms.len() <= MAX_OBLIGATIONS {
                        for arm in body_arms {
                            let lifted = Formula::some(decls.clone(), &arm);
                            decompose_inner(&lifted.implies(&ub), one_vars, out);
                        }
                    } else {
                        out.push(ua.implies(&ub));
                    }
                } else {
                    out.push(ua.implies(&ub));
                }
            }
            FormulaKind::Quantified(Quantifier::All, decls, body) => {
                let mut next_one: Vec<Variable> = one_vars.to_vec();
                for d in decls {
                    next_one.retain(|v| v != &d.var);
                    if d.mult == DeclMult::One {
                        next_one.push(d.var.clone());
                    }
                }
                let mut sub = Vec::new();
                decompose_inner(body, &next_one, &mut sub);
                if sub.len() > 1 && out.len() + sub.len() <= MAX_OBLIGATIONS {
                    for s in sub {
                        out.push(Formula::all(decls.clone(), &s));
                    }
                } else {
                    out.push(f.clone());
                }
            }
            _ => out.push(f.clone()),
        }
    }

    let mut out = Vec::new();
    decompose_inner(f, &[], &mut out);
    if out.is_empty() { vec![f.clone()] } else { out }
}

/// W29: True when `f` is a pure structural typing/FK/uniqueness fact (no
/// `CHECK`s, no `Int` arithmetic, no ordering axioms) used in Tier 2 of
/// layered per-obligation relaxation.
fn is_structural_typing_fact(f: &Formula) -> bool {
    match f.kind() {
        FormulaKind::Subset(lhs, _) => matches!(lhs.kind(), ExprKind::Relation(_)),
        FormulaKind::Quantified(Quantifier::All, decls, body) if decls.len() == 1 => {
            match body.kind() {
                FormulaKind::Multiplicity(
                    elinvar_logic::Multiplicity::One | elinvar_logic::Multiplicity::Lone,
                    me,
                ) => matches!(
                    me.kind(),
                    ExprKind::Binary(BinaryOp::Join, l, r)
                        if matches!(l.kind(), ExprKind::Variable(v) if *v == decls[0].var)
                            && matches!(r.kind(), ExprKind::Relation(_))
                ),
                FormulaKind::Subset(lhs, rhs) => {
                    matches!(
                        lhs.kind(),
                        ExprKind::Binary(BinaryOp::Join, l, r)
                            if matches!(l.kind(), ExprKind::Variable(v) if *v == decls[0].var)
                                && matches!(r.kind(), ExprKind::Relation(_))
                    ) && matches!(rhs.kind(), ExprKind::Relation(_))
                }
                _ => false,
            }
        }
        FormulaKind::Quantified(Quantifier::All, decls, body) if decls.len() == 2 => {
            matches!(
                body.kind(),
                FormulaKind::Implies(a, b)
                    if matches!(a.kind(), FormulaKind::Equal(_, _))
                        && matches!(b.kind(), FormulaKind::Equal(l, r)
                            if matches!(l.kind(), ExprKind::Variable(_))
                                && matches!(r.kind(), ExprKind::Variable(_)))
            )
        }
        _ => false,
    }
}

fn split_and_forall(f: &Formula, out: &mut Vec<Formula>) {
    match f.kind() {
        FormulaKind::And(fs) => {
            for sub in fs {
                split_and_forall(sub, out);
            }
        }
        FormulaKind::Temporal(TemporalOp::Always, inner) => {
            let mut parts = Vec::new();
            split_and_forall(inner, &mut parts);
            for p in parts {
                if matches!(p.kind(), FormulaKind::Temporal(TemporalOp::Always, _)) {
                    out.push(p);
                } else {
                    out.push(p.always());
                }
            }
        }
        FormulaKind::Quantified(Quantifier::All, decls, body) => {
            let mut body_parts = Vec::new();
            split_and(body, &mut body_parts);
            if body_parts.len() > 1 {
                for p in body_parts {
                    split_and_forall(&Formula::all(decls.clone(), &p), out);
                }
            } else {
                out.push(f.clone());
            }
        }
        _ => out.push(f.clone()),
    }
}

fn extract_first_state_instance(out: &Outcome, bounds: &Bounds) -> Option<Instance> {
    if let Some(inst) = &out.instance {
        return Some(inst.clone());
    }
    let tr = out.trace.as_ref()?;
    let mut inst = tr.fixed().clone();
    if let Some(st) = tr.states().first() {
        for r in bounds.relations() {
            if r.is_changing()
                && let Some(ts) = st.get(r)
            {
                let _ = inst.set(r, ts.clone());
            }
        }
    }
    Some(inst)
}

/// Builds a tightened copy of `ext_bounds` where every free arity-1 relation
/// in `comp_free` whose lower bound is empty has its upper bound capped to its
/// first atom, and every free arity >= 2 relation is restricted accordingly
/// (W27). Returns `None` if no relation can be capped.
fn cap_dropped_tables_to_one(
    ext_bounds: &Bounds,
    all_rels: &[Relation],
    comp_free: &BTreeSet<usize>,
    locked_kept: &BTreeSet<usize>,
) -> Option<Bounds> {
    let u = ext_bounds.universe();
    let n = u.size() as u64;
    if n == 0 {
        return None;
    }
    // Collect atoms dropped from free arity-1 sets (never dropping atoms used
    // by any locked kept relation or any non-empty lower bound).
    let mut protected: BTreeSet<u64> = BTreeSet::new();
    for (idx, _) in u.int_atoms() {
        protected.insert(idx as u64);
    }
    for rel in ext_bounds.relations() {
        if let Some(lo) = ext_bounds.lower(rel) {
            let arity = rel.arity();
            for mut flat in lo.indices() {
                for _ in 0..arity {
                    protected.insert(flat % n);
                    flat /= n;
                }
            }
        }
    }
    for &ri in locked_kept {
        let rel = &all_rels[ri];
        if let Some(up) = ext_bounds.upper(rel) {
            let arity = rel.arity();
            for mut flat in up.indices() {
                for _ in 0..arity {
                    protected.insert(flat % n);
                    flat /= n;
                }
            }
        }
    }
    let mut drop_atoms: BTreeSet<u64> = BTreeSet::new();
    for &ri in comp_free {
        let rel = &all_rels[ri];
        if rel.arity() != 1 {
            continue;
        }
        let (Some(lo), Some(up)) = (ext_bounds.lower(rel), ext_bounds.upper(rel)) else {
            continue;
        };
        if !lo.is_empty() || up.len() <= 1 {
            continue;
        }
        let mut iter = up.indices();
        let _keep_first = iter.next();
        for a in iter {
            if !protected.contains(&a) {
                drop_atoms.insert(a);
            }
        }
    }
    if drop_atoms.is_empty() {
        return None;
    }
    let mut capped = Bounds::new(u);
    for rel in ext_bounds.relations() {
        let lo = ext_bounds.lower(rel)?.clone();
        let up = ext_bounds.upper(rel)?;
        let arity = rel.arity();
        let mut new_up = TupleSet::empty(u, arity).ok()?;
        for flat in up.indices() {
            let mut tmp = flat;
            let mut ok = true;
            for _ in 0..arity {
                if drop_atoms.contains(&(tmp % n)) {
                    ok = false;
                    break;
                }
                tmp /= n;
            }
            if ok {
                new_up.insert_index(flat).ok()?;
            }
        }
        if !lo.is_subset(&new_up) {
            return None;
        }
        capped.bound(rel, lo, new_up).ok()?;
    }
    Some(capped)
}

fn first_col_atoms(bounds: &Bounds, rel: &Relation) -> BTreeSet<u64> {
    let mut out = BTreeSet::new();
    let Some(up) = bounds.upper(rel) else {
        return out;
    };
    let n = bounds.universe().size() as u64;
    let arity = rel.arity();
    if arity == 0 || n == 0 {
        return out;
    }
    let div = n.saturating_pow((arity - 1) as u32);
    if div == 0 {
        return out;
    }
    for idx in up.indices() {
        out.insert(idx / div);
    }
    out
}

/// Constructs a trivial monotone witness tuple set for a `SqlDateFn` helper
/// field (`to_date_*`, `add_*`) without invoking SAT. Callers always referee
/// the complete instance through `elinvar-logic` (AGENTS.md law 13).
fn fill_sql_date_fn_rel(
    bounds: &Bounds,
    rel: &Relation,
    n: u64,
    int_vals: &BTreeMap<u64, i64>,
) -> Option<TupleSet> {
    let u = bounds.universe();
    if bounds.lower(rel).is_some_and(|lo| !lo.is_empty()) {
        return None;
    }
    let up = bounds.upper(rel)?;
    let arity = rel.arity();
    if (arity != 3 && arity != 4) || n == 0 {
        return None;
    }
    let first_atoms = first_col_atoms(bounds, rel);
    if first_atoms.len() != 1 {
        return None;
    }
    let f0 = *first_atoms.iter().next()?;
    if !matches!(u.atom(f0 as usize), Some("SqlDateFn0" | "SqlOrdFn0")) {
        return None;
    }
    let fname = rel.name().rsplit('.').next().unwrap_or(rel.name());
    let mut out = TupleSet::empty(u, arity).ok()?;
    if arity == 3 {
        let pick_min =
            fname == "add_neg" || fname.starts_with("add_neg_") || fname.contains("_neg_");
        let mut by_in: BTreeMap<u64, (u64, u64)> = BTreeMap::new();
        for mut idx in up.indices() {
            let a2 = idx % n;
            idx /= n;
            let a1 = idx % n;
            idx /= n;
            let a0 = idx % n;
            if a0 != f0 {
                continue;
            }
            by_in
                .entry(a1)
                .and_modify(|(lo, hi)| {
                    if a2 < *lo {
                        *lo = a2;
                    }
                    if a2 > *hi {
                        *hi = a2;
                    }
                })
                .or_insert((a2, a2));
        }
        for (a1, (lo, hi)) in by_in {
            let chosen = if pick_min { lo } else { hi };
            let flat = (f0 * n + a1) * n + chosen;
            out.insert_index(flat).ok()?;
        }
        Some(out)
    } else {
        // arity == 4: `(SqlDateFn0, d, k, out_d)`
        let is_add_int = fname == "add_Int";
        let mut by_in: BTreeMap<(u64, u64), (bool, u64)> = BTreeMap::new();
        for mut idx in up.indices() {
            let a3 = idx % n;
            idx /= n;
            let a2 = idx % n;
            idx /= n;
            let a1 = idx % n;
            idx /= n;
            let a0 = idx % n;
            if a0 != f0 {
                continue;
            }
            let entry = by_in.entry((a1, a2)).or_insert((false, a3));
            if a3 == a1 {
                entry.0 = true;
            }
            if a3 > entry.1 {
                entry.1 = a3;
            }
        }
        for ((d, k), (has_self, hi)) in by_in {
            let chosen = if is_add_int && has_self && int_vals.get(&k).is_some_and(|&v| v <= 0) {
                d
            } else {
                hi
            };
            let flat = ((f0 * n + d) * n + k) * n + chosen;
            out.insert_index(flat).ok()?;
        }
        Some(out)
    }
}

/// W27: Single-state unread-table and unread-column relaxation for `check`.
///
/// When `assertion` is non-temporal `P` or `always P` (with `P` non-temporal)
/// and `full_facts` consists of static facts, `always` state invariants,
/// optional initial-state facts, and stutter-admitting transition disjunctions:
/// - Drops all transition arms and solves in 1 state (`steps = 1`).
/// - Drops unread columns (arity >= 2 relations not read by `P` or coupled via
///   shared constraints to a read column) and unread tables reachable only
///   through those unread columns (plus `Int` and `SqlDateFn` when unused).
/// - On `Holds`: proves `full_facts` is non-vacuous via a refereed full witness
///   before returning `Holds` (mathematically sound because `full_facts`
///   implies `relaxed_facts`).
/// - On `Vacuous`: returns `Vacuous` directly (`relaxed_facts` UNSAT implies
///   `full_facts` UNSAT).
/// - On `Counterexample`: when no initial-state constraint blocks stuttering
///   from an arbitrary state, extends the shrunk counterexample to `full_bounds`
///   with kept relations locked and referees the full model against
///   `full_facts and not assertion` (AGENTS.md law 13). Falls back cleanly to
///   `Ok(None)` if extension fails or if `StartEmpty` requires reachability.
fn try_check_single_state_relaxed<S, F>(
    full_bounds: &Bounds,
    full_facts: &Formula,
    assertion: &Formula,
    opts: &Options,
    make_solver: &mut F,
) -> Result<Option<Outcome>, Vec<elinvar_logic::Error>>
where
    S: crate::sat::Solver + 'static,
    F: FnMut() -> S,
{
    let all_rels: Vec<Relation> = full_bounds.relations().cloned().collect();
    if all_rels.len() < 4 {
        return Ok(None);
    }

    let (assert_body, is_always_assert) = match assertion.kind() {
        FormulaKind::Temporal(TemporalOp::Always, inner) if !inner.is_temporal() => {
            (inner.clone(), true)
        }
        FormulaKind::Quantified(Quantifier::All, decls, body)
            if matches!(
                body.kind(),
                FormulaKind::Temporal(TemporalOp::Always, inner) if !inner.is_temporal()
            ) && decls.iter().all(|d| {
                let mut d_rels = BTreeSet::new();
                let mut d_u = false;
                let mut d_i = false;
                collect_expr_rels(&d.expr, &all_rels, &mut d_rels, &mut d_u, &mut d_i);
                !d.expr.some().is_temporal()
                    && !d_u
                    && d_rels.iter().all(|&r| !all_rels[r].is_changing())
            }) =>
        {
            let FormulaKind::Temporal(TemporalOp::Always, inner) = body.kind() else {
                unreachable!();
            };
            (Formula::all(decls.clone(), inner), true)
        }
        FormulaKind::And(parts)
            if !parts.is_empty()
                && parts.iter().all(|p| {
                    matches!(p.kind(), FormulaKind::Temporal(TemporalOp::Always, inner) if !inner.is_temporal())
                }) =>
        {
            let inners: Vec<Formula> = parts
                .iter()
                .filter_map(|p| match p.kind() {
                    FormulaKind::Temporal(TemporalOp::Always, inner) => Some(inner.clone()),
                    _ => None,
                })
                .collect();
            (Formula::and_all(inners), true)
        }
        _ if !assertion.is_temporal() => (assertion.clone(), false),
        _ => return Ok(None),
    };

    let mut has_univ_or_iden = false;
    let mut seed_rels = BTreeSet::new();
    let mut seed_uses_int = false;
    collect_formula_rels(
        &assert_body,
        &all_rels,
        &mut seed_rels,
        &mut has_univ_or_iden,
        &mut seed_uses_int,
    );
    if has_univ_or_iden || seed_rels.is_empty() {
        return Ok(None);
    }

    struct StateItem {
        formula: Formula,
        rels: BTreeSet<usize>,
        uses_int: bool,
    }

    let mut raw_conjuncts = Vec::new();
    split_and_forall(full_facts, &mut raw_conjuncts);

    let mut state_items: Vec<StateItem> = Vec::new();
    let mut init_items: Vec<StateItem> = Vec::new();
    let mut has_stutter_transition = false;
    let mut has_init_on_changing = false;

    for c in raw_conjuncts {
        // W27: check stutter-admitting transition disjunctions before scanning
        // `has_univ_or_iden` so a dropped `fact trace` never blocks single-state COI.
        if extract_stutter_transition(&c, &all_rels).is_some() {
            has_stutter_transition = true;
            continue;
        }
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
            return Ok(None);
        }
        match c.kind() {
            FormulaKind::Temporal(TemporalOp::Always, inner) if !inner.is_temporal() => {
                state_items.push(StateItem {
                    formula: inner.clone(),
                    rels: c_rels,
                    uses_int: c_int,
                });
            }
            _ if !c.is_temporal() => {
                let touches_changing = c_rels.iter().any(|&r| all_rels[r].is_changing());
                if touches_changing {
                    has_init_on_changing = true;
                    if !is_always_assert {
                        state_items.push(StateItem {
                            formula: c,
                            rels: c_rels,
                            uses_int: c_int,
                        });
                    } else {
                        init_items.push(StateItem {
                            formula: c,
                            rels: c_rels,
                            uses_int: c_int,
                        });
                    }
                } else {
                    state_items.push(StateItem {
                        formula: c,
                        rels: c_rels,
                        uses_int: c_int,
                    });
                }
            }
            _ => {
                // Non-stutter temporal fact (`eventually`, `after`, etc.): skip fast path.
                return Ok(None);
            }
        }
    }

    // Exact relations (`lower == upper`) have zero solver variables. A changing
    // relation whose lower and upper bounds are identical (e.g. empty because
    // a target sig was shrunk to scope 0) is also fixed across every state (W27).
    let fixed_const_rels: BTreeSet<usize> = all_rels
        .iter()
        .enumerate()
        .filter(|(_, r)| {
            full_bounds.lower(r).is_some() && full_bounds.lower(r) == full_bounds.upper(r)
        })
        .map(|(i, _)| i)
        .collect();
    let int_rel_idx = all_rels.iter().position(|r| r.name() == "Int");

    // W27: propagate forced-empty relations (`upper == empty`, e.g. when
    // shrinking sets a parent/domain sig to scope 0) forward through
    // `f in T -> D` and `all x: T | one/some x.f` so multi-hop empty-scope
    // chains collapse in `relaxed_facts` with 0 Int and 0 SAT conflicts.
    let mut forced_empty: BTreeSet<usize> = all_rels
        .iter()
        .enumerate()
        .filter(|(_, r)| full_bounds.upper(r).is_some_and(TupleSet::is_empty))
        .map(|(i, _)| i)
        .collect();
    let mut empty_chain_items: BTreeSet<usize> = BTreeSet::new();
    if !forced_empty.is_empty() {
        let mut range_in_empty: BTreeMap<(usize, usize), usize> = BTreeMap::new();
        loop {
            let before = forced_empty.len();
            let before_rng = range_in_empty.len();
            for (idx, item) in state_items.iter().enumerate() {
                // `f in A -> B` (or `f in A -> B -> ...`): if any column set is
                // forced empty, `f` is forced empty.
                if let FormulaKind::Subset(lhs, rhs) = item.formula.kind()
                    && let ExprKind::Relation(f_rel) = lhs.kind()
                    && let Some(fi) = rel_idx(&all_rels, f_rel)
                    && !forced_empty.contains(&fi)
                {
                    let mut rhs_empty = false;
                    let mut stack = vec![rhs];
                    while let Some(e) = stack.pop() {
                        match e.kind() {
                            ExprKind::Relation(r) => {
                                if let Some(ri) = rel_idx(&all_rels, r)
                                    && forced_empty.contains(&ri)
                                {
                                    rhs_empty = true;
                                    break;
                                }
                            }
                            ExprKind::Binary(BinaryOp::Product, a, b) => {
                                stack.push(a);
                                stack.push(b);
                            }
                            _ => {}
                        }
                    }
                    if rhs_empty {
                        forced_empty.insert(fi);
                        empty_chain_items.insert(idx);
                    }
                }
                if let FormulaKind::Quantified(Quantifier::All, decls, body) = item.formula.kind()
                    && decls.len() == 1
                    && let ExprKind::Relation(t_rel) = decls[0].expr.kind()
                    && let Some(ti) = rel_idx(&all_rels, t_rel)
                {
                    // `all this: T | this.f in D`: if `D` is forced empty, record
                    // `(T, f)` so any `one/some this.f` forces `T` empty.
                    if let FormulaKind::Subset(lhs, rhs) = body.kind()
                        && let ExprKind::Binary(BinaryOp::Join, l, r) = lhs.kind()
                        && matches!(l.kind(), ExprKind::Variable(v) if *v == decls[0].var)
                        && let ExprKind::Relation(f_rel) = r.kind()
                        && let Some(fi) = rel_idx(&all_rels, f_rel)
                        && let ExprKind::Relation(d_rel) = rhs.kind()
                        && let Some(di) = rel_idx(&all_rels, d_rel)
                        && forced_empty.contains(&di)
                    {
                        range_in_empty.entry((ti, fi)).or_insert(idx);
                    }
                    // `all x: T | one (x.f)` or `all x: T | some (x.f)`: if `f`
                    // is forced empty OR `x.f in D` with `D` forced empty, then
                    // `T` is forced empty.
                    if !forced_empty.contains(&ti)
                        && let FormulaKind::Multiplicity(
                            elinvar_logic::Multiplicity::One | elinvar_logic::Multiplicity::Some,
                            me,
                        ) = body.kind()
                        && let ExprKind::Binary(BinaryOp::Join, l, r) = me.kind()
                        && matches!(l.kind(), ExprKind::Variable(v) if *v == decls[0].var)
                        && let ExprKind::Relation(f_rel) = r.kind()
                        && let Some(fi) = rel_idx(&all_rels, f_rel)
                    {
                        if forced_empty.contains(&fi) {
                            forced_empty.insert(ti);
                            empty_chain_items.insert(idx);
                        } else if let Some(&r_idx) = range_in_empty.get(&(ti, fi)) {
                            forced_empty.insert(ti);
                            empty_chain_items.insert(idx);
                            empty_chain_items.insert(r_idx);
                        }
                    }
                }
            }
            if forced_empty.len() == before && range_in_empty.len() == before_rng {
                break;
            }
        }
    }

    let mut kept_var_rels: BTreeSet<usize> = seed_rels
        .iter()
        .copied()
        .filter(|r| !fixed_const_rels.contains(r))
        .collect();
    let mut kept_all_rels: BTreeSet<usize> = seed_rels;
    let mut kept_uses_int = seed_uses_int;

    // Strict read-column closure: propagate through a constraint with fields
    // (arity >= 2) only when at least one of those fields is already kept, and
    // through a subset constraint `A in B` only when `A` is kept.
    loop {
        let prev_v = kept_var_rels.len();
        let prev_a = kept_all_rels.len();
        let prev_i = kept_uses_int;
        for item in &state_items {
            let mut has_field = false;
            let mut any_kept_field = false;
            for &r in &item.rels {
                if fixed_const_rels.contains(&r) {
                    continue;
                }
                if all_rels[r].arity() >= 2 {
                    has_field = true;
                    if kept_var_rels.contains(&r) {
                        any_kept_field = true;
                    }
                }
            }
            let relevant = if has_field {
                any_kept_field
            } else if let FormulaKind::Subset(lhs, _) = item.formula.kind()
                && let ExprKind::Relation(a) = lhs.kind()
                && let Some(ai) = rel_idx(&all_rels, a)
            {
                kept_var_rels.contains(&ai)
            } else {
                false
            };
            if relevant {
                for &r in &item.rels {
                    kept_all_rels.insert(r);
                    if !fixed_const_rels.contains(&r) {
                        kept_var_rels.insert(r);
                    }
                }
                kept_uses_int |= item.uses_int;
            }
        }
        if kept_var_rels.len() == prev_v && kept_all_rels.len() == prev_a && kept_uses_int == prev_i
        {
            break;
        }
    }

    // W27: if any kept relation is forced empty by an empty-scope FK/domain
    // chain, include only the tiny empty-chain items (zero Int, zero sibling
    // columns) so `relaxed_facts` proves `Holds` immediately.
    if kept_all_rels.iter().any(|r| forced_empty.contains(r)) {
        for &idx in &empty_chain_items {
            let item = &state_items[idx];
            for &r in &item.rels {
                kept_all_rels.insert(r);
                if !fixed_const_rels.contains(&r) {
                    kept_var_rels.insert(r);
                }
            }
            kept_uses_int |= item.uses_int;
        }
    }

    let dropped_var_rels: BTreeSet<usize> = (0..all_rels.len())
        .filter(|i| !kept_var_rels.contains(i) && !fixed_const_rels.contains(i))
        .collect();

    let obligations = decompose_check_obligations(&assert_body);

    // Only engage when we actually drop unread relations, collapse a temporal
    // check to 1 state, or decompose an equivalence/conjunction into smaller
    // Skolemizable obligations (W27).
    if dropped_var_rels.is_empty() && !has_stutter_transition && obligations.len() <= 1 {
        return Ok(None);
    }

    // Collect relaxed conjuncts: every state item whose variable relations are
    // a subset of `kept_var_rels` (and for constant-only items, whose relations
    // are already in `kept_all_rels` so unused ordered domains stay out).
    let mut relaxed_conjuncts = Vec::new();
    for item in &state_items {
        let var_count = item
            .rels
            .iter()
            .filter(|r| !fixed_const_rels.contains(r))
            .count();
        let include = if var_count == 0 {
            item.rels.iter().all(|r| kept_all_rels.contains(r))
        } else {
            item.rels
                .iter()
                .all(|r| fixed_const_rels.contains(r) || kept_var_rels.contains(r))
        };
        if include {
            relaxed_conjuncts.push(item.formula.clone());
            kept_all_rels.extend(item.rels.iter().copied());
            kept_uses_int |= item.uses_int;
        }
    }
    if kept_uses_int && let Some(ir) = int_rel_idx {
        kept_all_rels.insert(ir);
    }

    let Some(relaxed_bounds) =
        project_bounds(full_bounds, &all_rels, &kept_all_rels, kept_uses_int)
    else {
        return Ok(None);
    };
    let relaxed_facts = Formula::and_all(relaxed_conjuncts);
    let mut single_opts = *opts;
    single_opts.steps = 1;

    // W29: Solve each decomposed obligation with layered relaxation:
    //   Tier 1: bounds-only (`Formula::truth()`) projected to `ob`'s relations
    //   Tier 2: structural typing/FK/PK facts projected to `ob`'s closure
    //   Tier 3: per-obligation read-column closure (drops sibling arms' tables)
    //   Tier 4: full `relaxed_bounds` / `relaxed_facts`
    // Because every tier is a strict relaxation of `full_facts`, `Holds` at any
    // tier is mathematically sound (and non-vacuity of `full_facts` is still
    // verified below). Counterexamples fall through to the full `relaxed_facts`
    // so sibling facts are never missed.
    let cap_opts = |base: Options, max_c: u64| -> Options {
        let mut o = base;
        let c = o.budget.conflicts.map_or(max_c, |v| v.min(max_c));
        o.budget.conflicts = Some(c);
        o
    };

    let mut solve_obligation = |ob: &Formula| -> Result<Outcome, Vec<elinvar_logic::Error>> {
        let mut ob_seed = BTreeSet::new();
        let mut ob_u = false;
        let mut ob_int = false;
        collect_formula_rels(ob, &all_rels, &mut ob_seed, &mut ob_u, &mut ob_int);

        if !ob_u && !ob_seed.is_empty() {
            // Tier 1: bounds-only (`Formula::truth()`).
            let mut t1_rels = ob_seed.clone();
            if ob_int && let Some(ir) = int_rel_idx {
                t1_rels.insert(ir);
            }
            if let Some(t1_bounds) = project_bounds(full_bounds, &all_rels, &t1_rels, ob_int) {
                let t1_opts = cap_opts(single_opts, 2_000);
                let out = check_with_solver(
                    &t1_bounds,
                    &Formula::truth(),
                    ob,
                    &t1_opts,
                    &mut *make_solver,
                )?;
                if out.verdict == Verdict::Holds {
                    return Ok(out);
                }
            }

            // Tier 2: structural typing/FK/PK facts only (no CHECKs, no Int/order axioms).
            let mut t2_var: BTreeSet<usize> = ob_seed
                .iter()
                .copied()
                .filter(|r| !fixed_const_rels.contains(r))
                .collect();
            let mut t2_all: BTreeSet<usize> = ob_seed.clone();
            let mut t2_int = ob_int;
            loop {
                let pv = t2_var.len();
                let pa = t2_all.len();
                for item in &state_items {
                    if !is_structural_typing_fact(&item.formula) {
                        continue;
                    }
                    let mut has_field = false;
                    let mut any_kept_field = false;
                    for &r in &item.rels {
                        if fixed_const_rels.contains(&r) {
                            continue;
                        }
                        if all_rels[r].arity() >= 2 {
                            has_field = true;
                            if t2_var.contains(&r) {
                                any_kept_field = true;
                            }
                        }
                    }
                    let relevant = if has_field {
                        any_kept_field
                    } else if let FormulaKind::Subset(lhs, _) = item.formula.kind()
                        && let ExprKind::Relation(a) = lhs.kind()
                        && let Some(ai) = rel_idx(&all_rels, a)
                    {
                        t2_var.contains(&ai)
                    } else {
                        false
                    };
                    if relevant {
                        for &r in &item.rels {
                            t2_all.insert(r);
                            if !fixed_const_rels.contains(&r) {
                                t2_var.insert(r);
                            }
                        }
                        t2_int |= item.uses_int;
                    }
                }
                if t2_var.len() == pv && t2_all.len() == pa {
                    break;
                }
            }
            let mut t2_conjuncts = Vec::new();
            for item in &state_items {
                if !is_structural_typing_fact(&item.formula) {
                    continue;
                }
                let var_count = item
                    .rels
                    .iter()
                    .filter(|r| !fixed_const_rels.contains(r))
                    .count();
                let include = if var_count == 0 {
                    item.rels.iter().all(|r| t2_all.contains(r))
                } else {
                    item.rels
                        .iter()
                        .all(|r| fixed_const_rels.contains(r) || t2_var.contains(r))
                };
                if include {
                    t2_conjuncts.push(item.formula.clone());
                    t2_all.extend(item.rels.iter().copied());
                    t2_int |= item.uses_int;
                }
            }
            if !t2_conjuncts.is_empty() {
                if t2_int && let Some(ir) = int_rel_idx {
                    t2_all.insert(ir);
                }
                if let Some(t2_bounds) = project_bounds(full_bounds, &all_rels, &t2_all, t2_int) {
                    let t2_opts = cap_opts(single_opts, 5_000);
                    let out = check_with_solver(
                        &t2_bounds,
                        &Formula::and_all(t2_conjuncts),
                        ob,
                        &t2_opts,
                        &mut *make_solver,
                    )?;
                    if out.verdict == Verdict::Holds {
                        return Ok(out);
                    }
                }
            }

            // Tier 3: per-obligation read-column closure when `obligations.len() > 1`
            // drops extra relations compared to the union `kept_var_rels`.
            if obligations.len() > 1 {
                let mut t3_var: BTreeSet<usize> = ob_seed
                    .iter()
                    .copied()
                    .filter(|r| !fixed_const_rels.contains(r))
                    .collect();
                let mut t3_all: BTreeSet<usize> = ob_seed;
                let mut t3_int = ob_int;
                loop {
                    let pv = t3_var.len();
                    let pa = t3_all.len();
                    let pi = t3_int;
                    for item in &state_items {
                        let mut has_field = false;
                        let mut any_kept_field = false;
                        for &r in &item.rels {
                            if fixed_const_rels.contains(&r) {
                                continue;
                            }
                            if all_rels[r].arity() >= 2 {
                                has_field = true;
                                if t3_var.contains(&r) {
                                    any_kept_field = true;
                                }
                            }
                        }
                        let relevant = if has_field {
                            any_kept_field
                        } else if let FormulaKind::Subset(lhs, _) = item.formula.kind()
                            && let ExprKind::Relation(a) = lhs.kind()
                            && let Some(ai) = rel_idx(&all_rels, a)
                        {
                            t3_var.contains(&ai)
                        } else {
                            false
                        };
                        if relevant {
                            for &r in &item.rels {
                                t3_all.insert(r);
                                if !fixed_const_rels.contains(&r) {
                                    t3_var.insert(r);
                                }
                            }
                            t3_int |= item.uses_int;
                        }
                    }
                    if t3_var.len() == pv && t3_all.len() == pa && t3_int == pi {
                        break;
                    }
                }
                if t3_var.len() < kept_var_rels.len() {
                    let mut t3_conjuncts = Vec::new();
                    for item in &state_items {
                        let var_count = item
                            .rels
                            .iter()
                            .filter(|r| !fixed_const_rels.contains(r))
                            .count();
                        let include = if var_count == 0 {
                            item.rels.iter().all(|r| t3_all.contains(r))
                        } else {
                            item.rels
                                .iter()
                                .all(|r| fixed_const_rels.contains(r) || t3_var.contains(r))
                        };
                        if include {
                            t3_conjuncts.push(item.formula.clone());
                            t3_all.extend(item.rels.iter().copied());
                            t3_int |= item.uses_int;
                        }
                    }
                    if t3_int && let Some(ir) = int_rel_idx {
                        t3_all.insert(ir);
                    }
                    if let Some(t3_bounds) = project_bounds(full_bounds, &all_rels, &t3_all, t3_int)
                    {
                        let out = check_with_solver(
                            &t3_bounds,
                            &Formula::and_all(t3_conjuncts),
                            ob,
                            &single_opts,
                            &mut *make_solver,
                        )?;
                        if matches!(
                            out.verdict,
                            Verdict::Holds | Verdict::Vacuous | Verdict::Unknown
                        ) {
                            return Ok(out);
                        }
                    }
                }
            }
        }

        // Tier 4: full `relaxed_bounds` / `relaxed_facts`.
        check_with_solver(
            &relaxed_bounds,
            &relaxed_facts,
            ob,
            &single_opts,
            &mut *make_solver,
        )
    };

    let mut reduced = if obligations.len() <= 1 {
        let target = obligations.first().unwrap_or(&assert_body);
        solve_obligation(target)?
    } else {
        let mut combined_conflicts = 0u64;
        let mut max_gates = 0usize;
        let mut max_primary = 0u32;
        let mut final_out: Option<Outcome> = None;
        for ob in &obligations {
            let mut out = solve_obligation(ob)?;
            combined_conflicts = combined_conflicts.saturating_add(out.stats.conflicts);
            max_gates = max_gates.max(out.stats.gates);
            max_primary = max_primary.max(out.stats.primary_variables);
            if out.verdict != Verdict::Holds {
                out.stats.conflicts = combined_conflicts;
                out.stats.gates = max_gates;
                out.stats.primary_variables = max_primary;
                final_out = Some(out);
                break;
            }
            final_out = Some(out);
        }
        let mut out = final_out.expect("obligations non-empty");
        out.stats.conflicts = combined_conflicts;
        out.stats.gates = max_gates;
        out.stats.primary_variables = max_primary;
        out
    };

    let full_is_temporal = all_rels.iter().any(Relation::is_changing)
        || full_facts.is_temporal()
        || assertion.is_temporal();

    // Helper: checks whether a 1-state instance `inst` satisfies `full_bounds`
    // and `formula` (Law 13 refereeing).
    let check_full_inst = |inst: &Instance, formula: &Formula| -> bool {
        if !full_bounds.admits(inst) {
            return false;
        }
        if full_is_temporal {
            evaluate_trace(&Trace::of_instance(inst), formula) == Ok(true)
        } else {
            evaluate(inst, formula) == Ok(true)
        }
    };

    // Builds an instance with static arity-1 sets at their upper bound (so
    // abstract enums `E = E1 + E2` and `*_row` sigs are populated), default
    // monotone functions for `SqlDateFn` (refereed before use), and all
    // changing relations and other arity >= 2 relations at their lower bound.
    let static_upper_instance = |bounds: &Bounds| -> Option<Instance> {
        let u = bounds.universe();
        let n = u.size() as u64;
        let int_vals: BTreeMap<u64, i64> =
            u.int_atoms().map(|(idx, val)| (idx as u64, val)).collect();
        let mut inst = Instance::new(u);
        for rel in bounds.relations() {
            let ts = if !rel.is_changing() && rel.arity() == 1 {
                bounds.upper(rel)?.clone()
            } else if !rel.is_changing()
                && (rel.arity() == 3 || rel.arity() == 4)
                && let Some(filled) = fill_sql_date_fn_rel(bounds, rel, n, &int_vals)
            {
                filled
            } else {
                bounds.lower(rel)?.clone()
            };
            inst.set(rel, ts).ok()?;
        }
        Some(inst)
    };

    // Builds an instance like `static_upper_instance`, except arity-1 static sigs
    // with `lower == empty` that have outgoing arity-2 fields (e.g. static SQL
    // tables) are kept at their empty lower bound so `all this: T | one this.f`
    // holds vacuously on empty tables without SAT (W27).
    let static_table_rels: BTreeSet<usize> = {
        let mut s = BTreeSet::new();
        for item in &state_items {
            if let FormulaKind::Quantified(Quantifier::All, decls, _) = item.formula.kind()
                && decls.len() == 1
                && let ExprKind::Relation(t_rel) = decls[0].expr.kind()
                && let Some(ti) = rel_idx(&all_rels, t_rel)
                && !all_rels[ti].is_changing()
                && all_rels[ti].arity() == 1
                && full_bounds
                    .lower(&all_rels[ti])
                    .is_some_and(TupleSet::is_empty)
            {
                s.insert(ti);
            }
        }
        s
    };
    let empty_tables_instance = |bounds: &Bounds| -> Option<Instance> {
        let u = bounds.universe();
        let n = u.size() as u64;
        let int_vals: BTreeMap<u64, i64> =
            u.int_atoms().map(|(idx, val)| (idx as u64, val)).collect();
        let mut inst = Instance::new(u);
        for rel in bounds.relations() {
            let is_static_table =
                rel_idx(&all_rels, rel).is_some_and(|i| static_table_rels.contains(&i));
            let ts = if !rel.is_changing() && rel.arity() == 1 && !is_static_table {
                bounds.upper(rel)?.clone()
            } else if !rel.is_changing()
                && (rel.arity() == 3 || rel.arity() == 4)
                && let Some(filled) = fill_sql_date_fn_rel(bounds, rel, n, &int_vals)
            {
                filled
            } else {
                bounds.lower(rel)?.clone()
            };
            inst.set(rel, ts).ok()?;
        }
        Some(inst)
    };

    fn uf_find(p: &mut BTreeMap<usize, usize>, mut x: usize) -> usize {
        while let Some(&px) = p.get(&x) {
            if px == x {
                break;
            }
            x = px;
        }
        x
    }

    match reduced.verdict {
        Verdict::Unknown | Verdict::Vacuous => Ok(Some(reduced)),
        Verdict::Holds => {
            // Confirm `full_facts` is non-vacuous so we never hide `Vacuous`.
            // Fast path 1: trivial lower-bound or static-upper instance (0.01 ms, zero SAT).
            if let Some(lo) = lower_bound_instance(full_bounds)
                && check_full_inst(&lo, full_facts)
            {
                return Ok(Some(reduced));
            }
            if let Some(su) = static_upper_instance(full_bounds)
                && check_full_inst(&su, full_facts)
            {
                return Ok(Some(reduced));
            }
            if !static_table_rels.is_empty()
                && let Some(et) = empty_tables_instance(full_bounds)
                && check_full_inst(&et, full_facts)
            {
                return Ok(Some(reduced));
            }

            // Fast path 2: when the model has changing relations, hold all
            // changing relations at their lower bound (empty tables) and solve
            // only the static variable relations per connected component.
            let full_u = full_bounds.universe();
            let full_n = full_u.size() as u64;
            let has_changing = all_rels.iter().any(Relation::is_changing);
            if has_changing && let Some(mut merged) = static_upper_instance(full_bounds) {
                let static_var_rels: BTreeSet<usize> = (0..all_rels.len())
                    .filter(|&i| !all_rels[i].is_changing() && !fixed_const_rels.contains(&i))
                    .collect();
                let static_items: Vec<&StateItem> = state_items
                    .iter()
                    .chain(init_items.iter())
                    .filter(|it| it.rels.iter().all(|&r| !all_rels[r].is_changing()))
                    .collect();
                let mut parent: BTreeMap<usize, usize> =
                    static_var_rels.iter().map(|&r| (r, r)).collect();
                for item in &static_items {
                    let mut first: Option<usize> = None;
                    for &r in &item.rels {
                        if !static_var_rels.contains(&r) {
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
                for &r in &static_var_rels {
                    let root = uf_find(&mut parent, r);
                    comps.entry(root).or_default().insert(r);
                }
                let mut all_ok = true;
                for comp_vars in comps.values() {
                    let mut comp_all_rels: BTreeSet<usize> = comp_vars.clone();
                    let mut comp_conjuncts = Vec::new();
                    let mut comp_uses_int = false;
                    for item in &static_items {
                        if item.rels.iter().any(|r| comp_vars.contains(r)) {
                            comp_conjuncts.push(item.formula.clone());
                            comp_all_rels.extend(item.rels.iter().copied());
                            comp_uses_int |= item.uses_int;
                        }
                    }
                    if comp_conjuncts.is_empty() {
                        continue;
                    }
                    if comp_uses_int && let Some(ir) = int_rel_idx {
                        comp_all_rels.insert(ir);
                    }
                    let Some(mut comp_bounds) =
                        project_bounds(full_bounds, &all_rels, &comp_all_rels, comp_uses_int)
                    else {
                        all_ok = false;
                        break;
                    };
                    // Lock every relation outside `comp_vars` to its exact value
                    // in `merged` so the component witness agrees with `merged`.
                    let comp_u_b = comp_bounds.universe().clone();
                    let comp_n_b = comp_u_b.size() as u64;
                    let full_to_comp = atom_name_map(full_u, &comp_u_b);
                    let mut lock_ok = true;
                    for &ri in &comp_all_rels {
                        if comp_vars.contains(&ri) {
                            continue;
                        }
                        let rel = &all_rels[ri];
                        if let Some(src) = merged.get(rel)
                            && let Some(ts) =
                                map_tupleset(src, full_n, &comp_u_b, comp_n_b, &full_to_comp)
                        {
                            if comp_bounds.bound(rel, ts.clone(), ts).is_err() {
                                lock_ok = false;
                                break;
                            }
                        } else {
                            lock_ok = false;
                            break;
                        }
                    }
                    if !lock_ok {
                        all_ok = false;
                        break;
                    }
                    let comp_facts = Formula::and_all(comp_conjuncts);
                    let comp_inst = if let Some(su_i) = static_upper_instance(&comp_bounds)
                        && evaluate(&su_i, &comp_facts) == Ok(true)
                    {
                        Some(su_i)
                    } else {
                        let out = run_with_solver(
                            &comp_bounds,
                            &comp_facts,
                            &single_opts,
                            &mut *make_solver,
                        )?;
                        if out.verdict == Verdict::Found {
                            extract_first_state_instance(&out, &comp_bounds)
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
                    let amap = atom_name_map(comp_u, full_u);
                    for &ri in comp_vars {
                        let rel = &all_rels[ri];
                        if let Some(src) = ci.get(rel)
                            && let Some(ts) = map_tupleset(src, comp_n, full_u, full_n, &amap)
                        {
                            let _ = merged.set(rel, ts);
                        }
                    }
                }
                if all_ok && check_full_inst(&merged, full_facts) {
                    return Ok(Some(reduced));
                }
            }

            // Fast path 3: solve connected components of all variable relations
            // independently in 1 state and referee the merged instance.
            let all_var_rels: BTreeSet<usize> = (0..all_rels.len())
                .filter(|i| !fixed_const_rels.contains(i))
                .collect();
            let mut parent: BTreeMap<usize, usize> = all_var_rels.iter().map(|&r| (r, r)).collect();
            for item in state_items.iter().chain(init_items.iter()) {
                let mut first: Option<usize> = None;
                for &r in &item.rels {
                    if !all_var_rels.contains(&r) {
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
            for &r in &all_var_rels {
                let root = uf_find(&mut parent, r);
                comps.entry(root).or_default().insert(r);
            }

            if let Some(mut merged) = static_upper_instance(full_bounds) {
                let mut all_ok = true;
                for comp_vars in comps.values() {
                    let mut comp_all_rels: BTreeSet<usize> = comp_vars.clone();
                    let mut comp_conjuncts = Vec::new();
                    let mut comp_uses_int = false;
                    for item in state_items.iter().chain(init_items.iter()) {
                        if item.rels.iter().any(|r| comp_vars.contains(r)) {
                            comp_conjuncts.push(item.formula.clone());
                            comp_all_rels.extend(item.rels.iter().copied());
                            comp_uses_int |= item.uses_int;
                        }
                    }
                    if comp_uses_int && let Some(ir) = int_rel_idx {
                        comp_all_rels.insert(ir);
                    }
                    let Some(comp_bounds) =
                        project_bounds(full_bounds, &all_rels, &comp_all_rels, comp_uses_int)
                    else {
                        all_ok = false;
                        break;
                    };
                    let comp_facts = Formula::and_all(comp_conjuncts);
                    let comp_inst = if let Some(su_i) = static_upper_instance(&comp_bounds)
                        && evaluate(&su_i, &comp_facts) == Ok(true)
                    {
                        Some(su_i)
                    } else if let Some(lo_i) = lower_bound_instance(&comp_bounds)
                        && evaluate(&lo_i, &comp_facts) == Ok(true)
                    {
                        Some(lo_i)
                    } else {
                        let out = run_with_solver(
                            &comp_bounds,
                            &comp_facts,
                            &single_opts,
                            &mut *make_solver,
                        )?;
                        if out.verdict == Verdict::Found {
                            extract_first_state_instance(&out, &comp_bounds)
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
                    let amap = atom_name_map(comp_u, full_u);
                    for &ri in comp_vars {
                        let rel = &all_rels[ri];
                        if let Some(src) = ci.get(rel)
                            && let Some(ts) = map_tupleset(src, comp_n, full_u, full_n, &amap)
                        {
                            let _ = merged.set(rel, ts);
                        }
                    }
                }
                if all_ok && check_full_inst(&merged, full_facts) {
                    return Ok(Some(reduced));
                }
            }
            Ok(None)
        }
        Verdict::Counterexample => {
            // If `always P` has an initial-state constraint on changing
            // relations (e.g. `StartEmpty`), a single-state counterexample may
            // not be reachable from the initial state; fall back to full check.
            if is_always_assert && has_init_on_changing {
                return Ok(None);
            }
            let Some(coi_inst) = extract_first_state_instance(&reduced, &relaxed_bounds) else {
                return Ok(None);
            };
            let ref_formula = full_facts.and(&assertion.not());
            let full_u = full_bounds.universe();
            let full_n = full_u.size() as u64;
            let coi_u = coi_inst.universe();
            let coi_n = coi_u.size() as u64;
            let coi_map = atom_name_map(coi_u, full_u);

            // Start with `base_inst`: kept relations from `coi_inst`, static
            // arity-1 sets at upper bound (so enums and `*_row` sigs stay
            // populated), and dropped changing/field relations empty.
            let Some(mut base_inst) = static_upper_instance(full_bounds) else {
                return Ok(None);
            };
            for &ri in &kept_all_rels {
                let rel = &all_rels[ri];
                if let Some(src) = coi_inst.get(rel)
                    && let Some(ts) = map_tupleset(src, coi_n, full_u, full_n, &coi_map)
                {
                    let _ = base_inst.set(rel, ts);
                }
            }

            // Fast path 1: empty dropped relations already satisfy full model!
            if check_full_inst(&base_inst, &ref_formula) {
                if full_is_temporal {
                    reduced.instance = None;
                    reduced.trace = Some(Trace::of_instance(&base_inst));
                } else {
                    reduced.instance = Some(base_inst);
                    reduced.trace = None;
                }
                return Ok(Some(reduced));
            }

            // Fast path 2: find which dropped variable relations are needed to
            // satisfy the conjuncts that currently fail on `base_inst`, then
            // solve each connected component of `free_set` separately with
            // `kept_all_rels` locked to `coi_inst`.
            let mut need_free: BTreeSet<usize> = BTreeSet::new();
            for item in &state_items {
                if evaluate(&base_inst, &item.formula) != Ok(true) {
                    for &r in &item.rels {
                        if dropped_var_rels.contains(&r) {
                            need_free.insert(r);
                        }
                    }
                }
            }
            let mut table_upper_atoms: BTreeMap<usize, BTreeSet<u64>> = BTreeMap::new();
            let mut field_dom_atoms: BTreeMap<usize, BTreeSet<u64>> = BTreeMap::new();
            for &r in &dropped_var_rels {
                if all_rels[r].arity() == 1 {
                    table_upper_atoms.insert(r, first_col_atoms(full_bounds, &all_rels[r]));
                } else if all_rels[r].arity() >= 2 {
                    field_dom_atoms.insert(r, first_col_atoms(full_bounds, &all_rels[r]));
                }
            }
            loop {
                let before = need_free.len();
                for item in &state_items {
                    let touches_active_field = item
                        .rels
                        .iter()
                        .any(|r| all_rels[*r].arity() >= 2 && need_free.contains(r));
                    if touches_active_field {
                        for &r in &item.rels {
                            if dropped_var_rels.contains(&r) {
                                need_free.insert(r);
                            }
                        }
                    }
                }
                let active_tables: Vec<usize> = need_free
                    .iter()
                    .copied()
                    .filter(|r| all_rels[*r].arity() == 1)
                    .collect();
                for t in active_tables {
                    if let Some(tatoms) = table_upper_atoms.get(&t) {
                        for (&f, fatoms) in &field_dom_atoms {
                            if !tatoms.is_disjoint(fatoms) {
                                need_free.insert(f);
                            }
                        }
                    }
                }
                if need_free.len() == before {
                    break;
                }
            }

            let attempts: Vec<BTreeSet<usize>> = if need_free.is_empty() {
                vec![dropped_var_rels.clone()]
            } else {
                vec![need_free.clone()]
            };

            for free_set in attempts {
                // Split `free_set` into connected components over `state_items`
                // so e.g. `SqlDateFn` solves independently of unread table FKs.
                let mut parent: BTreeMap<usize, usize> = free_set.iter().map(|&r| (r, r)).collect();
                for item in &state_items {
                    if !item.rels.iter().all(|r| {
                        fixed_const_rels.contains(r)
                            || kept_var_rels.contains(r)
                            || free_set.contains(r)
                    }) {
                        continue;
                    }
                    let mut first: Option<usize> = None;
                    for &r in &item.rels {
                        if !free_set.contains(&r) {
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
                let mut free_comps: BTreeMap<usize, BTreeSet<usize>> = BTreeMap::new();
                for &r in &free_set {
                    let root = uf_find(&mut parent, r);
                    free_comps.entry(root).or_default().insert(r);
                }

                let mut full_inst = base_inst.clone();
                let mut all_comp_ok = true;
                for comp_free in free_comps.values() {
                    let mut ext_rels: BTreeSet<usize> = comp_free.clone();
                    let mut locked_kept: BTreeSet<usize> = BTreeSet::new();
                    let mut ext_conjuncts = Vec::new();
                    let mut ext_uses_int = false;
                    for item in &state_items {
                        if item.rels.iter().any(|r| comp_free.contains(r))
                            && item.rels.iter().all(|r| {
                                fixed_const_rels.contains(r)
                                    || kept_var_rels.contains(r)
                                    || comp_free.contains(r)
                            })
                        {
                            ext_conjuncts.push(item.formula.clone());
                            for &r in &item.rels {
                                ext_rels.insert(r);
                                if kept_all_rels.contains(&r) && !fixed_const_rels.contains(&r) {
                                    locked_kept.insert(r);
                                }
                            }
                            ext_uses_int |= item.uses_int;
                        }
                    }
                    if ext_conjuncts.is_empty() {
                        continue;
                    }
                    if ext_uses_int && let Some(ir) = int_rel_idx {
                        ext_rels.insert(ir);
                    }
                    let Some(mut ext_bounds) =
                        project_bounds(full_bounds, &all_rels, &ext_rels, ext_uses_int)
                    else {
                        all_comp_ok = false;
                        break;
                    };
                    let ext_u = ext_bounds.universe().clone();
                    let ext_n = ext_u.size() as u64;
                    let full_to_ext = atom_name_map(full_u, &ext_u);
                    let mut lock_ok = true;
                    for &ri in &locked_kept {
                        let rel = &all_rels[ri];
                        if let Some(src) = base_inst.get(rel)
                            && let Some(ts) = map_tupleset(src, full_n, &ext_u, ext_n, &full_to_ext)
                        {
                            if ext_bounds.bound(rel, ts.clone(), ts).is_err() {
                                lock_ok = false;
                                break;
                            }
                        } else {
                            lock_ok = false;
                            break;
                        }
                    }
                    if !lock_ok {
                        all_comp_ok = false;
                        break;
                    }
                    let ext_facts = Formula::and_all(ext_conjuncts);

                    // W27: try capping each dropped table in `comp_free` to at
                    // most 1 row first (eliminating pairwise uniqueness clauses
                    // and keeping extended counterexamples naturally small),
                    // falling back to uncapped `ext_bounds` if 1 row is unsat.
                    let capped_bounds =
                        cap_dropped_tables_to_one(&ext_bounds, &all_rels, comp_free, &locked_kept);
                    let mut solved_inst = None;
                    if let Some(cb) = &capped_bounds {
                        let out = run_with_solver(cb, &ext_facts, &single_opts, &mut *make_solver)?;
                        if out.verdict == Verdict::Found {
                            solved_inst = extract_first_state_instance(&out, cb);
                        }
                    }
                    if solved_inst.is_none() {
                        let ext_out = run_with_solver(
                            &ext_bounds,
                            &ext_facts,
                            &single_opts,
                            &mut *make_solver,
                        )?;
                        if ext_out.verdict == Verdict::Found {
                            solved_inst = extract_first_state_instance(&ext_out, &ext_bounds);
                        }
                    }
                    if let Some(ext_inst) = solved_inst {
                        let ext_to_full = atom_name_map(ext_inst.universe(), full_u);
                        let ext_in = ext_inst.universe().size() as u64;
                        for &ri in comp_free {
                            let rel = &all_rels[ri];
                            if let Some(src) = ext_inst.get(rel)
                                && let Some(ts) =
                                    map_tupleset(src, ext_in, full_u, full_n, &ext_to_full)
                            {
                                let _ = full_inst.set(rel, ts);
                            }
                        }
                    } else {
                        all_comp_ok = false;
                        break;
                    }
                }
                // Law 13: referee the extended counterexample against the FULL model.
                if all_comp_ok && check_full_inst(&full_inst, &ref_formula) {
                    if full_is_temporal {
                        reduced.instance = None;
                        reduced.trace = Some(Trace::of_instance(&full_inst));
                    } else {
                        reduced.instance = Some(full_inst);
                        reduced.trace = None;
                    }
                    return Ok(Some(reduced));
                }
            }

            // W27 CEGAR refinement: `coi_inst` could not be extended because an
            // unread column or FK parent table in `need_free` ruled it out (for
            // example during shrinking when a required parent sig scope is 0).
            // Re-solve in 1 state with `kept_var_rels U need_free` (still
            // dropping transition arms, `SqlDateFn`, and unrelated child/sibling
            // tables) before ever falling back to the full multi-step model.
            if !need_free.is_empty() {
                let mut ref_var_rels: BTreeSet<usize> = kept_var_rels.clone();
                ref_var_rels.extend(need_free.iter().copied());
                let mut ref_all_rels: BTreeSet<usize> = kept_all_rels.clone();
                ref_all_rels.extend(need_free.iter().copied());
                let mut ref_conjuncts = Vec::new();
                let mut ref_uses_int = kept_uses_int;
                for item in &state_items {
                    let var_count = item
                        .rels
                        .iter()
                        .filter(|r| !fixed_const_rels.contains(r))
                        .count();
                    let include = if var_count == 0 {
                        item.rels.iter().all(|r| ref_all_rels.contains(r))
                    } else {
                        item.rels
                            .iter()
                            .all(|r| fixed_const_rels.contains(r) || ref_var_rels.contains(r))
                    };
                    if include {
                        ref_conjuncts.push(item.formula.clone());
                        ref_all_rels.extend(item.rels.iter().copied());
                        ref_uses_int |= item.uses_int;
                    }
                }
                if ref_uses_int && let Some(ir) = int_rel_idx {
                    ref_all_rels.insert(ir);
                }
                if let Some(ref_bounds) =
                    project_bounds(full_bounds, &all_rels, &ref_all_rels, ref_uses_int)
                {
                    let ref_facts = Formula::and_all(ref_conjuncts);
                    let mut ref_out = check_with_solver(
                        &ref_bounds,
                        &ref_facts,
                        &assert_body,
                        &single_opts,
                        &mut *make_solver,
                    )?;
                    match ref_out.verdict {
                        Verdict::Unknown | Verdict::Vacuous => return Ok(Some(ref_out)),
                        Verdict::Holds => {
                            if let Some(su) = static_upper_instance(full_bounds)
                                && check_full_inst(&su, full_facts)
                            {
                                return Ok(Some(ref_out));
                            }
                            if let Some(lo) = lower_bound_instance(full_bounds)
                                && check_full_inst(&lo, full_facts)
                            {
                                return Ok(Some(ref_out));
                            }
                        }
                        Verdict::Counterexample => {
                            if let Some(ri_inst) =
                                extract_first_state_instance(&ref_out, &ref_bounds)
                                && let Some(mut merged) = static_upper_instance(full_bounds)
                            {
                                let ru = ri_inst.universe();
                                let rn = ru.size() as u64;
                                let rmap = atom_name_map(ru, full_u);
                                for &ri in &ref_all_rels {
                                    let rel = &all_rels[ri];
                                    if let Some(src) = ri_inst.get(rel)
                                        && let Some(ts) =
                                            map_tupleset(src, rn, full_u, full_n, &rmap)
                                    {
                                        let _ = merged.set(rel, ts);
                                    }
                                }
                                if check_full_inst(&merged, &ref_formula) {
                                    if full_is_temporal {
                                        ref_out.instance = None;
                                        ref_out.trace = Some(Trace::of_instance(&merged));
                                    } else {
                                        ref_out.instance = Some(merged);
                                        ref_out.trace = None;
                                    }
                                    return Ok(Some(ref_out));
                                }
                            }
                        }
                        Verdict::Found | Verdict::None | Verdict::Proved => {}
                    }
                }
            }
            Ok(None)
        }
        Verdict::Found | Verdict::None | Verdict::Proved => Ok(None),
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
            // Only a closed `R' = R` frames `R`. A one-row `p.f' = p.f` with a
            // free `p` (inside `some p | ...`) says nothing about other rows.
            if !matches!(a.kind(), ExprKind::Relation(_) | ExprKind::Prime(_))
                || !matches!(b.kind(), ExprKind::Relation(_) | ExprKind::Prime(_))
            {
                return None;
            }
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
            Some(s)
        }
        _ => None,
    }
}

/// `(field, domain)` index pairs for which a top-level fact (or `always`
/// fact) types the field as `field in domain -> ...` with `domain` a fixed,
/// non-changing relation: in every state the field's first column lies in
/// `domain`.
pub(crate) type TypedDomains = BTreeSet<(usize, usize)>;

pub(crate) fn typed_domains(facts: &Formula, all_rels: &[Relation]) -> TypedDomains {
    fn leftmost(e: &Expr) -> &Expr {
        match e.kind() {
            ExprKind::Binary(BinaryOp::Product, l, _) => leftmost(l),
            _ => e,
        }
    }
    let mut conjs = Vec::new();
    split_and(facts, &mut conjs);
    let mut out = BTreeSet::new();
    for c in &conjs {
        let body = match c.kind() {
            FormulaKind::Temporal(TemporalOp::Always, inner) => inner,
            _ => c,
        };
        if let FormulaKind::Subset(lhs, rhs) = body.kind()
            && let ExprKind::Relation(f) = lhs.kind()
            && matches!(rhs.kind(), ExprKind::Binary(BinaryOp::Product, _, _))
            && let ExprKind::Relation(d) = leftmost(rhs).kind()
            && !d.is_changing()
            && let (Some(fi), Some(di)) = (rel_idx(all_rels, f), rel_idx(all_rels, d))
        {
            out.insert((fi, di));
        }
    }
    out
}

/// The relations a frame-shaped formula (one `frame_relations_of` accepts)
/// fixes completely from one state to the next. `R' = R` fixes `R`;
/// `all x: D | x.f' = x.f` fixes `f` only when `D` is fixed and a fact types
/// `f` as `f in D -> ...`, so that no row of `f` lies outside `D` in either
/// state. A frame over part of `f`'s domain, or over a changing `D`, fixes
/// nothing: the rows outside `D` may still change.
fn exact_frames_of(f: &Formula, all_rels: &[Relation], typed: &TypedDomains) -> BTreeSet<usize> {
    let mut s = BTreeSet::new();
    match f.kind() {
        FormulaKind::Equal(a, b) => {
            if let Some(rel) = is_prime_eq_expr(a, b)
                && let Some(i) = rel_idx(all_rels, &rel)
            {
                s.insert(i);
            }
        }
        FormulaKind::And(fs) => {
            for sub in fs {
                s.extend(exact_frames_of(sub, all_rels, typed));
            }
        }
        FormulaKind::Quantified(Quantifier::All, decls, body) => {
            if let [decl] = decls.as_slice()
                && let ExprKind::Relation(dom) = decl.expr.kind()
                && !dom.is_changing()
                && let Some(di) = rel_idx(all_rels, dom)
            {
                let mut parts = Vec::new();
                split_and(body, &mut parts);
                for p in &parts {
                    if let FormulaKind::Equal(a, b) = p.kind()
                        && let Some(rel) = is_prime_eq_expr(a, b)
                        && let Some(fi) = rel_idx(all_rels, &rel)
                        && typed.contains(&(fi, di))
                    {
                        s.insert(fi);
                    }
                }
            }
        }
        _ => {}
    }
    s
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

/// Computes `(written, read, framed, uses_int)` for a transition arm, collecting
/// top-level framed relations (`same_U` / `U' = U`) separately from non-frame
/// written and read relations.
fn arm_written_and_read(
    arm: &Formula,
    all_rels: &[Relation],
    typed: &TypedDomains,
) -> (BTreeSet<usize>, BTreeSet<usize>, BTreeSet<usize>, bool) {
    let mut written = BTreeSet::new();
    let mut read = BTreeSet::new();
    let mut framed = BTreeSet::new();
    let mut uses_int = false;
    let mut dummy_univ = false;

    #[allow(clippy::too_many_arguments)]
    fn visit_arm(
        f: &Formula,
        all_rels: &[Relation],
        typed: &TypedDomains,
        written: &mut BTreeSet<usize>,
        read: &mut BTreeSet<usize>,
        framed: &mut BTreeSet<usize>,
        uses_int: &mut bool,
        dummy_univ: &mut bool,
    ) {
        if frame_relations_of(f, all_rels).is_some() {
            let exact = exact_frames_of(f, all_rels, typed);
            let mut primed = BTreeSet::new();
            collect_primed_formula_rels(f, all_rels, &mut primed);
            if !primed.is_subset(&exact) {
                // A partial frame, such as `all x: Sub | x.f' = x.f` with `f`
                // declared on a larger set, leaves the other rows of `f` free:
                // `f` is written, not framed.
                written.extend(primed.difference(&exact).copied());
                collect_formula_rels(f, all_rels, read, dummy_univ, uses_int);
            }
            framed.extend(exact);
            return;
        }
        match f.kind() {
            FormulaKind::And(fs) => {
                for sub in fs {
                    visit_arm(
                        sub, all_rels, typed, written, read, framed, uses_int, dummy_univ,
                    );
                }
            }
            FormulaKind::Quantified(Quantifier::Some, decls, body) => {
                for d in decls {
                    collect_expr_rels(&d.expr, all_rels, read, dummy_univ, uses_int);
                }
                visit_arm(
                    body, all_rels, typed, written, read, framed, uses_int, dummy_univ,
                );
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
        typed,
        &mut written,
        &mut read,
        &mut framed,
        &mut uses_int,
        &mut dummy_univ,
    );
    (written, read, framed, uses_int)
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

/// Projects `full_bounds` to only the relations referenced by `formula` (plus
/// `Int` when `formula` uses integers), for fact-free checks such as
/// `model.trivial_holds` (W27). Returns `None` if `formula` uses `univ`/`iden`
/// or mentions every relation in `full_bounds`.
pub(crate) fn project_bounds_for_formula(
    full_bounds: &Bounds,
    formula: &Formula,
) -> Option<Bounds> {
    let all_rels: Vec<Relation> = full_bounds.relations().cloned().collect();
    let mut keep = BTreeSet::new();
    let mut has_univ_or_iden = false;
    let mut uses_int = false;
    collect_formula_rels(
        formula,
        &all_rels,
        &mut keep,
        &mut has_univ_or_iden,
        &mut uses_int,
    );
    if has_univ_or_iden {
        return None;
    }
    if uses_int && let Some(ir) = all_rels.iter().position(|r| r.name() == "Int") {
        keep.insert(ir);
    }
    if keep.len() >= all_rels.len() {
        return None;
    }
    project_bounds(full_bounds, &all_rels, &keep, uses_int)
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
