//! Verus proof of lasso trace state indexing and loop periodicity, mirroring
//! `crates/elinvar-logic/src/trace.rs` (`Trace::state_at`).
//!
//! Run with `cargo x verus` (requires `verus` on PATH).

use vstd::prelude::*;

verus! {

/// Spec: state index shown at position `p` of a lasso trace of length `len`
/// looping back to `loop_to` (`0 <= loop_to < len`).
pub open spec fn state_at(p: nat, len: nat, loop_to: nat) -> nat
    recommends
        loop_to < len,
{
    if p < len {
        p
    } else {
        loop_to + ((p - loop_to) as nat) % ((len - loop_to) as nat)
    }
}

/// Theorem: `state_at(p, len, loop_to)` is always a valid state index `< len`.
pub proof fn lemma_state_at_in_bounds(p: nat, len: nat, loop_to: nat)
    requires
        loop_to < len,
    ensures
        state_at(p, len, loop_to) < len,
{
    if p >= len {
        let period = (len - loop_to) as nat;
        assert(period > 0);
        assert(((p - loop_to) as nat) % period < period);
    }
}

/// Theorem: from `loop_to` onward, `state_at` is periodic with period
/// `len - loop_to`.
pub proof fn lemma_state_at_periodic(p: nat, len: nat, loop_to: nat)
    requires
        loop_to < len,
        p >= loop_to,
    ensures
        state_at(p + (len - loop_to) as nat, len, loop_to) == state_at(p, len, loop_to),
{
    let period = (len - loop_to) as nat;
    assert(period > 0);
    let q = (p + period) as nat;
    assert(q >= len);
    let offset = (p - loop_to) as nat;
    vstd::arithmetic::div_mod::lemma_add_mod_noop(offset as int, period as int, period as int);
    vstd::arithmetic::div_mod::lemma_mod_self_0(period as int);
    vstd::arithmetic::div_mod::lemma_mod_twice(offset as int, period as int);
    if p < len {
        assert(offset < period);
        vstd::arithmetic::div_mod::lemma_small_mod(offset, period);
    }
}

fn main() {}

} // verus!
