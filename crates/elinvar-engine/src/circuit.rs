//! The boolean circuit (LOGIC.md sections 12.3 and 12.4).
//!
//! A value is a node and a sign. Node 0 is the constant true, nodes 1 to P
//! the primary variables, and later nodes are `and` gates in the order they
//! are first built. Building a gate simplifies and shares: asking twice for
//! an `and` of the same inputs gives the same gate.

use crate::sat::{Lit, Solver, Var};
#[allow(clippy::disallowed_types)]
use std::collections::HashMap;
use std::hash::{BuildHasher, Hash, Hasher};

/// A fast, deterministic, non-cryptographic hasher (FxHash-style) for
/// lookup-only caches that are never iterated (AGENTS.md law 16).
#[derive(Clone, Copy, Default)]
pub(crate) struct FastBuildHasher;

pub(crate) struct FastHasher(u64);

const FX_K: u64 = 0x517cc1b727220a95;

impl FastHasher {
    #[inline]
    fn mix(&mut self, word: u64) {
        self.0 = (self.0.rotate_left(5) ^ word).wrapping_mul(FX_K);
    }
}

impl Hasher for FastHasher {
    #[inline]
    fn finish(&self) -> u64 {
        self.0
    }

    #[inline]
    fn write(&mut self, bytes: &[u8]) {
        let (chunks, rem) = bytes.as_chunks::<8>();
        for &chunk in chunks {
            self.mix(u64::from_ne_bytes(chunk));
        }
        if !rem.is_empty() {
            let mut tail = [0u8; 8];
            tail[..rem.len()].copy_from_slice(rem);
            self.mix(u64::from_ne_bytes(tail));
        }
    }

    #[inline]
    fn write_u8(&mut self, i: u8) {
        self.mix(u64::from(i));
    }

    #[inline]
    fn write_u32(&mut self, i: u32) {
        self.mix(u64::from(i));
    }

    #[inline]
    fn write_u64(&mut self, i: u64) {
        self.mix(i);
    }

    #[inline]
    fn write_usize(&mut self, i: usize) {
        self.mix(i as u64);
    }
}

impl BuildHasher for FastBuildHasher {
    type Hasher = FastHasher;

    #[inline]
    fn build_hasher(&self) -> FastHasher {
        FastHasher(0)
    }
}

/// Lookup-only hash map with a deterministic hasher. Exposes no iteration
/// methods so hash order can never leak onto a result path (AGENTS.md law 16).
pub(crate) struct FastMap<K, V> {
    #[allow(clippy::disallowed_types)]
    inner: HashMap<K, V, FastBuildHasher>,
}

impl<K, V> Default for FastMap<K, V> {
    fn default() -> Self {
        FastMap {
            #[allow(clippy::disallowed_types)]
            inner: HashMap::with_hasher(FastBuildHasher),
        }
    }
}

impl<K: Eq + Hash, V> FastMap<K, V> {
    #[inline]
    pub(crate) fn get(&self, key: &K) -> Option<&V> {
        self.inner.get(key)
    }

    #[inline]
    pub(crate) fn insert(&mut self, key: K, value: V) {
        self.inner.insert(key, value);
    }
}

/// A boolean value of the circuit.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Bool(u32);

impl Bool {
    /// The constant true.
    pub const TRUE: Bool = Bool(0);
    /// The constant false.
    pub const FALSE: Bool = Bool(1);

    fn node(self) -> u32 {
        self.0 / 2
    }

    fn negated(self) -> bool {
        self.0 & 1 == 1
    }

    /// Whether this is a constant.
    pub fn is_constant(self) -> bool {
        self.node() == 0
    }
}

impl std::ops::Not for Bool {
    type Output = Bool;
    fn not(self) -> Bool {
        Bool(self.0 ^ 1)
    }
}

/// A gate of the circuit.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum Gate {
    And2(Bool, Bool),
    And(Vec<Bool>),
    Xor(Bool, Bool),
    Maj(Bool, Bool, Bool),
}

/// The circuit and the clauses already made from it.
#[derive(Default)]
pub struct Circuit {
    primary: u32,
    /// Each gate; gate `k` is node `primary + 1 + k`.
    gates: Vec<Gate>,
    /// Lookup only, never iterated (AGENTS.md law 16).
    shared: FastMap<Gate, u32>,
    /// Which of each gate's clauses are in the solver: bit 1 those that
    /// hold where it occurs positively (the gate implies its inputs'
    /// condition), bit 2 those for where it occurs negatively (the inputs'
    /// condition implies the gate).
    encoded: Vec<u8>,
    /// Solver variables made so far: one per node from 1.
    solver_vars: u32,
    /// Reusable scratch buffer for `and` with 3+ inputs.
    and_buf: Vec<Bool>,
    /// Reusable polarity buffer for `encode`.
    need_buf: Vec<u8>,
    /// Reusable missing-polarity buffer for `encode`.
    missing_buf: Vec<u8>,
    /// Reusable clause buffer for `encode`.
    clause_buf: Vec<Lit>,
}

impl Circuit {
    /// A circuit with no variables.
    pub fn new() -> Circuit {
        Circuit::default()
    }

    /// A new primary variable. All primary variables come before any gate.
    pub fn new_var(&mut self) -> Bool {
        assert!(
            self.gates.is_empty(),
            "primary variables are numbered before gates (LOGIC.md 12.3)"
        );
        self.primary += 1;
        Bool(self.primary * 2)
    }

    /// The number of gates.
    pub fn gate_count(&self) -> usize {
        self.gates.len()
    }

    /// `and` of the inputs, simplified (LOGIC.md 12.3).
    pub fn and(&mut self, inputs: impl IntoIterator<Item = Bool>) -> Bool {
        let mut iter = inputs.into_iter();
        let mut first = None;
        let mut second = None;
        while let Some(x) = iter.next() {
            if x == Bool::FALSE {
                return Bool::FALSE;
            }
            if x == Bool::TRUE {
                continue;
            }
            match (first, second) {
                (None, _) => first = Some(x),
                (Some(a), None) => {
                    if x == a {
                        continue;
                    }
                    if x == !a {
                        return Bool::FALSE;
                    }
                    second = Some(x);
                }
                (Some(a), Some(b)) => {
                    let mut xs = std::mem::take(&mut self.and_buf);
                    xs.clear();
                    xs.push(a);
                    xs.push(b);
                    xs.push(x);
                    for y in iter {
                        if y == Bool::FALSE {
                            self.and_buf = xs;
                            return Bool::FALSE;
                        }
                        if y != Bool::TRUE {
                            xs.push(y);
                        }
                    }
                    xs.sort_unstable();
                    xs.dedup();
                    // A value and its negation sort next to each other.
                    if xs.windows(2).any(|w| w[0].node() == w[1].node()) {
                        self.and_buf = xs;
                        return Bool::FALSE;
                    }
                    let res = match xs.len() {
                        0 => Bool::TRUE,
                        1 => xs[0],
                        2 => self.intern(Gate::And2(xs[0], xs[1])),
                        _ => {
                            let gate = Gate::And(xs.clone());
                            self.and_buf = xs;
                            return self.intern(gate);
                        }
                    };
                    self.and_buf = xs;
                    return res;
                }
            }
        }
        match (first, second) {
            (None, _) => Bool::TRUE,
            (Some(a), None) => a,
            (Some(mut a), Some(mut b)) => {
                if a > b {
                    std::mem::swap(&mut a, &mut b);
                }
                self.intern(Gate::And2(a, b))
            }
        }
    }

    fn intern(&mut self, gate: Gate) -> Bool {
        if let Some(&g) = self.shared.get(&gate) {
            return Bool(g * 2);
        }
        let node = self.primary + 1 + self.gates.len() as u32;
        self.gates.push(gate.clone());
        self.encoded.push(0);
        self.shared.insert(gate, node);
        Bool(node * 2)
    }

    /// `a xor b`, simplified and shared as one gate (LOGIC.md 16.4).
    pub fn xor(&mut self, a: Bool, b: Bool) -> Bool {
        if a == Bool::FALSE {
            return b;
        }
        if b == Bool::FALSE {
            return a;
        }
        if a == Bool::TRUE {
            return !b;
        }
        if b == Bool::TRUE {
            return !a;
        }
        if a == b {
            return Bool::FALSE;
        }
        if a == !b {
            return Bool::TRUE;
        }
        // xor(!x, y) == !xor(x, y): store both inputs positive and sorted.
        let flip = a.negated() ^ b.negated();
        let (mut x, mut y) = (Bool(a.node() * 2), Bool(b.node() * 2));
        if x > y {
            std::mem::swap(&mut x, &mut y);
        }
        let g = self.intern(Gate::Xor(x, y));
        if flip { !g } else { g }
    }

    /// Majority of three values: true when at least two are true (LOGIC.md 16.4).
    pub fn maj(&mut self, a: Bool, b: Bool, c: Bool) -> Bool {
        let mut xs = [a, b, c];
        xs.sort_unstable();
        let [x, y, z] = xs;
        if x == y {
            return x;
        }
        if y == z {
            return y;
        }
        if x == !y {
            return z;
        }
        if y == !z {
            return x;
        }
        if x == Bool::TRUE {
            return self.or([y, z]);
        }
        if x == Bool::FALSE {
            return self.and([y, z]);
        }
        // maj(!x, !y, !z) == !maj(x, y, z): canonicalize the first input positive.
        if x.negated() {
            let mut ys = [!x, !y, !z];
            ys.sort_unstable();
            !self.intern(Gate::Maj(ys[0], ys[1], ys[2]))
        } else {
            self.intern(Gate::Maj(x, y, z))
        }
    }

    /// `or` of the inputs: the `not` of the `and` of their `not`s.
    pub fn or(&mut self, inputs: impl IntoIterator<Item = Bool>) -> Bool {
        !self.and(inputs.into_iter().map(|x| !x))
    }

    /// `a implies b`
    pub fn implies(&mut self, a: Bool, b: Bool) -> Bool {
        self.or([!a, b])
    }

    /// `a iff b`
    pub fn iff(&mut self, a: Bool, b: Bool) -> Bool {
        !self.xor(a, b)
    }

    /// `if c then a else b`
    pub fn ite(&mut self, c: Bool, a: Bool, b: Bool) -> Bool {
        if c == Bool::TRUE || a == b {
            return a;
        }
        if c == Bool::FALSE {
            return b;
        }
        if a == Bool::TRUE || a == c {
            return self.or([c, b]);
        }
        if a == Bool::FALSE || a == !c {
            return self.and([!c, b]);
        }
        if b == Bool::TRUE || b == !c {
            return self.or([!c, a]);
        }
        if b == Bool::FALSE || b == c {
            return self.and([c, a]);
        }
        if a == !b {
            return !self.xor(c, a);
        }
        let then = self.and([c, a]);
        let otherwise = self.and([!c, b]);
        self.or([then, otherwise])
    }

    /// The solver literal of a non-constant value.
    pub fn lit(&self, b: Bool) -> Lit {
        debug_assert!(!b.is_constant());
        let var = Var(b.node() - 1);
        if b.negated() {
            Lit::negative(var)
        } else {
            Lit::positive(var)
        }
    }

    /// Makes sure the solver has a variable for every node so far, and the
    /// clauses `root` needs that it lacks, in gate order (LOGIC.md 12.4).
    /// A gate gets the clauses of each polarity it occurs in under `root`,
    /// as Kodkod's Bool2CNFTranslator does (Plaisted and Greenbaum): where
    /// it occurs positively, that it implies each input; negatively, that
    /// its inputs together imply it. Does not assert `root`.
    pub fn encode(&mut self, solver: &mut dyn Solver, root: Bool) {
        const POSITIVE: u8 = 1;
        const NEGATIVE: u8 = 2;
        let nodes = self.primary + self.gates.len() as u32;
        while self.solver_vars < nodes {
            solver.new_var();
            self.solver_vars += 1;
        }
        let gate =
            |b: Bool| (b.node() > self.primary).then(|| (b.node() - self.primary - 1) as usize);
        let flip = |p: u8, b: Bool| {
            if b.negated() {
                (p & 1) << 1 | (p >> 1)
            } else {
                p
            }
        };
        // A gate's inputs are numbered below it, so one pass from the top
        // gives every gate its polarities.
        let Some(top) = gate(root) else { return };
        let mut need = std::mem::take(&mut self.need_buf);
        need.clear();
        need.resize(top + 1, 0);
        need[top] = flip(POSITIVE, root);
        for k in (0..=top).rev() {
            if need[k] == 0 {
                continue;
            }
            match &self.gates[k] {
                Gate::And2(a, b) => {
                    for &x in &[*a, *b] {
                        if let Some(j) = gate(x) {
                            need[j] |= flip(need[k], x);
                        }
                    }
                }
                Gate::And(xs) => {
                    for &x in xs {
                        if let Some(j) = gate(x) {
                            need[j] |= flip(need[k], x);
                        }
                    }
                }
                Gate::Xor(a, b) => {
                    // Xor uses both inputs in both polarities regardless of output polarity.
                    for &x in &[*a, *b] {
                        if let Some(j) = gate(x) {
                            need[j] |= POSITIVE | NEGATIVE;
                        }
                    }
                }
                Gate::Maj(a, b, c) => {
                    for &x in &[*a, *b, *c] {
                        if let Some(j) = gate(x) {
                            need[j] |= flip(need[k], x);
                        }
                    }
                }
            }
        }
        let mut missing_buf = std::mem::take(&mut self.missing_buf);
        missing_buf.resize(top + 1, 0);
        crate::simd::diff_and_merge_u8(
            &mut missing_buf[..=top],
            &mut self.encoded[..=top],
            &need[..=top],
        );
        let mut long = std::mem::take(&mut self.clause_buf);
        for (k, &missing) in missing_buf.iter().enumerate().take(top + 1) {
            if missing == 0 {
                continue;
            }
            let g_lit = self.lit(Bool((self.primary + 1 + k as u32) * 2));
            match &self.gates[k] {
                Gate::And2(a, b) => {
                    let (la, lb) = (self.lit(*a), self.lit(*b));
                    if missing & POSITIVE != 0 {
                        solver.add_clause(&[!g_lit, la]);
                        solver.add_clause(&[!g_lit, lb]);
                    }
                    if missing & NEGATIVE != 0 {
                        solver.add_clause(&[g_lit, !la, !lb]);
                    }
                }
                Gate::And(xs) => {
                    if missing & POSITIVE != 0 {
                        for &x in xs {
                            solver.add_clause(&[!g_lit, self.lit(x)]);
                        }
                    }
                    if missing & NEGATIVE != 0 {
                        long.clear();
                        long.push(g_lit);
                        long.extend(xs.iter().map(|&x| !self.lit(x)));
                        solver.add_clause(&long);
                    }
                }
                Gate::Xor(a, b) => {
                    let (la, lb) = (self.lit(*a), self.lit(*b));
                    if missing & POSITIVE != 0 {
                        solver.add_clause(&[!g_lit, la, lb]);
                        solver.add_clause(&[!g_lit, !la, !lb]);
                    }
                    if missing & NEGATIVE != 0 {
                        solver.add_clause(&[g_lit, !la, lb]);
                        solver.add_clause(&[g_lit, la, !lb]);
                    }
                }
                Gate::Maj(a, b, c) => {
                    let (la, lb, lc) = (self.lit(*a), self.lit(*b), self.lit(*c));
                    if missing & POSITIVE != 0 {
                        solver.add_clause(&[!g_lit, la, lb]);
                        solver.add_clause(&[!g_lit, la, lc]);
                        solver.add_clause(&[!g_lit, lb, lc]);
                    }
                    if missing & NEGATIVE != 0 {
                        solver.add_clause(&[g_lit, !la, !lb]);
                        solver.add_clause(&[g_lit, !la, !lc]);
                        solver.add_clause(&[g_lit, !lb, !lc]);
                    }
                }
            }
        }
        self.need_buf = need;
        self.missing_buf = missing_buf;
        self.clause_buf = long;
    }

    /// Encodes `root` and asserts it. Returns false if it is the constant
    /// false.
    pub fn assert(&mut self, solver: &mut dyn Solver, root: Bool) -> bool {
        if root == Bool::FALSE {
            return false;
        }
        self.encode(solver, root);
        if root != Bool::TRUE {
            let l = self.lit(root);
            solver.add_clause(&[l]);
        }
        true
    }

    /// Encodes `b` and asserts `guard => b`, for assumption-based core
    /// extraction.
    pub fn assert_if(&mut self, solver: &mut dyn Solver, guard: Lit, b: Bool) {
        if b == Bool::TRUE {
            return;
        }
        if b == Bool::FALSE {
            solver.add_clause(&[!guard]);
            return;
        }
        self.encode(solver, b);
        let l = self.lit(b);
        solver.add_clause(&[!guard, l]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn simplifications() {
        let mut c = Circuit::new();
        let (a, b, d) = (c.new_var(), c.new_var(), c.new_var());
        assert_eq!(c.and([a, Bool::TRUE]), a);
        assert_eq!(c.and([a, Bool::FALSE]), Bool::FALSE);
        assert_eq!(c.and([a, !a]), Bool::FALSE);
        assert_eq!(c.and([]), Bool::TRUE);
        assert_eq!(c.and([a, a]), a);
        let g = c.and([a, b]);
        assert_eq!(c.and([b, a]), g);
        assert_eq!(c.gate_count(), 1);
        assert_eq!(c.or([a, !a]), Bool::TRUE);
        assert_eq!(c.xor(a, Bool::FALSE), a);
        assert_eq!(c.xor(a, Bool::TRUE), !a);
        assert_eq!(c.xor(a, a), Bool::FALSE);
        assert_eq!(c.xor(a, !a), Bool::TRUE);
        let x = c.xor(a, b);
        assert_eq!(c.xor(b, a), x);
        assert_eq!(c.xor(!a, b), !x);
        assert_eq!(c.xor(!a, !b), x);
        assert_eq!(c.maj(a, a, b), a);
        assert_eq!(c.maj(a, !a, b), b);
        assert_eq!(c.maj(Bool::FALSE, a, b), g);
        assert_eq!(c.maj(Bool::TRUE, a, b), c.or([a, b]));
        let m = c.maj(a, b, d);
        assert_eq!(c.maj(d, a, b), m);
        assert_eq!(c.maj(!a, !b, !d), !m);
    }

    /// Records the clauses it is given.
    #[derive(Default)]
    struct Clauses {
        vars: u32,
        clauses: Vec<Vec<Lit>>,
    }

    impl Solver for Clauses {
        fn new_var(&mut self) -> Var {
            self.vars += 1;
            Var(self.vars - 1)
        }
        fn add_clause(&mut self, clause: &[Lit]) {
            self.clauses.push(clause.to_vec());
        }
        fn solve(&mut self, _: &[Lit], _: &crate::sat::Budget) -> crate::sat::Solved {
            unreachable!("only clauses are recorded")
        }
        fn value(&self, _: Var) -> bool {
            false
        }
    }

    /// LOGIC.md 12.4, by hand: root = and(g, not h), g = and(a, b),
    /// h = and(a, c). The root and g occur positively, h negatively, so the
    /// root gives two clauses, g two (not g or a, not g or b), and h one
    /// (h or not a or not c); with the root's unit clause, six.
    #[test]
    fn clauses_follow_polarity() {
        let mut c = Circuit::new();
        let (a, b, x) = (c.new_var(), c.new_var(), c.new_var());
        let g = c.and([a, b]);
        let h = c.and([a, x]);
        let root = c.and([g, !h]);
        let mut s = Clauses::default();
        assert!(c.assert(&mut s, root));
        let (la, lb, lx, lg, lh, lr) = (
            c.lit(a),
            c.lit(b),
            c.lit(x),
            c.lit(g),
            c.lit(h),
            c.lit(root),
        );
        assert_eq!(
            s.clauses,
            vec![
                vec![!lg, la],
                vec![!lg, lb],
                vec![lh, !la, !lx],
                vec![!lr, lg],
                vec![!lr, !lh],
                vec![lr],
            ]
        );
    }
}

#[cfg(kani)]
mod kani_proofs {
    use super::*;

    /// Verifies that the Plaisted-Greenbaum clauses emitted for `And2`, `Xor`,
    /// and `Maj` gates hold under an assignment iff the gate output equals the
    /// gate's boolean truth table.
    #[kani::proof]
    fn kani_gate_clauses_match_truth_tables() {
        let a: bool = kani::any();
        let b: bool = kani::any();
        let c: bool = kani::any();
        let g: bool = kani::any();

        // Gate::And2(a, b): positive (!g | a) & (!g | b), negative (g | !a | !b)
        let and_clauses = (!g || a) && (!g || b) && (g || !a || !b);
        assert_eq!(and_clauses, g == (a && b));

        // Gate::Xor(a, b): (!g | a | b) & (!g | !a | !b) & (g | !a | b) & (g | a | !b)
        let xor_clauses = (!g || a || b) && (!g || !a || !b) && (g || !a || b) && (g || a || !b);
        assert_eq!(xor_clauses, g == (a ^ b));

        // Gate::Maj(a, b, c): positive (!g | a | b) & (!g | a | c) & (!g | b | c)
        //                     negative (g | !a | !b) & (g | !a | !c) & (g | !b | !c)
        let maj_clauses = (!g || a || b)
            && (!g || a || c)
            && (!g || b || c)
            && (g || !a || !b)
            && (g || !a || !c)
            && (g || !b || !c);
        assert_eq!(maj_clauses, g == ((a && b) || (a && c) || (b && c)));

        // Bool negation involutivity and constant checks.
        assert_eq!(!Bool::TRUE, Bool::FALSE);
        assert_eq!(!Bool::FALSE, Bool::TRUE);
        assert!(Bool::TRUE.is_constant());
        assert!(Bool::FALSE.is_constant());
    }
}
