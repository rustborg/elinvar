//! Verus proof of CDCL resolution soundness and unit-propagation implication,
//! mirroring `crates/elinvar-engine/src/sat.rs` (`Cdcl`).
//!
//! Run with `cargo x verus` (requires `verus` on PATH).

use vstd::prelude::*;

verus! {

/// A literal is `(var, positive)`.
pub struct LitSpec {
    pub var: nat,
    pub pos: bool,
}

pub open spec fn neg(l: LitSpec) -> LitSpec {
    LitSpec { var: l.var, pos: !l.pos }
}

pub open spec fn eval_lit(model: Map<nat, bool>, l: LitSpec) -> bool {
    model.dom().contains(l.var) && (model[l.var] == l.pos)
}

pub open spec fn eval_clause(model: Map<nat, bool>, clause: Seq<LitSpec>) -> bool {
    exists|i: int| 0 <= i < clause.len() && eval_lit(model, clause[i])
}

pub open spec fn eval_cnf(model: Map<nat, bool>, cnf: Seq<Seq<LitSpec>>) -> bool {
    forall|i: int| 0 <= i < cnf.len() ==> eval_clause(model, cnf[i])
}

/// Theorem (Unit Propagation Soundness): if a clause holds under `model` and
/// every literal except `clause[0]` is false under `model`, then `clause[0]`
/// must be true under `model`.
pub proof fn lemma_unit_prop_sound(model: Map<nat, bool>, clause: Seq<LitSpec>)
    requires
        clause.len() >= 1,
        eval_clause(model, clause),
        forall|i: int| 1 <= i < clause.len() ==> !eval_lit(model, clause[i]),
    ensures
        eval_lit(model, clause[0]),
{
    let idx = choose|i: int| 0 <= i < clause.len() && eval_lit(model, clause[i]);
    if idx != 0 {
        assert(!eval_lit(model, clause[idx]));
    }
}

/// Theorem (Resolution Soundness, foundation of 1-UIP learning): if `c1`
/// contains `p` and `c2` contains `neg(p)`, any model satisfying both `c1` and
/// `c2` satisfies their resolvent `(c1 \ {p}) U (c2 \ {neg(p)})`.
pub proof fn lemma_resolution_sound(
    model: Map<nat, bool>,
    c1: Seq<LitSpec>,
    c2: Seq<LitSpec>,
    p: LitSpec,
    resolvent: Seq<LitSpec>,
)
    requires
        model.dom().contains(p.var),
        eval_clause(model, c1),
        eval_clause(model, c2),
        forall|i: int| 0 <= i < c1.len() && c1[i] != p ==> resolvent.contains(c1[i]),
        forall|j: int| 0 <= j < c2.len() && c2[j] != neg(p) ==> resolvent.contains(c2[j]),
    ensures
        eval_clause(model, resolvent),
{
    if eval_lit(model, p) {
        let j = choose|j: int| 0 <= j < c2.len() && eval_lit(model, c2[j]);
        assert(c2[j] != neg(p));
        assert(resolvent.contains(c2[j]));
        let k = choose|k: int| 0 <= k < resolvent.len() && resolvent[k] == c2[j];
        assert(eval_lit(model, resolvent[k]));
    } else {
        let i = choose|i: int| 0 <= i < c1.len() && eval_lit(model, c1[i]);
        assert(c1[i] != p);
        assert(resolvent.contains(c1[i]));
        let k = choose|k: int| 0 <= k < resolvent.len() && resolvent[k] == c1[i];
        assert(eval_lit(model, resolvent[k]));
    }
}

fn main() {}

} // verus!
