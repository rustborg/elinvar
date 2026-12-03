//! Verus proof of wrapping two's-complement bitwidth arithmetic and Kodkod
//! division/remainder rules, mirroring `crates/elinvar-logic/src/universe.rs`
//! (`wrap_bits`) and `crates/elinvar-logic/src/eval.rs` (`Evaluator::int`).
//!
//! Run with `cargo x verus` (requires `verus` on PATH).

use vstd::prelude::*;

verus! {

/// Spec: `2^k` as a mathematical natural number.
pub open spec fn pow2(k: nat) -> nat
    decreases k,
{
    if k == 0 {
        1
    } else {
        2 * pow2((k - 1) as nat)
    }
}

/// Spec: signed two's-complement wrapping into `[-2^(w-1), 2^(w-1) - 1]`.
pub open spec fn wrap_spec(x: int, w: nat) -> int
    recommends
        w >= 1,
{
    let modulus = pow2(w) as int;
    let half = pow2((w - 1) as nat) as int;
    let r = x % modulus;
    if r >= half {
        r - modulus
    } else {
        r
    }
}

/// Spec: Kodkod division rule (LOGIC.md 16.2): toward zero; by 0, `-signum(x)`.
pub open spec fn kodkod_div(x: int, y: int) -> int {
    if y == 0 {
        if x > 0 {
            -1
        } else if x < 0 {
            1
        } else {
            0
        }
    } else {
        // Truncating division toward zero.
        if (x >= 0 && y > 0) || (x <= 0 && y < 0) {
            x / y
        } else {
            -((-x) / y)
        }
    }
}

/// Spec: Kodkod remainder rule (LOGIC.md 16.2): by 0, `x` itself.
pub open spec fn kodkod_rem(x: int, y: int) -> int {
    if y == 0 {
        x
    } else {
        x - kodkod_div(x, y) * y
    }
}

/// Lemma: `pow2(k) >= 1` for all `k`.
pub proof fn lemma_pow2_pos(k: nat)
    ensures
        pow2(k) >= 1,
    decreases k,
{
    if k > 0 {
        lemma_pow2_pos((k - 1) as nat);
    }
}

/// Theorem: `wrap_spec(x, w)` always lands in `[-2^(w-1), 2^(w-1) - 1]`.
pub proof fn lemma_wrap_in_range(x: int, w: nat)
    requires
        w >= 1,
    ensures
        -(pow2((w - 1) as nat) as int) <= wrap_spec(x, w),
        wrap_spec(x, w) < pow2((w - 1) as nat) as int,
{
    lemma_pow2_pos((w - 1) as nat);
    let half = pow2((w - 1) as nat) as int;
    let modulus = pow2(w) as int;
    assert(modulus == 2 * half);
    let r = x % modulus;
    assert(0 <= r && r < modulus);
}

/// Theorem: `wrap_spec` is idempotent on values already in range.
pub proof fn lemma_wrap_idempotent(x: int, w: nat)
    requires
        w >= 1,
        -(pow2((w - 1) as nat) as int) <= x,
        x < pow2((w - 1) as nat) as int,
    ensures
        wrap_spec(x, w) == x,
{
    lemma_pow2_pos((w - 1) as nat);
    let half = pow2((w - 1) as nat) as int;
    let modulus = pow2(w) as int;
    assert(modulus == 2 * half);
    if x >= 0 {
        vstd::arithmetic::div_mod::lemma_small_mod(x as nat, modulus as nat);
    } else {
        vstd::arithmetic::div_mod::lemma_add_mod_noop(x, modulus, modulus);
        vstd::arithmetic::div_mod::lemma_mod_self_0(modulus);
        vstd::arithmetic::div_mod::lemma_mod_twice(x, modulus);
        assert(0 <= x + modulus && x + modulus < modulus);
        vstd::arithmetic::div_mod::lemma_small_mod((x + modulus) as nat, modulus as nat);
        assert(x % modulus == x + modulus);
    }
}

/// Theorem: Kodkod division and remainder satisfy `x == div(x, y) * y + rem(x, y)`
/// for all `x, y` (including `y == 0`, where `rem(x, 0) == x`).
pub proof fn lemma_kodkod_div_rem_identity(x: int, y: int)
    ensures
        kodkod_div(x, y) * y + kodkod_rem(x, y) == x,
{
}

fn main() {}

} // verus!
