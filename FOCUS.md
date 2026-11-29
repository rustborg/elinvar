# Focus

What Elinvar is working on now, and in what order. One page, kept current: it changes in
the same commit as any change of focus. The reasons and the full record are in
[DESIGN.md section 13](docs/DESIGN.md#13-decisions-and-open-questions); the plan by phase is in
[section 11](docs/DESIGN.md#11-roadmap).

Updated 2026-11-28.

## Now

Phase 5, the agent door: `elinvar-als` reads a documented subset of Alloy 6, `elinvar-cli`
gives the `elinvar` binary with `check`, `run`, `eval`, and `explain`, `serve --mcp`,
`SKILL.md`, and the agent suite (R34, R35). LOGIC.md is extended first.

Carried over from phase 0: CI has not yet run `cargo x verify` on the three platforms.
`verify` has passed on macOS only (decided 2026-11-28 to go ahead meanwhile), and the first
green run on Linux and Windows is still owed.

Owed from phase 2: the first instances are golden files, but they are compared on three
platforms only once CI runs; `cargo x oracle` is not written (no Java); one corpus command
is slow ([CORPUS.md section 6](docs/CORPUS.md#6-the-first-ten)).

Owed from phase 3: the temporal models `leader` and `leader_events`, which open
`util/ordering`, are not translated.

## Next, in order

1. After phase 5: the owed items above, and stronger symmetry breaking for the slow corpus
   commands.

## Not now

- Integers, a visualizer, unbounded checking (REQUIREMENTS.md section 6).
- The ideas past Alloy in REQUIREMENTS.md section 8: a database schema as a model,
  explaining "no counterexample", checking as you type, comparing two designs.

## Done lately

- 2026-11-28: phase 4. Results as data with a JSON Schema and generated code table,
  stories, shrinking to fewer atoms and tuples, `assert_holds`, and a prelude. The README
  example is 32 lines of Rust, and its failure is the story of share, unfollow, note, with
  2 people and 1 item.
- 2026-11-28: phase 3. Changing relations, the ten temporal operators and the prime,
  traces as lassos, the evaluator on traces, finding the shortest trace, actions with
  frames, and labelled steps. The solver agrees with brute force on 300 random temporal
  problems; the README's sharing hole is found as a shortest trace and its fixed sibling
  holds; two of Alloy's temporal models agree with their reasoned answers.
- 2026-11-28: phase 2. `elinvar` finds instances: skolemization, the circuit, clauses,
  Elinvar's own CDCL solver, symmetry breaking, `run`, `check` with `holds` told from
  `vacuous`, budgets, the next instance, the referee, and the model builder. The solver
  agrees with brute force on 400 random problems; ten Alloy models agree with their
  expected answers; two planted holes are found and their fixed siblings hold.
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
