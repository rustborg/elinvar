# Focus

What Elinvar is working on now, and in what order. One page, kept current: it changes in
the same commit as any change of focus. The reasons and the full record are in
[DESIGN.md section 13](docs/DESIGN.md#13-decisions-and-open-questions); the plan by phase is in
[section 11](docs/DESIGN.md#11-roadmap).

Updated 2026-11-28.

## Now

Phase 2, finding: extend LOGIC.md first ([section 11](docs/LOGIC.md#11-not-yet-specified)), confirm the default solver
([DESIGN.md section 7.4](docs/DESIGN.md#74-the-solver)), settle how counts are compared when a command has
witnesses ([DESIGN.md section 13](docs/DESIGN.md#13-decisions-and-open-questions), item 9), choose the first ten corpus models
([CORPUS.md section 2](docs/CORPUS.md#2-inventory)).

Carried over from phase 0: CI has not yet run `cargo x verify` on the three platforms.
`verify` has passed on macOS only (decided 2026-11-28 to go ahead meanwhile), and the first
green run on Linux and Windows is still owed.

## Next, in order

1. Phase 3, time: changing relations, temporal formulas, traces, actions with frames.

## Not now

- Stories and shrinking (phase 4), the command line and Alloy text (phase 5).
- Integers, a visualizer, unbounded checking (REQUIREMENTS.md section 6).
- The ideas past Alloy in REQUIREMENTS.md section 8: a database schema as a model,
  explaining "no counterexample", checking as you type, comparing two designs.

## Done lately

- 2026-11-28: phase 1. `elinvar-logic` holds the universe, tuples, relations, bounds,
  instances, expressions and formulas with build-time errors, the evaluator, and
  brute-force counting. Every worked example of LOGIC.md section 9 and every known count of
  section 8 is a passing test.
- 2026-11-28: the first draft's proposals accepted ([DESIGN.md section 13](docs/DESIGN.md#13-decisions-and-open-questions)); LOGIC.md's
  phase 1 gaps closed after review, and its claims about upstream checked against the
  pinned sources.
- 2026-11-28: first draft of the design, the logic specification for phase 1, the corpus
  inventory, the laws, and the phase 0 `cargo x` verbs. Upstream pinned and read through
  `cargo x fetch`.
