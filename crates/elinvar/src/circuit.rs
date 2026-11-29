//! The boolean circuit (LOGIC.md sections 12.3 and 12.4).
//!
//! A value is a node and a sign. Node 0 is the constant true, nodes 1 to P
//! the primary variables, and later nodes are `and` gates in the order they
//! are first built. Building a gate simplifies and shares: asking twice for
//! an `and` of the same inputs gives the same gate.

use crate::sat::{Lit, Solver, Var};
use std::collections::BTreeMap;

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

/// The circuit and the clauses already made from it.
#[derive(Default)]
pub struct Circuit {
    primary: u32,
    /// The inputs of each gate; gate `k` is node `primary + 1 + k`.
    gates: Vec<Vec<Bool>>,
    /// Lookup only, never iterated (AGENTS.md law 16).
    shared: BTreeMap<Vec<Bool>, u32>,
    /// Whether each gate's clauses are in the solver.
    encoded: Vec<bool>,
    /// Solver variables made so far: one per node from 1.
    solver_vars: u32,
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

    /// The number of primary variables.
    pub fn primary_count(&self) -> u32 {
        self.primary
    }

    /// The number of gates.
    pub fn gate_count(&self) -> usize {
        self.gates.len()
    }

    /// `and` of the inputs, simplified (LOGIC.md 12.3).
    pub fn and(&mut self, inputs: impl IntoIterator<Item = Bool>) -> Bool {
        let mut xs: Vec<Bool> = Vec::new();
        for x in inputs {
            if x == Bool::FALSE {
                return Bool::FALSE;
            }
            if x != Bool::TRUE {
                xs.push(x);
            }
        }
        xs.sort_unstable();
        xs.dedup();
        // A value and its negation sort next to each other.
        if xs.windows(2).any(|w| w[0].node() == w[1].node()) {
            return Bool::FALSE;
        }
        match xs.len() {
            0 => Bool::TRUE,
            1 => xs[0],
            _ => {
                if let Some(&g) = self.shared.get(&xs) {
                    return Bool(g * 2);
                }
                let node = self.primary + 1 + self.gates.len() as u32;
                self.gates.push(xs.clone());
                self.encoded.push(false);
                self.shared.insert(xs, node);
                Bool(node * 2)
            }
        }
    }

    /// `or` of the inputs: the `not` of the `and` of their `not`s.
    pub fn or(&mut self, inputs: impl IntoIterator<Item = Bool>) -> Bool {
        let negated: Vec<Bool> = inputs.into_iter().map(|x| !x).collect();
        !self.and(negated)
    }

    /// `a implies b`
    pub fn implies(&mut self, a: Bool, b: Bool) -> Bool {
        self.or([!a, b])
    }

    /// `a iff b`
    pub fn iff(&mut self, a: Bool, b: Bool) -> Bool {
        let both = self.and([a, b]);
        let neither = self.and([!a, !b]);
        self.or([both, neither])
    }

    /// `if c then a else b`
    pub fn ite(&mut self, c: Bool, a: Bool, b: Bool) -> Bool {
        if c == Bool::TRUE || a == b {
            return a;
        }
        if c == Bool::FALSE {
            return b;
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
    /// clauses of every gate `root` reaches that it lacks, in gate order
    /// (LOGIC.md 12.4). Does not assert `root`.
    pub fn encode(&mut self, solver: &mut dyn Solver, root: Bool) {
        let nodes = self.primary + self.gates.len() as u32;
        while self.solver_vars < nodes {
            solver.new_var();
            self.solver_vars += 1;
        }
        let mut reached = Vec::new();
        let mut stack = vec![root.node()];
        while let Some(node) = stack.pop() {
            if node <= self.primary {
                continue;
            }
            let k = (node - self.primary - 1) as usize;
            if self.encoded[k] {
                continue;
            }
            self.encoded[k] = true;
            reached.push(k);
            stack.extend(self.gates[k].iter().map(|x| x.node()));
        }
        reached.sort_unstable();
        for k in reached {
            let g = Bool((self.primary + 1 + k as u32) * 2);
            let g_lit = self.lit(g);
            let mut long = vec![g_lit];
            for &x in &self.gates[k] {
                let x_lit = self.lit(x);
                solver.add_clause(&[!g_lit, x_lit]);
                long.push(!x_lit);
            }
            solver.add_clause(&long);
        }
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
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn simplifications() {
        let mut c = Circuit::new();
        let a = c.new_var();
        let b = c.new_var();
        assert_eq!(c.and([a, Bool::TRUE]), a);
        assert_eq!(c.and([a, Bool::FALSE]), Bool::FALSE);
        assert_eq!(c.and([a, !a]), Bool::FALSE);
        assert_eq!(c.and([]), Bool::TRUE);
        assert_eq!(c.and([a, a]), a);
        let g = c.and([a, b]);
        assert_eq!(c.and([b, a]), g);
        assert_eq!(c.gate_count(), 1);
        assert_eq!(c.or([a, !a]), Bool::TRUE);
    }
}
