# Formal proofs (Verus)

This directory holds optional [Verus](https://github.com/verus-lang/verus)
formal proofs for Elinvar's core invariants.

`proofs/` is intentionally excluded from `[workspace] members` in
[Cargo.toml](../Cargo.toml) so that building, testing, and publishing Elinvar
always stays on stable Rust 1.94 with zero external verification toolchains
([AGENTS.md](../AGENTS.md) laws 6 and 9).

## Running proofs

Install `verus` from <https://github.com/verus-lang/verus/releases> so `verus`
is on `PATH`, then run:

```sh
cargo x verus
```

## Proof map

| Proof file | Production module | Target invariants |
|---|---|---|
| [logic_universe.rs](logic_universe.rs) | [crates/elinvar-logic/src/universe.rs](../crates/elinvar-logic/src/universe.rs) | Tuple index encoding/decoding bijectivity and overflow-free capacity bounds |
| `logic_ints.rs` (planned) | [crates/elinvar-logic/src/eval.rs](../crates/elinvar-logic/src/eval.rs) | Wrapping two's-complement bitwidth arithmetic and Kodkod div/rem rules |
| `logic_trace.rs` (planned) | [crates/elinvar-logic/src/trace.rs](../crates/elinvar-logic/src/trace.rs) | Lasso trace step indexing and loop periodicity |
| `sat_cdcl.rs` (planned) | [crates/elinvar-engine/src/sat.rs](../crates/elinvar-engine/src/sat.rs) | Watch-list invariants, unit propagation soundness, 1-UIP implication, `Sat` model check |
| `circuit_tseitin.rs` (planned) | [crates/elinvar-engine/src/circuit.rs](../crates/elinvar-engine/src/circuit.rs) | Equisatisfiability of gate CNF encodings |
| `symmetry.rs` (planned) | [crates/elinvar-engine/src/symmetry.rs](../crates/elinvar-engine/src/symmetry.rs) | Lex-leader symmetry breaking preserves satisfiability |
