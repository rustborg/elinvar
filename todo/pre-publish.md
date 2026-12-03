# Pre-publish TODOs

Updated: 2026-12-03.

Remaining items before releasing Elinvar `0.1.0` as GitHub Release archives.
The crates were published on crates.io on 2026-12-03 (DESIGN.md section 13). All previously checked items (crate license bundling, `bitslice` and
workspace-path test guards, install docs, docs.rs metadata, CLI/MCP flag and
error-envelope fixes, Mermaid/DOT/explainer/sandbox bug fixes, `.gitattributes`,
Windows path/agent portability, CI/release/docs workflows, `CHANGELOG.md`,
upstream Kodkod citations and doc headers, `cargo x package`, `cargo x msrv` on
Rust `1.94.0`, `cargo x corpus` across all 224 Alloy 6.2.0 commands, the
`coverage` / `crap` / `mutants` / `verus` / `bench` harnesses, pushing `main`,
CI green on Linux, macOS, and Windows with golden first instances, run
47008296191 on 2026-12-03, and the move to the public `rustborg/elinvar`
with the book deployed by GitHub Pages) have been completed and cleared.

## 1. Release blockers (before `0.1.0`)

- [x] Tag `v0.1.0` once all checks are green, so `release.yml` builds and
  attaches the archives. Add `date-released` to `CITATION.cff` in the same
  commit, and keep its `version` with the workspace's.

## 1a. Open from the 2026-12-02 release audit

- [x] Analyzer options Alloy has and Elinvar lacks: `noOverflow` (`Options::no_overflow`,
  `Command::no_overflow`, CLI `--no-overflow`, MCP `no_overflow`), and
  symmetry-breaking flags (CLI `--symmetry N` / `--no-symmetry`, MCP `symmetry`).

## 2. Pre-release baselines and CI gates

- [x] Re-run the expanded 7-task agent suite (`cargo x agents`) and update
  [agents/baselines/claude-code.md](../agents/baselines/claude-code.md) (7 of 7 passed with Claude Code 2.1.336).
- [x] Record a full corpus benchmark baseline (`cargo x bench corpus --save`)
  comparing Elinvar vs Alloy 6.2.0 (`target/bench/corpus.txt` and `target/bench/micro.txt`).
- [x] Set baseline coverage floors in CI (`cargo x coverage --min 75` in
  [ci.yml](../.github/workflows/ci.yml); current workspace line coverage 79.96%).

## 3. Ongoing hardening (CRAP, mutation testing, formal proofs)

- [x] Refactor the highest-CRAP functions listed for hardening into focused
  helpers:
  - [crates/elinvar-engine/src/model.rs](../crates/elinvar-engine/src/model.rs): `bounds` (split into 6 helpers).
  - [crates/elinvar-als/src/read.rs](../crates/elinvar-als/src/read.rs): `int_builtin` (split into 3 helpers), `signatures` (split into `register_union_subset` / `register_single_sig`), `val_unplaced` (extracted `val_prefix`).
  - [crates/elinvar-als/src/parse.rs](../crates/elinvar-als/src/parse.rs): `file` (extracted `parse_open`).
  - [crates/elinvar-als/src/sql.rs](../crates/elinvar-als/src/sql.rs): `parse_table` (extracted `parse_table_foreign_key` / `is_table_exclude_constraint`).
- [x] Kill the remaining non-equivalent mutants on the core referee (`eval.rs`
  `next`/`state_at`/`shift`/65-item `bindings`, `trace.rs` `loop_to`/`state_at`,
  `universe.rs` `Tuple::atoms`, and `--config mutants.toml` in `xtask/src/mutants.rs`
  for `Debug`/`Display` exclusions). Remaining: run `cargo x mutants` across
  `ast.rs`, `elinvar`, `elinvar-als`, and `elinvar-engine` for a crate-wide baseline.
- [x] Add optional Kani bounded model-checking harness (`cargo x kani`,
  `#[cfg(kani)]` under `--no-default-features`) — all 6 harnesses across
  `elinvar-logic` (2/2) and `elinvar-engine` (4/4) verified with 0 failures:
  - [crates/elinvar-engine/src/circuit.rs](../crates/elinvar-engine/src/circuit.rs):
    `kani_gate_clauses_match_truth_tables`.
  - [crates/elinvar-engine/src/sat.rs](../crates/elinvar-engine/src/sat.rs):
    `kani_lit_and_watcher_roundtrip`, `kani_heap_order_and_invariants`.
  - [crates/elinvar-logic/src/eval.rs](../crates/elinvar-logic/src/eval.rs) &
    [crates/elinvar-logic/src/universe.rs](../crates/elinvar-logic/src/universe.rs):
    `kani_int_wrap_and_div_rem`, `kani_tuple_index_roundtrip`.
  - [crates/elinvar-engine/src/translate.rs](../crates/elinvar-engine/src/translate.rs):
    `kani_table_invariants`.
- [x] Run `cargo x verus` with `verus` installed (`0.2026.11.29.f823b28`) — all 6
  proof files in `proofs/` verified (32 verified, 0 errors).
- [x] Add remaining `elinvar-logic` Verus proofs:
  - [proofs/logic_ints.rs](../proofs/logic_ints.rs) ->
    [crates/elinvar-logic/src/eval.rs](../crates/elinvar-logic/src/eval.rs) /
    [crates/elinvar-logic/src/universe.rs](../crates/elinvar-logic/src/universe.rs):
    wrapping two's-complement bitwidth arithmetic and Kodkod div/rem rules.
  - [proofs/logic_trace.rs](../proofs/logic_trace.rs) ->
    [crates/elinvar-logic/src/trace.rs](../crates/elinvar-logic/src/trace.rs):
    lasso trace state and loop-index periodicity.
- [x] Add `elinvar` solver and translation Verus proofs:
  - [proofs/sat_cdcl.rs](../proofs/sat_cdcl.rs) ->
    [crates/elinvar-engine/src/sat.rs](../crates/elinvar-engine/src/sat.rs):
    unit propagation soundness and resolution soundness (1-UIP foundation).
  - [proofs/circuit_tseitin.rs](../proofs/circuit_tseitin.rs) ->
    [crates/elinvar-engine/src/circuit.rs](../crates/elinvar-engine/src/circuit.rs):
    equisatisfiability of `And2`, `Xor`, and `Maj` gate encodings.
  - [proofs/symmetry.rs](../proofs/symmetry.rs) ->
    [crates/elinvar-engine/src/symmetry.rs](../crates/elinvar-engine/src/symmetry.rs):
    lex-leader symmetry breaking preserves satisfiability via orbit minimum.

## 4. Performance work (post-0.1.0 or as needed)

Every optimization must preserve exact determinism ([AGENTS.md](../AGENTS.md)
law 16) and full corpus agreement (`cargo x corpus`, [AGENTS.md](../AGENTS.md)
law 15). `elinvar-logic` stays unoptimized by design ([AGENTS.md](../AGENTS.md)
law 12).

- [x] **CDCL solver ([crates/elinvar-engine/src/sat.rs](../crates/elinvar-engine/src/sat.rs)) (hot paths, vivification, probing, binary minimization done; BVE remains):**
  - Blocking literals in watch lists, binary-clause fast path, binary-first
    watch ordering on `reduce`, and compact flat clause arena with in-place
    dead-clause compaction.
  - Packed 8-byte `Watcher`, `u32` `reason` / `Heap::position`, reusable
    `learnt_buf` / `clause_buf` scratch buffers, and `macerator` SIMD scaling
    via [crates/elinvar-engine/src/simd.rs](../crates/elinvar-engine/src/simd.rs).
  - Deterministic level-0 failed-literal probing (`probe`), clause vivification
    (`vivify`) with subsumed-clause demotion, and binary-clause resolution
    minimization (`minimize_binary`) — cut `handshake` P16 by 3.5x and P12 by
    13.9x.
  - Evaluated Glucose-style LBD/EMA restarts, on-the-fly LBD updates, and
    partial trail reuse: kept Luby restarts (`cancel_until(0)`) because LBD/EMA
    regressed `handshake` P16 (3.7x) and trail reuse regressed `ceilingsAndFloors`
    scope 10 (6x).
  - Remaining: evaluate bounded variable elimination (BVE) preprocessing
    (keeping tie-breaking strictly deterministic).
- [x] **Translation and circuit ([crates/elinvar-engine/src/translate.rs](../crates/elinvar-engine/src/translate.rs), [crates/elinvar-engine/src/circuit.rs](../crates/elinvar-engine/src/circuit.rs)):**
  - Replaced `Table`'s `BTreeMap` with a compact sorted `Vec<(u64, Bool)>`,
    using O(N+M) two-pointer merge scans for set operations, contiguous slice
    indexing in `join`, flat sort-group in `Comprehension`/`Prime`, and early
    fixpoint exit in `closure`.
  - Sequential-counter cardinality encodings for `one` and `lone`, polarity-aware
    Plaisted-Greenbaum CNF emission with `macerator` SIMD polarity diff/merge,
    `Gate::And2` zero-alloc 2-input gates, deterministic lookup-only `FastMap`
    caches, and simplified `iff`/`ite`.
- [x] **Temporal solving and shrinking ([crates/elinvar-engine/src/solve.rs](../crates/elinvar-engine/src/solve.rs), [crates/elinvar-engine/src/report.rs](../crates/elinvar-engine/src/report.rs)):**
  - `shrink_tuples` reuses one solver via assumptions, tracks primary bits
    (`solve_assuming_bits`), and batches 4-tuple removals; atom shrinking caps
    `options.steps` to the current trace length and jumps directly to `used`
    atoms when `used + 1 < k` (cut `sharing_hole_solve_and_shrink` 2.4x and
    `chord` counterexample shrinking by 35-51%).
  - Variable-loop temporal unrolling changes loop-back and liveness clauses per
    trace length, so per-length circuits stay separate.
- [x] **Symmetry breaking ([crates/elinvar-engine/src/symmetry.rs](../crates/elinvar-engine/src/symmetry.rs)):**
  - Removed unused trailing gates in `lex_leq` and measured conflict counts
    across `--symmetry 0, 10, 20, 40, 80`: default `20` cuts `buffer
    orderIsPreserved` 16x (800,449 -> 50,002 conflicts) while keeping
    `handshake P12` optimal (2,721 vs 20,939 at 40/80).
- [x] **Allocation and hot-path profiling:**
  - Profiled `buffer`, `handshake`, `chord`, `dijkstra`, `ceilingsAndFloors`,
    and `sets2` via `cargo x bench profile` and `cargo x bench corpus`,
    eliminating `BTreeMap`/`BTreeSet` and per-conflict/per-gate allocations
    across `sat.rs`, `circuit.rs`, `translate.rs`, and `solve.rs`.
