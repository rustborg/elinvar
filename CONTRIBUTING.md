# Contributing to Elinvar

Thank you for your interest in contributing to Elinvar.

## Ground rules

All contributors (people and coding agents alike) follow [AGENTS.md](AGENTS.md)
and check [FOCUS.md](FOCUS.md) for current priorities.

Key principles:

- **Spec first:** Document behavior changes in [docs/LOGIC.md](docs/LOGIC.md)
  or [docs/DESIGN.md](docs/DESIGN.md) alongside the code.
- **Pure Rust, no `unsafe`:** Edition 2024, MSRV 1.94, no C/Java/Python
  toolchain required to build or test.
- **Independent referee:** `elinvar-logic` must never depend on the solver or
  translation; every returned instance is checked by the evaluator.
- **Determinism:** The same input gives the same verdict and instance on every
  platform; avoid hash-order dependence on result paths.
- **Tests first for bugs:** Start bug fixes with a failing test; wrong
  "no counterexample" bugs become planted-hole models.

## Running checks

Every workspace operation is a `cargo x <verb>` command (defined in
[AGENTS.md](AGENTS.md) law 31):

```sh
cargo x fmt      # format the workspace
cargo x verify   # everything CI runs: fmt, lint, test, doc, generate, agents, deny
cargo x msrv     # run tests on Rust 1.94.0
cargo x corpus   # run the full release corpus against Alloy 6.2.0 answers
```

The `fuzz` tests compare Elinvar with a real database, so `cargo x verify`
needs the `sqlite3` command on `PATH`.

## Licensing

Unless you explicitly state otherwise, any contribution intentionally submitted
for inclusion in Elinvar, as defined in the Apache-2.0 license, is dual
licensed under [MIT](LICENSE-MIT) OR [Apache-2.0](LICENSE-APACHE), without
any additional terms or conditions. See [NOTICES.md](NOTICES.md).
