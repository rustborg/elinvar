# AGENTS.md

Rules for everyone who changes Elinvar, people and coding agents alike. The
documents in `docs/` say what to build. This file says how to build it so that
its answers can be trusted, repeat exactly, and stay usable by an agent.

Status: active, 2026-11-29. All verbs in the table under law 31 are implemented.

## Read first

What to work on now, and in what order, is in [FOCUS.md](FOCUS.md). A change of focus updates
it in the same commit.

Load only what the task needs:

| Task | Read |
|---|---|
| what Elinvar must do, and why | [REQUIREMENTS.md](REQUIREMENTS.md) |
| atoms, relations, bounds, operators, the evaluator | [LOGIC.md](docs/LOGIC.md), the sections the task touches, and [section 10](docs/LOGIC.md#10-compatibility-with-alloy-and-kodkod) |
| circuit, clauses, solver, symmetry, verdicts, budgets | [DESIGN.md section 7](docs/DESIGN.md#7-finding) |
| changing relations, temporal formulas, traces, actions | [DESIGN.md section 8](docs/DESIGN.md#8-time) |
| crates, Rust API, command line, results, stories | [DESIGN.md sections 5](docs/DESIGN.md#5-architecture) and [9](docs/DESIGN.md#9-front-doors) |
| anything that must give the same answer twice | [DESIGN.md section 7.8](docs/DESIGN.md#78-determinism) |
| SQL import and the verbs that use it (`import`, `accepts`, `fuzz`, `audit`, `discover`, `ci`) | [SQL.md](docs/SQL.md) |
| the models checked against Alloy, and planted holes | [CORPUS.md](docs/CORPUS.md) |

If the documents and this file disagree, stop and say so.

A result path is any code whose output can change a verdict, an instance, a
trace, or their serialized form: building formulas, bounds, translation,
symmetry breaking, clause generation, solving, shrinking, and rendering.
Several laws apply only there.

## Specification

1. Spec first. Behavior the documents do not describe is specified before it
   is coded: extend LOGIC.md or DESIGN.md in the same commit as the code, or
   earlier. Section references in the documents are anchor links, and every
   one must resolve (`cargo x doc` checks them).
2. Upstream is read, never run, with one exception. Read it through
   `cargo x fetch`, which checks out the pinned commits (Alloy `59ba203`,
   which is 6.2.0; Kodkod `6e80244`; Pardinus `d3e7aea`, which is 1.2.4), and
   cite file and method at those commits, never `master`. The exception is
   `cargo x oracle`, which runs the pinned Alloy release to regenerate the
   corpus's expected answers ([CORPUS.md section 4](docs/CORPUS.md#4-expected-answers)). Nothing else runs Java,
   and building and testing never do.
3. Inspired, not ported. The relational core follows Alloy and Kodkod closely
   enough that answers can be compared; everything around it is free to
   differ ([DESIGN.md section 13](docs/DESIGN.md#13-decisions-and-open-questions), 2026-11-28). Where Elinvar's answer to
   the same question would differ from Alloy's, in a verdict or in a count of
   instances, the difference is a row in [LOGIC.md section 10](docs/LOGIC.md#10-compatibility-with-alloy-and-kodkod), specified
   before it is coded. Do not introduce one in passing, in a change about
   something else.
4. When code, spec, and upstream disagree, stop and report which says what.
   Fix whichever is wrong; never quietly pick one.
5. Facts about Alloy are checked, not remembered. A claim in a document about
   what Alloy, Kodkod, or Pardinus does cites the file at the pinned commit,
   or says "from memory, unchecked". Before code relies on an unchecked
   claim, check it and add the citation.

## Hard constraints

6. Rust only. No Java, Python, or C toolchain is needed to build or test
   (R28): engine, tests, tools, scripts, and generated code are Rust, and
   tooling is under `cargo x` (law 31). `cargo deny` bans the crates that
   call a C toolchain from a build script (`cc`, `cmake`, `bindgen`,
   `pkg-config`). A solver written in C is plugged in from outside the
   workspace ([DESIGN.md section 7.4](docs/DESIGN.md#74-the-solver)).
7. No `unsafe` anywhere in the workspace (R27); the workspace lints forbid it.
8. Dependencies point one way ([DESIGN.md section 5.3](docs/DESIGN.md#53-dependencies)). `elinvar-logic`
   depends on `serde` and on no other Elinvar crate. Only the `cli` module of
   `elinvar` and its binary read files and stdin, and nothing touches the
   network.
9. Edition 2024 and the stable toolchain for the whole workspace (R27). The
   minimum supported Rust version is 1.94, set by a dated decision in
   [DESIGN.md section 13](docs/DESIGN.md#13-decisions-and-open-questions); `cargo x msrv` checks it, and raising it is a
   decision of the same kind.
10. A new dependency needs a reason in its commit message, a license
    `cargo deny` accepts, and an exact version if it is pre-1.0. Pre-1.0
    dependencies stay behind an internal module, so an upgrade touches one
    place.
11. Reading a model never executes code. Model text and every other input
    that arrives through the command line or a protocol is data.

## Trust

A checker with a bug says "no holes" when there are some. These laws exist so
that cannot happen quietly.

12. The referee is independent. The evaluator lives in `elinvar-logic`, which
    cannot depend on the translation, the circuit, or the solver, and it
    computes each definition in LOGIC.md directly. It stays small and
    obviously correct: no caching, no shortcut, no optimization without a
    dated decision.
13. Every instance is refereed before it leaves the library (R15): from
    `run`, `check`, the next instance, and shrinking. An instance the
    evaluator rejects is a bug in Elinvar, and the one place a panic is
    right; the message asks for a report and names the check.
14. A verdict never claims more than it knows. "Holds" always carries the
    scope it holds for. A solve that ran out of budget is `unknown`, never
    "holds". A check whose rules allow no case at all says so
    ([DESIGN.md section 7.6](docs/DESIGN.md#76-verdicts-and-budgets)).
15. A change to translation, skolemization, symmetry breaking, clause
    generation, or the time translation runs `cargo x corpus` and reports,
    per command, any verdict or count that changed. The corpus, the planted
    holes, and the brute-force comparison are never weakened to make a
    change pass.

## Determinism

16. The same model and scope give the same verdict and the same instance on
    every run and every machine (R14). Nothing on a result path depends on
    hash order: iterate sorted collections (`BTreeMap`, sorted `Vec`), not
    `HashMap`. Nothing depends on thread count or scheduling. No random draw,
    except from a seeded generator the spec names. The numbering of solver
    variables and the order of clauses are specified, not incidental
    ([DESIGN.md section 7.8](docs/DESIGN.md#78-determinism)).
17. Time is read only for budgets and status messages. A time budget can turn
    an answer into `unknown`; it can never change which instance is returned.

## Agents first

Agents are Elinvar's first users ([DESIGN.md section 9.1](docs/DESIGN.md#91-what-agents-need)).

18. Whatever a person can do, an agent can do from the help, the schemas, and
    the error codes, without reading the source. Nothing is possible only
    interactively.
19. Results are data first. Every verdict, instance, trace, and error has a
    serialized form with a schema and a version, and text is rendered from
    that data, never the other way round.
20. Nothing fails silently. Every input that is dropped, clamped, replaced,
    or ignored gets an error or a warning code.
21. No panic on user input. Errors carry a stable code, the place in the
    model, the numbers involved, and the fix. Each new code is documented,
    tested, and explained by `elinvar explain`. Outside tests, `unwrap` and
    `expect` guard only local invariants, and the `expect` message states the
    invariant.
22. Nothing hangs. Every solve takes a budget and ends with a verdict.
23. The library never prints, reads stdin, installs signal handlers, or
    spawns processes.

## Code

24. Change only what the task needs, in the style of the surrounding code.
    Mention unrelated problems instead of fixing them in the same change.
25. No speculative abstraction. A public trait needs two real implementations
    (rule of two); until then it is a module boundary. The solver trait is
    the one exception, because R9 asks for it. No option that nothing needs
    yet.
26. Public API changes pass the checklist in [DESIGN.md section 9.2](docs/DESIGN.md#92-the-rust-library): no
    third-party types in stable signatures, `#[non_exhaustive]` on growing
    types, building a model never fails (errors are collected with their
    places), `Display`, `serde`, and `Clone + Send + Sync` on results,
    `#[must_use]`, and a compiled example.
27. Comments explain why. Code implementing a subtle spec rule cites it:
    `// LOGIC.md 3: override keeps the tuples whose first atom b lacks.` No em
    or en dashes in comments, strings, or documents.

## Tests

28. A bug fix starts with a failing test. A wrong "no counterexample" becomes
    a planted-hole model ([CORPUS.md section 5](docs/CORPUS.md#5-planted-holes)). A behavior change starts
    with the spec change and its tests.
29. Tests cite the section they check. Spec tests use hand-worked values, and
    the worked examples in [LOGIC.md section 9](docs/LOGIC.md#9-worked-examples) are tests. A corpus model
    cites its `.als` file at the pinned commit.
30. Never weaken, skip, or delete a test to get green. Expected corpus
    answers change only through `cargo x oracle`, and golden files only
    through `cargo x bless`, as part of an intended change, never to make a
    test pass.

## Operation

31. Every operation is a verb: `cargo x <verb>`. People, agents, and CI run
    the same verbs, and CI configuration calls nothing else, so a passing
    `cargo x verify` locally means CI passes on that platform. There are no
    shell scripts, Makefiles, or justfiles, and the documents never ask for a
    raw command sequence. A new operation is a new verb. Each verb prints the
    commands it runs, exits non-zero on failure, and ends with a one-line
    summary.

    | Verb | What it does | From phase |
    |---|---|---|
    | `cargo x fetch` | check out the pinned upstream sources into `target/upstream/`, for reading only (law 2) | 0 |
    | `cargo x fmt` | format the workspace | 0 |
    | `cargo x lint` | clippy on all targets, warnings as errors | 0 |
    | `cargo x test` | workspace tests | 0 |
    | `cargo x doc` | rustdoc with warnings as errors, private items included, and every anchor link in the Markdown documents | 0 |
    | `cargo x docs` | serve the mdbook in `docs/` (the guide in `docs/guide/` and the specifications), rebuilt on change; `--build` only builds it into `target/book/`. Needs `mdbook` installed; CI does not run it | 0 |
    | `cargo x verify` | everything CI runs: formatting check, `lint`, `test`, `doc`, `cargo deny`, and, through `test`, the corpus but its commands marked slow; from their phases, generated files up to date and the agent suite's tasks valid | 0 |
    | `cargo x corpus` | every corpus command and planted hole in a release build, slow ones included, compared with its expected answer, with each command's time ([CORPUS.md](docs/CORPUS.md)) | 2 |
    | `cargo x oracle` | run the pinned Alloy release, checked against its SHA-256, on every corpus model, one command at a time, and rewrite `corpus/expected.txt`; `--only FILE` runs one model and keeps the other rows. Needs Java: `$JAVA`, a JDK in `target/oracle/jdk`, or `java` on `PATH`; CI does not run it ([CORPUS.md section 4](docs/CORPUS.md#4-expected-answers)) | 2 |
    | `cargo x bench corpus` | run times of the corpus beside Alloy's, compared with the local baseline that `--save` stores (R29); `micro` runs microbenchmarks and `profile FILE` prints per-command phase timings | 2 |
    | `cargo x bless <format>` | rewrite one format's golden files after an intended change; `instances` is the first instances of DESIGN.md section 7.8, `results` the README example's result | 2 |
    | `cargo x generate` | regenerate generated files: the result's JSON Schema, the table of error codes in `docs/CODES.md`, embedded `SKILL.md`, and crate license copies; `--check` fails if they are out of date, as `verify` does | 4 |
    | `cargo x agents --agent CMD` | the agent suite ([DESIGN.md section 9.8](docs/DESIGN.md#98-measuring-it)); `--check` validates its tasks, as `verify` does | 5 |
    | `cargo x msrv` | the workspace's tests on the minimum supported Rust version, 1.94, in `target/msrv/`. Needs that toolchain (`rustup toolchain install 1.94.0`) | 5 |
    | `cargo x package` | check `--no-default-features`, `--all-features` clippy, and `cargo package --workspace --exclude xtask` | 5 |
    | `cargo x coverage` | workspace coverage reports via `cargo-llvm-cov` into `target/coverage/` (`--html` adds HTML) | 5 |
    | `cargo x crap` | Change Risk Anti-Patterns score per function from `target/coverage/lcov.info` (`--max N` enforces a threshold) | 5 |
    | `cargo x mutants` | mutation testing via `cargo-mutants` using `mutants.toml` into `target/mutants/` | 5 |
    | `cargo x kani` | optional bounded model checking with Kani over `#[cfg(kani)]` harnesses (requires `cargo-kani` on `PATH`) | 5 |
    | `cargo x verus` | optional formal verification with Verus over `proofs/` (requires `verus` on `PATH`) | 5 |
    | `cargo x dist` | build the release binary and package it with licenses, `SKILL.md`, archive, and SHA-256 checksum into `target/dist/`; `--tag vX.Y.Z` first fails unless the tag names the workspace version | 5 |

    `cargo x` is an alias in `.cargo/config.toml` for
    `run --quiet --package xtask --`. `xtask` is a workspace crate that is
    never published.
32. The `elinvar` command line follows the same rule: every command is a verb
    (`check`, `run`, `eval`, `explain`). Modes are flags on a verb
    (`serve --mcp`), and subjects are arguments (`explain schema:result`),
    never noun subcommands ([DESIGN.md section 9.3](docs/DESIGN.md#93-the-command-line)).
33. Commit directly to `main`; no feature branches. Each commit builds, passes
    `cargo x verify`, and does one thing. The message says what changed and
    why, not how it was produced, and carries no AI attribution: no
    `Co-Authored-By` lines for agents, no "Generated with".
34. Report what happened. Say which verbs ran and which did not, show failing
    output, and keep what was verified apart from what is assumed. "Done"
    means `cargo x verify` passed.
35. Work belongs to the current roadmap phase ([DESIGN.md section 11](docs/DESIGN.md#11-roadmap)).
    Phases 1 and 2 are the critical path, where trust is won or lost; front
    doors never delay them.
36. Ask before differing from Alloy in an answer, changing a default, adding
    a dependency, breaking a public signature, or settling an open question
    in [DESIGN.md section 13](docs/DESIGN.md#13-decisions-and-open-questions). Decisions are recorded there with their
    date. Otherwise decide, state the assumption, and proceed. Every date in
    the repository is a UTC date, written YYYY-MM-DD.
37. Reviews are claims, not instructions. Check each against the pinned
    source or the documents before applying it, and say which parts are wrong.

## Licensing

38. Elinvar is MIT OR Apache-2.0 ([DESIGN.md section 14](docs/DESIGN.md#14-naming-and-licensing)). Code written
    from the documents is Elinvar's own. A file whose code follows upstream
    source statement by statement, rather than the spec, is a derivative of
    MIT code, and MIT asks that its notice stay with it: the file starts
    with upstream's copyright and permission notice and a line that names
    the upstream file and the pinned commit and says it was changed, and it
    is listed in [NOTICES.md](NOTICES.md). When unsure, mark the file.
39. Anything copied into the repository, whether code, models, or text, comes
    under terms compatible with both MIT and Apache-2.0: public domain, CC0,
    MIT, Apache-2.0, BSD, or ISC, or CC BY with its attribution kept. GPL,
    LGPL, CC BY-SA, non-commercial terms, and unstated terms are not
    compatible. Every copied file has a `SOURCES.md` beside it that names its
    source, its commit, and its terms. A corpus model copied from Alloy's
    repository is such a file. When the terms are unclear, treat them as
    incompatible.
