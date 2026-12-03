//! Verus proof of mixed-radix tuple indexing bijectivity, mirroring
//! `crates/elinvar-logic/src/universe.rs` (`Universe::tuple` and `tuple_of`).
//!
//! Run with `cargo x verus` (requires `verus` on PATH).

use vstd::prelude::*;

verus! {

/// Spec: encodes a sequence of atom indices in `0..n` as a base-`n` natural number.
pub open spec fn encode_tuple(atoms: Seq<nat>, n: nat) -> nat
    decreases atoms.len(),
{
    if atoms.len() == 0 {
        0
    } else {
        encode_tuple(atoms.drop_last(), n) * n + atoms.last()
    }
}

/// Spec: decodes a base-`n` index into `arity` atom indices in `0..n`.
pub open spec fn decode_tuple(idx: nat, arity: nat, n: nat) -> Seq<nat>
    decreases arity,
{
    if arity == 0 {
        Seq::empty()
    } else {
        decode_tuple(idx / n, (arity - 1) as nat, n).push(idx % n)
    }
}

/// Spec: `n^arity` as a mathematical natural number.
pub open spec fn pow_nat(n: nat, arity: nat) -> nat
    decreases arity,
{
    if arity == 0 {
        1
    } else {
        pow_nat(n, (arity - 1) as nat) * n
    }
}

/// Lemma: encoding any valid tuple stays strictly below `n^arity`.
pub proof fn lemma_encode_in_bounds(atoms: Seq<nat>, n: nat)
    requires
        n > 0,
        forall|i: int| 0 <= i < atoms.len() ==> atoms[i] < n,
    ensures
        encode_tuple(atoms, n) < pow_nat(n, atoms.len()),
    decreases atoms.len(),
{
    if atoms.len() > 0 {
        let prefix = atoms.drop_last();
        lemma_encode_in_bounds(prefix, n);
        let p = encode_tuple(prefix, n);
        let bound = pow_nat(n, prefix.len());
        assert(p * n + atoms.last() < bound * n) by (nonlinear_arith)
            requires
                p < bound,
                atoms.last() < n,
                n > 0;
        assert(pow_nat(n, atoms.len()) == bound * n);
    }
}

/// Theorem: decoding an encoded tuple recovers the original tuple (left inverse).
pub proof fn lemma_decode_encode_inverse(atoms: Seq<nat>, n: nat)
    requires
        n > 0,
        forall|i: int| 0 <= i < atoms.len() ==> atoms[i] < n,
    ensures
        decode_tuple(encode_tuple(atoms, n), atoms.len(), n) =~= atoms,
    decreases atoms.len(),
{
    if atoms.len() > 0 {
        let prefix = atoms.drop_last();
        let last = atoms.last();
        let p = encode_tuple(prefix, n);
        vstd::arithmetic::div_mod::lemma_div_multiples_vanish_fancy(p as int, last as int, n as int);
        vstd::arithmetic::div_mod::lemma_mod_multiples_vanish(p as int, last as int, n as int);
        vstd::arithmetic::div_mod::lemma_small_mod(last, n);
        assert((p * n + last) / n == p);
        assert((p * n + last) % n == last);
        lemma_decode_encode_inverse(prefix, n);
    }
}

/// Theorem: encoding a decoded index in `0..n^arity` recovers the index (right inverse).
pub proof fn lemma_encode_decode_inverse(idx: nat, arity: nat, n: nat)
    requires
        n > 0,
        idx < pow_nat(n, arity),
    ensures
        encode_tuple(decode_tuple(idx, arity, n), n) == idx,
    decreases arity,
{
    if arity > 0 {
        let q = idx / n;
        let r = idx % n;
        assert(q < pow_nat(n, (arity - 1) as nat)) by (nonlinear_arith)
            requires
                n > 0,
                idx < pow_nat(n, (arity - 1) as nat) * n,
                q == idx / n;
        lemma_encode_decode_inverse(q, (arity - 1) as nat, n);
        let decoded = decode_tuple(idx, arity, n);
        assert(decoded.drop_last() =~= decode_tuple(q, (arity - 1) as nat, n));
        assert(decoded.last() == r);
        assert(q * n + r == idx) by (nonlinear_arith)
            requires
                n > 0,
                q == idx / n,
                r == idx % n;
    }
}

fn main() {}

} // verus!
