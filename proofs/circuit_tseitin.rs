//! Verus proof of Tseitin / Plaisted-Greenbaum gate encoding equisatisfiability,
//! mirroring `crates/elinvar-engine/src/circuit.rs` (`Circuit::encode`).
//!
//! Run with `cargo x verus` (requires `verus` on PATH).

use vstd::prelude::*;

verus! {

/// Positive and negative clauses for `And2(a, b)` with gate variable `g`.
pub open spec fn and2_pos(g: bool, a: bool, b: bool) -> bool {
    (!g || a) && (!g || b)
}

pub open spec fn and2_neg(g: bool, a: bool, b: bool) -> bool {
    g || !a || !b
}

/// Positive and negative clauses for `Xor(a, b)` with gate variable `g`.
pub open spec fn xor_pos(g: bool, a: bool, b: bool) -> bool {
    (!g || a || b) && (!g || !a || !b)
}

pub open spec fn xor_neg(g: bool, a: bool, b: bool) -> bool {
    (g || !a || b) && (g || a || !b)
}

/// Positive and negative clauses for `Maj(a, b, c)` with gate variable `g`.
pub open spec fn maj_pos(g: bool, a: bool, b: bool, c: bool) -> bool {
    (!g || a || b) && (!g || a || c) && (!g || b || c)
}

pub open spec fn maj_neg(g: bool, a: bool, b: bool, c: bool) -> bool {
    (g || !a || !b) && (g || !a || !c) && (g || !b || !c)
}

/// Theorem: `And2` positive clauses enforce `g ==> (a && b)` and negative
/// clauses enforce `(a && b) ==> g`; together they hold iff `g == (a && b)`.
pub proof fn lemma_and2_equisat(g: bool, a: bool, b: bool)
    ensures
        and2_pos(g, a, b) <==> (g ==> (a && b)),
        and2_neg(g, a, b) <==> ((a && b) ==> g),
        (and2_pos(g, a, b) && and2_neg(g, a, b)) <==> (g == (a && b)),
{
}

/// Theorem: `Xor` clauses hold iff `g == (a != b)`.
pub proof fn lemma_xor_equisat(g: bool, a: bool, b: bool)
    ensures
        xor_pos(g, a, b) <==> (g ==> (a != b)),
        xor_neg(g, a, b) <==> ((a != b) ==> g),
        (xor_pos(g, a, b) && xor_neg(g, a, b)) <==> (g == (a != b)),
{
}

/// Theorem: `Maj` clauses hold iff `g` is the majority of `(a, b, c)`.
pub proof fn lemma_maj_equisat(g: bool, a: bool, b: bool, c: bool)
    ensures
        maj_pos(g, a, b, c) <==> (g ==> ((a && b) || (a && c) || (b && c))),
        maj_neg(g, a, b, c) <==> (((a && b) || (a && c) || (b && c)) ==> g),
        (maj_pos(g, a, b, c) && maj_neg(g, a, b, c))
            <==> (g == ((a && b) || (a && c) || (b && c))),
{
}

fn main() {}

} // verus!
