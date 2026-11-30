# Pre-publish TODOs

Updated: 2026-11-29 (at `8663a0b`).

Remaining items before publishing Elinvar `0.1.0` to crates.io and GitHub
Releases. All previously checked items (crate license bundling, `bitslice` and
workspace-path test guards, install docs, docs.rs metadata, CLI/MCP flag and
error-envelope fixes, Mermaid/DOT/explainer/sandbox bug fixes, `.gitattributes`,
Windows path/agent portability, CI/release/docs workflows, `cargo x coverage`,
`cargo x crap`, `cargo x mutants`, `cargo x verus`, and `cargo x bench`
harnesses) have been completed and cleared.

## 1. Release blockers (before `0.1.0`)

- [ ] Re-run `cargo x msrv` (Rust `1.94.0`) and `cargo x corpus` (release mode,
  all 212 bounded commands) after the post-`bb4a4f5` engine, COI, and SQL
  changes (`cargo x package` passed at `8663a0b`).
- [ ] Update [CHANGELOG.md](../CHANGELOG.md) to cover the features added since
  `bb4a4f5` (`import --temporal` and SQL triggers, `tests`, `accepts`,
  k-induction `by induction` / `--induction`, `diff --of` and SQL schema diff
  COI, `check --climb` / `--summary`, `run --all` / `--shrink`, `render --sql`
  and model diagrams, `util/history`, and new warnings).
- [ ] Verify the remaining `"from memory, unchecked"` upstream claims in
  [docs/LOGIC.md](../docs/LOGIC.md#10-compatibility-with-alloy-and-kodkod) and
  [docs/DESIGN.md](../docs/DESIGN.md), and update stale `"draft"` /
  `"not published yet"` headers in [docs/DESIGN.md](../docs/DESIGN.md),
  [docs/LOGIC.md](../docs/LOGIC.md), and [AGENTS.md](../AGENTS.md).
- [ ] Decide whether to add versioned JSON Schemas for `diff`, `import`,
  `render`, `eval`, `tests`, and `accepts` responses
  ([AGENTS.md](../AGENTS.md) law 19).
- [ ] Push local commits on `main` to `origin/main` (26 commits ahead).
- [ ] Unblock GitHub Actions billing and observe CI green on Linux, macOS, and
  Windows (including golden first instances on all three platforms).
- [ ] Verify and reserve the four crate names on crates.io (`elinvar-logic`,
  `elinvar`, `elinvar-als`, `elinvar-cli`).
- [ ] Publish crates in dependency order once all checks are green:
  `elinvar-logic` -> `elinvar` -> `elinvar-als` -> `elinvar-cli`.

## 2. Pre-release baselines and CI gates

- [ ] Re-run the expanded 7-task agent suite (`cargo x agents`) and update
  [agents/baselines/claude-code.md](../agents/baselines/claude-code.md).
- [ ] Record a full corpus benchmark baseline (`cargo x bench corpus --save`)
  comparing Elinvar vs Alloy 6.2.0 and identifying the slowest 10 corpus
  commands (R29).
- [ ] Set baseline coverage floors in CI once Linux/Windows CI is running.

## 3. Ongoing hardening (CRAP, mutation testing, formal proofs)

- [ ] Refactor the remaining highest-CRAP functions and add branch tests until
  every result-path function is within the CRAP budget:
  - [crates/elinvar-als/src/read.rs](../crates/elinvar-als/src/read.rs):
    `val_unplaced`, `int_builtin`, `signatures`
  - [crates/elinvar-als/src/parse.rs](../crates/elinvar-als/src/parse.rs):
    `file`, `expr`, `atom`
  - [crates/elinvar-als/src/sql.rs](../crates/elinvar-als/src/sql.rs):
    `parse_table` (split into helpers)
  - [crates/elinvar/src/model.rs](../crates/elinvar/src/model.rs): `bounds`
    (split into helpers)
- [ ] Kill the remaining 11 mutants on the core referee (`eval.rs` lines 223,
  231, 498; `trace.rs` line 90; `universe.rs` `Tuple::atoms` and `Debug`
  regex), run `cargo x mutants` on `ast.rs` and the remaining crates
  (`elinvar`, `elinvar-als`, `elinvar-cli`), and record a mutation-score
  baseline.
- [ ] Run `cargo x verus` with `verus` installed to verify
  [proofs/logic_universe.rs](../proofs/logic_universe.rs) (tuple index
  encoding/decoding bijectivity and capacity bounds).
- [ ] Add remaining `elinvar-logic` Verus proofs:
  - `proofs/logic_ints.rs` ->
    [crates/elinvar-logic/src/eval.rs](../crates/elinvar-logic/src/eval.rs):
    wrapping two's-complement bitwidth arithmetic and Kodkod div/rem rules.
  - `proofs/logic_trace.rs` ->
    [crates/elinvar-logic/src/trace.rs](../crates/elinvar-logic/src/trace.rs):
    lasso trace state and loop-index periodicity.
  - Evaluator totality on checked expressions and formulas.
- [ ] Add `elinvar` solver and translation Verus proofs:
  - `proofs/sat_cdcl.rs` ->
    [crates/elinvar/src/sat.rs](../crates/elinvar/src/sat.rs): two-watched
    literal invariants, unit propagation soundness, 1-UIP learned-clause
    implication, and model satisfaction on `Solved::Sat`.
  - `proofs/circuit_tseitin.rs` ->
    [crates/elinvar/src/circuit.rs](../crates/elinvar/src/circuit.rs):
    equisatisfiability of each gate encoding.
  - `proofs/symmetry.rs` ->
    [crates/elinvar/src/symmetry.rs](../crates/elinvar/src/symmetry.rs):
    preserves satisfiability.

## 4. Performance work (post-0.1.0 or as needed)

Every optimization must preserve exact determinism ([AGENTS.md](../AGENTS.md)
law 16) and full corpus agreement (`cargo x corpus`, [AGENTS.md](../AGENTS.md)
law 15). `elinvar-logic` stays unoptimized by design ([AGENTS.md](../AGENTS.md)
law 12).

- [ ] **CDCL solver ([crates/elinvar/src/sat.rs](../crates/elinvar/src/sat.rs)):**
  - Add blocking literals in watch lists and fast-path binary clauses to cut
    cache misses during `propagate`.
  - Use a compact flat clause arena with garbage collection during `reduce` to
    improve locality and reduce allocator churn.
  - Evaluate Glucose-style LBD/EMA restarts, clause vivification, failed-literal
    probing, and bounded variable elimination (BVE) preprocessing (keeping
    tie-breaking strictly deterministic).
- [ ] **Translation and circuit ([crates/elinvar/src/translate.rs](../crates/elinvar/src/translate.rs), [crates/elinvar/src/circuit.rs](../crates/elinvar/src/circuit.rs)):**
  - Use sparser relational matrix/table representations to skip provably-false
    entries earlier during joins, products, and transitive closures.
  - Use sequential-counter / commander cardinality encodings for `one` and
    `lone` instead of quadratic pairwise clauses on larger scopes.
  - Strengthen structural hashing and algebraic gate simplifications (constant
    folding, ITE simplification, subsumption) and verify polarity-aware
    Plaisted-Greenbaum CNF emission.
- [ ] **Temporal solving and shrinking ([crates/elinvar/src/solve.rs](../crates/elinvar/src/solve.rs), [crates/elinvar/src/report.rs](../crates/elinvar/src/report.rs)):**
  - Reuse solver state via assumptions across shrinking steps and (where sound)
    across trace lengths instead of rebuilding circuits from scratch.
  - Speed up atom/tuple shrinking with binary search or batched removals while
    keeping the shrunk result deterministic.
- [ ] **Symmetry breaking ([crates/elinvar/src/symmetry.rs](../crates/elinvar/src/symmetry.rs)):**
  - Measure conflict counts on the slowest corpus models and tighten symmetry
    predicates / partition refinement where it measurably cuts search.
- [ ] **Allocation and hot-path profiling:**
  - Profile the slowest corpus models (for example `buffer`, `handshake`,
    `chord`, `dijkstra`) with `samply` or `cargo flamegraph` to eliminate
    avoidable cloning and `BTreeMap` lookups on hot paths.
