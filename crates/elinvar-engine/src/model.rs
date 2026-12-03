//! The model builder (LOGIC.md section 12.9, R11): sets with a scope,
//! subsets, relations and fields, facts, and commands.

use crate::skolem::substitute_formula;
use crate::solve::{HoldsCore, Options, Outcome, StepLabel, check_with_solver, run_with_solver};
use elinvar_logic::{
    Bounds, Code, Decl, Error, Expr, ExprKind, Formula, Multiplicity, Place, Relation, Trace,
    TupleSet, Universe, Variable, evaluate_trace_at, evaluate_trace_expr_at,
};
use std::collections::BTreeMap;

/// The engine's own error codes, beside those of the logic.
pub const MODEL_CODES: &[Code] = &[
    Code::new(
        "model.bitwidth",
        "a command asks for a bitwidth above 16 in a model with integers, whose `Int` set would have 2^w atoms",
        "give the command a bitwidth from 1 to 16 with `bitwidth`",
    ),
    Code::new(
        "model.no_scope",
        "a command leaves a top-level set without a scope",
        "give the set a scope with `scope`, `scope_of`, or `exactly`",
    ),
    Code::new(
        "model.not_a_set",
        "a scope is given for something that is not a top-level set of the model, or an ordering for a set that changes over time",
        "give scopes only to the model's top-level sets",
    ),
    Code::new(
        "model.not_changing",
        "an action's effect names something that is not a changing relation of the model",
        "name a relation declared with `changing_field`, `changing_relation`, or `changing_subset`",
    ),
    Code::new(
        "model.changing_after_action",
        "a changing relation is declared after an action, so that action's frame misses it",
        "declare every changing relation before the first action",
    ),
    Code::new(
        "model.diff_mismatch",
        "two models being compared with `diff` do not declare the same signatures and fields with the same arities and mutability",
        "compare models that share the same signatures, fields, arities, and `var` declarations",
    ),
    Code::new(
        "model.trivial_holds",
        "a `check` assertion holds from the bounds alone without using any rule of the model",
        "check whether the promise is a tautology or restates a definition rather than testing a rule",
    ),
    Code::new(
        "model.vacuous_premise",
        "an implication promise's premise is never satisfied in any allowed case within the scope",
        "increase the scope or steps, or inspect why the premise can never happen",
    ),
    Code::new(
        "model.premise_unknown",
        "warning: a `check` of an implication holds, but whether its premise is ever satisfied was not settled within the budget for that question, so the `holds` may be vacuous",
        "raise `--budget` or `--timeout`, or lower the scope, and check again; or `run` the premise to see a case of it",
    ),
    Code::new(
        "model.invalid_steps",
        "a command asks for 0 steps; a trace needs at least 1 state",
        "use at least 1 step (`but 1 steps` or `--steps 1`)",
    ),
    Code::new(
        "model.scope_too_large",
        "a command asks for more atoms, or more possible tuples, than the bounded checker supports",
        "lower the command's scope (at most 4096 non-integer atoms, and 16777216 possible tuples over all relations)",
    ),
];

pub(crate) fn model_error(code: &'static str, message: String) -> Error {
    let fix = MODEL_CODES
        .iter()
        .find(|c| c.code == code)
        .map(|c| c.fix)
        .expect("every model error code is listed in MODEL_CODES");
    Error::with_fix(code, message, fix)
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum SetKind {
    Top,
    One,
    Sub { parent: usize, extends: bool },
}

#[derive(Clone, Debug)]
struct SetDecl {
    relation: Relation,
    kind: SetKind,
    is_abstract: bool,
    /// A subset declared to hold exactly one atom.
    one: bool,
    /// The set of integer atoms, `Int` (LOGIC.md 16.1): exactly the
    /// integers of the command's bitwidth.
    ints: bool,
    /// Where the set was declared, when known (such as model text).
    place: Option<Place>,
}

/// What an ordering orders: a set, or a subset of a union of sets, which
/// is a relation of one column over several (LOGIC.md 12.9).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Ordered {
    Set(usize),
    Union(usize),
}

#[derive(Clone, Debug)]
struct RelationDecl {
    relation: Relation,
    /// Each column, as the union of the sets it ranges over.
    columns: Vec<Vec<usize>>,
    multiplicity: Option<Multiplicity>,
    /// Where the relation was declared, when known (such as model text).
    place: Option<Place>,
}

/// A named step with parameters (LOGIC.md 13.5).
#[derive(Clone, Debug)]
pub struct Action {
    name: String,
    vars: Vec<Variable>,
    ranges: Vec<Expr>,
    formula: Formula,
}

impl Action {
    /// The action's name.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// That the action happens now with these arguments: its guard, its
    /// effects, and its frame.
    pub fn happens(&self, args: &[&Expr]) -> Formula {
        let map: Vec<(Variable, Expr)> = self
            .vars
            .iter()
            .cloned()
            .zip(args.iter().map(|&a| a.clone()))
            .collect();
        substitute_formula(&self.formula, &map, &mut BTreeMap::new())
    }

    /// That the action happens now with some arguments.
    fn happens_somehow(&self) -> Formula {
        if self.vars.is_empty() {
            return self.formula.clone();
        }
        let decls = self
            .vars
            .iter()
            .zip(&self.ranges)
            .map(|(v, r)| Decl::new(v, r))
            .collect();
        Formula::some(decls, &self.formula)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Effect {
    Add,
    Remove,
    Set,
}

/// What an action does: its guard and its effects (LOGIC.md 13.5).
#[derive(Debug, Default)]
pub struct Step {
    guards: Vec<Formula>,
    effects: Vec<(Expr, Effect, Expr)>,
}

impl Step {
    /// The action can happen only when `f` holds.
    pub fn when(&mut self, f: Formula) {
        self.guards.push(f);
    }

    /// `r' = r + e`, combined with the action's other effects on `r` in
    /// the order written.
    pub fn add(&mut self, r: &Expr, e: Expr) {
        self.effects.push((r.clone(), Effect::Add, e));
    }

    /// `r' = r - e`
    pub fn remove(&mut self, r: &Expr, e: Expr) {
        self.effects.push((r.clone(), Effect::Remove, e));
    }

    /// `r' = e`
    pub fn set(&mut self, r: &Expr, e: Expr) {
        self.effects.push((r.clone(), Effect::Set, e));
    }
}

/// One guard condition inside a step predicate (N11, N14).
#[derive(Clone, Debug)]
#[non_exhaustive]
pub struct StepGuard {
    /// Source-level condition label (or trigger name for SQL imports).
    pub label: String,
    /// Guard formula over the step's parameters.
    pub formula: Formula,
}

impl StepGuard {
    /// Creates a guard with its display label and formula.
    #[must_use]
    pub fn new(label: impl Into<String>, formula: Formula) -> StepGuard {
        StepGuard {
            label: label.into(),
            formula,
        }
    }
}

/// Structured decomposition of one step arm in a transition fact (N11, N14, W14).
#[derive(Clone, Debug)]
#[non_exhaustive]
pub struct StepSpec {
    /// Step predicate name (for example `release` or `insert_orders`).
    pub name: String,
    /// Quantified parameter variables (`some r: T_row | ...`).
    pub vars: Vec<Variable>,
    /// Parameter domains matching `vars`.
    pub ranges: Vec<Expr>,
    /// Individual guard conjuncts.
    pub guards: Vec<StepGuard>,
    /// Remaining effect and frame conjuncts.
    pub effect: Formula,
    /// Label of the transition fact this step belongs to (for example `fact Steps`).
    pub fact_name: String,
}

impl StepSpec {
    /// Builds a structured step specification.
    #[must_use]
    pub fn new(
        name: impl Into<String>,
        vars: Vec<Variable>,
        ranges: Vec<Expr>,
        guards: Vec<StepGuard>,
        effect: Formula,
        fact_name: impl Into<String>,
    ) -> StepSpec {
        StepSpec {
            name: name.into(),
            vars,
            ranges,
            guards,
            effect,
            fact_name: fact_name.into(),
        }
    }

    /// Quantifies `body` existentially over this step's parameters (`some v: r | body`).
    #[must_use]
    pub fn quantify(&self, body: Formula) -> Formula {
        if self.vars.is_empty() {
            body
        } else {
            let decls: Vec<Decl> = self
                .vars
                .iter()
                .zip(&self.ranges)
                .map(|(v, r)| Decl::new(v, r))
                .collect();
            Formula::some(decls, &body)
        }
    }

    /// Rebuilds the step arm with only the guards marked active.
    #[must_use]
    pub fn with_active_guards(&self, active: &[bool]) -> Formula {
        let mut parts = Vec::with_capacity(self.guards.len() + 1);
        for (g, &keep) in self.guards.iter().zip(active) {
            if keep {
                parts.push(g.formula.clone());
            }
        }
        parts.push(self.effect.clone());
        self.quantify(Formula::and_all(parts))
    }

    /// Full step arm (`some v: r | all_guards and effect`).
    #[must_use]
    pub fn full_arm(&self) -> Formula {
        let active = vec![true; self.guards.len()];
        self.with_active_guards(&active)
    }
}

/// A model: sets, relations, actions, and facts.
#[derive(Clone, Debug, Default)]
pub struct Model {
    sets: Vec<SetDecl>,
    relations: Vec<RelationDecl>,
    facts: Vec<(String, Formula)>,
    actions: Vec<Action>,
    /// Named step predicates registered solely for labelling trace steps (for
    /// example from Alloy text's `always (a[...] or b[...] or nothing)`),
    /// without adding any transition fact.
    step_labels: Vec<Action>,
    /// Structured step decompositions for fine-grained cores (N14), model-based
    /// test generation (N11), and model diagrams (W14).
    step_specs: Vec<StepSpec>,
    /// Unmodified/stutter arms per transition fact name (such as `nothing`),
    /// preserved when rebuilding a transition fact during guard refinement.
    transition_extras: BTreeMap<String, Vec<Formula>>,
    /// Orderings: the set, its `first` and `next`, and whether it is an enum
    /// ordering whose `one` extensions follow declaration order (LOGIC.md 12.9, B27).
    orderings: Vec<(Ordered, Relation, Relation, bool)>,
    errors: Vec<Error>,
}

/// An ordering of a set's atoms (LOGIC.md 12.9): `first` and `next`.
#[derive(Clone, Debug)]
pub struct Ordering {
    /// The set.
    pub set: Expr,
    /// Its first atom.
    pub first: Expr,
    /// Each atom to the one after it.
    pub next: Expr,
}

impl Model {
    /// An empty model.
    pub fn new() -> Model {
        Model::default()
    }

    fn add_set(&mut self, name: &str, kind: SetKind, is_abstract: bool) -> Expr {
        self.add_set_changing(name, kind, is_abstract, false)
    }

    fn note_changing(&mut self, name: &str) {
        if !self.actions.is_empty() {
            self.errors.push(model_error(
                "model.changing_after_action",
                format!("`{name}` is declared after an action"),
            ));
        }
    }

    fn add_set_changing(
        &mut self,
        name: &str,
        kind: SetKind,
        is_abstract: bool,
        changing: bool,
    ) -> Expr {
        let relation = if changing {
            self.note_changing(name);
            Relation::changing(name, 1)
        } else {
            Relation::unary(name)
        };
        let e = Expr::relation(&relation);
        self.sets.push(SetDecl {
            relation,
            kind,
            is_abstract,
            one: false,
            ints: false,
            place: None,
        });
        e
    }

    fn index_of(&self, e: &Expr) -> Option<usize> {
        match e.kind() {
            ExprKind::Relation(r) => self.sets.iter().position(|s| &s.relation == r),
            _ => None,
        }
    }

    /// A top-level set: its own atoms, as many as the command's scope.
    pub fn set(&mut self, name: &str) -> Expr {
        self.add_set(name, SetKind::Top, false)
    }

    /// A top-level set whose members may change from state to state; its
    /// atoms are fixed by the scope as any top-level set's are.
    pub fn changing_set(&mut self, name: &str) -> Expr {
        self.add_set_changing(name, SetKind::Top, false, true)
    }

    /// `Int`, the top-level set of integer atoms: in each command, exactly
    /// one atom for each integer of its bitwidth, named by the integer, from
    /// the least (LOGIC.md 12.9 and 16.1). The same set every time it is
    /// asked for.
    pub fn ints(&mut self) -> Expr {
        if let Some(s) = self.sets.iter().find(|s| s.ints) {
            return Expr::relation(&s.relation);
        }
        let e = self.add_set("Int", SetKind::Top, false);
        if let Some(s) = self.sets.last_mut() {
            s.ints = true;
        }
        e
    }

    /// A top-level set that is the union of the sets that extend it.
    pub fn abstract_set(&mut self, name: &str) -> Expr {
        self.add_set(name, SetKind::Top, true)
    }

    /// A top-level set of exactly one atom.
    pub fn one(&mut self, name: &str) -> Expr {
        self.add_set(name, SetKind::One, false)
    }

    fn parent(&self, parent: &Expr) -> usize {
        self.index_of(parent)
            .expect("the parent of a subset is a set of this model")
    }

    /// A subset of `parent`.
    ///
    /// # Panics
    ///
    /// If `parent` is not a set of this model: a mistake in the Rust that
    /// builds the model, found the first time it runs.
    pub fn subset(&mut self, name: &str, parent: &Expr) -> Expr {
        let parent = self.parent(parent);
        self.add_set(
            name,
            SetKind::Sub {
                parent,
                extends: false,
            },
            false,
        )
    }

    /// An extension of `parent` with exactly one atom: Alloy's `one sig X
    /// extends P`. Its parent's scope makes room for it (LOGIC.md 12.9).
    ///
    /// # Panics
    ///
    /// As [`Model::subset`].
    pub fn one_extends(&mut self, name: &str, parent: &Expr) -> Expr {
        let e = self.extends(name, parent);
        if let Some(s) = self.sets.last_mut() {
            s.one = true;
        }
        self.fact_named(format!("sig {name}"), e.one());
        e
    }

    /// A subset of `parent`, disjoint from the parent's other extensions.
    ///
    /// # Panics
    ///
    /// As [`Model::subset`].
    pub fn extends(&mut self, name: &str, parent: &Expr) -> Expr {
        let parent = self.parent(parent);
        self.add_set(
            name,
            SetKind::Sub {
                parent,
                extends: true,
            },
            false,
        )
    }

    /// A subset of `parent` that may change from state to state.
    ///
    /// # Panics
    ///
    /// As [`Model::subset`].
    pub fn changing_subset(&mut self, name: &str, parent: &Expr) -> Expr {
        let parent = self.parent(parent);
        self.add_set_changing(
            name,
            SetKind::Sub {
                parent,
                extends: false,
            },
            false,
            true,
        )
    }

    /// A relation over columns that may change from state to state.
    pub fn changing_relation(&mut self, name: &str, columns: &[&Expr]) -> Expr {
        self.add_relation_changing(name, columns, None, true)
    }

    /// A field that may change from state to state.
    pub fn changing_field(&mut self, name: &str, domain: &Expr, range: &Expr) -> Expr {
        self.add_relation_changing(name, &[domain, range], None, true)
    }

    /// A field with a multiplicity that may change from state to state; the
    /// multiplicity holds in every state.
    pub fn changing_field_with(
        &mut self,
        name: &str,
        domain: &Expr,
        multiplicity: Multiplicity,
        range: &Expr,
    ) -> Expr {
        self.add_relation_changing(name, &[domain, range], Some(multiplicity), true)
    }

    /// Every set and relation of the model, in declaration order, then the
    /// relations of orderings.
    pub fn relations(&self) -> Vec<Relation> {
        self.sets
            .iter()
            .map(|s| s.relation.clone())
            .chain(self.relations.iter().map(|r| r.relation.clone()))
            .chain(
                self.orderings
                    .iter()
                    .flat_map(|(_, f, n, _)| [f.clone(), n.clone()]),
            )
            .collect()
    }

    /// The top-level sets a relation's columns range over: a set's own top-
    /// level set, a relation's columns' (LOGIC.md 12.9). `None` for a
    /// relation that is not this model's.
    pub fn column_tops(&self, r: &Relation) -> Option<Vec<Expr>> {
        let top = |i: usize| Expr::relation(&self.sets[self.top(i)].relation);
        if let Some(i) = self.sets.iter().position(|s| &s.relation == r) {
            return Some(vec![top(i)]);
        }
        if let Some(d) = self.relations.iter().find(|d| &d.relation == r) {
            // A column over several top-level sets has none of its own.
            return d
                .columns
                .iter()
                .map(|c| {
                    let mut tops: Vec<usize> = c.iter().map(|&i| self.top(i)).collect();
                    tops.dedup();
                    match tops.as_slice() {
                        [one] => Some(top(*one)),
                        _ => None,
                    }
                })
                .collect();
        }
        self.orderings.iter().find_map(|(o, f, n, _)| {
            if f != r && n != r {
                return None;
            }
            // A union over several top-level sets has none of its own.
            let t = match *o {
                Ordered::Set(i) => top(i),
                Ordered::Union(j) => {
                    let mut tops: Vec<usize> = self.relations[j].columns[0]
                        .iter()
                        .map(|&i| self.top(i))
                        .collect();
                    tops.dedup();
                    match tops.as_slice() {
                        [one] => top(*one),
                        _ => return Some(None),
                    }
                }
            };
            Some(Some(if f == r { vec![t] } else { vec![t.clone(), t] }))
        })?
    }

    /// The top-level sets each of a relation's columns ranges over, by
    /// name and in declaration order, a union having several.
    pub fn column_sets(&self, r: &Relation) -> Option<Vec<Vec<String>>> {
        let name = |i: usize| self.sets[self.top(i)].relation.name().to_string();
        if let Some(d) = self.relations.iter().find(|d| &d.relation == r) {
            return Some(
                d.columns
                    .iter()
                    .map(|c| {
                        let mut tops: Vec<String> = Vec::new();
                        for &i in c {
                            let t = name(i);
                            if !tops.contains(&t) {
                                tops.push(t);
                            }
                        }
                        tops
                    })
                    .collect(),
            );
        }
        self.column_tops(r)
            .map(|t| t.iter().map(|e| vec![e.to_string()]).collect())
    }

    /// The top-level set a set of this model is inside.
    pub fn top_of(&self, set: &Expr) -> Option<Expr> {
        let i = self.index_of(set)?;
        Some(Expr::relation(&self.sets[self.top(i)].relation))
    }

    /// An ordering of a set (LOGIC.md 12.9). On a top-level set, its scope
    /// becomes exact, and `first` and `next` follow its atoms in order. On
    /// a set that extends or is `in` another, or a subset of a union made
    /// by `relation_over_unions` with one column, `first` and `next` are a
    /// total order of it that the solver finds, and its size is fixed as
    /// LOGIC.md 12.9 says. An ordering on a set that changes over time is
    /// `model.not_a_set`.
    ///
    /// # Panics
    ///
    /// If `set` is neither a set of this model nor such a subset of a
    /// union.
    pub fn ordering(&mut self, set: &Expr) -> Ordering {
        self.add_ordering(set, false)
    }

    /// An ordering for an `enum` set whose `one` extensions are fixed in
    /// declaration order (`BoundsComputer.java`, `isEnum`, B27).
    pub fn enum_ordering(&mut self, set: &Expr) -> Ordering {
        self.add_ordering(set, true)
    }

    fn add_ordering(&mut self, set: &Expr, is_enum: bool) -> Ordering {
        let union = match set.kind() {
            ExprKind::Relation(r) if self.index_of(set).is_none() => self
                .relations
                .iter()
                .position(|d| &d.relation == r && d.columns.len() == 1),
            _ => None,
        };
        let (ordered, relation, free) = match union {
            Some(j) => (Ordered::Union(j), self.relations[j].relation.clone(), true),
            None => {
                let i = self.parent(set);
                let sub = matches!(self.sets[i].kind, SetKind::Sub { .. });
                (Ordered::Set(i), self.sets[i].relation.clone(), sub)
            }
        };
        let name = relation.name().to_string();
        let first = Relation::unary(format!("{name}/first"));
        let next = Relation::binary(format!("{name}/next"));
        if free {
            if relation.is_changing() {
                self.errors.push(model_error(
                    "model.not_a_set",
                    format!("an ordering on `{name}`, which changes over time"),
                ));
            } else {
                // LOGIC.md 12.9: `first` and `next` are free, and a fact
                // makes them a total order of the set; each command makes
                // the set's size exact (`scope_facts`).
                let (s, f, nx) = (
                    Expr::relation(&relation),
                    Expr::relation(&first),
                    Expr::relation(&next),
                );
                let x = Variable::new("x");
                let xe = Expr::variable(&x);
                let order = Formula::and_all([
                    f.one(),
                    f.is_in(&s),
                    nx.is_in(&s.product(&s)),
                    nx.join(&f).no(),
                    Formula::all(
                        vec![Decl::new(&x, &s)],
                        &xe.join(&nx).lone().and(&nx.join(&xe).lone()),
                    ),
                    s.is_in(&f.join(&nx.reflexive_closure())),
                    nx.closure().intersection(&Expr::iden()).no(),
                ]);
                self.fact_named(format!("ordering {name}"), order);
            }
        }
        self.orderings
            .push((ordered, first.clone(), next.clone(), is_enum));
        Ordering {
            set: set.clone(),
            first: Expr::relation(&first),
            next: Expr::relation(&next),
        }
    }

    fn is_ordered(&self, i: usize) -> bool {
        self.orderings
            .iter()
            .any(|(o, _, _, _)| *o == Ordered::Set(i))
    }

    fn is_non_enum_ordered(&self, i: usize) -> bool {
        self.orderings
            .iter()
            .any(|(o, _, _, is_enum)| *o == Ordered::Set(i) && !*is_enum)
    }

    pub(crate) fn has_changing(&self) -> bool {
        !self.changing_relations().is_empty()
    }

    fn changing_relations(&self) -> Vec<Relation> {
        let sets = self.sets.iter().map(|s| &s.relation);
        let rels = self.relations.iter().map(|r| &r.relation);
        sets.chain(rels)
            .filter(|r| r.is_changing())
            .cloned()
            .collect()
    }

    /// An action: a named step with parameters, one per set in `params`
    /// (LOGIC.md 13.5). `body` gets the step and the parameters, and says
    /// when the action can happen and what it changes. Every changing
    /// relation it does not change stays as it was.
    pub fn action<const N: usize>(
        &mut self,
        name: &str,
        params: [&Expr; N],
        body: impl FnOnce(&mut Step, [Expr; N]),
    ) -> Action {
        let vars: Vec<Variable> = (0..N)
            .map(|i| Variable::new(format!("{name}.{i}")))
            .collect();
        let args: [Expr; N] = std::array::from_fn(|i| Expr::variable(&vars[i]));
        let mut step = Step::default();
        body(&mut step, args);
        let mut parts = step.guards;
        let changing = self.changing_relations();
        let mut changed: Vec<Relation> = Vec::new();
        for (target, _, _) in &step.effects {
            match target.kind() {
                ExprKind::Relation(r) if changing.contains(r) => {
                    if !changed.contains(r) {
                        changed.push(r.clone());
                    }
                }
                _ => self.errors.push(model_error(
                    "model.not_changing",
                    format!("the action `{name}` changes `{target}`"),
                )),
            }
        }
        for r in &changed {
            let current = Expr::relation(r);
            let mut next = current.clone();
            for (target, effect, e) in &step.effects {
                if matches!(target.kind(), ExprKind::Relation(t) if t == r) {
                    next = match effect {
                        Effect::Add => next.union(e),
                        Effect::Remove => next.difference(e),
                        Effect::Set => e.clone(),
                    };
                }
            }
            parts.push(current.prime().equals(&next));
        }
        for r in changing.iter().filter(|r| !changed.contains(r)) {
            let e = Expr::relation(r);
            parts.push(e.prime().equals(&e));
        }
        let action = Action {
            name: name.to_string(),
            vars,
            ranges: params.iter().map(|&p| p.clone()).collect(),
            formula: Formula::and_all(parts),
        };
        self.actions.push(action.clone());
        action
    }

    fn add_relation(
        &mut self,
        name: &str,
        columns: &[&Expr],
        multiplicity: Option<Multiplicity>,
    ) -> Expr {
        self.add_relation_changing(name, columns, multiplicity, false)
    }

    fn add_relation_changing(
        &mut self,
        name: &str,
        columns: &[&Expr],
        multiplicity: Option<Multiplicity>,
        changing: bool,
    ) -> Expr {
        let columns: Vec<Vec<usize>> = columns.iter().map(|c| vec![self.parent(c)]).collect();
        self.add_relation_columns(name, columns, multiplicity, changing)
    }

    /// A relation whose columns each range over a union of sets: Alloy's
    /// `f: set A + B` (LOGIC.md 15.1).
    ///
    /// # Panics
    ///
    /// If a column names a set that is not this model's, or is empty.
    pub fn relation_over_unions(
        &mut self,
        name: &str,
        columns: &[Vec<&Expr>],
        changing: bool,
    ) -> Expr {
        let columns: Vec<Vec<usize>> = columns
            .iter()
            .map(|c| {
                assert!(!c.is_empty(), "a column ranges over at least one set");
                c.iter().map(|e| self.parent(e)).collect()
            })
            .collect();
        self.add_relation_columns(name, columns, None, changing)
    }

    fn add_relation_columns(
        &mut self,
        name: &str,
        columns: Vec<Vec<usize>>,
        multiplicity: Option<Multiplicity>,
        changing: bool,
    ) -> Expr {
        let relation = if changing {
            self.note_changing(name);
            Relation::changing(name, columns.len())
        } else {
            Relation::new(name, columns.len())
        };
        let e = Expr::relation(&relation);
        self.relations.push(RelationDecl {
            relation,
            columns,
            multiplicity,
            place: None,
        });
        e
    }

    /// Records the source place of a set or relation declared on this model,
    /// so any bounds error on it points to that place rather than Elinvar's
    /// internal source.
    pub fn set_place(&mut self, expr: &Expr, place: Place) {
        if let ExprKind::Relation(rel) = expr.kind() {
            if let Some(s) = self.sets.iter_mut().find(|s| &s.relation == rel) {
                s.place = Some(place);
            } else if let Some(r) = self.relations.iter_mut().find(|r| &r.relation == rel) {
                r.place = Some(place);
            }
        }
    }

    /// A relation over the given columns, each a set of this model.
    ///
    /// # Panics
    ///
    /// If a column is not a set of this model.
    pub fn relation(&mut self, name: &str, columns: &[&Expr]) -> Expr {
        self.add_relation(name, columns, None)
    }

    /// A field from `domain` to `range`: each `x` of the domain is related
    /// to any number of the range.
    pub fn field(&mut self, name: &str, domain: &Expr, range: &Expr) -> Expr {
        self.add_relation(name, &[domain, range], None)
    }

    /// A field with a multiplicity: each `x` of the domain is related to
    /// `one`, `lone`, or `some` of the range.
    pub fn field_with(
        &mut self,
        name: &str,
        domain: &Expr,
        multiplicity: Multiplicity,
        range: &Expr,
    ) -> Expr {
        self.add_relation(name, &[domain, range], Some(multiplicity))
    }

    /// A fact: true in every instance.
    pub fn fact(&mut self, f: Formula) {
        let name = format!("fact {}", self.facts.len() + 1);
        self.facts.push((name, f));
    }

    /// A named fact: true in every instance, identified by `name` in
    /// unsat-core explanations ([`Command::explain_holds`]).
    pub fn fact_named(&mut self, name: impl Into<String>, f: Formula) {
        self.facts.push((name.into(), f));
    }

    /// The union of the top-level sets (LOGIC.md 12.9).
    pub fn univ(&self) -> Expr {
        let mut tops = self
            .sets
            .iter()
            .filter(|s| !matches!(s.kind, SetKind::Sub { .. }))
            .map(|s| Expr::relation(&s.relation));
        let first = tops.next().unwrap_or_else(Expr::none);
        tops.fold(first, |acc, s| acc.union(&s))
    }

    /// `iden` restricted to the builder's `univ`.
    pub fn iden(&self) -> Expr {
        self.univ().domain_restriction(&Expr::iden())
    }

    /// A command that looks for an instance of the facts and `f`.
    pub fn run(&self, f: &Formula) -> Command<'_> {
        Command::new(self, f.clone(), false)
    }

    /// A command that looks for a counterexample to `assertion` under the
    /// facts.
    pub fn check(&self, assertion: &Formula) -> Command<'_> {
        Command::new(self, assertion.clone(), true)
    }

    /// The facts the declarations imply, then the model's own.
    pub(crate) fn all_facts(&self) -> Formula {
        let mut fs = Vec::new();
        for i in 0..self.sets.len() {
            fs.extend(self.set_facts(i));
        }
        for r in &self.relations {
            fs.extend(self.field_facts(r));
        }
        fs.extend(self.step_fact());
        fs.extend(self.facts.iter().map(|(_, f)| f.clone()));
        Formula::and_all(fs)
    }

    /// Every fact of the model paired with a human-readable rule label, for
    /// unsat-core explanations: the facts of `all_facts`, grouped.
    pub(crate) fn named_facts(&self) -> Vec<(String, Formula)> {
        let mut out = Vec::new();
        for (i, s) in self.sets.iter().enumerate() {
            let parts = self.set_facts(i);
            if !parts.is_empty() {
                out.push((
                    format!("sig {}", s.relation.name()),
                    Formula::and_all(parts),
                ));
            }
        }
        for r in &self.relations {
            out.push((
                format!("field {}", r.relation.name()),
                Formula::and_all(self.field_facts(r)),
            ));
        }
        if let Some(f) = self.step_fact() {
            out.push(("actions".to_string(), f));
        }
        out.extend(self.facts.iter().cloned());
        out
    }

    /// `one A` for each set declared `one` (`one sig`, a member of an
    /// `enum`). The bounds alone make such a set exact, so no fact says it;
    /// `diff`, which compares facts, needs it said.
    pub(crate) fn one_set_facts(&self) -> Vec<Formula> {
        self.sets
            .iter()
            .filter(|s| s.kind == SetKind::One)
            .map(|s| Expr::relation(&s.relation).one())
            .collect()
    }

    /// The indices of the sets that extend set `i`, in declaration order.
    fn extensions(&self, i: usize) -> impl Iterator<Item = usize> + '_ {
        (0..self.sets.len()).filter(move |&j| {
            self.sets[j].kind
                == SetKind::Sub {
                    parent: i,
                    extends: true,
                }
        })
    }

    /// The facts set `i`'s declaration implies: inside its parent, its
    /// extensions disjoint, and, if abstract, the union of its extensions.
    fn set_facts(&self, i: usize) -> Vec<Formula> {
        let s = &self.sets[i];
        let e = Expr::relation(&s.relation);
        let mut fs = Vec::new();
        if let SetKind::Sub { parent, .. } = s.kind {
            let inside = e.is_in(&Expr::relation(&self.sets[parent].relation));
            // A changing set is inside its parent in every state.
            fs.push(if s.relation.is_changing() {
                inside.always()
            } else {
                inside
            });
        }
        let extensions: Vec<Expr> = self
            .extensions(i)
            .map(|j| Expr::relation(&self.sets[j].relation))
            .collect();
        for a in 0..extensions.len() {
            for b in a + 1..extensions.len() {
                fs.push(extensions[a].intersection(&extensions[b]).no());
            }
        }
        if s.is_abstract && !extensions.is_empty() {
            let union = extensions[1..]
                .iter()
                .fold(extensions[0].clone(), |acc, x| acc.union(x));
            fs.push(e.equals(&union));
        }
        fs
    }

    /// The facts a field's declaration implies: its typing and multiplicity.
    fn field_facts(&self, r: &RelationDecl) -> Vec<Formula> {
        let e = Expr::relation(&r.relation);
        let cols: Vec<Expr> = r
            .columns
            .iter()
            .map(|c| {
                let sets: Vec<Expr> = c
                    .iter()
                    .map(|&i| Expr::relation(&self.sets[i].relation))
                    .collect();
                sets[1..]
                    .iter()
                    .fold(sets[0].clone(), |acc, x| acc.union(x))
            })
            .collect();
        let product = cols[1..]
            .iter()
            .fold(cols[0].clone(), |acc, c| acc.product(c));
        let mut typing = vec![e.is_in(&product)];
        if let Some(m) = r.multiplicity {
            let x = Variable::new("x");
            typing.push(Formula::all(
                vec![Decl::new(&x, &cols[0])],
                &Expr::variable(&x).join(&e).apply_multiplicity(m),
            ));
        }
        // A changing relation is typed in every state.
        if r.relation.is_changing() {
            typing.into_iter().map(|t| t.always()).collect()
        } else {
            typing
        }
    }

    /// LOGIC.md 13.5: every step is an action, or nothing changes. `None`
    /// for a model without actions.
    fn step_fact(&self) -> Option<Formula> {
        if self.actions.is_empty() {
            return None;
        }
        let mut steps: Vec<Formula> = self.actions.iter().map(Action::happens_somehow).collect();
        steps.push(Formula::and_all(
            self.changing_relations()
                .iter()
                .map(|r| {
                    let e = Expr::relation(r);
                    e.prime().equals(&e)
                })
                .collect::<Vec<_>>(),
        ));
        Some(Formula::or_all(steps).always())
    }

    /// Registers a named step predicate for labelling trace steps in stories
    /// without adding a frame or transition fact to the model.
    pub fn register_step_label(
        &mut self,
        name: impl Into<String>,
        vars: Vec<Variable>,
        ranges: Vec<Expr>,
        formula: Formula,
    ) {
        self.step_labels.push(Action {
            name: name.into(),
            vars,
            ranges,
            formula,
        });
    }

    /// Registers a structured step decomposition (guards + effect) for
    /// per-guard unsat cores (N14), test generation (N11), and model diagrams (W14).
    pub fn register_step_spec(&mut self, spec: StepSpec) {
        self.step_specs.push(spec);
    }

    /// Records a non-decomposed arm (such as `nothing`) of transition fact
    /// `fact_name`, so rebuilding the transition fact during guard refinement
    /// preserves it.
    pub fn register_transition_extra(&mut self, fact_name: impl Into<String>, arm: Formula) {
        self.transition_extras
            .entry(fact_name.into())
            .or_default()
            .push(arm);
    }

    /// The structured step specifications registered on this model (N11, N14, W14).
    #[must_use]
    pub fn step_specs(&self) -> &[StepSpec] {
        &self.step_specs
    }

    /// Every fact of the model paired with its rule label (for `accepts` and
    /// diagnostic reporting, N12).
    #[must_use]
    pub fn all_facts_named(&self) -> Vec<(String, Formula)> {
        self.named_facts()
    }

    pub(crate) fn transition_extras_for(&self, fact_name: &str) -> &[Formula] {
        self.transition_extras
            .get(fact_name)
            .map_or(&[], Vec::as_slice)
    }

    pub(crate) fn replace_fact(&mut self, fact_name: &str, replacement: Formula) {
        for (name, f) in &mut self.facts {
            if name == fact_name {
                *f = replacement.clone();
            }
        }
    }

    /// Clones this model with initial-state constraints on changing relations
    /// removed (such as `fact StartEmpty` or the `init` conjunct of a
    /// transition fact), while keeping every `always` invariant, transition
    /// rule, and static-relation fact intact (B22).
    pub(crate) fn without_initial_constraints(&self) -> Model {
        let mut cloned = self.clone();
        for (_, f) in &mut cloned.facts {
            let mut parts = Vec::new();
            flatten_and_conjuncts(f, &mut parts);
            let kept: Vec<Formula> = parts
                .into_iter()
                .filter(|p| {
                    matches!(
                        p.kind(),
                        elinvar_logic::FormulaKind::Temporal(elinvar_logic::TemporalOp::Always, _)
                    ) || !formula_mentions_changing(p)
                })
                .collect();
            *f = if kept.is_empty() {
                Formula::truth()
            } else {
                Formula::and_all(kept)
            };
        }
        cloned
    }

    /// The sets declared on this model (name, parent name if any, changing).
    #[must_use]
    pub fn set_summaries(&self) -> Vec<(String, Option<String>, bool)> {
        self.sets
            .iter()
            .filter(|s| !s.ints)
            .map(|s| {
                let parent = match s.kind {
                    SetKind::Sub { parent, .. } => {
                        Some(self.sets[parent].relation.name().to_string())
                    }
                    _ => None,
                };
                (
                    s.relation.name().to_string(),
                    parent,
                    s.relation.is_changing(),
                )
            })
            .collect()
    }

    /// The fields/relations declared on this model (name, column set names, changing).
    #[must_use]
    pub fn relation_summaries(&self) -> Vec<(String, Vec<String>, bool)> {
        self.relations
            .iter()
            .map(|r| {
                let cols = r
                    .columns
                    .iter()
                    .map(|c| {
                        c.iter()
                            .map(|&i| self.sets[i].relation.name())
                            .collect::<Vec<_>>()
                            .join(" + ")
                    })
                    .collect();
                (
                    r.relation.name().to_string(),
                    cols,
                    r.relation.is_changing(),
                )
            })
            .collect()
    }

    /// The top-level set a set's atoms come from.
    fn top(&self, mut i: usize) -> usize {
        while let SetKind::Sub { parent, .. } = self.sets[i].kind {
            i = parent;
        }
        i
    }
}

/// An iterator over every instance (or trace) of a [`Command`] up to symmetry
/// breaking (N16). Call [`InstanceIter::hit_budget`] after iteration to check
/// whether enumeration finished completely or stopped at the solver budget.
#[must_use]
pub struct InstanceIter {
    finder: crate::solve::Finder,
    done: bool,
    hit_budget: bool,
}

impl InstanceIter {
    /// Whether enumeration stopped because the solver budget ran out rather
    /// than exhausting all instances.
    #[must_use]
    pub fn hit_budget(&self) -> bool {
        self.hit_budget
    }
}

impl Iterator for InstanceIter {
    type Item = crate::solve::Next;

    fn next(&mut self) -> Option<Self::Item> {
        if self.done {
            return None;
        }
        match self.finder.next_instance() {
            crate::solve::Next::Done => {
                self.done = true;
                None
            }
            crate::solve::Next::Unknown => {
                self.done = true;
                self.hit_budget = true;
                None
            }
            item => Some(item),
        }
    }
}

/// A `run` or `check` with its scope.
#[derive(Clone, Debug)]
#[must_use]
pub struct Command<'m> {
    pub(crate) model: &'m Model,
    pub(crate) formula: Formula,
    pub(crate) is_check: bool,
    pub(crate) name: String,
    default_scope: Option<usize>,
    /// The bitwidth of the integers (LOGIC.md 16.1).
    bitwidth: u32,
    scopes: Vec<(Expr, usize, bool)>,
    pub(crate) options: Options,
    /// Errors of this command alone, such as a scope a reader of model
    /// text could not give it.
    errors: Vec<Error>,
    /// Non-fatal warnings attached to this command (such as wrapped integer
    /// literals or unconstrained `var` relations).
    pub(crate) warnings: Vec<Error>,
    /// Optional `expect 0` / `expect 1` annotation from model text (W16).
    pub(crate) expect: Option<u64>,
    /// Optional k-induction depth (`Some(k)` for `by induction [k]`, N9).
    pub(crate) inductive: Option<usize>,
    /// Optional helper invariants assumed and proved jointly (`using Q`, N9).
    pub(crate) using_invariants: Vec<Formula>,
    /// Whether to shrink found counterexamples or instances (W13; true for
    /// `check`, false by default for `run`).
    pub(crate) shrink: bool,
    /// Facts specific to this command (such as `seq/Int` bounds).
    extra_facts: Vec<(String, Formula)>,
    /// Step labels specific to this command's own trace formula (B12), tried
    /// before model-wide `step_labels` so two designs in one file never steal
    /// each other's step names.
    pub(crate) extra_step_labels: Vec<Action>,
    /// Internal replacement for `model.all_facts()` used by `diff` when
    /// one-step transition reduction drops unchanged transition arms (W25).
    override_model_facts: Option<Formula>,
    /// Internal flag to skip `holds_warnings` on internal `diff` checks (W25).
    pub(crate) skip_holds_warnings: bool,
}

impl<'m> Command<'m> {
    fn new(model: &'m Model, formula: Formula, is_check: bool) -> Command<'m> {
        Command {
            model,
            formula,
            is_check,
            name: String::new(),
            default_scope: None,
            bitwidth: elinvar_logic::DEFAULT_BITWIDTH,
            scopes: Vec::new(),
            options: Options::default(),
            errors: Vec::new(),
            warnings: Vec::new(),
            expect: None,
            inductive: None,
            using_invariants: Vec::new(),
            shrink: is_check,
            extra_facts: Vec::new(),
            extra_step_labels: Vec::new(),
            override_model_facts: None,
            skip_holds_warnings: false,
        }
    }

    pub(crate) fn with_override_model_facts(mut self, facts: Formula) -> Command<'m> {
        self.override_model_facts = Some(facts);
        self
    }

    pub(crate) fn without_holds_warnings(mut self) -> Command<'m> {
        self.skip_holds_warnings = true;
        self
    }

    /// Registers a named step predicate scoped to this command alone (B12).
    pub fn with_step_label(
        mut self,
        name: impl Into<String>,
        vars: Vec<Variable>,
        ranges: Vec<Expr>,
        formula: Formula,
    ) -> Command<'m> {
        self.extra_step_labels.push(Action {
            name: name.into(),
            vars,
            ranges,
            formula,
        });
        self
    }

    /// Enables or disables shrinking of found instances or counterexamples
    /// (W13). Defaults to `true` for `check` and `false` for `run`.
    pub fn shrink(mut self, yes: bool) -> Command<'m> {
        self.shrink = yes;
        self
    }

    /// Proves a `check` of `always P` for any number of steps within the scope
    /// using k-induction (`k >= 1`, N9). If the inductive step fails from a
    /// possibly unreachable state, falls back to bounded trace checking with a
    /// note in the result.
    pub fn by_induction(mut self, k: usize) -> Command<'m> {
        self.inductive = Some(k.max(1));
        self
    }

    /// Adds a helper invariant `Q` (for `by induction ... using Q`, N9) that is
    /// proved jointly with the target promise so that a false helper can never
    /// produce a false proof.
    pub fn using_invariant(mut self, invariant: Formula) -> Command<'m> {
        self.using_invariants.push(invariant);
        self
    }

    /// Records the command's expected outcome (`0` for no instance/counterexample,
    /// `1` for an instance/counterexample).
    pub fn expect(mut self, expect: u64) -> Command<'m> {
        self.expect = Some(expect);
        self
    }

    /// Attaches a non-fatal warning to this command's report.
    pub fn with_warning(mut self, warning: Error) -> Command<'m> {
        self.warnings.push(warning);
        self
    }

    /// Adds a command-specific fact (used, for example, for `seq/Int` bounds).
    pub fn with_fact(mut self, name: impl Into<String>, f: Formula) -> Command<'m> {
        self.extra_facts.push((name.into(), f));
        self
    }

    /// The command's name, used in its result and story.
    pub fn named(mut self, name: &str) -> Command<'m> {
        self.name = name.to_string();
        self
    }

    /// The scope this command gives set `i` itself, the last one given
    /// winning: the most atoms and whether that is exact (LOGIC.md 12.9).
    fn own_scope(&self, i: usize) -> Option<(usize, bool)> {
        self.scopes
            .iter()
            .rev()
            .find(|(e, _, _)| self.model.index_of(e) == Some(i))
            .map(|&(_, k, exact)| (k, exact))
    }

    /// The size of top-level set `i` under this command (LOGIC.md 12.9):
    /// the most atoms and whether that is exact, or `None` without a scope.
    fn size_of(&self, i: usize) -> Option<(usize, bool)> {
        let m = self.model;
        let s = &m.sets[i];
        let own = self.own_scope(i);
        let ordered = m.is_ordered(i);
        // `one` subsets must fit, as Alloy's ScopeComputer.computeLowerBound
        // makes them.
        let ones = (0..m.sets.len())
            .filter(|&j| j != i && m.sets[j].one && m.top(j) == i)
            .count();
        let children: Vec<usize> = m.extensions(i).collect();
        let all_one = !children.is_empty() && children.iter().all(|&c| m.sets[c].one);
        // Exactly scoped extensions must fit, as `one` ones do.
        let exact_below: usize = children
            .iter()
            .filter_map(|&c| self.own_scope(c))
            .filter(|&(_, exact)| exact)
            .map(|(k, _)| k)
            .sum();
        // derive_abstract_scope: an abstract set without a scope of its own,
        // each of whose extensions has a scope or is `one`, has their sum.
        let children_sum: Option<usize> = children
            .iter()
            .map(|&c| {
                if m.sets[c].one {
                    Some(1)
                } else {
                    self.own_scope(c).map(|(k, _)| k)
                }
            })
            .sum();
        if s.ints {
            return Some((1usize << self.bitwidth.min(16), true));
        }
        let (k, exact) = match (&s.kind, own, self.default_scope) {
            (SetKind::One, _, _) => (1, true),
            (SetKind::Sub { .. }, _, _) => return None,
            (SetKind::Top, Some((k, exact)), _) => (k, exact || ordered),
            // ScopeComputer.derive_abstract_scope: an abstract set without
            // its own scope, whose extensions are all `one`, has their sum.
            (SetKind::Top, None, _) if s.is_abstract && all_one => (children.len(), true),
            (SetKind::Top, None, _)
                if s.is_abstract && !children.is_empty() && children_sum.is_some() =>
            {
                (children_sum.unwrap_or(0), ordered)
            }
            (SetKind::Top, None, Some(k)) => (k, ordered),
            (SetKind::Top, None, None) => return None,
        };
        Some((k.max(ones + exact_below), exact))
    }

    /// ScopeComputer.derive_abstract_scope's second rule: an abstract set with
    /// a scope, all of whose extensions but one have a scope and none is
    /// `one`, gives the one left the difference (LOGIC.md 12.9).
    fn derived_scopes(&self) -> Vec<(Expr, usize, bool)> {
        let m = self.model;
        let own = |j: usize| self.own_scope(j).map(|(k, _)| k);
        let mut out = Vec::new();
        for (i, s) in m.sets.iter().enumerate() {
            if !s.is_abstract {
                continue;
            }
            let Some(total) = own(i) else { continue };
            let children: Vec<usize> = m.extensions(i).collect();
            let missing: Vec<usize> = children
                .iter()
                .copied()
                .filter(|&j| own(j).is_none() && !m.sets[j].one)
                .collect();
            if let [j] = missing.as_slice() {
                let given: usize = children
                    .iter()
                    .filter(|&&c| c != *j)
                    .map(|&c| {
                        if m.sets[c].one {
                            1
                        } else {
                            own(c).unwrap_or(0)
                        }
                    })
                    .sum();
                out.push((
                    Expr::relation(&m.sets[*j].relation),
                    total.saturating_sub(given),
                    false,
                ));
            }
        }
        out
    }

    /// The facts of this command: the model's, and for each set that extends
    /// another and has a scope, that it has at most (or exactly) that many
    /// atoms, stated as Alloy's `BoundsComputer.size` states it at `59ba203`
    /// (LOGIC.md 12.9).
    pub fn facts(&self) -> Formula {
        self.facts_for(None)
    }

    pub(crate) fn facts_for(&self, bounds: Option<&Bounds>) -> Formula {
        let base = self
            .override_model_facts
            .clone()
            .unwrap_or_else(|| self.model.all_facts());
        let mut fs = vec![base];
        fs.extend(self.scope_facts(bounds).into_iter().map(|(_, f)| f));
        fs.extend(self.extra_facts.iter().map(|(_, f)| f.clone()));
        Formula::and_all(fs)
    }

    /// The size facts of the scoped extensions, labelled `scope <set>`, for
    /// `facts_for` and `explain_holds`.
    fn scope_facts(&self, bounds: Option<&Bounds>) -> Vec<(String, Formula)> {
        let m = self.model;
        let mut out = Vec::new();
        let mut done: Vec<usize> = Vec::new();
        let mut scopes: Vec<(Expr, usize, bool)> = self.scopes.clone();
        scopes.extend(self.derived_scopes());
        for (e, k, exact) in scopes.iter().rev() {
            let Some(i) = m.index_of(e) else { continue };
            if done.contains(&i) || !matches!(m.sets[i].kind, SetKind::Sub { extends: true, .. }) {
                continue;
            }
            done.push(i);
            // An exact bound of size `k` already enforces `exactly k`.
            if *exact
                && let Some(b) = bounds
                && let (Some(lo), Some(hi)) =
                    (b.lower(&m.sets[i].relation), b.upper(&m.sets[i].relation))
                && lo == hi
                && lo.len() == *k
            {
                continue;
            }
            // LOGIC.md 12.9: a scope no smaller than the set's upper bound
            // says nothing, as Alloy's BoundsComputer adds no fact when
            // `upper.size() <= n`. Without bounds, the top-level set's atoms,
            // which hold that upper bound, stand in for it.
            let room = match bounds.and_then(|b| b.upper(&m.sets[i].relation)) {
                Some(upper) => upper.len(),
                None => self.size_of(m.top(i)).map_or(0, |(n, _)| n),
            };
            if !*exact && *k >= room {
                continue;
            }
            out.push((
                format!("scope {}", m.sets[i].relation.name()),
                size_fact(e, *k, *exact),
            ));
        }
        out.extend(self.ordering_sizes(bounds));
        out
    }

    /// LOGIC.md 12.9: the sizes orderings fix. util/ordering's parameter is
    /// `exactly elem`, so a set that extends another has exactly its own
    /// scope, or else its top-level set's. A set `in` another is exact only
    /// as Pardinus's `SymmetryBreaker.breakTotalOrder` at `d3e7aea` makes
    /// it: when its upper bound lies in one part of the universe that no
    /// ordering before it has taken, it is that upper bound. The parts are
    /// those of the bounds without the orderings' own relations, which
    /// Alloy does not fix in advance, and the orderings are taken in the
    /// order the model declares them.
    fn ordering_sizes(&self, bounds: Option<&Bounds>) -> Vec<(String, Formula)> {
        let m = self.model;
        let mut out = Vec::new();
        let computed;
        let bounds = match bounds {
            Some(b) => Some(b),
            None => {
                computed = self.bounds().ok();
                computed.as_ref()
            }
        };
        let own: Vec<&Relation> = m.orderings.iter().flat_map(|(_, f, n, _)| [f, n]).collect();
        let mut parts = bounds
            .map(|b| crate::symmetry::partition_without(b, &own))
            .unwrap_or_default();
        for (o, _, _, _) in &m.orderings {
            let (relation, kind) = match *o {
                Ordered::Set(i) => (&m.sets[i].relation, Some((i, &m.sets[i].kind))),
                Ordered::Union(j) => (&m.relations[j].relation, None),
            };
            let upper: Vec<u64> = bounds
                .and_then(|b| b.upper(relation))
                .map(|t| t.indices().collect())
                .unwrap_or_default();
            let part = upper
                .first()
                .and_then(|a| parts.iter().position(|p| p.contains(a)))
                .filter(|&k| upper.iter().all(|a| parts[k].contains(a)));
            // A set that extends another has atoms of its own in Alloy,
            // and so a part of its own, which nothing else is inside.
            let extends = matches!(kind, Some((_, SetKind::Sub { extends: true, .. })));
            if let Some(k) = part
                && !extends
            {
                parts.remove(k);
            }
            let k = match kind {
                Some((i, SetKind::Sub { extends: true, .. })) => match self.own_scope(i) {
                    Some((k, _)) => Some(k),
                    None => self.size_of(m.top(i)).map(|(k, _)| k),
                },
                Some((_, SetKind::Sub { .. })) | None => part.map(|_| upper.len()),
                Some(_) => None,
            };
            if let Some(k) = k {
                let e = Expr::relation(relation);
                out.push((
                    format!("ordering {}", relation.name()),
                    size_fact(&e, k, true),
                ));
            }
        }
        out
    }

    /// The top-level sets with the scope this command gives them: the set,
    /// its name, the most atoms, and whether that number is exact (as it
    /// is for a `one` set). A set without a scope is left out.
    pub(crate) fn top_sizes(&self) -> Vec<(Expr, String, usize, bool)> {
        let m = self.model;
        m.sets
            .iter()
            .enumerate()
            .filter_map(|(i, s)| {
                let (k, exact) = self.size_of(i)?;
                Some((
                    Expr::relation(&s.relation),
                    s.relation.name().to_string(),
                    k,
                    exact,
                ))
            })
            .collect()
    }

    /// The same command with set `set` given at most `k` atoms.
    pub(crate) fn with_scope(&self, set: &Expr, k: usize) -> Command<'m> {
        self.clone().scope_of(set, k)
    }

    /// At most `k` atoms in every top-level set without its own scope.
    pub fn scope(mut self, k: usize) -> Command<'m> {
        self.default_scope = Some(k);
        self
    }

    /// At most `k` atoms in `set`.
    pub fn scope_of(mut self, set: &Expr, k: usize) -> Command<'m> {
        self.scopes.push((set.clone(), k, false));
        self
    }

    /// Exactly `k` atoms in `set`.
    pub fn exactly(mut self, set: &Expr, k: usize) -> Command<'m> {
        self.scopes.push((set.clone(), k, true));
        self
    }

    /// Integers of `w` bits (LOGIC.md 16.1); 4 by default, as in Alloy.
    pub fn bitwidth(mut self, w: u32) -> Command<'m> {
        self.bitwidth = w;
        self
    }

    /// At most `n` states in a trace (LOGIC.md 13.4).
    pub fn steps(mut self, n: usize) -> Command<'m> {
        self.options.steps = n;
        self
    }

    /// Whether a trace shows what this command looks for: for `check`, the
    /// facts hold and the assertion fails; for `run`, the facts and the
    /// formula hold. The agent suite replays an agent's answer so (DESIGN.md
    /// section 9.8). A static instance is a trace of one state.
    pub fn witnessed_by(&self, trace: &Trace) -> Result<bool, Vec<Error>> {
        let facts = self.facts();
        let f = if self.is_check {
            facts.and(&self.formula.not())
        } else {
            facts.and(&self.formula)
        };
        elinvar_logic::evaluate_trace(trace, &f)
    }

    /// The same command with an error of its own, reported when it runs.
    pub fn with_error(mut self, e: Error) -> Command<'m> {
        self.errors.push(e);
        self
    }

    /// Another budget for each solve, keeping the other options.
    pub fn budget(mut self, budget: crate::sat::Budget) -> Command<'m> {
        self.options.budget = budget;
        self
    }

    /// Slicing on or off (DESIGN.md section 7.9); on by default.
    pub fn slicing(mut self, on: bool) -> Command<'m> {
        self.options.slicing = on;
        self
    }

    /// Symmetry breaking on or off (DESIGN.md section 7.5); on by default.
    pub fn symmetry_breaking(mut self, on: bool) -> Command<'m> {
        self.options.symmetry_breaking = on;
        self
    }

    /// Maximum entries compared per symmetry pair (default 20, as in Alloy).
    pub fn predicate_length(mut self, length: usize) -> Command<'m> {
        self.options.predicate_length = length;
        self
    }

    /// Forbid signed integer overflow (Alloy `noOverflow`); off by default.
    pub fn no_overflow(mut self, on: bool) -> Command<'m> {
        self.options.no_overflow = on;
        self
    }

    /// Search options: symmetry breaking and the budget.
    pub fn options(mut self, options: Options) -> Command<'m> {
        self.options = options;
        self
    }

    /// The bounds the scopes give (LOGIC.md 12.9).
    ///
    /// Errors: `model.no_scope`, `model.not_a_set`.
    pub fn bounds(&self) -> Result<Bounds, Vec<Error>> {
        let (sizes, has_ints) = self.validate_bounds_inputs()?;
        let (u, ranges) = self.build_universe(&sizes, has_ints)?;
        let (set_lower, set_upper) = self.compute_set_bounds(&sizes, &ranges);
        let mut b = Bounds::new(&u);
        self.bind_sets(&mut b, &u, &set_lower, &set_upper)?;
        self.bind_relations(&mut b, &u, &set_upper)?;
        self.bind_orderings(&mut b, &u, &ranges)?;
        Ok(b)
    }

    #[allow(clippy::type_complexity)]
    fn validate_bounds_inputs(&self) -> Result<(Vec<(usize, bool)>, bool), Vec<Error>> {
        let m = self.model;
        let mut errors = m.errors.clone();
        errors.extend(self.errors.iter().cloned());
        let mut sizes: Vec<(usize, bool)> = Vec::new();
        for (i, s) in m.sets.iter().enumerate() {
            let size = match (&s.kind, self.size_of(i)) {
                (SetKind::Sub { .. }, _) => (0, false),
                (_, Some(size)) => size,
                (_, None) => {
                    errors.push(model_error(
                        "model.no_scope",
                        format!("`{}` has no scope", s.relation),
                    ));
                    (0, false)
                }
            };
            sizes.push(size);
        }
        for (e, _, _) in &self.scopes {
            // A top-level set, or one that extends another (LOGIC.md 12.9).
            let top = m
                .index_of(e)
                .is_some_and(|i| !matches!(m.sets[i].kind, SetKind::Sub { extends: false, .. }));
            if !top {
                errors.push(model_error(
                    "model.not_a_set",
                    format!("`{e}` is given a scope but is not a top-level set of the model"),
                ));
            }
        }
        let has_ints = m.sets.iter().any(|s| s.ints);
        if has_ints && self.bitwidth > 16 {
            errors.push(model_error(
                "model.bitwidth",
                format!(
                    "a bitwidth of {} would give `Int` 2^{} atoms",
                    self.bitwidth, self.bitwidth
                ),
            ));
        }
        if self.options.steps == 0 {
            errors.push(model_error(
                "model.invalid_steps",
                "a command asks for 0 steps; a trace needs at least 1 state".to_string(),
            ));
        }
        // B35: reject absurdly large scopes before allocating atom pools.
        const MAX_SCOPE_ATOMS: usize = 4096;
        let non_int_atoms: usize = m
            .sets
            .iter()
            .zip(&sizes)
            .filter(|(s, _)| !s.ints && !matches!(s.kind, SetKind::Sub { .. }))
            .fold(0usize, |acc, (_, &(k, _))| acc.saturating_add(k));
        if non_int_atoms > MAX_SCOPE_ATOMS {
            errors.push(model_error(
                "model.scope_too_large",
                format!("scope asks for {non_int_atoms} atoms (maximum is {MAX_SCOPE_ATOMS})"),
            ));
        }
        if !errors.is_empty() {
            return Err(errors);
        }
        Ok((sizes, has_ints))
    }

    fn build_universe(
        &self,
        sizes: &[(usize, bool)],
        has_ints: bool,
    ) -> Result<(Universe, Vec<std::ops::Range<u64>>), Vec<Error>> {
        let m = self.model;
        let mut names = Vec::new();
        let mut ranges = Vec::new();
        let mut ints: Vec<(String, i64)> = Vec::new();
        for (s, &(k, _)) in m.sets.iter().zip(sizes) {
            let start = names.len() as u64;
            if s.ints {
                // LOGIC.md 16.1: one atom per integer, named by it.
                let least = -(1i64 << (self.bitwidth.max(1) - 1));
                for j in 0..k as i64 {
                    let name = (least + j).to_string();
                    ints.push((name.clone(), least + j));
                    names.push(name);
                }
            } else if !matches!(s.kind, SetKind::Sub { .. }) {
                for j in 0..k {
                    names.push(format!("{}{j}", s.relation.name()));
                }
            }
            ranges.push(start..names.len() as u64);
        }
        if names.is_empty() {
            names.push("unused".to_string());
        }
        let strip = |mut e: Error| {
            e.place = None;
            vec![e]
        };
        let u = Universe::new(names).map_err(strip)?;
        let u = if has_ints || self.bitwidth != elinvar_logic::DEFAULT_BITWIDTH {
            let pairs: Vec<(&str, i64)> = ints.iter().map(|(n, v)| (n.as_str(), *v)).collect();
            u.with_ints(self.bitwidth, &pairs).map_err(strip)?
        } else {
            u
        };
        Ok((u, ranges))
    }

    fn compute_set_bounds(
        &self,
        sizes: &[(usize, bool)],
        ranges: &[std::ops::Range<u64>],
    ) -> (Vec<Vec<u64>>, Vec<Vec<u64>>) {
        let m = self.model;
        // Tight lower and upper atom lists per set (LOGIC.md 12.9): static
        // exact extensions of an unordered top-level set get disjoint exact
        // atoms, as Alloy's BoundsComputer assigns them.
        let mut set_lower: Vec<Vec<u64>> = (0..m.sets.len())
            .map(|i| {
                if sizes[i].1 {
                    ranges[i].clone().collect()
                } else {
                    Vec::new()
                }
            })
            .collect();
        let mut set_upper: Vec<Vec<u64>> = (0..m.sets.len())
            .map(|i| ranges[m.top(i)].clone().collect())
            .collect();
        for (top, s) in m.sets.iter().enumerate() {
            if matches!(s.kind, SetKind::Sub { .. }) || m.is_non_enum_ordered(top) || s.ints {
                continue;
            }
            if let Some((lo, hi)) = self.extends_bounds(top, ranges[top].clone(), sizes[top].1) {
                for (i, atoms) in lo {
                    set_lower[i] = atoms;
                }
                for (i, atoms) in hi {
                    set_upper[i] = atoms;
                }
            }
        }
        for (i, s) in m.sets.iter().enumerate() {
            if let SetKind::Sub {
                parent,
                extends: false,
            } = s.kind
            {
                set_upper[i] = set_upper[parent].clone();
            }
        }
        (set_lower, set_upper)
    }

    fn bind_sets(
        &self,
        b: &mut Bounds,
        u: &Universe,
        set_lower: &[Vec<u64>],
        set_upper: &[Vec<u64>],
    ) -> Result<(), Vec<Error>> {
        let make_set = |atoms: &[u64]| -> Result<TupleSet, Error> {
            let mut t = TupleSet::empty(u, 1)?;
            for &a in atoms {
                t.insert_index(a)?;
            }
            Ok(t)
        };
        let at_place = |place: &Option<Place>| {
            let p = place.clone();
            move |mut e: Error| {
                e.place = p;
                vec![e]
            }
        };
        for (i, s) in self.model.sets.iter().enumerate() {
            let lower = make_set(&set_lower[i]).map_err(at_place(&s.place))?;
            let upper = make_set(&set_upper[i]).map_err(at_place(&s.place))?;
            b.bound(&s.relation, lower, upper)
                .map_err(at_place(&s.place))?;
        }
        Ok(())
    }

    fn bind_relations(
        &self,
        b: &mut Bounds,
        u: &Universe,
        set_upper: &[Vec<u64>],
    ) -> Result<(), Vec<Error>> {
        let m = self.model;
        let n = u.size() as u64;
        let at_place = |place: &Option<Place>| {
            let p = place.clone();
            move |mut e: Error| {
                e.place = p;
                vec![e]
            }
        };
        // Each possible tuple of a relation is a solver variable, so a
        // relation of high arity at a large scope would exhaust memory before
        // any budget is consulted (AGENTS.md law 22). Count them first.
        const MAX_UPPER_TUPLES: u64 = 1 << 24;
        let column_atoms = |c: &[usize]| -> u64 {
            let mut atoms: Vec<u64> = c
                .iter()
                .flat_map(|&i| set_upper[i].iter().copied())
                .collect();
            atoms.sort_unstable();
            atoms.dedup();
            atoms.len() as u64
        };
        let mut total: u64 = 0;
        for r in &m.relations {
            let tuples = r
                .columns
                .iter()
                .fold(1u64, |acc, c| acc.saturating_mul(column_atoms(c)));
            total = total.saturating_add(tuples);
            if total > MAX_UPPER_TUPLES {
                let mut e = model_error(
                    "model.scope_too_large",
                    format!(
                        "the scope gives {} possible tuples over the relations up to `{}`, \
                         which has {tuples} (maximum is {MAX_UPPER_TUPLES})",
                        total,
                        r.relation.name()
                    ),
                );
                e.place = r.place.clone();
                return Err(vec![e]);
            }
        }
        for r in &m.relations {
            let mut upper = TupleSet::empty(u, r.columns.len()).map_err(at_place(&r.place))?;
            let mut indices = vec![0u64];
            for c in &r.columns {
                let mut atoms: Vec<u64> = Vec::new();
                for &i in c {
                    for &a in &set_upper[i] {
                        if !atoms.contains(&a) {
                            atoms.push(a);
                        }
                    }
                }
                atoms.sort_unstable();
                indices = indices
                    .iter()
                    .flat_map(|&i| atoms.iter().map(move |&a| i * n + a))
                    .collect();
            }
            for i in indices {
                upper.insert_index(i).map_err(at_place(&r.place))?;
            }
            b.bound_upper(&r.relation, upper)
                .map_err(at_place(&r.place))?;
        }
        Ok(())
    }

    fn bind_orderings(
        &self,
        b: &mut Bounds,
        u: &Universe,
        ranges: &[std::ops::Range<u64>],
    ) -> Result<(), Vec<Error>> {
        let m = self.model;
        let n = u.size() as u64;
        let at_place = |place: &Option<Place>| {
            let p = place.clone();
            move |mut e: Error| {
                e.place = p;
                vec![e]
            }
        };
        // LOGIC.md 12.9: an ordering follows its set's atoms in order; one
        // on a subset ranges over its top-level set's atoms.
        for (o, first, next, _) in &m.orderings {
            let (i, union) = match *o {
                Ordered::Set(i) => (i, None),
                Ordered::Union(j) => (m.relations[j].columns[0][0], Some(j)),
            };
            let place = match union {
                Some(j) => &m.relations[j].place,
                None => &m.sets[i].place,
            };
            if union.is_some() || matches!(m.sets[i].kind, SetKind::Sub { .. }) {
                // A subset of a union ranges over its sets' top-level sets.
                let mut tops: Vec<usize> = match union {
                    Some(j) => m.relations[j].columns[0]
                        .iter()
                        .map(|&c| m.top(c))
                        .collect(),
                    None => vec![m.top(i)],
                };
                tops.sort_unstable();
                tops.dedup();
                let atoms: Vec<u64> = tops.iter().flat_map(|&t| ranges[t].clone()).collect();
                let mut f = TupleSet::empty(u, 1).map_err(at_place(place))?;
                let mut nx = TupleSet::empty(u, 2).map_err(at_place(place))?;
                for &a in &atoms {
                    f.insert_index(a).map_err(at_place(place))?;
                    for &c in &atoms {
                        nx.insert_index(a * n + c).map_err(at_place(place))?;
                    }
                }
                b.bound_upper(first, f).map_err(at_place(place))?;
                b.bound_upper(next, nx).map_err(at_place(place))?;
                continue;
            }
            let atoms: Vec<u64> = ranges[i].clone().collect();
            let mut f = TupleSet::empty(u, 1).map_err(at_place(place))?;
            let mut nx = TupleSet::empty(u, 2).map_err(at_place(place))?;
            if let Some(&a) = atoms.first() {
                f.insert_index(a).map_err(at_place(place))?;
            }
            for w in atoms.windows(2) {
                nx.insert_index(w[0] * n + w[1]).map_err(at_place(place))?;
            }
            b.bound_exactly(first, f).map_err(at_place(place))?;
            b.bound_exactly(next, nx).map_err(at_place(place))?;
        }
        Ok(())
    }

    /// Assigns disjoint exact atoms to static `one` and `exactly k`
    /// extensions of an unordered top-level set `top`, as Alloy's
    /// `BoundsComputer.computeLowerBound` and `computeUpperBound` do.
    /// Returns `None` if any set in the extension tree changes over time or
    /// if the requested exact sizes conflict with the available atoms.
    #[allow(clippy::type_complexity)]
    fn extends_bounds(
        &self,
        top: usize,
        range: std::ops::Range<u64>,
        top_exact: bool,
    ) -> Option<(Vec<(usize, Vec<u64>)>, Vec<(usize, Vec<u64>)>)> {
        let m = self.model;
        let ext_children = |parent: usize| -> Vec<usize> { m.extensions(parent).collect() };
        // Collect every set in `top`'s extension tree; skip if any changes.
        let mut tree = vec![top];
        let mut cursor = 0;
        while cursor < tree.len() {
            let cur = tree[cursor];
            cursor += 1;
            if m.sets[cur].relation.is_changing() {
                return None;
            }
            tree.extend(ext_children(cur));
        }
        let exact_target = |j: usize| -> Option<usize> {
            if j == top {
                return None;
            }
            if m.sets[j].one {
                return Some(1);
            }
            self.own_scope(j).and_then(|(k, exact)| exact.then_some(k))
        };
        if !tree.iter().any(|&j| exact_target(j).is_some()) {
            return None;
        }
        let mut pool: std::collections::VecDeque<u64> = range.clone().collect();
        let mut lower: BTreeMap<usize, Vec<u64>> = BTreeMap::new();
        fn compute_lower(
            node: usize,
            ext_children: &dyn Fn(usize) -> Vec<usize>,
            exact_target: &dyn Fn(usize) -> Option<usize>,
            pool: &mut std::collections::VecDeque<u64>,
            lower: &mut BTreeMap<usize, Vec<u64>>,
        ) -> Option<Vec<u64>> {
            let mut atoms = Vec::new();
            for c in ext_children(node) {
                atoms.extend(compute_lower(c, ext_children, exact_target, pool, lower)?);
            }
            if let Some(k) = exact_target(node) {
                if k < atoms.len() {
                    return None;
                }
                let need = k - atoms.len();
                if need > pool.len() {
                    return None;
                }
                for _ in 0..need {
                    atoms.push(pool.pop_front()?);
                }
            }
            atoms.sort_unstable();
            lower.insert(node, atoms.clone());
            Some(atoms)
        }
        compute_lower(top, &ext_children, &exact_target, &mut pool, &mut lower)?;
        if top_exact {
            lower.insert(top, range.clone().collect());
        }
        let mut upper: BTreeMap<usize, Vec<u64>> = BTreeMap::new();
        upper.insert(top, range.collect());
        fn compute_upper(
            node: usize,
            ext_children: &dyn Fn(usize) -> Vec<usize>,
            exact_target: &dyn Fn(usize) -> Option<usize>,
            lower: &BTreeMap<usize, Vec<u64>>,
            upper: &mut BTreeMap<usize, Vec<u64>>,
        ) {
            let children = ext_children(node);
            let mut claimed: Vec<u64> = children
                .iter()
                .flat_map(|c| lower[c].iter().copied())
                .collect();
            claimed.sort_unstable();
            let free: Vec<u64> = upper[&node]
                .iter()
                .copied()
                .filter(|a| claimed.binary_search(a).is_err())
                .collect();
            for c in children {
                let hi = if exact_target(c).is_some() {
                    lower[&c].clone()
                } else {
                    let mut u = lower[&c].clone();
                    u.extend(&free);
                    u.sort_unstable();
                    u
                };
                upper.insert(c, hi);
                compute_upper(c, ext_children, exact_target, lower, upper);
            }
        }
        compute_upper(top, &ext_children, &exact_target, &lower, &mut upper);
        Some((lower.into_iter().collect(), upper.into_iter().collect()))
    }

    /// The command's target formula (predicate for `run`, assertion for `check`).
    #[must_use]
    pub fn formula(&self) -> &Formula {
        &self.formula
    }

    /// Runs the command with the default solver.
    ///
    /// Errors: those of [`Command::bounds`], then every error of the
    /// formulas.
    pub fn solve(&self) -> Result<Outcome, Vec<Error>> {
        self.solve_with(crate::sat::Cdcl::new)
    }

    /// Returns an iterator over every instance (or trace) of this command up to
    /// symmetry breaking within its scope (N16, R13). Each item is refereed by
    /// `elinvar-logic` before being yielded.
    ///
    /// Errors: those of [`Command::bounds`], then every error of the formulas.
    pub fn iter_instances(&self) -> Result<InstanceIter, Vec<Error>> {
        let bounds = self.bounds()?;
        let facts = self.facts_for(Some(&bounds));
        let opts = self.effective_options(&facts);
        let formula = if self.is_check {
            facts.and(&self.formula.not())
        } else {
            facts.and(&self.formula)
        };
        let finder = crate::solve::Finder::new(&bounds, &formula, &opts)?;
        Ok(InstanceIter {
            finder,
            done: false,
            hit_budget: false,
        })
    }

    /// Runs the command with a solver built by `make_solver` (R9,
    /// DESIGN.md section 7.4). Every returned instance or trace is still
    /// refereed by `elinvar-logic`.
    ///
    /// Errors: those of [`Command::bounds`], then every error of the
    /// formulas.
    /// B8: when every conjunct of `facts` is either non-temporal or a pure
    /// state invariant `always P` (with `P` free of temporal operators and
    /// primes), and the command formula itself is free of temporal operators
    /// and primes, any valid state extends to a 1-state stuttering trace, so
    /// 1 step suffices.
    fn effective_options(&self, facts: &Formula) -> Options {
        fn is_state_or_always_state(f: &Formula) -> bool {
            use elinvar_logic::{FormulaKind, TemporalOp};
            if !f.is_temporal() {
                return true;
            }
            match f.kind() {
                FormulaKind::And(fs) => fs.iter().all(is_state_or_always_state),
                FormulaKind::Temporal(TemporalOp::Always, inner) => !inner.is_temporal(),
                _ => false,
            }
        }
        let mut opts = self.options;
        if opts.steps > 1 && !self.formula.is_temporal() && is_state_or_always_state(facts) {
            opts.steps = 1;
        }
        opts
    }

    /// Attempts a `k`-induction proof without falling back to bounded trace
    /// checking or counterexample shrinking when induction does not close (W23).
    ///
    /// Returns:
    /// - `Ok(Some(out))` when induction proved the assertion (`Verdict::Proved`),
    ///   found the model vacuous (`Verdict::Vacuous`), or ran out of budget
    ///   (`Verdict::Unknown`);
    /// - `Ok(None)` when the base case or inductive step failed to close.
    ///
    /// ```
    /// use elinvar_engine::{Model, Verdict};
    ///
    /// let mut m = Model::new();
    /// let item = m.set("Item");
    /// let kept = m.changing_subset("kept", &item);
    /// m.fact(kept.no());
    /// m.fact(kept.is_in(&kept.prime()).always());
    /// let out = m
    ///     .check(&kept.is_in(&kept.prime()).always())
    ///     .scope(2)
    ///     .prove_by_induction(1)
    ///     .unwrap()
    ///     .unwrap();
    /// assert_eq!(out.verdict, Verdict::Proved);
    /// ```
    pub fn prove_by_induction(&self, k: usize) -> Result<Option<Outcome>, Vec<Error>> {
        if !self.is_check {
            return Ok(None);
        }
        let bounds = self.bounds()?;
        let facts = self.facts_for(Some(&bounds));
        let opts = self.effective_options(&facts);
        let mut make_solver = crate::sat::Cdcl::new;
        match self.try_inductive(&bounds, &facts, k.max(1), &opts, &mut make_solver)? {
            Ok(out) => Ok(Some(out)),
            Err(note) if note.contains("ran out of budget") => Ok(Some(Outcome {
                verdict: crate::solve::Verdict::Unknown,
                instance: None,
                trace: None,
                labels: Vec::new(),
                note: Some(note),
                stats: crate::solve::Stats::default(),
            })),
            Err(_) => Ok(None),
        }
    }

    pub fn solve_with<S, F>(&self, mut make_solver: F) -> Result<Outcome, Vec<Error>>
    where
        S: crate::sat::Solver + 'static,
        F: FnMut() -> S,
    {
        let bounds = self.bounds()?;
        let facts = self.facts_for(Some(&bounds));
        let opts = self.effective_options(&facts);
        let mut fallback_note: Option<String> = None;
        if self.is_check
            && let Some(k) = self.inductive
        {
            match self.try_inductive(&bounds, &facts, k, &opts, &mut make_solver)? {
                Ok(out) => return Ok(out),
                Err(note) => fallback_note = Some(note),
            }
        }
        let mut out = if self.is_check {
            if let Some(coi_out) =
                crate::coi::try_check_coi(&bounds, &facts, &self.formula, &opts, &mut make_solver)?
            {
                coi_out
            } else {
                check_with_solver(&bounds, &facts, &self.formula, &opts, make_solver)?
            }
        } else {
            run_with_solver(&bounds, &facts.and(&self.formula), &opts, make_solver)?
        };
        if let Some(trace) = &out.trace {
            out.labels = self.model.labels_with(trace, &self.extra_step_labels);
        }
        if out.note.is_none() {
            out.note = fallback_note;
        }
        Ok(out)
    }

    /// Attempts a k-induction proof of `self.formula` (N9).
    /// Returns `Ok(Ok(outcome))` when induction settles the check (`Proved` or
    /// `Vacuous`), or `Ok(Err(note))` when induction does not close and the
    /// caller should fall back to bounded trace checking with `note`.
    fn try_inductive<S, F>(
        &self,
        bounds: &Bounds,
        facts: &Formula,
        k: usize,
        opts: &Options,
        make_solver: &mut F,
    ) -> Result<Result<Outcome, String>, Vec<Error>>
    where
        S: crate::sat::Solver + 'static,
        F: FnMut() -> S,
    {
        use crate::solve::{Next, Stats, Verdict, solve_fixed_states};

        let Some((extra_init, prop, is_transition)) = extract_always_inductive(&self.formula)
        else {
            return Ok(Err(
                "induction applies only to promises of the form `always P` (where P reads one state or one transition); fell back to bounded traces"
                    .to_string(),
            ));
        };

        let mut helper_parts = Vec::new();
        for h in &self.using_invariants {
            if let Some((None, hp, false)) = extract_always_inductive(h) {
                helper_parts.push(hp);
            } else if !h.is_temporal() {
                helper_parts.push(h.clone());
            } else {
                return Ok(Err(
                    "helper invariant in `using` must be a state invariant `always Q`; fell back to bounded traces"
                        .to_string(),
                ));
            }
        }
        let joint = if is_transition {
            prop.clone()
        } else {
            let mut all = vec![prop.clone()];
            all.extend(helper_parts.iter().cloned());
            Formula::and_all(all)
        };
        let helpers_joint = if helper_parts.is_empty() {
            None
        } else {
            Some(Formula::and_all(helper_parts))
        };

        let mut coi_seed_parts = vec![joint.clone()];
        if let Some(h) = &helpers_joint {
            coi_seed_parts.push(h.clone());
        }
        if let Some(ei) = &extra_init {
            coi_seed_parts.push(ei.clone());
        }
        let coi_seed = Formula::and_all(coi_seed_parts);
        let coi_part = crate::coi::partition_coi(bounds, facts, &coi_seed, opts);
        let eff_bounds = coi_part.as_ref().map_or(bounds, |p| &p.coi_bounds);
        let eff_facts = coi_part.as_ref().map_or(facts, |p| &p.coi_facts);

        let mut static_facts = Vec::new();
        let mut init_only = Vec::new();
        let mut state_invs = Vec::new();
        let mut step_rels = Vec::new();
        let mut conjuncts = Vec::new();
        flatten_and_conjuncts(eff_facts, &mut conjuncts);
        for c in conjuncts {
            if !c.is_temporal() {
                if formula_mentions_changing(&c) {
                    init_only.push(c);
                } else {
                    static_facts.push(c);
                }
            } else if let elinvar_logic::FormulaKind::Temporal(
                elinvar_logic::TemporalOp::Always,
                inner,
            ) = c.kind()
            {
                if !inner.is_temporal() {
                    state_invs.push(inner.clone());
                } else if is_one_step_formula(inner) {
                    step_rels.push(inner.clone());
                } else {
                    return Ok(Err(
                        "model has multi-step or liveness temporal facts outside induction; fell back to bounded traces"
                            .to_string(),
                    ));
                }
            } else {
                return Ok(Err(
                    "model has non-invariant temporal facts outside induction; fell back to bounded traces"
                        .to_string(),
                ));
            }
        }

        let state_inv = Formula::and_all(state_invs);
        let step_rel = Formula::and_all(step_rels);
        let static_f = Formula::and_all(static_facts);
        let init_f = Formula::and_all(init_only);

        let after_n = |f: &Formula, n: usize| -> Formula {
            let mut cur = f.clone();
            for _ in 0..n {
                cur = cur.after();
            }
            cur
        };

        let mut total_stats = Stats::default();

        // Step 1: Base case. State invariants need `k` states (`0..k`);
        // 1-step transition invariants need `k + 1` states (`0..=k`) to cover `k` transitions.
        let base_states = if is_transition { k + 1 } else { k };
        let mut base_parts = vec![static_f.clone(), init_f.clone()];
        for t in 0..base_states {
            base_parts.push(after_n(&state_inv, t));
        }
        for t in 0..base_states.saturating_sub(1) {
            base_parts.push(after_n(&step_rel, t));
        }
        let base_facts = Formula::and_all(base_parts);
        let base_check_facts = match &extra_init {
            Some(ei) => base_facts.and(ei),
            None => base_facts.clone(),
        };
        let mut base_bad_arms: Vec<Formula> = (0..k).map(|t| after_n(&joint, t).not()).collect();
        if is_transition && let Some(h) = &helpers_joint {
            for t in 0..base_states {
                base_bad_arms.push(after_n(h, t).not());
            }
        }
        // B69: share one wall-clock deadline across base case, inductive step,
        // non-vacuity check, and COI witness check.
        let ind_deadline = opts.budget.time.map(|d| std::time::Instant::now() + d);
        let rem_opts = |base: Options| -> Option<Options> {
            match ind_deadline {
                Some(d) => {
                    let rem = d.checked_duration_since(std::time::Instant::now())?;
                    if rem.is_zero() {
                        return None;
                    }
                    let mut o = base;
                    o.budget.time = Some(rem);
                    Some(o)
                }
                None => Some(base),
            }
        };
        let base_bad = Formula::or_all(base_bad_arms);
        let (base_next, st1) = solve_fixed_states(
            eff_bounds,
            &base_check_facts.and(&base_bad),
            base_states,
            opts,
            &mut *make_solver,
        )?;
        total_stats.primary_variables = total_stats.primary_variables.max(st1.primary_variables);
        total_stats.gates = total_stats.gates.max(st1.gates);
        total_stats.conflicts += st1.conflicts;

        match base_next {
            Next::Unknown => {
                return Ok(Err(
                    "induction base case ran out of budget; fell back to bounded traces"
                        .to_string(),
                ));
            }
            Next::Instance(_) | Next::Trace(_) => {
                return Ok(Err(
                    "induction base case failed; checking bounded traces for a counterexample"
                        .to_string(),
                ));
            }
            Next::Done => {}
        }

        let Some(step_opts) = rem_opts(*opts) else {
            return Ok(Err(
                "induction step ran out of time budget; fell back to bounded traces".to_string(),
            ));
        };

        // Step 2: Inductive step over k + 1 states (0..=k) from an arbitrary state 0.
        // Run before the non-vacuity witness check so non-inductive candidates fail
        // fast without paying for an extra SAT solve (W23).
        let mut step_parts = vec![static_f];
        for t in 0..=k {
            step_parts.push(after_n(&state_inv, t));
        }
        for t in 0..k {
            step_parts.push(after_n(&step_rel, t));
        }
        let step_bad = if is_transition {
            for t in 0..(k - 1) {
                step_parts.push(after_n(&joint, t));
            }
            let mut bad_arms = vec![after_n(&joint, k - 1).not()];
            if let Some(h) = &helpers_joint {
                for t in 0..k {
                    step_parts.push(after_n(h, t));
                }
                bad_arms.push(after_n(h, k).not());
            }
            Formula::or_all(bad_arms)
        } else {
            for t in 0..k {
                step_parts.push(after_n(&joint, t));
            }
            after_n(&joint, k).not()
        };
        let step_facts = Formula::and_all(step_parts);
        let (step_next, st2) = solve_fixed_states(
            eff_bounds,
            &step_facts.and(&step_bad),
            k + 1,
            &step_opts,
            &mut *make_solver,
        )?;
        total_stats.primary_variables = total_stats.primary_variables.max(st2.primary_variables);
        total_stats.gates = total_stats.gates.max(st2.gates);
        total_stats.conflicts += st2.conflicts;

        match step_next {
            Next::Done => {
                // Verify `eff_facts` admits a real infinite lasso trace (without
                // `extra_init`) so neither deadlocking initial states nor
                // unsatisfiable assertion premises can give a false Vacuous/Proved.
                // Fast path: solve `base_facts` (no `fact trace`) and referee its
                // 1-state stuttering trace against `eff_facts` in ~1 ms; only fall
                // back to full lasso solving when the base witness cannot stutter.
                let Some(vac_opts0) = rem_opts(*opts) else {
                    return Ok(Err(
                        "induction non-vacuity check ran out of time budget; fell back to bounded traces"
                            .to_string(),
                    ));
                };
                let (vac_fast, st_vf) = solve_fixed_states(
                    eff_bounds,
                    &base_facts,
                    base_states,
                    &vac_opts0,
                    &mut *make_solver,
                )?;
                total_stats.conflicts += st_vf.conflicts;
                let fast_ok = match &vac_fast {
                    Next::Instance(inst) => {
                        elinvar_logic::evaluate_trace(
                            &elinvar_logic::Trace::of_instance(inst),
                            eff_facts,
                        ) == Ok(true)
                    }
                    Next::Trace(tr) => {
                        tr.states().first().is_some_and(|s0| {
                            let mut inst = tr.fixed().clone();
                            for (rel, ts) in s0.entries() {
                                if rel.is_changing() {
                                    let _ = inst.set(rel, ts.clone());
                                }
                            }
                            elinvar_logic::evaluate_trace(
                                &elinvar_logic::Trace::of_instance(&inst),
                                eff_facts,
                            ) == Ok(true)
                        })
                    }
                    Next::Done | Next::Unknown => false,
                };
                if !fast_ok {
                    let Some(mut vac_opts) = rem_opts(*opts) else {
                        return Ok(Err(
                            "induction non-vacuity check ran out of time budget; fell back to bounded traces"
                                .to_string(),
                        ));
                    };
                    vac_opts.steps = 1;
                    let mut vac_out =
                        run_with_solver(eff_bounds, eff_facts, &vac_opts, &mut *make_solver)?;
                    total_stats.conflicts += vac_out.stats.conflicts;
                    if vac_out.verdict == Verdict::None {
                        let Some(mut vac_opts2) = rem_opts(*opts) else {
                            return Ok(Err(
                                "induction non-vacuity check ran out of time budget; fell back to bounded traces"
                                    .to_string(),
                            ));
                        };
                        vac_opts2.steps = opts.steps.max(2);
                        vac_out =
                            run_with_solver(eff_bounds, eff_facts, &vac_opts2, &mut *make_solver)?;
                        total_stats.conflicts += vac_out.stats.conflicts;
                    }
                    match vac_out.verdict {
                        Verdict::Found => {}
                        Verdict::None => {
                            return Ok(Ok(Outcome {
                                verdict: Verdict::Vacuous,
                                instance: None,
                                trace: None,
                                labels: Vec::new(),
                                note: None,
                                stats: total_stats,
                            }));
                        }
                        _ => {
                            return Ok(Err(
                                "induction could not confirm a non-vacuous trace; fell back to bounded traces"
                                    .to_string(),
                            ));
                        }
                    }
                }
                // W25: when COI dropped unrelated tables, confirm the dropped
                // component admits a 1-state stuttering witness so we never
                // mask a vacuous dropped component as `Proved`.
                if let Some(part) = &coi_part {
                    let Some(coi_opts) = rem_opts(*opts) else {
                        return Ok(Err(
                            "dropped COI witness check ran out of time budget; fell back to bounded traces"
                                .to_string(),
                        ));
                    };
                    if part
                        .find_dropped_stutter_witness(bounds, &coi_opts, &mut *make_solver)?
                        .is_none()
                    {
                        return Ok(Err(
                            "dropped COI component could not confirm a 1-state witness; fell back to bounded traces"
                                .to_string(),
                        ));
                    }
                }
                let kind = if k == 1 {
                    "induction".to_string()
                } else {
                    format!("{k}-induction")
                };
                Ok(Ok(Outcome {
                    verdict: Verdict::Proved,
                    instance: None,
                    trace: None,
                    labels: Vec::new(),
                    note: Some(format!("proved for any number of steps by {kind}")),
                    stats: total_stats,
                }))
            }
            Next::Trace(t) => {
                let labels = self.model.labels_with(&t, &self.extra_step_labels);
                let step_desc = labels
                    .get(k - 1)
                    .and_then(|l| l.action.as_ref())
                    .map(|a| format!(" (action `{a}`)"))
                    .unwrap_or_default();
                Ok(Err(format!(
                    "inductive step failed{step_desc} from a possibly unreachable state; fell back to bounded traces"
                )))
            }
            Next::Instance(_) => Ok(Err(
                "inductive step failed from a possibly unreachable state; fell back to bounded traces"
                    .to_string(),
            )),
            Next::Unknown => Ok(Err(
                "inductive step ran out of budget; fell back to bounded traces".to_string(),
            )),
        }
    }

    /// Explains why a `check` command holds (or is vacuous) within its scope
    /// by extracting a minimal unsatisfiable core of the model's named rules
    /// (REQUIREMENTS.md section 8). Returns `Ok(None)` if a counterexample
    /// exists, if this is a `run` command, or if the budget runs out.
    ///
    /// When the rules alone are unsatisfiable (`vacuous`), explains why the
    /// rules contradict each other without conjoining `!assertion`.
    pub fn explain_holds(&self) -> Result<Option<HoldsCore>, Vec<Error>> {
        if !self.is_check {
            return Ok(None);
        }
        let mut remaining = self
            .options
            .budget
            .conflicts
            .unwrap_or(crate::solve::DEFAULT_CONFLICTS);
        let bounds = self.bounds()?;
        let mut rules = self.model.named_facts();
        rules.extend(self.scope_facts(Some(&bounds)));
        rules.extend(self.extra_facts.iter().cloned());
        let facts = self.facts_for(Some(&bounds));
        let opts = self.effective_options(&facts);
        let mut make_solver = crate::sat::Cdcl::new;

        // W25: when COI drops unrelated tables and the dropped component has a
        // 1-state stuttering witness, both vacuity and assertion core extraction
        // run strictly on the smaller COI slice.
        if let Some(part) = crate::coi::partition_coi(&bounds, &facts, &self.formula, &opts)
            && part
                .find_dropped_stutter_witness(&bounds, &opts, &mut make_solver)?
                .is_some()
        {
            let coi_rules = part.project_named_rules(&rules);
            if let crate::solve::CoreResult::Complete(core) = crate::solve::explain_core_budgeted(
                &part.coi_bounds,
                &coi_rules,
                &Formula::falsity(),
                &opts,
                &mut remaining,
            )? {
                return Ok(Some(core));
            }
            let res = crate::solve::explain_core_budgeted(
                &part.coi_bounds,
                &coi_rules,
                &self.formula,
                &opts,
                &mut remaining,
            )?;
            if let crate::solve::CoreResult::Complete(mut core) = res {
                if self
                    .refine_guard_core(
                        &part.coi_bounds,
                        &coi_rules,
                        &opts,
                        &mut core,
                        &mut remaining,
                        Some(&part),
                    )
                    .is_some()
                {
                    return Ok(None);
                }
                return Ok(Some(core));
            }
            return Ok(None);
        }

        if let crate::solve::CoreResult::Complete(core) =
            self.explain_vacuous_budgeted(&mut remaining)?
        {
            return Ok(Some(core));
        }
        match self.explain_assertion_budgeted(&mut remaining)? {
            crate::solve::CoreResult::Complete(core) => Ok(Some(core)),
            _ => Ok(None),
        }
    }

    pub(crate) fn explain_vacuous_budgeted(
        &self,
        remaining: &mut u64,
    ) -> Result<crate::solve::CoreResult, Vec<Error>> {
        if !self.is_check {
            return Ok(crate::solve::CoreResult::NotUnsat);
        }
        let bounds = self.bounds()?;
        let mut rules = self.model.named_facts();
        rules.extend(self.scope_facts(Some(&bounds)));
        rules.extend(self.extra_facts.iter().cloned());
        let facts = self.facts_for(Some(&bounds));
        let opts = self.effective_options(&facts);
        crate::solve::explain_core_budgeted(&bounds, &rules, &Formula::falsity(), &opts, remaining)
    }

    /// Why a `run` has no instance within its scope (REQUIREMENTS.md
    /// section 8): a minimal core of the named rules that, with the run's
    /// own constraint, admits none, or, when the rules alone admit none,
    /// a minimal core of the rules alone, with `true` beside it.
    pub(crate) fn explain_no_instance_budgeted(
        &self,
        remaining: &mut u64,
    ) -> Result<(crate::solve::CoreResult, bool), Vec<Error>> {
        if self.is_check {
            return Ok((crate::solve::CoreResult::NotUnsat, false));
        }
        let bounds = self.bounds()?;
        let mut rules = self.model.named_facts();
        rules.extend(self.scope_facts(Some(&bounds)));
        rules.extend(self.extra_facts.iter().cloned());
        let facts = self.facts_for(Some(&bounds));
        let opts = self.effective_options(&facts);
        let alone = crate::solve::explain_core_budgeted(
            &bounds,
            &rules,
            &Formula::falsity(),
            &opts,
            remaining,
        )?;
        if !matches!(alone, crate::solve::CoreResult::NotUnsat) {
            return Ok((alone, true));
        }
        // No instance of F is a check of `not F`.
        let with_run = crate::solve::explain_core_budgeted(
            &bounds,
            &rules,
            &self.formula.not(),
            &opts,
            remaining,
        )?;
        Ok((with_run, false))
    }

    pub(crate) fn explain_assertion_budgeted(
        &self,
        remaining: &mut u64,
    ) -> Result<crate::solve::CoreResult, Vec<Error>> {
        if !self.is_check {
            return Ok(crate::solve::CoreResult::NotUnsat);
        }
        let bounds = self.bounds()?;
        let mut rules = self.model.named_facts();
        rules.extend(self.scope_facts(Some(&bounds)));
        rules.extend(self.extra_facts.iter().cloned());
        let facts = self.facts_for(Some(&bounds));
        let opts = self.effective_options(&facts);
        let coi_part = crate::coi::partition_coi(&bounds, &facts, &self.formula, &opts);
        let (eff_bounds, eff_rules, eff_part) = if let Some(part) = &coi_part {
            (
                &part.coi_bounds,
                part.project_named_rules(&rules),
                Some(part),
            )
        } else {
            (&bounds, rules, None)
        };
        let res = crate::solve::explain_core_budgeted(
            eff_bounds,
            &eff_rules,
            &self.formula,
            &opts,
            remaining,
        )?;
        match res {
            crate::solve::CoreResult::Complete(mut core) => {
                // N14 & B13: refine any transition fact in `core.used` down to individual
                // step guards under the same shared conflict budget.
                if let Some(note) = self.refine_guard_core(
                    eff_bounds, &eff_rules, &opts, &mut core, remaining, eff_part,
                ) {
                    Ok(crate::solve::CoreResult::Incomplete {
                        core: Some(core),
                        note,
                    })
                } else {
                    Ok(crate::solve::CoreResult::Complete(core))
                }
            }
            other => Ok(other),
        }
    }

    fn refine_guard_core(
        &self,
        bounds: &Bounds,
        rules: &[(String, Formula)],
        opts: &Options,
        core: &mut HoldsCore,
        remaining: &mut u64,
        coi_part: Option<&crate::coi::CoiPartition>,
    ) -> Option<String> {
        if self.model.step_specs.is_empty() {
            return None;
        }
        fn extract_init_conjuncts(f: &Formula, out: &mut Vec<Formula>) {
            match f.kind() {
                elinvar_logic::FormulaKind::And(fs) => {
                    for g in fs {
                        extract_init_conjuncts(g, out);
                    }
                }
                elinvar_logic::FormulaKind::Temporal(elinvar_logic::TemporalOp::Always, _) => {}
                _ => out.push(f.clone()),
            }
        }
        // Group step specs by their transition fact name.
        let mut by_fact: BTreeMap<String, Vec<&StepSpec>> = BTreeMap::new();
        for s in &self.model.step_specs {
            by_fact.entry(s.fact_name.clone()).or_default().push(s);
        }
        for (fact_name, specs) in by_fact {
            if !core.used.contains(&fact_name) {
                continue;
            }
            if specs.iter().all(|s| s.guards.is_empty()) {
                continue;
            }
            let other_used: Vec<Formula> = rules
                .iter()
                .filter(|(n, _)| n != &fact_name && core.used.contains(n))
                .map(|(_, f)| f.clone())
                .collect();
            let mut init_conjuncts = Vec::new();
            for (n, f) in rules {
                if n == &fact_name {
                    extract_init_conjuncts(f, &mut init_conjuncts);
                }
            }
            let extras: Vec<Formula> = self
                .model
                .transition_extras
                .get(&fact_name)
                .cloned()
                .unwrap_or_default()
                .into_iter()
                .filter_map(|arm| match coi_part {
                    Some(part) => part.strip_arm_to_coi(&arm),
                    None => Some(arm),
                })
                .collect();
            let specs: Vec<&StepSpec> = if let Some(part) = coi_part {
                specs
                    .into_iter()
                    .filter(|s| part.strip_arm_to_coi(&s.full_arm()).is_some())
                    .collect()
            } else {
                specs
            };

            let rebuild = |active: &[Vec<bool>], include_init: bool| -> Formula {
                let mut arms = extras.clone();
                for (spec, flags) in specs.iter().zip(active) {
                    let arm = spec.with_active_guards(flags);
                    if let Some(part) = coi_part {
                        if let Some(stripped) = part.strip_arm_to_coi(&arm) {
                            arms.push(stripped);
                        }
                    } else {
                        arms.push(arm);
                    }
                }
                let trans = Formula::or_all(arms).always();
                if include_init && !init_conjuncts.is_empty() {
                    let mut parts = init_conjuncts.clone();
                    parts.push(trans);
                    Formula::and_all(parts)
                } else {
                    trans
                }
            };

            let mut active: Vec<Vec<bool>> =
                specs.iter().map(|s| vec![true; s.guards.len()]).collect();

            let probe =
                |parts: Vec<Formula>, remaining: &mut u64| -> Option<crate::solve::Verdict> {
                    if *remaining == 0 {
                        return Some(crate::solve::Verdict::Unknown);
                    }
                    let mut check_opts = *opts;
                    check_opts.budget = crate::sat::Budget {
                        conflicts: Some(*remaining),
                        time: opts.budget.time,
                    };
                    let out = run_with_solver(
                        bounds,
                        &Formula::and_all(parts),
                        &check_opts,
                        crate::sat::Cdcl::new,
                    )
                    .ok()?;
                    *remaining = remaining.saturating_sub(out.stats.conflicts);
                    Some(out.verdict)
                };

            // Verify our reconstructed transition fact (with init conjuncts!)
            // matches the UNSAT core before testing guards.
            let mut base_parts = other_used.clone();
            base_parts.push(rebuild(&active, true));
            base_parts.push(self.formula.not());
            match probe(base_parts, remaining) {
                Some(crate::solve::Verdict::None) => {}
                Some(crate::solve::Verdict::Unknown) => {
                    return Some("guard core refinement did not finish within budget".to_string());
                }
                _ => continue,
            }

            let mut needed_guards = Vec::new();
            let mut unused_guards = Vec::new();
            for (si, spec) in specs.iter().enumerate() {
                for (gi, guard) in spec.guards.iter().enumerate() {
                    active[si][gi] = false;
                    let mut trial_parts = other_used.clone();
                    trial_parts.push(rebuild(&active, true));
                    trial_parts.push(self.formula.not());
                    let label = format!("{}: `{}`", spec.name, guard.label);
                    match probe(trial_parts, remaining) {
                        Some(crate::solve::Verdict::None) => {
                            unused_guards.push(label);
                        }
                        Some(crate::solve::Verdict::Unknown) => {
                            active[si][gi] = true;
                            return Some(
                                "guard core refinement did not finish within budget".to_string(),
                            );
                        }
                        _ => {
                            active[si][gi] = true;
                            needed_guards.push(label);
                        }
                    }
                }
            }
            let init_needed = if !init_conjuncts.is_empty() && !needed_guards.is_empty() {
                let mut trial_parts = other_used.clone();
                trial_parts.push(rebuild(&active, false));
                trial_parts.push(self.formula.not());
                !matches!(
                    probe(trial_parts, remaining),
                    Some(crate::solve::Verdict::None)
                )
            } else {
                false
            };
            if !needed_guards.is_empty()
                && let Some(pos) = core.used.iter().position(|n| n == &fact_name)
            {
                core.used.remove(pos);
                let mut replacements = Vec::new();
                if init_needed {
                    replacements.push(format!("{fact_name} (init)"));
                }
                replacements.extend(needed_guards);
                for (offset, g) in replacements.into_iter().enumerate() {
                    core.used.insert(pos + offset, g);
                }
            }
            for g in unused_guards {
                if !core.unused.contains(&g) {
                    core.unused.push(g);
                }
            }
        }
        None
    }

    /// N13: checks whether a `holds` or `proved` check held without using any
    /// rule of the model (`model.trivial_holds`) or because its implication
    /// premise can never be satisfied (`model.vacuous_premise`).
    pub(crate) fn holds_warnings<S, F>(&self, make_solver: &mut F) -> Vec<Error>
    where
        S: crate::sat::Solver + 'static,
        F: FnMut() -> S,
    {
        if !self.is_check {
            return Vec::new();
        }
        let Ok(bounds) = self.bounds() else {
            return Vec::new();
        };
        let facts = self.facts_for(Some(&bounds));
        let mut out = Vec::new();
        let cap = |b: crate::sat::Budget| -> crate::sat::Budget {
            let max_c = 50_000u64;
            let c = b.conflicts.map_or(max_c, |v| v.min(max_c));
            crate::sat::Budget {
                conflicts: Some(c),
                time: b.time,
            }
        };

        // 1. Rule-free holds: `!assertion` is UNSAT under bounds alone (no facts).
        // W27/W29: with no facts, only relations mentioned in each decomposed
        // obligation matter, and `!(always P)` for non-temporal `P` is SAT iff
        // `!P` is SAT in 1 step.
        let (triv_assert, triv_single_step) = match self.formula.kind() {
            elinvar_logic::FormulaKind::Temporal(elinvar_logic::TemporalOp::Always, inner)
                if !inner.is_temporal() =>
            {
                (inner.clone(), true)
            }
            _ => (self.formula.clone(), !self.formula.is_temporal()),
        };
        let mut triv_opts = self.effective_options(&Formula::truth());
        if triv_single_step {
            triv_opts.steps = 1;
        }
        triv_opts.budget = cap(triv_opts.budget);
        let triv_obligations = if triv_single_step {
            crate::coi::decompose_check_obligations(&triv_assert)
        } else {
            vec![triv_assert]
        };
        let mut all_triv_unsat = !triv_obligations.is_empty();
        for ob in &triv_obligations {
            let neg_ob = ob.not();
            let triv_proj = crate::coi::project_bounds_for_formula(&bounds, &neg_ob);
            let triv_bounds = triv_proj.as_ref().unwrap_or(&bounds);
            match run_with_solver(triv_bounds, &neg_ob, &triv_opts, &mut *make_solver) {
                Ok(res) if res.verdict == crate::solve::Verdict::None => {}
                _ => {
                    all_triv_unsat = false;
                    break;
                }
            }
        }
        if all_triv_unsat {
            out.push(
                model_error(
                    "model.trivial_holds",
                    format!(
                        "assertion `{}` holds from bounds alone without using any rule of the model",
                        self.name
                    ),
                )
                .at(self.formula.place().clone()),
            );
        }

        // 2. Vacuous premise: for `A implies B` (under optional `always` / `all`),
        //    check whether `A` can ever hold in any allowed case.
        //    W27: `facts and eventually P` is UNSAT iff `facts => always (not P)`
        //    holds, so reuse `try_check_coi` to drop unread tables and collapse
        //    stutter-admitting transitions before falling back to full solving.
        if let Some(witness) = premise_witness(&self.formula) {
            let mut prem_opts = self.effective_options(&facts);
            prem_opts.budget = cap(prem_opts.budget);
            let neg_witness = match witness.kind() {
                elinvar_logic::FormulaKind::Temporal(
                    elinvar_logic::TemporalOp::Eventually,
                    inner,
                ) if !inner.is_temporal() => inner.not().always(),
                _ => witness.not(),
            };
            use crate::solve::Verdict as V;
            // `Some(true)` the premise never holds, `Some(false)` it can,
            // `None` the capped budget ran out before either was known.
            let vacuous = match crate::coi::try_check_coi(
                &bounds,
                &facts,
                &neg_witness,
                &prem_opts,
                &mut *make_solver,
            ) {
                Ok(Some(res)) if res.verdict == V::Unknown => None,
                Ok(Some(res)) => Some(res.verdict == V::Holds),
                _ => {
                    let prem_part =
                        crate::coi::partition_coi(&bounds, &facts, &witness, &prem_opts);
                    let (p_bounds, p_facts) = prem_part
                        .as_ref()
                        .map_or((&bounds, &facts), |p| (&p.coi_bounds, &p.coi_facts));
                    match run_with_solver(
                        p_bounds,
                        &p_facts.and(&witness),
                        &prem_opts,
                        &mut *make_solver,
                    ) {
                        Ok(res) if res.verdict == V::Unknown => None,
                        Ok(res) => Some(res.verdict == V::None),
                        // The check's own solve reports the error.
                        Err(_) => Some(false),
                    }
                }
            };
            if vacuous.is_none() {
                // AGENTS.md laws 14 and 20: a `holds` over a premise that may
                // never happen is not left to look like a plain `holds`.
                out.push(
                    model_error(
                        "model.premise_unknown",
                        format!(
                            "whether the premise of `{}` can ever be satisfied was not found \
                             within {} conflicts, so this `holds` may be vacuous",
                            self.name,
                            prem_opts.budget.conflicts.unwrap_or(0)
                        ),
                    )
                    .at(self.formula.place().clone()),
                );
            }
            if vacuous == Some(true) {
                out.push(
                    model_error(
                        "model.vacuous_premise",
                        format!(
                            "the premise of `{}` is never satisfied in any allowed case within the scope",
                            self.name
                        ),
                    )
                    .at(self.formula.place().clone()),
                );
            }
        }
        out
    }
}

/// Extracts a formula that witnesses the premise of an implication promise
/// being satisfied at least once (N13).
fn premise_witness(f: &Formula) -> Option<Formula> {
    use elinvar_logic::{FormulaKind, Quantifier, TemporalOp};
    match f.kind() {
        FormulaKind::Implies(a, b) => {
            if let Some(inner) = premise_witness(b) {
                Some(a.and(&inner))
            } else {
                Some(a.clone())
            }
        }
        FormulaKind::Quantified(Quantifier::All, decls, body) => {
            let inner = premise_witness(body)?;
            Some(Formula::some(decls.clone(), &inner))
        }
        FormulaKind::Temporal(TemporalOp::Always, inner) => {
            let w = premise_witness(inner)?;
            Some(w.eventually())
        }
        FormulaKind::And(fs) if fs.len() == 1 => premise_witness(&fs[0]),
        _ => None,
    }
}

impl Model {
    /// LOGIC.md 13.5: each step of the trace, labelled with the first
    /// action or registered step predicate and arguments that happen at it,
    /// trying command-scoped `extra` step predicates before model-wide
    /// `step_labels`, and leaving no-change steps unlabelled (`nothing changes`)
    /// for Alloy-text models (B12).
    pub(crate) fn labels_with(&self, trace: &Trace, extra: &[Action]) -> Vec<StepLabel> {
        let candidates: Vec<&Action> = self
            .actions
            .iter()
            .chain(extra)
            .chain(&self.step_labels)
            .collect();
        if candidates.is_empty() {
            return (0..trace.states().len())
                .map(|_| StepLabel {
                    action: None,
                    args: Vec::new(),
                })
                .collect();
        }
        let states = trace.states();
        (0..states.len())
            .map(|k| {
                // B12: when using Alloy-text step labels (`self.actions.is_empty()`),
                // a step where no changing relation actually changes is always
                // `nothing changes`, never an idempotent write predicate.
                if self.actions.is_empty() {
                    let to = if k + 1 < states.len() {
                        k + 1
                    } else {
                        trace.loop_to()
                    };
                    let any_changed = states[k]
                        .entries()
                        .any(|(r, now)| states[to].get(r).is_some_and(|next| next != now));
                    if !any_changed {
                        return StepLabel {
                            action: None,
                            args: Vec::new(),
                        };
                    }
                }
                for a in &candidates {
                    let mut domains: Vec<Vec<usize>> = Vec::with_capacity(a.vars.len());
                    let mut empty = false;
                    for r in &a.ranges {
                        let atoms: Vec<usize> = match evaluate_trace_expr_at(trace, r, k) {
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
                    // Cap combinatorial enumeration per step so large scopes stay fast.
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
                        let bindings: Vec<(Variable, usize)> =
                            a.vars.iter().cloned().zip(atoms.iter().copied()).collect();
                        if evaluate_trace_at(trace, &a.formula, k, &bindings) == Ok(true) {
                            return StepLabel {
                                action: Some(a.name.clone()),
                                args: atoms
                                    .iter()
                                    .map(|&x| {
                                        trace
                                            .universe()
                                            .atom(x)
                                            .expect("an atom of the universe")
                                            .to_string()
                                    })
                                    .collect(),
                            };
                        }
                    }
                }
                StepLabel {
                    action: None,
                    args: Vec::new(),
                }
            })
            .collect()
    }
}

/// `s` has at most `k` atoms, or exactly `k`: `no s or some v1, ..., vk: s |
/// s = v1 + ... + vk`, the `vi` disjoint when exact, as Alloy's
/// `BoundsComputer.size` states it (LOGIC.md 12.9).
fn size_fact(s: &Expr, k: usize, exact: bool) -> Formula {
    match k {
        0 => return s.no(),
        1 => return if exact { s.one() } else { s.lone() },
        _ => {}
    }
    let vars: Vec<Variable> = (1..=k).map(|j| Variable::new(format!("v{j}"))).collect();
    let es: Vec<Expr> = vars.iter().map(Expr::variable).collect();
    let mut sum = es[0].clone();
    let mut disjoint = Vec::new();
    for e in &es[1..] {
        disjoint.push(e.intersection(&sum).no());
        sum = e.union(&sum);
    }
    let decls: Vec<Decl> = vars.iter().map(|v| Decl::new(v, s)).collect();
    if exact {
        Formula::some(decls, &sum.equals(s).and(&Formula::and_all(disjoint)))
    } else {
        s.no().or(&Formula::some(decls, &sum.equals(s)))
    }
}

fn extract_always_inductive(f: &Formula) -> Option<(Option<Formula>, Formula, bool)> {
    use elinvar_logic::{FormulaKind, TemporalOp};
    match f.kind() {
        FormulaKind::Temporal(TemporalOp::Always, inner) if !inner.is_temporal() => {
            Some((None, inner.clone(), false))
        }
        FormulaKind::Temporal(TemporalOp::Always, inner) if is_one_step_formula(inner) => {
            Some((None, inner.clone(), true))
        }
        FormulaKind::And(fs) if fs.len() == 1 => extract_always_inductive(&fs[0]),
        FormulaKind::Implies(a, b) if !a.is_temporal() => {
            let (extra, p, is_trans) = extract_always_inductive(b)?;
            let init = match extra {
                Some(e) => a.and(&e),
                None => a.clone(),
            };
            Some((Some(init), p, is_trans))
        }
        _ => None,
    }
}

fn flatten_and_conjuncts(f: &Formula, out: &mut Vec<Formula>) {
    match f.kind() {
        elinvar_logic::FormulaKind::And(fs) => {
            for sub in fs {
                flatten_and_conjuncts(sub, out);
            }
        }
        _ => out.push(f.clone()),
    }
}

fn formula_mentions_changing(f: &Formula) -> bool {
    use elinvar_logic::{ExprKind, FormulaKind, IntExprKind};
    fn expr_ch(e: &Expr) -> bool {
        match e.kind() {
            ExprKind::Relation(r) => r.is_changing(),
            ExprKind::Variable(_) | ExprKind::None | ExprKind::Univ | ExprKind::Iden => false,
            ExprKind::Unary(_, a) | ExprKind::Prime(a) => expr_ch(a),
            ExprKind::Binary(_, a, b) => expr_ch(a) || expr_ch(b),
            ExprKind::Comprehension(decls, body) => {
                decls.iter().any(|d| expr_ch(&d.expr)) || formula_mentions_changing(body)
            }
            ExprKind::IfThenElse(c, a, b) => {
                formula_mentions_changing(c) || expr_ch(a) || expr_ch(b)
            }
            ExprKind::IntToSet(i) => int_ch(i),
        }
    }
    fn int_ch(i: &elinvar_logic::IntExpr) -> bool {
        match i.kind() {
            IntExprKind::Constant(_) => false,
            IntExprKind::Count(e) | IntExprKind::Sum(e) => expr_ch(e),
            IntExprKind::Binary(_, a, b) => int_ch(a) || int_ch(b),
            IntExprKind::Negate(a) => int_ch(a),
            IntExprKind::IfThenElse(c, a, b) => {
                formula_mentions_changing(c) || int_ch(a) || int_ch(b)
            }
            IntExprKind::SumOver(decls, body) => {
                decls.iter().any(|d| expr_ch(&d.expr)) || int_ch(body)
            }
        }
    }
    match f.kind() {
        FormulaKind::Constant(_) => false,
        FormulaKind::Subset(a, b) | FormulaKind::Equal(a, b) => expr_ch(a) || expr_ch(b),
        FormulaKind::Multiplicity(_, e) => expr_ch(e),
        FormulaKind::Not(a) | FormulaKind::Temporal(_, a) => formula_mentions_changing(a),
        FormulaKind::And(fs) | FormulaKind::Or(fs) => fs.iter().any(formula_mentions_changing),
        FormulaKind::Implies(a, b)
        | FormulaKind::Iff(a, b)
        | FormulaKind::TemporalBinary(_, a, b) => {
            formula_mentions_changing(a) || formula_mentions_changing(b)
        }
        FormulaKind::Quantified(_, decls, body) => {
            decls.iter().any(|d| expr_ch(&d.expr)) || formula_mentions_changing(body)
        }
        FormulaKind::IntCompare(_, a, b) => int_ch(a) || int_ch(b),
    }
}

/// Whether `f` reads only the current and next state (primes or depth-1
/// `after`, with no `always`/`eventually`/`until`/past operators).
fn is_one_step_formula(f: &Formula) -> bool {
    use elinvar_logic::{ExprKind, FormulaKind, IntExprKind, TemporalOp};
    fn expr_non_temporal(e: &Expr) -> bool {
        match e.kind() {
            ExprKind::Relation(_)
            | ExprKind::Variable(_)
            | ExprKind::None
            | ExprKind::Univ
            | ExprKind::Iden => true,
            ExprKind::Prime(_) => false,
            ExprKind::Unary(_, a) => expr_non_temporal(a),
            ExprKind::Binary(_, a, b) => expr_non_temporal(a) && expr_non_temporal(b),
            ExprKind::Comprehension(decls, body) => {
                decls.iter().all(|d| expr_non_temporal(&d.expr)) && !body.is_temporal()
            }
            ExprKind::IfThenElse(c, a, b) => {
                !c.is_temporal() && expr_non_temporal(a) && expr_non_temporal(b)
            }
            ExprKind::IntToSet(i) => int_non_temporal(i),
        }
    }
    fn int_non_temporal(i: &elinvar_logic::IntExpr) -> bool {
        match i.kind() {
            IntExprKind::Constant(_) => true,
            IntExprKind::Count(e) | IntExprKind::Sum(e) => expr_non_temporal(e),
            IntExprKind::Binary(_, a, b) => int_non_temporal(a) && int_non_temporal(b),
            IntExprKind::Negate(a) => int_non_temporal(a),
            IntExprKind::IfThenElse(c, a, b) => {
                !c.is_temporal() && int_non_temporal(a) && int_non_temporal(b)
            }
            IntExprKind::SumOver(decls, body) => {
                decls.iter().all(|d| expr_non_temporal(&d.expr)) && int_non_temporal(body)
            }
        }
    }
    fn expr_ok(e: &Expr) -> bool {
        match e.kind() {
            ExprKind::Relation(_)
            | ExprKind::Variable(_)
            | ExprKind::None
            | ExprKind::Univ
            | ExprKind::Iden => true,
            ExprKind::Prime(inner) => expr_non_temporal(inner),
            ExprKind::Unary(_, a) => expr_ok(a),
            ExprKind::Binary(_, a, b) => expr_ok(a) && expr_ok(b),
            ExprKind::Comprehension(decls, body) => {
                decls.iter().all(|d| expr_ok(&d.expr)) && is_one_step_formula(body)
            }
            ExprKind::IfThenElse(c, a, b) => is_one_step_formula(c) && expr_ok(a) && expr_ok(b),
            ExprKind::IntToSet(i) => int_ok(i),
        }
    }
    fn int_ok(i: &elinvar_logic::IntExpr) -> bool {
        match i.kind() {
            IntExprKind::Constant(_) => true,
            IntExprKind::Count(e) | IntExprKind::Sum(e) => expr_ok(e),
            IntExprKind::Binary(_, a, b) => int_ok(a) && int_ok(b),
            IntExprKind::Negate(a) => int_ok(a),
            IntExprKind::IfThenElse(c, a, b) => is_one_step_formula(c) && int_ok(a) && int_ok(b),
            IntExprKind::SumOver(decls, body) => {
                decls.iter().all(|d| expr_ok(&d.expr)) && int_ok(body)
            }
        }
    }
    match f.kind() {
        FormulaKind::Constant(_) => true,
        FormulaKind::Subset(a, b) | FormulaKind::Equal(a, b) => expr_ok(a) && expr_ok(b),
        FormulaKind::Multiplicity(_, e) => expr_ok(e),
        FormulaKind::Not(a) => is_one_step_formula(a),
        FormulaKind::And(fs) | FormulaKind::Or(fs) => fs.iter().all(is_one_step_formula),
        FormulaKind::Implies(a, b) | FormulaKind::Iff(a, b) => {
            is_one_step_formula(a) && is_one_step_formula(b)
        }
        FormulaKind::Quantified(_, decls, body) => {
            decls.iter().all(|d| expr_ok(&d.expr)) && is_one_step_formula(body)
        }
        FormulaKind::Temporal(TemporalOp::After, inner) => !inner.is_temporal(),
        FormulaKind::Temporal(_, _) | FormulaKind::TemporalBinary(_, _, _) => false,
        FormulaKind::IntCompare(_, a, b) => int_ok(a) && int_ok(b),
    }
}
