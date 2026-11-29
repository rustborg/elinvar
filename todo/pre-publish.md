# Pre-publish TODOs

Created: 2026-11-29.

Checklist of gaps to close before publishing Elinvar `0.1.0` to crates.io and
GitHub Releases.

## 1. Packaging and crates.io blockers

- [x] Include `LICENSE-MIT` and `LICENSE-APACHE` in all four published `.crate`
  archives (`elinvar-logic`, `elinvar`, `elinvar-als`, `elinvar-cli`) via
  `cargo x generate` (verified with `cargo x package`).
- [x] Gate `count_bitsliced` tests in
  [crates/elinvar/tests/brute_force.rs](../crates/elinvar/tests/brute_force.rs)
  behind `#[cfg(feature = "bitslice")]` so `cargo test` compiles on the
  published `elinvar` crate once Cargo strips the path-only self
  `dev-dependency` in
  [crates/elinvar/Cargo.toml](../crates/elinvar/Cargo.toml).
- [x] Guard workspace-relative integration tests so `cargo test` passes on
  unpacked `.crate` archives while remaining strict inside the workspace:
  - [crates/elinvar-logic/tests/errors.rs](../crates/elinvar-logic/tests/errors.rs) (`../../docs/LOGIC.md`)
  - [crates/elinvar/tests/schema.rs](../crates/elinvar/tests/schema.rs) (`../../docs/LOGIC.md`)
  - [crates/elinvar-als/tests/text.rs](../crates/elinvar-als/tests/text.rs) (`../../corpus/...`)
  - [crates/elinvar-cli/tests/cli.rs](../crates/elinvar-cli/tests/cli.rs) (`../../corpus/holes/...`)
- [ ] Verify and reserve the four crate names on crates.io (`elinvar-logic`,
  `elinvar`, `elinvar-als`, `elinvar-cli`).
- [x] Update install commands from `cargo install --path crates/elinvar-cli` to
  `cargo install elinvar-cli` (and clarify that the binary lives in
  `elinvar-cli`, not `elinvar`) in [README.md](../README.md),
  [docs/guide/quickstart.md](../docs/guide/quickstart.md), and
  [docs/guide/agents.md](../docs/guide/agents.md).
- [x] Add `[package.metadata.docs.rs]` (`all-features = true`) in
  [crates/elinvar/Cargo.toml](../crates/elinvar/Cargo.toml).
- [ ] Push local commit(s) on `main` to `origin/main`.

## 2. Functional and security bugs

- [x] Fix `Command::explain_holds` in
  [crates/elinvar/src/model.rs](../crates/elinvar/src/model.rs) so `vacuous`
  checks extract the minimal unsat core of the rules alone (without conjoining
  `!assertion`). Added regression test in
  [crates/elinvar/tests/verdicts.rs](../crates/elinvar/tests/verdicts.rs) and
  updated [docs/guide/examples.md](../docs/guide/examples.md).
- [x] Name internal signature and field multiplicity facts in
  [crates/elinvar-als/src/read.rs](../crates/elinvar-als/src/read.rs) and
  [crates/elinvar/src/model.rs](../crates/elinvar/src/model.rs) with
  `fact_named` instead of unnamed `fact`, so `--explain` no longer leaks
  `fact 1`. Updated [docs/guide/quickstart.md](../docs/guide/quickstart.md).
- [x] Fix Mermaid trace rendering in
  [crates/elinvar-cli/src/verbs.rs](../crates/elinvar-cli/src/verbs.rs) by
  replacing `line.replace("n_", ...)` with `elinvar::render_states` in
  [crates/elinvar/src/render.rs](../crates/elinvar/src/render.rs), with
  regression tests in
  [crates/elinvar/tests/verdicts.rs](../crates/elinvar/tests/verdicts.rs) and
  [crates/elinvar-cli/tests/cli.rs](../crates/elinvar-cli/tests/cli.rs).
- [x] Fix Graphviz DOT label double-escaping in
  [crates/elinvar/src/render.rs](../crates/elinvar/src/render.rs) so `\n` is
  not escaped to `\\n`.
- [x] Disable local filesystem module loading in
  [crates/elinvar-cli/src/verbs.rs](../crates/elinvar-cli/src/verbs.rs) when
  reading inline model text from MCP
  ([crates/elinvar-cli/src/mcp.rs](../crates/elinvar-cli/src/mcp.rs)) or stdin
  (`-`), with a regression test in
  [crates/elinvar-cli/tests/cli.rs](../crates/elinvar-cli/tests/cli.rs).
- [x] Pass the local module loader in `verbs::eval`
  ([crates/elinvar-cli/src/verbs.rs](../crates/elinvar-cli/src/verbs.rs)) via
  `elinvar_als::read_with_expression_loader` for file-based models.

## 3. Cross-platform (Linux and Windows) and CI

- [x] Add [.gitattributes](../.gitattributes) enforcing LF line endings
  (`* text=auto eol=lf`) so Windows checkouts do not break
  [xtask/src/agents.rs](../xtask/src/agents.rs),
  [crates/elinvar/tests/golden.rs](../crates/elinvar/tests/golden.rs),
  [crates/elinvar/tests/readme.rs](../crates/elinvar/tests/readme.rs), and
  `cargo x generate --check`.
- [x] Fix `elinvar_als::module_file` in
  [crates/elinvar-als/src/read.rs](../crates/elinvar-als/src/read.rs) to handle
  Windows backslash path separators, with tests in
  [crates/elinvar-als/tests/text.rs](../crates/elinvar-als/tests/text.rs).
- [x] Make `cargo x agents --agent` in
  [xtask/src/agents.rs](../xtask/src/agents.rs) portable on Windows (`.exe`
  suffix, `\r\n` normalization, and `cmd /C`).
- [x] Add full CI workflow definitions:
  - [.github/workflows/ci.yml](../.github/workflows/ci.yml): `cargo x verify`
    on `ubuntu-latest`, `macos-latest`, and `windows-latest`, plus `cargo x
    msrv` (Rust `1.94.0`) and `cargo x package` (`--no-default-features`,
    `--all-features` clippy, and `cargo package --workspace --exclude xtask`).
  - [.github/workflows/quality.yml](../.github/workflows/quality.yml):
    scheduled/manual `cargo x coverage`, `cargo x crap`, and `cargo x mutants`.
  - [.github/workflows/release.yml](../.github/workflows/release.yml):
    tag-triggered `cargo x dist` binaries and SHA-256 checksums for Linux,
    macOS, and Windows.
  - [.github/workflows/docs.yml](../.github/workflows/docs.yml): GitHub Pages
    deployment via `cargo x docs --build`.
- [ ] Unblock GitHub Actions billing and observe CI green on Linux, macOS, and
  Windows (including golden first instances on all three platforms).
  Cross-target `cargo check --workspace --all-targets --locked` passed locally
  on `x86_64-pc-windows-msvc`, `x86_64-unknown-linux-gnu`, and
  `i686-unknown-linux-gnu`.
- [x] Run `cargo x corpus` in release mode and confirm all 212 bounded commands
  still agree with Alloy 6.2.0 (passed: 14/14 Rust corpus, 4/4 planted holes,
  16/16 `.als` tests).

## 4. Public API, schemas, and CLI/MCP contracts

- [x] Hide the internal library modules of `elinvar-cli`
  ([crates/elinvar-cli/src/lib.rs](../crates/elinvar-cli/src/lib.rs)) with
  `#[doc(hidden)]` and document that `elinvar-cli` is primarily a binary crate.
- [x] Audit public types against
  [DESIGN.md section 9.2](../docs/DESIGN.md#92-the-rust-library) and
  [AGENTS.md](../AGENTS.md) law 26:
  - Added `#[non_exhaustive]` to `CommandSpec`, `AlsModel`, and `Evaluable` in
    [crates/elinvar-als/src/read.rs](../crates/elinvar-als/src/read.rs) and
    `Next` in [crates/elinvar/src/solve.rs](../crates/elinvar/src/solve.rs).
  - Implemented `Display` on `SqlImport` in
    [crates/elinvar-als/src/sql.rs](../crates/elinvar-als/src/sql.rs), and on
    `Outcome` and `HoldsCore` in
    [crates/elinvar/src/solve.rs](../crates/elinvar/src/solve.rs).
- [x] Unify JSON error envelopes across all verbs and align with
  [docs/schema/result-v1.json](../docs/schema/result-v1.json) (keep
  `Report::of_errors` for `check`/`run`, emit `"elinvar": 1` consistently on
  `eval`, `diff`, `import`, `eval_error`, and unknown `explain` subjects).
- [ ] Decide whether to add versioned JSON Schemas for `diff`, `import`,
  `render`, and `eval` responses ([AGENTS.md](../AGENTS.md) law 19).
- [x] Reject silently ignored flags and arguments ([AGENTS.md](../AGENTS.md)
  law 20):
  - Reject unknown single-dash flags, inapplicable verb flags, and extra
    positional args to `explain` in
    [crates/elinvar-cli/src/bin.rs](../crates/elinvar-cli/src/bin.rs).
  - Reject wrong-typed MCP tool arguments and set `"isError": out.status == 3`
    in [crates/elinvar-cli/src/mcp.rs](../crates/elinvar-cli/src/mcp.rs).

## 5. Release automation, documentation, and repo hygiene

- [x] Extend `cargo x dist` in [xtask/src/main.rs](../xtask/src/main.rs) to
  include the host target triple, build `.tar.gz`/`.zip` archives, and emit
  SHA-256 checksums.
- [x] Add GitHub Release and GitHub Pages workflows
  ([.github/workflows/release.yml](../.github/workflows/release.yml),
  [.github/workflows/docs.yml](../.github/workflows/docs.yml)).
- [x] Fix broken relative links in the built mdbook (`target/book/`) via
  [docs/book.toml](../docs/book.toml) and
  [docs/fix-root-links.js](../docs/fix-root-links.js).
- [x] Add [CHANGELOG.md](../CHANGELOG.md),
  [CONTRIBUTING.md](../CONTRIBUTING.md), and
  [SECURITY.md](../SECURITY.md).
- [ ] Re-run the expanded 7-task agent suite and update
  [agents/baselines/claude-code.md](../agents/baselines/claude-code.md).
- [ ] Verify the last `"from memory, unchecked"` upstream claim in
  [docs/LOGIC.md](../docs/LOGIC.md#10-compatibility-with-alloy-and-kodkod) and
  update stale `"draft"` / `"not published yet"` headers in
  [docs/DESIGN.md](../docs/DESIGN.md), [docs/LOGIC.md](../docs/LOGIC.md), and
  [AGENTS.md](../AGENTS.md).
- [ ] Publish crates in dependency order once all checks are green:
  `elinvar-logic` -> `elinvar` -> `elinvar-als` -> `elinvar-cli`.

## 6. Verification, testing rigor, and formal proofs

Keep normal `cargo build` and `cargo test` dependency-free on stable Rust
([AGENTS.md](../AGENTS.md) laws 6 and 9), and expose each workflow as a
`cargo x <verb>` command ([AGENTS.md](../AGENTS.md) law 31).

### Layout

| Area | Location | Notes |
|---|---|---|
| Coverage runner | [xtask/src/coverage.rs](../xtask/src/coverage.rs) | `cargo x coverage`, outputs under `target/coverage/` |
| CRAP analyzer | [xtask/src/crap.rs](../xtask/src/crap.rs) | `cargo x crap`, reads coverage + Rust complexity |
| Mutation runner and config | [xtask/src/mutants.rs](../xtask/src/mutants.rs), [mutants.toml](../mutants.toml) | `cargo x mutants`, outputs under `target/mutants/` |
| Referee invariant tests | [crates/elinvar-logic/tests/invariants.rs](../crates/elinvar-logic/tests/invariants.rs) | Edge-case and mutant-killing tests for `elinvar-logic` |
| Engine unit/integration tests | `crates/elinvar/src/*.rs` (`#[cfg(test)]`), [crates/elinvar/tests/diff_and_render.rs](../crates/elinvar/tests/diff_and_render.rs) | Internal solver/circuit invariants + `diff`, `render`, `prelude`, `shrink` tests |
| Parser/SQL/module tests | [crates/elinvar-als/tests/text.rs](../crates/elinvar-als/tests/text.rs), [crates/elinvar-als/tests/sql.rs](../crates/elinvar-als/tests/sql.rs) | Alloy text, modules, and SQL DDL suites |
| CLI and MCP tests | [crates/elinvar-cli/tests/cli.rs](../crates/elinvar-cli/tests/cli.rs) | Flag validation, JSON error shapes, all 7 MCP tools, replay, MCP sandboxing |
| Verus formal proofs | [proofs/README.md](../proofs/README.md), [xtask/src/verus.rs](../xtask/src/verus.rs) | Excluded from `[workspace] members` so stable builds stay untouched |

### Code coverage reports

- [x] Add [xtask/src/coverage.rs](../xtask/src/coverage.rs) and `cargo x
  coverage [--html]` (wrapping `cargo-llvm-cov`) writing reports under
  `target/coverage/`.
- [x] Run `cargo x coverage --html` across all four crates and close initial
  gaps (`bounds.rs`/`check.rs`/`symmetry.rs`/`prelude.rs` 100%, `translate.rs`
  99.9%, `render.rs` 98.6%, `sat.rs` 97.3%, `circuit.rs` 97.1%, `mcp.rs`
  94.0%, `diff.rs` 90.4%, `sql.rs` 87.4%; workspace total 82.5% lines
  including `xtask`).
- [ ] Set baseline coverage floors in CI once Linux/Windows CI is running.

### CRAP score (Change Risk Anti-Patterns)

- [x] Add [xtask/src/crap.rs](../xtask/src/crap.rs) and `cargo x crap
  [--max N]` combining per-function cyclomatic complexity with LCOV line
  coverage (`CRAP(m) = comp(m)^2 * (1 - cov(m))^3 + comp(m)`).
- [x] Run `cargo x crap` and drop top gaps (`sql.rs::parse_table` 495.3 ->
  68.0, `mcp.rs::call` 177.4 -> 30.0, `ast.rs::fmt` 552.0 -> 76.8,
  `diff.rs::rebind_int` 72.0 -> covered).
- [ ] Refactor the remaining highest-CRAP functions and add branch tests until
  every result-path function is within the CRAP budget:
  - [crates/elinvar-als/src/read.rs](../crates/elinvar-als/src/read.rs):
    `val_unplaced` (comp 210, cov 75.7%, CRAP 839.1), `int_builtin` (CRAP
    185.6), `signatures` (CRAP 126.0)
  - [crates/elinvar-als/src/parse.rs](../crates/elinvar-als/src/parse.rs):
    `file` (CRAP 72.9), `expr` (CRAP 63.0), `atom` (CRAP 51.9)
  - [crates/elinvar-als/src/sql.rs](../crates/elinvar-als/src/sql.rs):
    `parse_table` (comp 67, cov 94.0%, CRAP 68.0; split into helpers)
  - [crates/elinvar/src/model.rs](../crates/elinvar/src/model.rs): `bounds`
    (comp 55, cov 96.3%, CRAP 55.2; split into helpers)

### Mutation testing

- [x] Add [mutants.toml](../mutants.toml) and
  [xtask/src/mutants.rs](../xtask/src/mutants.rs) (`cargo x mutants`, with
  default parallel `--jobs`).
- [x] Add referee invariant and mutant-killing tests in
  [crates/elinvar-logic/tests/invariants.rs](../crates/elinvar-logic/tests/invariants.rs):
  cut surviving mutants on the core referee (`eval.rs`, `check.rs`,
  `bounds.rs`, `universe.rs`, `trace.rs`) from **78 missed** down to **11
  missed** (372 caught, 38 unviable, 4 timeouts; 0 missed in `bounds.rs` and
  `check.rs`).
- [ ] Kill the remaining 11 mutants on the core referee (`eval.rs` lines 223,
  231, 498; `trace.rs` line 90; `universe.rs` `Tuple::atoms` and `Debug`
  regex), run `cargo x mutants` on `ast.rs` and the remaining crates
  (`elinvar`, `elinvar-als`, `elinvar-cli`), and record a mutation-score
  baseline.

### Formal verification with Verus

- [x] Add [proofs/README.md](../proofs/README.md),
  [proofs/logic_universe.rs](../proofs/logic_universe.rs), and
  [xtask/src/verus.rs](../xtask/src/verus.rs) (`cargo x verus`), isolated from
  `[workspace] members` in [Cargo.toml](../Cargo.toml).
- [ ] Run `cargo x verus` with `verus` installed to verify
  [proofs/logic_universe.rs](../proofs/logic_universe.rs) (tuple index
  encoding/decoding bijectivity and capacity bounds).
- [ ] Add remaining `elinvar-logic` proofs:
  - `proofs/logic_ints.rs` ->
    [crates/elinvar-logic/src/eval.rs](../crates/elinvar-logic/src/eval.rs):
    wrapping two's-complement bitwidth arithmetic and Kodkod div/rem rules.
  - `proofs/logic_trace.rs` ->
    [crates/elinvar-logic/src/trace.rs](../crates/elinvar-logic/src/trace.rs):
    lasso trace state and loop-index periodicity.
  - Evaluator totality on checked expressions and formulas.
- [ ] Add `elinvar` solver and translation soundness proofs:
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

## 7. Benchmarking and performance

Every optimization must preserve exact determinism ([AGENTS.md](../AGENTS.md)
law 16) and full corpus agreement (`cargo x corpus`, [AGENTS.md](../AGENTS.md)
law 15). `elinvar-logic` stays unoptimized by design ([AGENTS.md](../AGENTS.md)
law 12).

### Benchmark suite and measurement

- [x] Extract benchmarking into [xtask/src/bench.rs](../xtask/src/bench.rs)
  with `cargo x bench corpus [--save]`, `cargo x bench micro [--save]`, and
  `cargo x bench profile FILE`.
- [x] Add zero-dependency microbenchmark harnesses:
  - [crates/elinvar/benches/sat.rs](../crates/elinvar/benches/sat.rs)
  - [crates/elinvar/benches/translate.rs](../crates/elinvar/benches/translate.rs)
  - [crates/elinvar/benches/temporal.rs](../crates/elinvar/benches/temporal.rs)
  - [crates/elinvar-als/benches/parse.rs](../crates/elinvar-als/benches/parse.rs)
- [ ] Record a full corpus benchmark baseline (`cargo x bench corpus --save`)
  comparing Elinvar vs Alloy 6.2.0 and identifying the slowest 10 corpus
  commands (R29).

### Speed improvements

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
