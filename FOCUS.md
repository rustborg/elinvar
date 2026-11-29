# Focus

What Elinvar is working on now, and in what order. One page, kept current: it changes in
the same commit as any change of focus. The reasons and the full record are in
[DESIGN.md section 13](docs/DESIGN.md#13-decisions-and-open-questions); the plan by phase is in
[section 11](docs/DESIGN.md#11-roadmap).

Updated 2026-11-28.

## Now

Every phase of the roadmap is built. What remains is owed work, below, and the first
release: CI green on three platforms, then a minimum Rust version and crates published
(AGENTS.md law 9).

## Owed

- CI has never run: GitHub refuses the jobs for a billing reason. `cargo x verify` has
  passed on macOS only, so Linux, Windows, and the golden first instances on three
  platforms are unchecked.
- `util/ordering` is read, and `farmer`, `dijkstra`, `leader`, and `leader_events` run
  unmodified; the other models that open it use constructs not yet read
  ([CORPUS.md section 6](docs/CORPUS.md#6-the-first-ten)).
- 17 of the 86 corpus files are not read: integers and `#`, mostly ([CORPUS.md section 4](docs/CORPUS.md#4-expected-answers)). One readable command runs out
  of its comparison budget.
- The third command of `appendixE/p306-hotel` runs out of its 2,000,000-conflict comparison
  budget (Alloy: 14 s). It is not symmetry: a predicate of length 200 searches as one of 20 does.
  The buffer checks take about 7 s in a release build.

## Next, in order

1. CI green, then the owed items above in their order.

## Not now

- Integers, a visualizer, unbounded checking (REQUIREMENTS.md section 6).
- The ideas past Alloy in REQUIREMENTS.md section 8: a database schema as a model,
  explaining "no counterexample", checking as you type, comparing two designs.

## Done lately

- 2026-11-28: the first agent baseline, Claude Code, 4 of 4 tasks
  ([agents/baselines/claude-code.md](agents/baselines/claude-code.md)). The minimum supported Rust version is 1.94.
- 2026-11-28: model text reads fields typed by other fields, overloaded fields, arrow
  multiplicities on any arrow, and util/relation, util/graph, and util/boolean; 112
  commands agree with Alloy. A bit-sliced brute-force counter with SIMD (`macerator`)
  takes the solver's comparison with brute force to five atoms.
- 2026-11-28: `cargo x oracle` written and run: Alloy 6.2.0 answered 214 commands, and the
  77 that Elinvar reads all agree. It settled `dijkstra` (Alloy agrees with Elinvar; the
  file's `expect` line is wrong) and found three constraints the reader dropped, a wrong
  "holds" among them, now fixed. Declarations over sets and relations are read and
  skolemized.
- 2026-11-28: phase 5. `elinvar-als` reads the subset of Alloy 6 in LOGIC.md section 15;
  eight of Alloy's models and the three planted holes run unmodified and agree. The
  `elinvar` binary has `check`, `run`, `eval`, `explain`, and `serve --mcp`; `SKILL.md`
  guides agents; the agent suite has four tasks, validated by `verify`; `cargo x dist`
  packages a release.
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
