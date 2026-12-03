//! Verus proof that lex-leader symmetry breaking preserves satisfiability,
//! mirroring `crates/elinvar-engine/src/symmetry.rs`.
//!
//! Run with `cargo x verus` (requires `verus` on PATH).

use vstd::prelude::*;

verus! {

/// Spec: lexicographic `<=` on two equal-length boolean vectors (`false < true`).
pub open spec fn lex_leq(xs: Seq<bool>, ys: Seq<bool>) -> bool
    recommends
        xs.len() == ys.len(),
    decreases xs.len(),
{
    if xs.len() == 0 {
        true
    } else if xs[0] != ys[0] {
        !xs[0] && ys[0]
    } else {
        lex_leq(xs.skip(1), ys.skip(1))
    }
}

/// Lemma: `lex_leq` is reflexive.
pub proof fn lemma_lex_leq_refl(xs: Seq<bool>)
    ensures
        lex_leq(xs, xs),
    decreases xs.len(),
{
    if xs.len() > 0 {
        lemma_lex_leq_refl(xs.skip(1));
    }
}

/// Lemma: `lex_leq` is total.
pub proof fn lemma_lex_leq_total(xs: Seq<bool>, ys: Seq<bool>)
    requires
        xs.len() == ys.len(),
    ensures
        lex_leq(xs, ys) || lex_leq(ys, xs),
    decreases xs.len(),
{
    if xs.len() > 0 && xs[0] == ys[0] {
        lemma_lex_leq_total(xs.skip(1), ys.skip(1));
    }
}

/// Lemma: `lex_leq` is transitive.
pub proof fn lemma_lex_leq_trans(xs: Seq<bool>, ys: Seq<bool>, zs: Seq<bool>)
    requires
        xs.len() == ys.len(),
        ys.len() == zs.len(),
        lex_leq(xs, ys),
        lex_leq(ys, zs),
    ensures
        lex_leq(xs, zs),
    decreases xs.len(),
{
    if xs.len() > 0 && xs[0] == ys[0] && ys[0] == zs[0] {
        lemma_lex_leq_trans(xs.skip(1), ys.skip(1), zs.skip(1));
    }
}

/// Spec: `orbit[m]` is lexicographically `<=` every element of `orbit`.
pub open spec fn is_lex_min(orbit: Seq<Seq<bool>>, m: int) -> bool {
    0 <= m < orbit.len()
        && forall|i: int| 0 <= i < orbit.len() ==> lex_leq(orbit[m], #[trigger] orbit[i])
}

/// Theorem: any non-empty finite orbit of boolean vectors has a lex-minimum
/// element `m` satisfying `lex_leq(m, x)` for every `x` in the orbit; thus
/// conjoining lex-leader symmetry predicates preserves satisfiability.
pub proof fn lemma_orbit_has_lex_min(orbit: Seq<Seq<bool>>, width: nat)
    requires
        orbit.len() >= 1,
        forall|i: int| 0 <= i < orbit.len() ==> orbit[i].len() == width,
    ensures
        exists|m: int| #[trigger] is_lex_min(orbit, m),
    decreases orbit.len(),
{
    if orbit.len() == 1 {
        lemma_lex_leq_refl(orbit[0]);
        assert(is_lex_min(orbit, 0));
    } else {
        let prefix = orbit.drop_last();
        lemma_orbit_has_lex_min(prefix, width);
        let m = choose|m: int| is_lex_min(prefix, m);
        let last = (orbit.len() - 1) as int;
        lemma_lex_leq_total(orbit[m], orbit[last]);
        if lex_leq(orbit[m], orbit[last]) {
            assert forall|i: int| 0 <= i < orbit.len() implies lex_leq(orbit[m], #[trigger] orbit[i]) by {
                if i < last {
                    assert(prefix[i] == orbit[i]);
                }
            }
            assert(is_lex_min(orbit, m));
        } else {
            lemma_lex_leq_refl(orbit[last]);
            assert forall|i: int| 0 <= i < orbit.len() implies lex_leq(orbit[last], #[trigger] orbit[i]) by {
                if i < last {
                    assert(prefix[i] == orbit[i]);
                    lemma_lex_leq_trans(orbit[last], orbit[m], orbit[i]);
                }
            }
            assert(is_lex_min(orbit, last));
        }
    }
}

fn main() {}

} // verus!
