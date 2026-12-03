//! From formulas to the circuit (LOGIC.md section 12.3).
//!
//! An expression of arity `k` becomes a table from tuple index to boolean
//! value, absent meaning false. Quantifiers are grounded over the atoms
//! their declarations can hold. A node met again with the same values of
//! its free variables is translated once (R8).

use crate::circuit::{Bool, Circuit, FastMap};
use elinvar_logic::{
    BinaryOp, Bounds, Decl, Expr, ExprKind, Formula, FormulaKind, IntComparison, IntExpr,
    IntExprKind, IntOp, Multiplicity, Quantifier, Relation, TemporalBinaryOp, TemporalOp, UnaryOp,
    Variable,
};
use std::rc::Rc;

/// A sparse table: sorted `(tuple index, value)` pairs. Absent entries are false.
#[derive(Clone, Debug, Default)]
pub struct Table {
    pub arity: usize,
    pub entries: Vec<(u64, Bool)>,
}

impl Table {
    fn new(arity: usize) -> Table {
        Table {
            arity,
            entries: Vec::new(),
        }
    }

    fn with_capacity(arity: usize, cap: usize) -> Table {
        Table {
            arity,
            entries: Vec::with_capacity(cap),
        }
    }

    /// Visits every key present in `a` or `b`, in ascending order, with `(va, vb)`.
    fn merge_with(a: &Table, b: &Table, mut f: impl FnMut(u64, Bool, Bool)) {
        let (mut i, mut j) = (0, 0);
        let (ae, be) = (&a.entries, &b.entries);
        while i < ae.len() && j < be.len() {
            let (ka, va) = ae[i];
            let (kb, vb) = be[j];
            match ka.cmp(&kb) {
                std::cmp::Ordering::Less => {
                    f(ka, va, Bool::FALSE);
                    i += 1;
                }
                std::cmp::Ordering::Greater => {
                    f(kb, Bool::FALSE, vb);
                    j += 1;
                }
                std::cmp::Ordering::Equal => {
                    f(ka, va, vb);
                    i += 1;
                    j += 1;
                }
            }
        }
        while i < ae.len() {
            let (ka, va) = ae[i];
            f(ka, va, Bool::FALSE);
            i += 1;
        }
        while j < be.len() {
            let (kb, vb) = be[j];
            f(kb, Bool::FALSE, vb);
            j += 1;
        }
    }

    pub(crate) fn get(&self, i: u64) -> Bool {
        match self.entries.binary_search_by_key(&i, |&(k, _)| k) {
            Ok(idx) => self.entries[idx].1,
            Err(_) => Bool::FALSE,
        }
    }

    /// Appends `(i, v)` when keys are produced in strictly ascending order.
    #[inline]
    fn push_sorted(&mut self, i: u64, v: Bool) {
        if v != Bool::FALSE {
            debug_assert!(self.entries.last().is_none_or(|&(last, _)| i > last));
            self.entries.push((i, v));
        }
    }

    fn insert(&mut self, i: u64, v: Bool) {
        if v == Bool::FALSE {
            return;
        }
        if self.entries.last().is_none_or(|&(last, _)| i > last) {
            self.entries.push((i, v));
            return;
        }
        match self.entries.binary_search_by_key(&i, |&(k, _)| k) {
            Ok(idx) => self.entries[idx].1 = v,
            Err(idx) => self.entries.insert(idx, (i, v)),
        }
    }
}

/// The shape of a trace: `states` states looping to a fixed `loop_to` or,
/// when `loop_to` is `None` (`states > 1`), choosing the loop target with
/// selector variables in the circuit across `past_depth + 1` copies.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Shape {
    pub states: usize,
    pub loop_to: Option<usize>,
    pub past_depth: usize,
    pub positions: usize,
}

impl Shape {
    /// The shape of a static problem: one state looping to itself.
    pub fn single(past_depth: usize) -> Shape {
        Shape::new(1, 0, past_depth)
    }

    /// `states` states looping to a fixed `loop_to`.
    pub fn new(states: usize, loop_to: usize, past_depth: usize) -> Shape {
        Shape {
            states,
            loop_to: Some(loop_to),
            past_depth,
            positions: loop_to + (past_depth + 1) * (states - loop_to),
        }
    }

    /// `states` states with a circuit-chosen loop target and `past_depth + 1`
    /// unrolling copies (`pos = d * states + k` for copy `d` and state `k`).
    pub fn variable_loop(states: usize, past_depth: usize) -> Shape {
        if states <= 1 {
            return Shape::single(past_depth);
        }
        Shape {
            states,
            loop_to: None,
            past_depth,
            positions: (past_depth + 1) * states,
        }
    }

    fn period(&self) -> usize {
        self.states - self.loop_to.expect("fixed loop target")
    }

    fn next(&self, p: usize) -> usize {
        if p + 1 < self.positions {
            p + 1
        } else {
            self.positions - self.period()
        }
    }

    fn state_at(&self, p: usize) -> usize {
        if self.loop_to.is_none() {
            return p % self.states;
        }
        if p < self.states {
            p
        } else {
            let j = self.loop_to.expect("fixed loop target");
            j + (p - j) % self.period()
        }
    }

    /// The positions from `p` on, until one repeats (fixed loop only).
    fn forward(&self, p: usize) -> Vec<usize> {
        let mut seq = vec![p];
        let mut q = p;
        loop {
            q = self.next(q);
            if seq.contains(&q) {
                return seq;
            }
            seq.push(q);
        }
    }
}

/// The translation of one problem: the circuit, the tables of the
/// relations, and the caches.
pub struct Translator<'c> {
    pub circuit: &'c mut Circuit,
    n: u64,
    shape: Shape,
    pos: usize,
    /// A fixed relation has one table; a changing one, one per state.
    relations: Vec<(Relation, Vec<Table>)>,
    /// Selector variables `loop_0..loop_{L-1}` when `shape.loop_to` is `None`.
    loop_vars: Vec<Bool>,
    /// `in_loop[q] = loop_0 or ... or loop_q`: whether state `q` is in the loop.
    in_loop: Vec<Bool>,
    env: Vec<(Variable, u64)>,
    /// Lookup-only caches, never iterated (AGENTS.md law 16).
    free_vars: FastMap<usize, Vec<Variable>>,
    expr_cache: FastMap<(usize, usize, Vec<u64>), Rc<Table>>,
    formula_cache: FastMap<(usize, usize, Vec<u64>), Bool>,
    int_cache: FastMap<(usize, usize, Vec<u64>), Vec<Bool>>,
    /// The bitwidth, and the integer atoms with their integers, in index
    /// order (LOGIC.md 16.1).
    width: usize,
    ints: Vec<(u64, i64)>,
    deadline: Option<std::time::Instant>,
    timed_out: bool,
    ticks: u32,
    no_overflow: bool,
    overflow_guards: Vec<Bool>,
}

/// One primary variable: its relation's position in the bounds, the state
/// (0 for a fixed relation), the tuple, and the value.
#[derive(Clone, Copy, Debug)]
pub struct Primary {
    pub relation: usize,
    pub state: usize,
    pub tuple: u64,
    pub value: Bool,
}

impl<'c> Translator<'c> {
    /// Makes the tables of the relations: true on the lower bound, a new
    /// primary variable on the rest of the upper bound, relation by
    /// relation, a changing relation's state by state, and by tuple index
    /// (LOGIC.md 12.3 and 13.4). When `shape.loop_to` is `None`, also
    /// allocates one loop-selector variable per state after the primaries.
    pub fn new(
        circuit: &'c mut Circuit,
        bounds: &Bounds,
        shape: Shape,
    ) -> (Translator<'c>, Vec<Primary>, Vec<Bool>) {
        let mut relations = Vec::new();
        let mut primaries = Vec::new();
        for (pos, (r, lower, upper)) in bounds.entries().enumerate() {
            let lower: Vec<u64> = lower.indices().collect();
            let count = if r.is_changing() { shape.states } else { 1 };
            let mut tables = Vec::with_capacity(count);
            for state in 0..count {
                let mut t = Table::new(r.arity());
                for i in upper.indices() {
                    let v = if lower.binary_search(&i).is_ok() {
                        Bool::TRUE
                    } else {
                        let v = circuit.new_var();
                        primaries.push(Primary {
                            relation: pos,
                            state,
                            tuple: i,
                            value: v,
                        });
                        v
                    };
                    t.insert(i, v);
                }
                tables.push(t);
            }
            relations.push((r.clone(), tables));
        }
        let loop_vars: Vec<Bool> = if shape.loop_to.is_none() {
            (0..shape.states).map(|_| circuit.new_var()).collect()
        } else {
            Vec::new()
        };
        let mut in_loop = Vec::with_capacity(loop_vars.len());
        let mut acc = Bool::FALSE;
        for &lv in &loop_vars {
            acc = circuit.or([acc, lv]);
            in_loop.push(acc);
        }
        let tr = Translator {
            circuit,
            n: bounds.universe().size() as u64,
            shape,
            pos: 0,
            relations,
            loop_vars: loop_vars.clone(),
            in_loop,
            env: Vec::new(),
            free_vars: FastMap::default(),
            expr_cache: FastMap::default(),
            formula_cache: FastMap::default(),
            int_cache: FastMap::default(),
            width: bounds.universe().bitwidth() as usize,
            ints: bounds
                .universe()
                .int_atoms()
                .map(|(a, v)| (a as u64, v))
                .collect(),
            deadline: None,
            timed_out: false,
            ticks: 0,
            no_overflow: false,
            overflow_guards: Vec::new(),
        };
        (tr, primaries, loop_vars)
    }

    /// Enables or disables Alloy-style signed integer overflow prevention
    /// (`noOverflow` in `A4Options.java`).
    pub fn set_no_overflow(&mut self, on: bool) {
        self.no_overflow = on;
    }

    /// Conjunction of all overflow-freedom guards collected during translation.
    pub fn overflow_free(&mut self) -> Bool {
        let guards = std::mem::take(&mut self.overflow_guards);
        self.circuit.and(guards)
    }

    fn record_add_overflow(&mut self, x: &[Bool], y: &[Bool], res: &[Bool]) {
        if !self.no_overflow || x.is_empty() {
            return;
        }
        let (sx, sy, sr) = (x[x.len() - 1], y[y.len() - 1], res[res.len() - 1]);
        let same_sign = !self.circuit.xor(sx, sy);
        let sign_flipped = self.circuit.xor(sx, sr);
        let overflow = self.circuit.and([same_sign, sign_flipped]);
        self.overflow_guards.push(!overflow);
    }

    fn record_sub_overflow(&mut self, x: &[Bool], y: &[Bool], res: &[Bool]) {
        if !self.no_overflow || x.is_empty() {
            return;
        }
        let (sx, sy, sr) = (x[x.len() - 1], y[y.len() - 1], res[res.len() - 1]);
        let diff_sign = self.circuit.xor(sx, sy);
        let sign_flipped = self.circuit.xor(sx, sr);
        let overflow = self.circuit.and([diff_sign, sign_flipped]);
        self.overflow_guards.push(!overflow);
    }

    fn record_div_overflow(&mut self, x: &[Bool], y: &[Bool]) {
        if !self.no_overflow || x.is_empty() {
            return;
        }
        let w = x.len();
        // Signed division overflows iff x == MIN (100...0) and y == -1 (111...1).
        let mut is_min_parts = Vec::with_capacity(w);
        is_min_parts.push(x[w - 1]);
        for &b in &x[..w - 1] {
            is_min_parts.push(!b);
        }
        let is_min = self.circuit.and(is_min_parts);
        let is_neg1 = self.circuit.and(y.iter().copied());
        let overflow = self.circuit.and([is_min, is_neg1]);
        self.overflow_guards.push(!overflow);
    }

    fn record_mul_overflow(&mut self, x: &[Bool], y: &[Bool]) {
        if !self.no_overflow || x.is_empty() {
            return;
        }
        let w = x.len();
        let wide_w = w * 2;
        let mut sx = x.to_vec();
        sx.resize(wide_w, x[w - 1]);
        let mut sy = y.to_vec();
        sy.resize(wide_w, y[w - 1]);
        let prod = self.multiply(&sx, &sy);
        let sign = prod[w - 1];
        for &hi in &prod[w..wide_w] {
            let diff = self.circuit.xor(hi, sign);
            self.overflow_guards.push(!diff);
        }
    }

    /// Sets an optional wall-clock deadline checked periodically during translation
    /// (B69, Law 17: can only abort translation into `Unknown`, never change an instance).
    pub fn set_deadline(&mut self, deadline: Option<std::time::Instant>) {
        self.deadline = deadline;
    }

    /// Whether translation stopped early because the wall-clock deadline expired.
    pub fn timed_out(&self) -> bool {
        self.timed_out
    }

    fn check_deadline(&mut self) -> bool {
        if self.timed_out {
            return true;
        }
        if let Some(d) = self.deadline {
            self.ticks = self.ticks.wrapping_add(1);
            if self.ticks & 0xff == 0 && std::time::Instant::now() >= d {
                self.timed_out = true;
                return true;
            }
        }
        false
    }

    /// Constrains the loop selector variables so that exactly one state is
    /// the loop target (`Bool::TRUE` when the loop target is fixed).
    pub fn loop_constraint(&mut self) -> Bool {
        if self.loop_vars.is_empty() {
            return Bool::TRUE;
        }
        let vs = self.loop_vars.clone();
        self.count(Multiplicity::One, vs)
    }

    fn pow(&self, k: usize) -> u64 {
        self.n.pow(k as u32)
    }

    fn arity(e: &Expr) -> usize {
        e.arity()
            .expect("problems are checked before translation, so every node is well formed")
    }

    /// The table of a relation in a state; a fixed relation has one.
    pub fn relation_table_in(&self, r: &Relation, state: usize) -> &Table {
        let tables = &self
            .relations
            .iter()
            .find(|(s, _)| s == r)
            .expect("problems are checked before translation, so every relation is bounded")
            .1;
        &tables[if r.is_changing() { state } else { 0 }]
    }

    /// The table of a relation at the current position.
    fn relation_table(&self, r: &Relation) -> &Table {
        self.relation_table_in(r, self.shape.state_at(self.pos))
    }

    fn at<T>(&mut self, p: usize, f: impl FnOnce(&mut Self) -> T) -> T {
        let old = self.pos;
        self.pos = p;
        let out = f(self);
        self.pos = old;
        out
    }

    // Free variables, by first occurrence, for the cache key.

    fn expr_free(&mut self, e: &Expr) -> Vec<Variable> {
        let id = node_id_expr(e);
        if let Some(v) = self.free_vars.get(&id) {
            return v.clone();
        }
        let mut out = Vec::new();
        match e.kind() {
            ExprKind::Variable(v) => out.push(v.clone()),
            ExprKind::Binary(_, a, b) => {
                add_all(&mut out, self.expr_free(a));
                add_all(&mut out, self.expr_free(b));
            }
            ExprKind::Unary(_, a) | ExprKind::Prime(a) => add_all(&mut out, self.expr_free(a)),
            ExprKind::Comprehension(decls, body) => {
                let inner = self.formula_free(body);
                add_all(&mut out, self.decls_free(decls, inner));
            }
            ExprKind::IfThenElse(c, a, b) => {
                add_all(&mut out, self.formula_free(c));
                add_all(&mut out, self.expr_free(a));
                add_all(&mut out, self.expr_free(b));
            }
            ExprKind::IntToSet(v) => add_all(&mut out, self.int_free(v)),
            _ => {}
        }
        self.free_vars.insert(id, out.clone());
        out
    }

    fn int_free(&mut self, v: &IntExpr) -> Vec<Variable> {
        let id = node_id_int(v);
        if let Some(fv) = self.free_vars.get(&id) {
            return fv.clone();
        }
        let mut out = Vec::new();
        match v.kind() {
            IntExprKind::Constant(_) => {}
            IntExprKind::Count(e) | IntExprKind::Sum(e) => add_all(&mut out, self.expr_free(e)),
            IntExprKind::Binary(_, a, b) => {
                add_all(&mut out, self.int_free(a));
                add_all(&mut out, self.int_free(b));
            }
            IntExprKind::Negate(a) => add_all(&mut out, self.int_free(a)),
            IntExprKind::IfThenElse(c, a, b) => {
                add_all(&mut out, self.formula_free(c));
                add_all(&mut out, self.int_free(a));
                add_all(&mut out, self.int_free(b));
            }
            IntExprKind::SumOver(decls, body) => {
                let inner = self.int_free(body);
                add_all(&mut out, self.decls_free(decls, inner));
            }
        }
        self.free_vars.insert(id, out.clone());
        out
    }

    fn decls_free(&mut self, decls: &[Decl], body: Vec<Variable>) -> Vec<Variable> {
        let mut out = Vec::new();
        for (i, d) in decls.iter().enumerate() {
            let fv = self.expr_free(&d.expr);
            add_all(
                &mut out,
                fv.into_iter()
                    .filter(|v| !decls[..i].iter().any(|e| &e.var == v))
                    .collect(),
            );
        }
        add_all(
            &mut out,
            body.into_iter()
                .filter(|v| !decls.iter().any(|d| &d.var == v))
                .collect(),
        );
        out
    }

    fn formula_free(&mut self, f: &Formula) -> Vec<Variable> {
        let id = node_id_formula(f);
        if let Some(v) = self.free_vars.get(&id) {
            return v.clone();
        }
        let mut out = Vec::new();
        match f.kind() {
            FormulaKind::Subset(a, b) | FormulaKind::Equal(a, b) => {
                add_all(&mut out, self.expr_free(a));
                add_all(&mut out, self.expr_free(b));
            }
            FormulaKind::Multiplicity(_, a) => add_all(&mut out, self.expr_free(a)),
            FormulaKind::Not(g) => add_all(&mut out, self.formula_free(g)),
            FormulaKind::And(fs) | FormulaKind::Or(fs) => {
                for g in fs {
                    add_all(&mut out, self.formula_free(g));
                }
            }
            FormulaKind::Implies(a, b)
            | FormulaKind::Iff(a, b)
            | FormulaKind::TemporalBinary(_, a, b) => {
                add_all(&mut out, self.formula_free(a));
                add_all(&mut out, self.formula_free(b));
            }
            FormulaKind::Temporal(_, g) => add_all(&mut out, self.formula_free(g)),
            FormulaKind::Quantified(_, decls, body) => {
                let inner = self.formula_free(body);
                add_all(&mut out, self.decls_free(decls, inner));
            }
            FormulaKind::IntCompare(_, a, b) => {
                add_all(&mut out, self.int_free(a));
                add_all(&mut out, self.int_free(b));
            }
            FormulaKind::Constant(_) => {}
        }
        self.free_vars.insert(id, out.clone());
        out
    }

    fn key(&self, vars: &[Variable]) -> Vec<u64> {
        vars.iter()
            .map(|v| {
                self.env
                    .iter()
                    .rev()
                    .find(|(w, _)| w == v)
                    .map(|(_, a)| *a)
                    .expect("problems are checked before translation, so no variable is free")
            })
            .collect()
    }

    /// The table of an expression.
    pub fn expr(&mut self, e: &Expr) -> Rc<Table> {
        let fv = self.expr_free(e);
        let key = (node_id_expr(e), self.pos, self.key(&fv));
        if let Some(t) = self.expr_cache.get(&key) {
            return Rc::clone(t);
        }
        let t = Rc::new(self.expr_uncached(e));
        self.expr_cache.insert(key, Rc::clone(&t));
        t
    }

    fn expr_uncached(&mut self, e: &Expr) -> Table {
        let n = self.n;
        let arity = Self::arity(e);
        let mut out = Table::new(arity);
        match e.kind() {
            ExprKind::Relation(r) => return self.relation_table(r).clone(),
            ExprKind::Variable(v) => {
                let atom = self.key(std::slice::from_ref(v))[0];
                out.insert(atom, Bool::TRUE);
            }
            ExprKind::None => {}
            ExprKind::Univ => {
                for a in 0..n {
                    out.insert(a, Bool::TRUE);
                }
            }
            ExprKind::Iden => {
                for a in 0..n {
                    out.insert(a * n + a, Bool::TRUE);
                }
            }
            ExprKind::Binary(op, a, b) => {
                let ta = self.expr(a);
                let tb = self.expr(b);
                return self.binary(*op, &ta, &tb, arity);
            }
            ExprKind::Unary(op, a) => {
                let ta = self.expr(a);
                return match op {
                    UnaryOp::Transpose => {
                        out.entries.reserve(ta.entries.len());
                        for &(i, v) in &ta.entries {
                            out.entries.push(((i % n) * n + i / n, v));
                        }
                        out.entries.sort_unstable_by_key(|&(k, _)| k);
                        out
                    }
                    UnaryOp::Closure => self.closure(&ta),
                    UnaryOp::ReflexiveClosure => {
                        let t = self.closure(&ta);
                        let mut diag = Table::with_capacity(2, n as usize);
                        for a in 0..n {
                            diag.push_sorted(a * n + a, Bool::TRUE);
                        }
                        let mut merged = Table::with_capacity(2, t.entries.len() + n as usize);
                        Table::merge_with(&t, &diag, |k, vt, vd| {
                            merged.push_sorted(k, if vd == Bool::TRUE { Bool::TRUE } else { vt });
                        });
                        merged
                    }
                };
            }
            ExprKind::Comprehension(decls, body) => {
                let mut pairs: Vec<(u64, Bool)> = Vec::new();
                let mut chosen = Vec::new();
                let mut guards = Vec::new();
                self.bindings(decls, &mut chosen, &mut guards, &mut |tr, atoms, guards| {
                    let b = tr.formula(body);
                    let mut all = guards.to_vec();
                    all.push(b);
                    let v = tr.circuit.and(all);
                    if v != Bool::FALSE {
                        let idx = atoms.iter().fold(0u64, |acc, &x| acc * n + x);
                        pairs.push((idx, v));
                    }
                });
                pairs.sort_by_key(|&(k, _)| k);
                let mut i = 0;
                while i < pairs.len() {
                    let k = pairs[i].0;
                    let start = i;
                    while i < pairs.len() && pairs[i].0 == k {
                        i += 1;
                    }
                    let v = self.circuit.or(pairs[start..i].iter().map(|&(_, b)| b));
                    out.push_sorted(k, v);
                }
            }
            ExprKind::Prime(a) => {
                if self.shape.loop_to.is_some() {
                    let next = self.shape.next(self.pos);
                    return Rc::unwrap_or_clone(self.at(next, |tr| tr.expr(a)));
                }
                let l = self.shape.states;
                let d = self.pos / l;
                let k = self.pos % l;
                if k + 1 < l {
                    return Rc::unwrap_or_clone(self.at(self.pos + 1, |tr| tr.expr(a)));
                }
                let d_next = (d + 1).min(self.shape.past_depth);
                let tables: Vec<Rc<Table>> = (0..l)
                    .map(|j| self.at(d_next * l + j, |tr| tr.expr(a)))
                    .collect();
                let mut keys: Vec<u64> = tables
                    .iter()
                    .flat_map(|t| t.entries.iter().map(|&(k, _)| k))
                    .collect();
                keys.sort_unstable();
                keys.dedup();
                for idx in keys {
                    let parts: Vec<Bool> = (0..l)
                        .map(|j| {
                            let lv = self.loop_vars[j];
                            self.circuit.and([lv, tables[j].get(idx)])
                        })
                        .collect();
                    let v = self.circuit.or(parts);
                    out.push_sorted(idx, v);
                }
            }
            ExprKind::IntToSet(v) => {
                // LOGIC.md 16.4: an integer atom's entry is whether the
                // value is its integer.
                let bits = self.int(v);
                for (atom, k) in self.ints.clone() {
                    let c = self.constant(k);
                    let eq = self.int_equal(&bits, &c);
                    out.insert(atom, eq);
                }
            }
            ExprKind::IfThenElse(c, a, b) => {
                let cv = self.formula(c);
                let ta = self.expr(a);
                let tb = self.expr(b);
                Table::merge_with(&ta, &tb, |i, va, vb| {
                    let v = self.circuit.ite(cv, va, vb);
                    out.push_sorted(i, v);
                });
            }
        }
        out
    }

    fn binary(&mut self, op: BinaryOp, a: &Table, b: &Table, arity: usize) -> Table {
        let n = self.n;
        let mut out = Table::new(arity);
        match op {
            BinaryOp::Union => {
                out.entries.reserve(a.entries.len().max(b.entries.len()));
                Table::merge_with(a, b, |i, va, vb| {
                    let v = self.circuit.or([va, vb]);
                    out.push_sorted(i, v);
                });
            }
            BinaryOp::Intersection => {
                let (mut i, mut j) = (0, 0);
                let (ae, be) = (&a.entries, &b.entries);
                while i < ae.len() && j < be.len() {
                    match ae[i].0.cmp(&be[j].0) {
                        std::cmp::Ordering::Less => i += 1,
                        std::cmp::Ordering::Greater => j += 1,
                        std::cmp::Ordering::Equal => {
                            let w = self.circuit.and([ae[i].1, be[j].1]);
                            out.push_sorted(ae[i].0, w);
                            i += 1;
                            j += 1;
                        }
                    }
                }
            }
            BinaryOp::Difference => {
                let (mut i, mut j) = (0, 0);
                let (ae, be) = (&a.entries, &b.entries);
                while i < ae.len() && j < be.len() {
                    match ae[i].0.cmp(&be[j].0) {
                        std::cmp::Ordering::Less => {
                            out.push_sorted(ae[i].0, ae[i].1);
                            i += 1;
                        }
                        std::cmp::Ordering::Greater => j += 1,
                        std::cmp::Ordering::Equal => {
                            let w = self.circuit.and([ae[i].1, !be[j].1]);
                            out.push_sorted(ae[i].0, w);
                            i += 1;
                            j += 1;
                        }
                    }
                }
                while i < ae.len() {
                    out.push_sorted(ae[i].0, ae[i].1);
                    i += 1;
                }
            }
            BinaryOp::Join => return self.join(a, b),
            BinaryOp::Product => {
                let shift = self.pow(b.arity);
                out.entries.reserve(a.entries.len() * b.entries.len());
                for &(x, va) in &a.entries {
                    for &(y, vb) in &b.entries {
                        let v = self.circuit.and([va, vb]);
                        out.push_sorted(x * shift + y, v);
                    }
                }
            }
            BinaryOp::Override => {
                // LOGIC.md 3: a tuple of A stays when B has no tuple with
                // its first atom.
                let row = self.pow(a.arity - 1);
                let mut row_any: Vec<Bool> = vec![Bool::FALSE; n as usize];
                let mut j = 0;
                while j < b.entries.len() {
                    let r = (b.entries[j].0 / row) as usize;
                    let start = j;
                    while j < b.entries.len() && (b.entries[j].0 / row) as usize == r {
                        j += 1;
                    }
                    row_any[r] = self.circuit.or(b.entries[start..j].iter().map(|&(_, v)| v));
                }
                Table::merge_with(a, b, |i, va, vb| {
                    let blocked = row_any[(i / row) as usize];
                    let keep = self.circuit.and([va, !blocked]);
                    let v = self.circuit.or([keep, vb]);
                    out.push_sorted(i, v);
                });
            }
            BinaryOp::DomainRestriction => {
                let row = self.pow(b.arity - 1);
                for &(y, vb) in &b.entries {
                    let v = self.circuit.and([vb, a.get(y / row)]);
                    out.push_sorted(y, v);
                }
            }
            BinaryOp::RangeRestriction => {
                for &(x, va) in &a.entries {
                    let v = self.circuit.and([va, b.get(x % n)]);
                    out.push_sorted(x, v);
                }
            }
        }
        out
    }

    fn join(&mut self, a: &Table, b: &Table) -> Table {
        let out_arity = a.arity + b.arity - 2;
        if a.entries.is_empty() || b.entries.is_empty() {
            return Table::new(out_arity);
        }
        let n = self.n;
        let tail = self.pow(b.arity - 1);
        // `b.entries` is sorted by `y`, so entries sharing `first = y / tail`
        // form a contiguous slice.
        let mut ranges = vec![(0usize, 0usize); n as usize];
        let mut idx = 0;
        while idx < b.entries.len() {
            let first = (b.entries[idx].0 / tail) as usize;
            let start = idx;
            while idx < b.entries.len() && (b.entries[idx].0 / tail) as usize == first {
                idx += 1;
            }
            ranges[first] = (start, idx);
        }
        let mut pairs: Vec<(u64, Bool)> = Vec::new();
        for &(x, va) in &a.entries {
            let (start, end) = ranges[(x % n) as usize];
            if start < end {
                let prefix = (x / n) * tail;
                for &(y, vb) in &b.entries[start..end] {
                    let v = self.circuit.and([va, vb]);
                    if v != Bool::FALSE {
                        pairs.push((prefix + (y % tail), v));
                    }
                }
            }
        }
        if pairs.is_empty() {
            return Table::new(out_arity);
        }
        pairs.sort_by_key(|&(k, _)| k);
        let mut out = Table::new(out_arity);
        let mut i = 0;
        while i < pairs.len() {
            let k = pairs[i].0;
            let start = i;
            while i < pairs.len() && pairs[i].0 == k {
                i += 1;
            }
            let v = self.circuit.or(pairs[start..i].iter().map(|&(_, b)| b));
            out.push_sorted(k, v);
        }
        out
    }

    /// LOGIC.md 12.3: `T = A`, then `T = T + T . T` until `T` covers paths
    /// of length `n`.
    fn closure(&mut self, a: &Table) -> Table {
        if a.entries.is_empty() {
            return Table::new(2);
        }
        let mut t = a.clone();
        let mut covered = 1u64;
        while covered < self.n {
            let tt = self.join(&t, &t);
            if tt.entries.is_empty() {
                break;
            }
            let next = self.binary(BinaryOp::Union, &t, &tt, 2);
            if next.entries == t.entries {
                break;
            }
            t = next;
            covered *= 2;
        }
        t
    }

    /// Calls `visit` for each binding of the declarations, with the atoms
    /// and the guards along the way (LOGIC.md 12.3).
    fn bindings(
        &mut self,
        decls: &[Decl],
        chosen: &mut Vec<u64>,
        guards: &mut Vec<Bool>,
        visit: &mut Visit<'_, 'c>,
    ) {
        let k = chosen.len();
        if k == decls.len() {
            visit(self, chosen, guards);
            return;
        }
        let range = self.expr(&decls[k].expr);
        for &(atom, g) in &range.entries {
            self.env.push((decls[k].var.clone(), atom));
            chosen.push(atom);
            guards.push(g);
            self.bindings(decls, chosen, guards, visit);
            guards.pop();
            chosen.pop();
            self.env.pop();
        }
    }

    /// LOGIC.md 12.3: `lone` as a sequential counter. With `p0` false and
    /// `pi = p(i-1) or vi`, no `vi` is true when `p(i-1)` is. Returns the
    /// condition and the last prefix, `pk`, which is `some`.
    fn sequential(&mut self, vs: &[Bool]) -> (Bool, Bool) {
        let mut parts = Vec::with_capacity(vs.len());
        let mut prefix = Bool::FALSE;
        for &v in vs {
            let both = self.circuit.and([v, prefix]);
            parts.push(!both);
            prefix = self.circuit.or([prefix, v]);
        }
        (self.circuit.and(parts), prefix)
    }

    fn count(&mut self, m: Multiplicity, vs: Vec<Bool>) -> Bool {
        match m {
            Multiplicity::Some => self.circuit.or(vs),
            Multiplicity::No => !self.circuit.or(vs),
            Multiplicity::Lone => self.sequential(&vs).0,
            Multiplicity::One => {
                let (lone, some) = self.sequential(&vs);
                self.circuit.and([lone, some])
            }
        }
    }

    /// The value of a formula.
    pub fn formula(&mut self, f: &Formula) -> Bool {
        if self.check_deadline() {
            return Bool::FALSE;
        }
        let fv = self.formula_free(f);
        let key = (node_id_formula(f), self.pos, self.key(&fv));
        if let Some(&b) = self.formula_cache.get(&key) {
            return b;
        }
        let b = self.formula_uncached(f);
        self.formula_cache.insert(key, b);
        b
    }

    fn formula_uncached(&mut self, f: &Formula) -> Bool {
        match f.kind() {
            FormulaKind::Constant(true) => Bool::TRUE,
            FormulaKind::Constant(false) => Bool::FALSE,
            FormulaKind::Subset(a, b) => {
                let ta = self.expr(a);
                let tb = self.expr(b);
                let mut parts = Vec::with_capacity(ta.entries.len());
                let (mut i, mut j) = (0, 0);
                let (ae, be) = (&ta.entries, &tb.entries);
                while i < ae.len() {
                    let (ka, va) = ae[i];
                    while j < be.len() && be[j].0 < ka {
                        j += 1;
                    }
                    let vb = if j < be.len() && be[j].0 == ka {
                        be[j].1
                    } else {
                        Bool::FALSE
                    };
                    parts.push(self.circuit.implies(va, vb));
                    i += 1;
                }
                self.circuit.and(parts)
            }
            FormulaKind::Equal(a, b) => {
                let ta = self.expr(a);
                let tb = self.expr(b);
                // LOGIC.md 12.3: equality is inclusion both ways.
                let mut parts = Vec::with_capacity((ta.entries.len() + tb.entries.len()) * 2);
                Table::merge_with(&ta, &tb, |_, va, vb| {
                    parts.push(self.circuit.implies(va, vb));
                    parts.push(self.circuit.implies(vb, va));
                });
                self.circuit.and(parts)
            }
            FormulaKind::Multiplicity(m, a) => {
                let ta = self.expr(a);
                let vs: Vec<Bool> = ta.entries.iter().map(|&(_, v)| v).collect();
                self.count(*m, vs)
            }
            FormulaKind::Not(g) => !self.formula(g),
            FormulaKind::And(fs) => {
                let vs: Vec<Bool> = fs.iter().map(|g| self.formula(g)).collect();
                self.circuit.and(vs)
            }
            FormulaKind::Or(fs) => {
                let vs: Vec<Bool> = fs.iter().map(|g| self.formula(g)).collect();
                self.circuit.or(vs)
            }
            FormulaKind::Implies(a, b) => {
                let (va, vb) = (self.formula(a), self.formula(b));
                self.circuit.implies(va, vb)
            }
            FormulaKind::Iff(a, b) => {
                let (va, vb) = (self.formula(a), self.formula(b));
                self.circuit.iff(va, vb)
            }
            FormulaKind::Quantified(q, decls, body) => {
                let mut cases: Vec<(Bool, Bool)> = Vec::new();
                let mut chosen = Vec::new();
                let mut guards = Vec::new();
                self.bindings(decls, &mut chosen, &mut guards, &mut |tr, _, guards| {
                    let g = tr.circuit.and(guards.iter().copied());
                    let b = tr.formula(body);
                    cases.push((g, b));
                });
                match q {
                    Quantifier::All => {
                        let parts: Vec<Bool> = cases
                            .iter()
                            .map(|&(g, b)| self.circuit.implies(g, b))
                            .collect();
                        self.circuit.and(parts)
                    }
                    _ => {
                        let vs: Vec<Bool> = cases
                            .iter()
                            .map(|&(g, b)| self.circuit.and([g, b]))
                            .collect();
                        let m = match q {
                            Quantifier::Some => Multiplicity::Some,
                            Quantifier::No => Multiplicity::No,
                            Quantifier::One => Multiplicity::One,
                            Quantifier::Lone | Quantifier::All => Multiplicity::Lone,
                        };
                        self.count(m, vs)
                    }
                }
            }
            FormulaKind::Temporal(op, g) => self.temporal(f, *op, g),
            FormulaKind::TemporalBinary(op, a, b) => self.temporal_binary(f, *op, a, b),
            FormulaKind::IntCompare(op, a, b) => {
                let (x, y) = (self.int(a), self.int(b));
                match op {
                    IntComparison::Equal => self.int_equal(&x, &y),
                    IntComparison::Less => self.int_less(&x, &y),
                    IntComparison::Greater => self.int_less(&y, &x),
                    IntComparison::LessOrEqual => {
                        let (lt, eq) = (self.int_less(&x, &y), self.int_equal(&x, &y));
                        self.circuit.or([lt, eq])
                    }
                    IntComparison::GreaterOrEqual => {
                        let (lt, eq) = (self.int_less(&y, &x), self.int_equal(&x, &y));
                        self.circuit.or([lt, eq])
                    }
                }
            }
        }
    }

    /// The bits of an integer expression, least significant first, `width`
    /// of them (LOGIC.md 16.4).
    pub fn int(&mut self, v: &IntExpr) -> Vec<Bool> {
        let fv = self.int_free(v);
        let key = (node_id_int(v), self.pos, self.key(&fv));
        if let Some(bits) = self.int_cache.get(&key) {
            return bits.clone();
        }
        let bits = self.int_uncached(v);
        self.int_cache.insert(key, bits.clone());
        bits
    }

    fn int_uncached(&mut self, v: &IntExpr) -> Vec<Bool> {
        let w = self.width;
        match v.kind() {
            IntExprKind::Constant(k) => self.constant(*k),
            IntExprKind::Count(e) => {
                // LOGIC.md 16.4: balanced tree of adders over the entries of
                // `e` in index order, as Kodkod's BooleanFactory.sum builds it.
                let t = self.expr(e);
                let entries: Vec<Bool> = t.entries.iter().map(|&(_, v)| v).collect();
                let mut sum = self.sum_bits(&entries);
                sum.resize(w, Bool::FALSE);
                sum
            }
            IntExprKind::Sum(e) => {
                let t = self.expr(e);
                let terms: Vec<Vec<Bool>> = self
                    .ints
                    .clone()
                    .into_iter()
                    .map(|(atom, k)| {
                        let entry = t.get(atom);
                        let c = self.constant(k);
                        let zero = self.constant(0);
                        self.ite_bits(entry, &c, &zero)
                    })
                    .collect();
                self.sum_tree(&terms)
            }
            IntExprKind::Binary(op, a, b) => {
                let (x, y) = (self.int(a), self.int(b));
                match op {
                    IntOp::Plus => {
                        let res = self.add(&x, &y, Bool::FALSE);
                        self.record_add_overflow(&x, &y, &res);
                        res
                    }
                    IntOp::Minus => {
                        let res = self.subtract(&x, &y);
                        self.record_sub_overflow(&x, &y, &res);
                        res
                    }
                    IntOp::Times => {
                        self.record_mul_overflow(&x, &y);
                        self.multiply(&x, &y)
                    }
                    IntOp::Divide => {
                        self.record_div_overflow(&x, &y);
                        self.divide(&x, &y).0
                    }
                    IntOp::Remainder => self.divide(&x, &y).1,
                    IntOp::ShiftLeft | IntOp::ShiftRight | IntOp::UnsignedShiftRight => {
                        self.shift(*op, &x, &y)
                    }
                    // `IntOp` is `#[non_exhaustive]` for other crates; every
                    // operator of this version has its arm above.
                    _ => unreachable!("IntOp {op:?} has no circuit in this version of elinvar"),
                }
            }
            IntExprKind::Negate(a) => {
                let x = self.int(a);
                let zero = self.constant(0);
                let res = self.subtract(&zero, &x);
                self.record_sub_overflow(&zero, &x, &res);
                res
            }
            IntExprKind::IfThenElse(c, a, b) => {
                let cv = self.formula(c);
                let (x, y) = (self.int(a), self.int(b));
                self.ite_bits(cv, &x, &y)
            }
            IntExprKind::SumOver(decls, body) => {
                let mut terms: Vec<(Bool, Vec<Bool>)> = Vec::new();
                let mut chosen = Vec::new();
                let mut guards = Vec::new();
                self.bindings(decls, &mut chosen, &mut guards, &mut |tr, _, guards| {
                    let g = tr.circuit.and(guards.iter().copied());
                    let n = tr.int(body);
                    terms.push((g, n));
                });
                let terms: Vec<Vec<Bool>> = terms
                    .into_iter()
                    .map(|(g, n)| {
                        let zero = self.constant(0);
                        self.ite_bits(g, &n, &zero)
                    })
                    .collect();
                self.sum_tree(&terms)
            }
        }
    }

    /// Balanced binary tree sum of 1-bit values, keeping only as many bits as
    /// each subtree's maximum count needs, capped at `self.width`.
    fn sum_bits(&mut self, bits: &[Bool]) -> Vec<Bool> {
        match bits {
            [] => vec![Bool::FALSE],
            [only] => vec![*only],
            _ => {
                let mid = bits.len() / 2;
                let mut left = self.sum_bits(&bits[..mid]);
                let mut right = self.sum_bits(&bits[mid..]);
                let need = (bits.len().ilog2() as usize + 1).min(self.width);
                left.resize(need, Bool::FALSE);
                right.resize(need, Bool::FALSE);
                self.add(&left, &right, Bool::FALSE)
            }
        }
    }

    /// Balanced binary tree sum of `self.width`-bit numbers.
    fn sum_tree(&mut self, terms: &[Vec<Bool>]) -> Vec<Bool> {
        match terms {
            [] => self.constant(0),
            [only] => only.clone(),
            _ => {
                let mid = terms.len() / 2;
                let left = self.sum_tree(&terms[..mid]);
                let right = self.sum_tree(&terms[mid..]);
                let res = self.add(&left, &right, Bool::FALSE);
                self.record_add_overflow(&left, &right, &res);
                res
            }
        }
    }

    /// The bits of `k` wrapped at the width: constants.
    fn constant(&self, k: i64) -> Vec<Bool> {
        (0..self.width)
            .map(|i| {
                if (k >> i.min(63)) & 1 == 1 {
                    Bool::TRUE
                } else {
                    Bool::FALSE
                }
            })
            .collect()
    }

    /// LOGIC.md 16.4: `x xor y`.
    fn xor(&mut self, x: Bool, y: Bool) -> Bool {
        self.circuit.xor(x, y)
    }

    /// LOGIC.md 16.4: majority of three values.
    fn maj(&mut self, x: Bool, y: Bool, z: Bool) -> Bool {
        self.circuit.maj(x, y, z)
    }

    fn ite_bits(&mut self, c: Bool, x: &[Bool], y: &[Bool]) -> Vec<Bool> {
        x.iter()
            .zip(y)
            .map(|(&a, &b)| self.circuit.ite(c, a, b))
            .collect()
    }

    /// LOGIC.md 16.4: Pardinus's barrel shifter (`TwosComplementInt.shl`
    /// and `shr` at `d3e7aea`): for each of the `m` low bits `i` of `y`, `m`
    /// the bits of `w - 1`, the value becomes itself moved by `2^i` where
    /// that bit is true. `>>` fills with the sign bit of `x`, the others
    /// with false.
    fn shift(&mut self, op: IntOp, x: &[Bool], y: &[Bool]) -> Vec<Bool> {
        let w = x.len();
        let fill = if op == IntOp::ShiftRight {
            x[w - 1]
        } else {
            Bool::FALSE
        };
        let m = (usize::BITS - (w - 1).leading_zeros()) as usize;
        let mut v = x.to_vec();
        for (i, &bit) in y.iter().take(m).enumerate() {
            let by = 1usize.checked_shl(i as u32).unwrap_or(usize::MAX);
            let moved: Vec<Bool> = (0..w)
                .map(|j| {
                    if op == IntOp::ShiftLeft {
                        j.checked_sub(by).map_or(Bool::FALSE, |k| v[k])
                    } else {
                        j.checked_add(by).filter(|&k| k < w).map_or(fill, |k| v[k])
                    }
                })
                .collect();
            v = self.ite_bits(bit, &moved, &v);
        }
        v
    }

    /// `x + y + carry`, on as many bits as `x` has, from bit 0.
    fn add(&mut self, x: &[Bool], y: &[Bool], carry: Bool) -> Vec<Bool> {
        let mut c = carry;
        let mut out = Vec::with_capacity(x.len());
        for (&a, &b) in x.iter().zip(y) {
            let ab = self.xor(a, b);
            out.push(self.xor(ab, c));
            c = self.maj(a, b, c);
        }
        out
    }

    /// `x - y`: `x + not y + 1`.
    fn subtract(&mut self, x: &[Bool], y: &[Bool]) -> Vec<Bool> {
        let not_y: Vec<Bool> = y.iter().map(|&b| !b).collect();
        self.add(x, &not_y, Bool::TRUE)
    }

    /// LOGIC.md 16.4: for each bit `i` of `y`, add `x` shifted by `i` where
    /// that bit is true.
    fn multiply(&mut self, x: &[Bool], y: &[Bool]) -> Vec<Bool> {
        let w = x.len();
        let mut acc = vec![Bool::FALSE; w];
        for (i, &bit) in y.iter().enumerate() {
            let shifted: Vec<Bool> = (0..w)
                .map(|j| {
                    if j >= i {
                        self.circuit.and([bit, x[j - i]])
                    } else {
                        Bool::FALSE
                    }
                })
                .collect();
            acc = self.add(&acc, &shifted, Bool::FALSE);
        }
        acc
    }

    /// Whether `x < y` as unsigned numbers of the same width: decided at the
    /// highest bit where they differ, so built from bit 0 up, each bit
    /// overriding the ones below it.
    fn unsigned_less(&mut self, x: &[Bool], y: &[Bool]) -> Bool {
        let mut lt = Bool::FALSE;
        for (&a, &b) in x.iter().zip(y) {
            let here = self.circuit.and([!a, b]);
            let same = self.circuit.iff(a, b);
            let below = self.circuit.and([same, lt]);
            lt = self.circuit.or([here, below]);
        }
        lt
    }

    /// LOGIC.md 16.4: signed `x < y`.
    fn int_less(&mut self, x: &[Bool], y: &[Bool]) -> Bool {
        let w = x.len();
        let (sx, sy) = (x[w - 1], y[w - 1]);
        let neg_pos = self.circuit.and([sx, !sy]);
        let same = self.circuit.iff(sx, sy);
        let ult = self.unsigned_less(x, y);
        let both = self.circuit.and([same, ult]);
        self.circuit.or([neg_pos, both])
    }

    fn int_equal(&mut self, x: &[Bool], y: &[Bool]) -> Bool {
        let parts: Vec<Bool> = x
            .iter()
            .zip(y)
            .map(|(&a, &b)| !self.circuit.xor(a, b))
            .collect();
        self.circuit.and(parts)
    }

    /// LOGIC.md 16.2 and 16.4: the quotient rounded toward zero and the
    /// remainder with the sign of `x`, by long division of the magnitudes on
    /// one bit more than the width; by 0, minus the sign of `x`, and `x`.
    fn divide(&mut self, x: &[Bool], y: &[Bool]) -> (Vec<Bool>, Vec<Bool>) {
        let w = x.len();
        let (s, t) = (x[w - 1], y[w - 1]);
        // Sign-extended to w + 1 bits, then the magnitude.
        let wide = |v: &[Bool]| {
            let mut e = v.to_vec();
            e.push(v[w - 1]);
            e
        };
        let (xw, yw) = (wide(x), wide(y));
        let zero_wide = vec![Bool::FALSE; w + 1];
        let neg_x = self.subtract(&zero_wide, &xw);
        let neg_y = self.subtract(&zero_wide, &yw);
        let mag_x = self.ite_bits(s, &neg_x, &xw);
        let mag_y = self.ite_bits(t, &neg_y, &yw);
        // Long division from the top bit of |x| down.
        let mut r = vec![Bool::FALSE; w + 1];
        let mut q = vec![Bool::FALSE; w + 1];
        for i in (0..=w).rev() {
            let mut shifted = Vec::with_capacity(w + 1);
            shifted.push(mag_x[i]);
            shifted.extend_from_slice(&r[..w]);
            let less = self.unsigned_less(&shifted, &mag_y);
            let reduced = self.subtract(&shifted, &mag_y);
            r = self.ite_bits(!less, &reduced, &shifted);
            q[i] = !less;
        }
        let q_low = &q[..w];
        let r_low = &r[..w];
        let zero = self.constant(0);
        let neg_q = self.subtract(&zero, q_low);
        let neg_r = self.subtract(&zero, r_low);
        let opposite = self.xor(s, t);
        let quotient = self.ite_bits(opposite, &neg_q, q_low);
        let remainder = self.ite_bits(s, &neg_r, r_low);
        // By 0: -1 for a positive x, 1 for a negative one, 0 for 0.
        let y_zero = !self.circuit.or(y.iter().copied());
        let x_zero = !self.circuit.or(x.iter().copied());
        let (one, minus_one) = (self.constant(1), self.constant(-1));
        let not_neg = self.ite_bits(x_zero, &zero, &minus_one);
        let by_zero = self.ite_bits(s, &one, &not_neg);
        (
            self.ite_bits(y_zero, &by_zero, &quotient),
            self.ite_bits(y_zero, x, &remainder),
        )
    }

    fn values_at(&mut self, positions: &[usize], f: &Formula) -> Vec<Bool> {
        positions
            .iter()
            .map(|&q| self.at(q, |tr| tr.formula(f)))
            .collect()
    }

    /// Successor of `self.pos` in variable-loop mode, evaluating `f`.
    fn var_next(&mut self, f: &Formula) -> Bool {
        let l = self.shape.states;
        let d = self.pos / l;
        let k = self.pos % l;
        if k + 1 < l {
            return self.at(self.pos + 1, |tr| tr.formula(f));
        }
        let d_next = (d + 1).min(self.shape.past_depth);
        let parts: Vec<Bool> = (0..l)
            .map(|j| {
                let v = self.at(d_next * l + j, |tr| tr.formula(f));
                let lv = self.loop_vars[j];
                self.circuit.and([lv, v])
            })
            .collect();
        self.circuit.or(parts)
    }

    /// Predecessor of `self.pos` in variable-loop mode, evaluating `f`
    /// (`init` at `(0, 0)` where there is no predecessor).
    fn var_pred(&mut self, f: &Formula, init: Bool) -> Bool {
        let l = self.shape.states;
        let d = self.pos / l;
        let k = self.pos % l;
        if d == 0 {
            return if k == 0 {
                init
            } else {
                self.at(k - 1, |tr| tr.formula(f))
            };
        }
        let from_wrap = self.at((d - 1) * l + (l - 1), |tr| tr.formula(f));
        if k == 0 {
            return from_wrap;
        }
        let from_prev = self.at(d * l + (k - 1), |tr| tr.formula(f));
        let is_loop_start = self.loop_vars[k];
        self.circuit.ite(is_loop_start, from_wrap, from_prev)
    }

    /// LOGIC.md 13.2 and 13.4: the definitions on the positions of 13.3,
    /// with `and` for "every" and `or` for "some".
    fn temporal(&mut self, outer: &Formula, op: TemporalOp, g: &Formula) -> Bool {
        let p = self.pos;
        if self.shape.loop_to.is_none() {
            let l = self.shape.states;
            let d = p / l;
            let k = p % l;
            let max_d = self.shape.past_depth;
            return match op {
                TemporalOp::After => self.var_next(g),
                TemporalOp::Always => {
                    if d < max_d {
                        let here = self.formula(g);
                        let next = self.var_next(outer);
                        return self.circuit.and([here, next]);
                    }
                    let base = d * l;
                    let mut parts = Vec::with_capacity(l);
                    for q in k..l {
                        parts.push(self.at(base + q, |tr| tr.formula(g)));
                    }
                    for q in 0..k {
                        let v = self.at(base + q, |tr| tr.formula(g));
                        let il = self.in_loop[q];
                        parts.push(self.circuit.implies(il, v));
                    }
                    self.circuit.and(parts)
                }
                TemporalOp::Eventually => {
                    if d < max_d {
                        let here = self.formula(g);
                        let next = self.var_next(outer);
                        return self.circuit.or([here, next]);
                    }
                    let base = d * l;
                    let mut parts = Vec::with_capacity(l);
                    for q in k..l {
                        parts.push(self.at(base + q, |tr| tr.formula(g)));
                    }
                    for q in 0..k {
                        let v = self.at(base + q, |tr| tr.formula(g));
                        let il = self.in_loop[q];
                        parts.push(self.circuit.and([il, v]));
                    }
                    self.circuit.or(parts)
                }
                TemporalOp::Before => self.var_pred(g, Bool::FALSE),
                TemporalOp::Once => {
                    let here = self.formula(g);
                    let prev = self.var_pred(outer, Bool::FALSE);
                    self.circuit.or([here, prev])
                }
                TemporalOp::Historically => {
                    let here = self.formula(g);
                    let prev = self.var_pred(outer, Bool::TRUE);
                    self.circuit.and([here, prev])
                }
            };
        }
        match op {
            TemporalOp::After => {
                let q = self.shape.next(p);
                self.at(q, |tr| tr.formula(g))
            }
            TemporalOp::Always => {
                let vs = self.values_at(&self.shape.forward(p), g);
                self.circuit.and(vs)
            }
            TemporalOp::Eventually => {
                let vs = self.values_at(&self.shape.forward(p), g);
                self.circuit.or(vs)
            }
            TemporalOp::Before => {
                if p == 0 {
                    Bool::FALSE
                } else {
                    self.at(p - 1, |tr| tr.formula(g))
                }
            }
            TemporalOp::Historically => {
                let back: Vec<usize> = (0..=p).collect();
                let vs = self.values_at(&back, g);
                self.circuit.and(vs)
            }
            TemporalOp::Once => {
                let back: Vec<usize> = (0..=p).collect();
                let vs = self.values_at(&back, g);
                self.circuit.or(vs)
            }
        }
    }

    /// `f until g` along `seq`: some `g`, with `f` at every position before
    /// it.
    fn until_along(&mut self, seq: &[usize], f: &Formula, g: &Formula) -> Bool {
        let fs = self.values_at(seq, f);
        let gs = self.values_at(seq, g);
        self.until_values(fs, gs)
    }

    /// `fs until gs` over values already taken along a sequence of positions.
    fn until_values(&mut self, fs: Vec<Bool>, gs: Vec<Bool>) -> Bool {
        let mut cases = Vec::with_capacity(fs.len());
        let mut so_far = Bool::TRUE;
        for (fv, gv) in fs.into_iter().zip(gs) {
            cases.push(self.circuit.and([so_far, gv]));
            so_far = self.circuit.and([so_far, fv]);
        }
        self.circuit.or(cases)
    }

    /// `fs until gs` from `p` on a variable-loop lasso of length `fs.len()`.
    fn until_var(&mut self, p: usize, fs: &[Bool], gs: &[Bool]) -> Bool {
        let l = fs.len();
        let mut cases = Vec::with_capacity(l);
        let mut so_far = Bool::TRUE;
        for q in p..l {
            cases.push(self.circuit.and([so_far, gs[q]]));
            so_far = self.circuit.and([so_far, fs[q]]);
        }
        for j in 0..p {
            let mut wrap_cases = Vec::with_capacity(p - j);
            let mut w_so_far = Bool::TRUE;
            for q in j..p {
                wrap_cases.push(self.circuit.and([w_so_far, gs[q]]));
                w_so_far = self.circuit.and([w_so_far, fs[q]]);
            }
            let w_until = self.circuit.or(wrap_cases);
            let lv = self.loop_vars[j];
            cases.push(self.circuit.and([so_far, lv, w_until]));
        }
        self.circuit.or(cases)
    }

    fn temporal_binary(
        &mut self,
        outer: &Formula,
        op: TemporalBinaryOp,
        f: &Formula,
        g: &Formula,
    ) -> Bool {
        let p = self.pos;
        if self.shape.loop_to.is_none() {
            let l = self.shape.states;
            let d = p / l;
            let k = p % l;
            let max_d = self.shape.past_depth;
            return match op {
                TemporalBinaryOp::Until => {
                    if d < max_d {
                        let fv = self.formula(f);
                        let gv = self.formula(g);
                        let next = self.var_next(outer);
                        let cont = self.circuit.and([fv, next]);
                        return self.circuit.or([gv, cont]);
                    }
                    let base = d * l;
                    let states: Vec<usize> = (base..base + l).collect();
                    let fs = self.values_at(&states, f);
                    let gs = self.values_at(&states, g);
                    self.until_var(k, &fs, &gs)
                }
                TemporalBinaryOp::Releases => {
                    if d < max_d {
                        let fv = self.formula(f);
                        let gv = self.formula(g);
                        let next = self.var_next(outer);
                        let keep = self.circuit.or([fv, next]);
                        return self.circuit.and([gv, keep]);
                    }
                    let base = d * l;
                    let states: Vec<usize> = (base..base + l).collect();
                    let nfs: Vec<Bool> =
                        self.values_at(&states, f).into_iter().map(|v| !v).collect();
                    let ngs: Vec<Bool> =
                        self.values_at(&states, g).into_iter().map(|v| !v).collect();
                    !self.until_var(k, &nfs, &ngs)
                }
                TemporalBinaryOp::Since => {
                    let fv = self.formula(f);
                    let gv = self.formula(g);
                    let prev = self.var_pred(outer, Bool::FALSE);
                    let cont = self.circuit.and([fv, prev]);
                    self.circuit.or([gv, cont])
                }
                TemporalBinaryOp::Triggered => {
                    let fv = self.formula(f);
                    let gv = self.formula(g);
                    let prev = self.var_pred(outer, Bool::TRUE);
                    let keep = self.circuit.or([fv, prev]);
                    self.circuit.and([gv, keep])
                }
            };
        }
        let forward = self.shape.forward(p);
        let back: Vec<usize> = (0..=p).rev().collect();
        match op {
            TemporalBinaryOp::Until => self.until_along(&forward, f, g),
            TemporalBinaryOp::Since => self.until_along(&back, f, g),
            // LOGIC.md 13.2: `not (not f until not g)`, and the same with
            // since.
            TemporalBinaryOp::Releases | TemporalBinaryOp::Triggered => {
                let seq = if op == TemporalBinaryOp::Releases {
                    forward
                } else {
                    back
                };
                let fs = self.values_at(&seq, f).into_iter().map(|v| !v).collect();
                let gs = self.values_at(&seq, g).into_iter().map(|v| !v).collect();
                !self.until_values(fs, gs)
            }
        }
    }
}

/// What [`Translator::bindings`] calls for each binding: the atoms and the
/// guards.
type Visit<'v, 'c> = dyn FnMut(&mut Translator<'c>, &[u64], &[Bool]) + 'v;

fn add_all(out: &mut Vec<Variable>, vs: Vec<Variable>) {
    for v in vs {
        if !out.contains(&v) {
            out.push(v);
        }
    }
}

/// A key for a node: its address, used for lookup only. Distinct live
/// nodes have distinct addresses, and every node stays alive while the
/// formula does.
fn node_id_expr(e: &Expr) -> usize {
    (e.kind() as *const ExprKind) as usize
}

fn node_id_formula(f: &Formula) -> usize {
    (f.kind() as *const FormulaKind) as usize
}

fn node_id_int(v: &IntExpr) -> usize {
    (v.kind() as *const IntExprKind) as usize
}

#[cfg(kani)]
mod kani_proofs {
    use super::*;

    #[kani::proof]
    #[kani::unwind(5)]
    fn kani_table_invariants() {
        let mut a = Table::with_capacity(1, 2);
        let mut b = Table::with_capacity(1, 2);
        let k0: u64 = kani::any();
        let k1: u64 = kani::any();
        let k2: u64 = kani::any();
        kani::assume(k0 < 8 && k1 < 8 && k2 < 8);
        let v0 = if kani::any() { Bool::TRUE } else { Bool::FALSE };
        let v1 = if kani::any() { Bool::TRUE } else { Bool::FALSE };
        let v2 = if kani::any() { Bool::TRUE } else { Bool::FALSE };
        a.insert(k0, v0);
        a.insert(k1, v1);
        b.insert(k1, v1);
        b.insert(k2, v2);
        // Strictly ascending keys and no `Bool::FALSE` entries.
        for w in a.entries.windows(2) {
            assert!(w[0].0 < w[1].0);
        }
        for &(_, v) in &a.entries {
            assert!(v != Bool::FALSE);
        }
        let mut prev: Option<u64> = None;
        Table::merge_with(&a, &b, |k, va, vb| {
            if let Some(p) = prev {
                assert!(k > p);
            }
            prev = Some(k);
            assert!(va != Bool::FALSE || vb != Bool::FALSE);
        });
    }
}
