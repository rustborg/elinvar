# Pre-publish TODOs

Updated: 2026-12-02.

Remaining items before releasing Elinvar `0.1.0` as GitHub Release archives.
The crates are not published on crates.io (DESIGN.md section 13). All previously checked items (crate license bundling, `bitslice` and
workspace-path test guards, install docs, docs.rs metadata, CLI/MCP flag and
error-envelope fixes, Mermaid/DOT/explainer/sandbox bug fixes, `.gitattributes`,
Windows path/agent portability, CI/release/docs workflows, `CHANGELOG.md`,
upstream Kodkod citations and doc headers, `cargo x package`, `cargo x msrv` on
Rust `1.94.0`, `cargo x corpus` across all 224 Alloy 6.2.0 commands, and the
`coverage` / `crap` / `mutants` / `verus` / `bench` harnesses) have been
completed and cleared.

## 1. Release blockers (before `0.1.0`)

- [ ] Push local commits on `main` to `origin/main`.
- [ ] Unblock GitHub Actions billing and observe CI green on Linux, macOS, and
  Windows (including golden first instances on all three platforms).
- [ ] Tag `v0.1.0` once all checks are green, so `release.yml` builds and
  attaches the archives.

## 1a. Open from the 2026-12-02 release audit

Decisions for the user (AGENTS.md law 36):

- [ ] Shrinking runs under a fresh time deadline (`report.rs`, `shrink_with`),
  so `--timeout` can change which instance is returned, against LOGIC.md
  14.3 and law 17. Either make shrinking conflict-bounded only (a 3 s
  `--timeout` at scope 30 then shrinks for minutes), or record a dated
  exception in DESIGN.md section 13.
- [ ] Shift operators `<<`, `>>`, `>>>` need new `IntOp` variants, and
  `IntOp` is not `#[non_exhaustive]`: a public signature change. Kodkod's
  barrel shifter (`TwosComplementInt.shl`/`shr`/`sha` at `6e80244`) reads
  the shift amount as unsigned, so any amount at least the bitwidth
  shifts out every bit.

Work not yet done:

- [ ] `fuzz --timeout` lets wall-clock time decide which row templates,
  aimed scripts, and shrinks are made (`fuzz.rs`, law 17): plan the
  scripts without time, and let time only stop running them, as
  `complete: false`.
- [ ] Static SQL import counts a trigger as skipped even when a later
  `DROP TRIGGER` removes it; a migrations directory's places name the
  directory, with lines counted in the joined text.
- [ ] Alloy text still refused (LOGIC.md 15.2): `sig C in A + B`, an
  ordering on a signature that extends or is `in` another, predicates
  overloaded by receiver type, `util/natural`, `util/ternary`,
  `util/time`, `util/sequence`, `util/seqrel`, an explicit
  `open util/sequniv`, `String`, and the shifts above. Each new construct
  gets a model in `corpus/language/` and its answers from
  `cargo x oracle --only`.
- [ ] Analyzer options Alloy has and Elinvar lacks: `noOverflow`, an
  `--explain` on `run`, and solver and symmetry-breaking flags.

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
