//! The evaluator: the referee for every answer (LOGIC.md section 7,
//! AGENTS.md law 12).
//!
//! It computes each definition of LOGIC.md sections 3 to 5 as written, on
//! sorted sets of tuple indices. No caching, no shortcut, no optimization.

use crate::ast::{
    BinaryOp, Decl, Expr, ExprKind, Formula, FormulaKind, Multiplicity, Quantifier, UnaryOp,
};
use crate::bounds::Instance;
use crate::check::{Against, check_expr, check_formula};
use crate::error::Error;
use crate::relation::Variable;
use crate::universe::{TupleSet, capacity};
use std::collections::BTreeSet;

/// The truth value of a formula with no free variables in an instance.
///
/// Every error is returned, together, before anything is computed
/// (LOGIC.md section 7).
pub fn evaluate(instance: &Instance, formula: &Formula) -> Result<bool, Vec<Error>> {
    let errors = check_formula(formula, Against::Instance(instance));
    if !errors.is_empty() {
        return Err(errors);
    }
    Ok(Evaluator::new(instance).formula(formula))
}

/// The tuple set an expression with no free variables denotes in an
/// instance.
pub fn evaluate_expr(instance: &Instance, expr: &Expr) -> Result<TupleSet, Vec<Error>> {
    let errors = check_expr(expr, Against::Instance(instance));
    if !errors.is_empty() {
        return Err(errors);
    }
    let set = Evaluator::new(instance).expr(expr);
    Ok(TupleSet::from_indices(
        instance.universe(),
        set.arity,
        set.indices,
    ))
}

/// Evaluates a formula already checked against an instance with the same
/// relations.
pub(crate) fn evaluate_checked(instance: &Instance, formula: &Formula) -> bool {
    Evaluator::new(instance).formula(formula)
}

struct Set {
    arity: usize,
    indices: BTreeSet<u64>,
}

struct Evaluator<'a> {
    instance: &'a Instance,
    n: u64,
    env: Vec<(Variable, u64)>,
}

impl<'a> Evaluator<'a> {
    fn new(instance: &'a Instance) -> Evaluator<'a> {
        Evaluator {
            instance,
            n: instance.universe().size() as u64,
            env: Vec::new(),
        }
    }

    /// `n^k`. Capacity was checked for every arity in the formula.
    fn pow(&self, k: usize) -> u64 {
        capacity(self.n as usize, k).expect("capacity is checked before evaluation")
    }

    fn arity(e: &Expr) -> usize {
        e.arity()
            .expect("ill-formed nodes are rejected before evaluation")
    }

    fn expr(&mut self, e: &Expr) -> Set {
        let n = self.n;
        let arity = Self::arity(e);
        let indices: BTreeSet<u64> = match e.kind() {
            ExprKind::Relation(r) => self
                .instance
                .get(r)
                .expect("missing relations are rejected before evaluation")
                .indices
                .clone(),
            ExprKind::Variable(v) => {
                let atom = self
                    .env
                    .iter()
                    .rev()
                    .find(|(w, _)| w == v)
                    .map(|(_, a)| *a)
                    .expect("free variables are rejected before evaluation");
                BTreeSet::from([atom])
            }
            ExprKind::None => BTreeSet::new(),
            ExprKind::Univ => (0..n).collect(),
            ExprKind::Iden => (0..n).map(|a| a * n + a).collect(),
            ExprKind::Binary(op, a, b) => {
                let sa = self.expr(a);
                let sb = self.expr(b);
                self.binary(*op, &sa, &sb)
            }
            ExprKind::Unary(op, a) => {
                let sa = self.expr(a);
                match op {
                    UnaryOp::Transpose => transpose(n, &sa.indices),
                    UnaryOp::Closure => self.closure(&sa),
                    UnaryOp::ReflexiveClosure => {
                        // LOGIC.md 3: *a is ^a + iden, over the whole universe.
                        let mut t = self.closure(&sa);
                        t.extend((0..n).map(|x| x * n + x));
                        t
                    }
                }
            }
            ExprKind::Comprehension(decls, body) => {
                let mut out = BTreeSet::new();
                let mut chosen = Vec::new();
                self.bindings(decls, &mut chosen, &mut |ev, atoms| {
                    if ev.formula(body) {
                        out.insert(atoms.iter().fold(0u64, |acc, &x| acc * n + x));
                    }
                });
                out
            }
            ExprKind::IfThenElse(c, a, b) => {
                if self.formula(c) {
                    self.expr(a).indices
                } else {
                    self.expr(b).indices
                }
            }
        };
        Set { arity, indices }
    }

    fn binary(&self, op: BinaryOp, a: &Set, b: &Set) -> BTreeSet<u64> {
        let n = self.n;
        match op {
            BinaryOp::Union => a.indices.union(&b.indices).copied().collect(),
            BinaryOp::Intersection => a.indices.intersection(&b.indices).copied().collect(),
            BinaryOp::Difference => a.indices.difference(&b.indices).copied().collect(),
            BinaryOp::Join => self.join(a, b),
            BinaryOp::Product => {
                let shift = self.pow(b.arity);
                let mut out = BTreeSet::new();
                for &x in &a.indices {
                    for &y in &b.indices {
                        out.insert(x * shift + y);
                    }
                }
                out
            }
            BinaryOp::Override => {
                // LOGIC.md 3: keep the tuples of A whose first atom is the
                // first atom of no tuple of B, and every tuple of B.
                let row = self.pow(a.arity - 1);
                let firsts: BTreeSet<u64> = b.indices.iter().map(|y| y / row).collect();
                let mut out: BTreeSet<u64> = a
                    .indices
                    .iter()
                    .copied()
                    .filter(|x| !firsts.contains(&(x / row)))
                    .collect();
                out.extend(b.indices.iter().copied());
                out
            }
            BinaryOp::DomainRestriction => {
                let row = self.pow(b.arity - 1);
                b.indices
                    .iter()
                    .copied()
                    .filter(|y| a.indices.contains(&(y / row)))
                    .collect()
            }
            BinaryOp::RangeRestriction => a
                .indices
                .iter()
                .copied()
                .filter(|x| b.indices.contains(&(x % n)))
                .collect(),
        }
    }

    /// LOGIC.md 3: `(a1, ..., a(i-1), b2, ..., bj)` for every pair with
    /// `ai = b1`.
    fn join(&self, a: &Set, b: &Set) -> BTreeSet<u64> {
        let n = self.n;
        let tail = self.pow(b.arity - 1);
        let mut out = BTreeSet::new();
        for &x in &a.indices {
            let last = x % n;
            let prefix = x / n;
            for &y in &b.indices {
                if y / tail == last {
                    out.insert(prefix * tail + y % tail);
                }
            }
        }
        out
    }

    /// LOGIC.md 7: start from `T = A` and replace `T` by `T + T . A` until
    /// it stops growing.
    fn closure(&self, a: &Set) -> BTreeSet<u64> {
        let mut t = Set {
            arity: 2,
            indices: a.indices.clone(),
        };
        loop {
            let step = self.join(&t, a);
            let next: BTreeSet<u64> = t.indices.union(&step).copied().collect();
            if next.len() == t.indices.len() {
                return next;
            }
            t.indices = next;
        }
    }

    /// Calls `visit` once per binding of the declarations, first
    /// declaration outermost, each in tuple order (LOGIC.md section 7).
    fn bindings(
        &mut self,
        decls: &[Decl],
        chosen: &mut Vec<u64>,
        visit: &mut dyn FnMut(&mut Evaluator<'a>, &[u64]),
    ) {
        let k = chosen.len();
        if k == decls.len() {
            visit(self, chosen);
            return;
        }
        let range = self.expr(&decls[k].expr);
        for atom in range.indices {
            self.env.push((decls[k].var.clone(), atom));
            chosen.push(atom);
            self.bindings(decls, chosen, visit);
            chosen.pop();
            self.env.pop();
        }
    }

    fn formula(&mut self, f: &Formula) -> bool {
        match f.kind() {
            FormulaKind::Constant(b) => *b,
            FormulaKind::Subset(a, b) => {
                let sa = self.expr(a);
                let sb = self.expr(b);
                sa.indices.is_subset(&sb.indices)
            }
            FormulaKind::Equal(a, b) => {
                let sa = self.expr(a);
                let sb = self.expr(b);
                sa.indices == sb.indices
            }
            FormulaKind::Multiplicity(m, a) => {
                let len = self.expr(a).indices.len();
                match m {
                    Multiplicity::Some => len >= 1,
                    Multiplicity::No => len == 0,
                    Multiplicity::One => len == 1,
                    Multiplicity::Lone => len <= 1,
                }
            }
            FormulaKind::Not(g) => !self.formula(g),
            FormulaKind::And(fs) => fs.iter().all(|g| self.formula(g)),
            FormulaKind::Or(fs) => fs.iter().any(|g| self.formula(g)),
            FormulaKind::Implies(a, b) => !self.formula(a) || self.formula(b),
            FormulaKind::Iff(a, b) => self.formula(a) == self.formula(b),
            FormulaKind::Quantified(q, decls, body) => {
                // LOGIC.md 5: bindings are counted as tuples.
                let mut total = 0u64;
                let mut true_count = 0u64;
                let mut chosen = Vec::new();
                self.bindings(decls, &mut chosen, &mut |ev, _| {
                    total += 1;
                    if ev.formula(body) {
                        true_count += 1;
                    }
                });
                match q {
                    Quantifier::All => true_count == total,
                    Quantifier::Some => true_count >= 1,
                    Quantifier::No => true_count == 0,
                    Quantifier::One => true_count == 1,
                    Quantifier::Lone => true_count <= 1,
                }
            }
        }
    }
}

fn transpose(n: u64, a: &BTreeSet<u64>) -> BTreeSet<u64> {
    a.iter().map(|x| (x % n) * n + x / n).collect()
}
