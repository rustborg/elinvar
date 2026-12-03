# Requirements

Status: phases 1 to 5 and bounded integers are built, 2026-11-29. Decisions
are recorded in [docs/DESIGN.md section 13](docs/DESIGN.md#13-decisions-and-open-questions).

Facts about Alloy here come from its documentation and from memory. Check each against the
source before relying on it.

## 1. Goal

Elinvar is inspired by Alloy and extends it. It is not a line-by-line port: the relational
core follows Alloy's and Kodkod's design closely enough that answers can be compared with
Alloy's, and everything around the core is free to differ (decided 2026-11-28).

A Rust library that answers one question about a design: **can this promise break, and if
so, how?** It answers by searching every case up to a chosen size.

Success looks like this: a model of about fifty lines, a check that runs in `cargo test` in
seconds, and a failing check that prints the shortest story of how the promise broke.

## 2. Who uses it

A coding agent first (decided 2026-11-28), and a developer through the same doors: someone
designing a data model, a permission system or a protocol, who wants the holes found before
the code exists and again each time the design changes.

## 3. How Alloy is built, and what Elinvar takes from it

| part of Alloy | what it does | in Elinvar |
|---|---|---|
| the language (`.als` files) | signatures, fields, facts, predicates, assertions, `run` and `check` | models are written in Rust or in a documented subset of Alloy 6 (`elinvar-als`) |
| Kodkod | relational logic with bounds, translated to a boolean circuit, then to clauses for a SAT solver | phases 1 and 2: the core, rebuilt in Rust after its design |
| symmetry breaking | skips cases that differ only by renaming atoms | phase 2 |
| SAT solvers (SAT4J, MiniSat, Glucose) | solve the clauses | Elinvar's own pure-Rust CDCL solver behind a pluggable `Solver` trait |
| time, from Alloy 6 (Pardinus) | changing relations, `always`, `eventually`, steps | phase 3 |
| the visualizer | draws an instance | text stories, plus Graphviz `dot` and Mermaid (`elinvar render`) |
| the unbounded backend (nuXmv) | proves a temporal property with no step limit | out of scope |

## 4. Requirements

### Relational core (phase 1)

- **R1. Universe and atoms.** A finite, ordered set of named atoms.
- **R2. Relations.** A relation has a name and an arity of one or more. A set is a relation
  of arity one.
- **R3. Bounds.** Each relation has a lower bound (tuples it must hold) and an upper bound
  (tuples it may hold). An exact bound fixes it.
- **R4. Expressions.** Union, intersection, difference, join, product, transpose, transitive
  closure, reflexive transitive closure, override, domain and range restriction,
  comprehension, if-then-else, and the constants none, univ and iden.
- **R5. Formulas.** Subset and equality; `some`, `no`, `one`, `lone` on an expression; and,
  or, not, implies, iff; the quantifiers all, some, no, one and lone over bound variables.
- **R6. Type errors are caught early.** An arity mismatch is reported when the model is
  built, with the place it happened. Where Rust's types can catch it at compile time, they
  do.
- **R7. An evaluator.** Given an instance, evaluate any expression or formula directly, with
  no solver. It is small, obviously correct, and the referee for everything else (R15).

### Finding (phase 2)

- **R8. Translation.** Formulas and bounds become a boolean circuit with shared
  subterms, then clauses in conjunctive normal form.
- **R9. The solver sits behind a trait.** The default is pure Rust, so the crate builds with
  `cargo` alone. A faster solver can be plugged in.
- **R10. Run and check.** `run` finds an instance of a formula. `check` looks for an
  instance of the negation of an assertion: a counterexample. Each returns an instance or
  "none up to this size".
- **R11. Scopes.** A size limit per set, as in Alloy's `for 3 but 2 Item`.
- **R12. Symmetry breaking.** On by default; can be switched off (R16 needs that).
- **R13. More instances.** Ask for the next different instance, as Alloy's "Next" does.
- **R14. Determinism.** The same model and scope give the same answer and the same instance
  on every run and machine.

### Trust (every phase)

A checker with a bug says "no holes" when there are some. So:

- **R15. Every instance is refereed.** Before an instance is returned, the evaluator (R7)
  confirms it satisfies the formula. A failure is a bug in Elinvar and panics.
- **R16. Agreement with Alloy, where the two overlap.** A corpus of models exists twice: as
  `.als` and as Rust. An extension Alloy does not have is tested by R15, R17 and R18 alone.
  For each command the verdict matches Alloy 6 (instance found, or none), and with symmetry
  breaking off the number of instances matches. Alloy's own example models are the first
  corpus. Java and Alloy are needed only to regenerate the expected answers, never to build
  or test.
- **R17. Known holes are found.** Models with a planted hole, such as the sharing example
  in the README. If Elinvar reports no counterexample, Elinvar is wrong.
- **R18. Small cases by brute force.** For tiny universes, enumerate every instance without
  a solver and compare with the solver's answer.

### Time (phase 3)

- **R19. Changing relations.** A relation is fixed or may change from step to step.
- **R20. Temporal formulas.** always, eventually, after, until, releases; the past
  operators before, historically, once, since, triggered; and the primed form for "in the
  next state".
- **R21. Traces.** A counterexample is a finite list of states that loops back, with a
  limit on steps (`for 3 but 6 steps`).
- **R22. Actions with frames.** A helper for writing a step as "this changes, everything
  else stays", since forgetting what stays is the most common modelling mistake.

### Using it (phase 4)

- **R23. Models read well in Rust.** A builder first; a macro or derive if the builder is
  noisy. A model of the README's example fits on one screen.
- **R24. Readable counterexamples.** Plain text: the atoms, each relation's tuples, and for
  a trace what changed at each step.
- **R25. Smallest counterexample.** Shrink a counterexample to fewer atoms and fewer steps
  before showing it. Alloy shows the first one found.
- **R26. In `cargo test`.** One call asserts a check holds; on failure the counterexample
  is the test's message.

### Engineering

- **R27.** Rust, edition 2024, stable toolchain. No `unsafe` in the core.
- **R28.** No Java, Python or C toolchain needed to build or test.
- **R29.** Speed is not a first goal. The corpus's run times are recorded beside Alloy's,
  and a slowdown between commits is visible.

### Agents first (every phase)

Added 2026-11-28.

- **R30. Agents are the first users.** Whatever a person can do with Elinvar, an agent can
  do from the help, the schemas and the error codes, without reading the source.
- **R31. Results are data.** Every verdict, instance, trace and error has a JSON form with
  a schema and a version. Text is made from the data.
- **R32. No silent success, and no hang.** Every check has a budget and ends with a
  verdict: holds up to this size, a counterexample, rules that allow no case at all, or
  unknown.
- **R33. Errors say where, and how to fix it,** under a stable code.
- **R34. A command line and a model as text.** One binary, one call per check
  (`elinvar check model.als --json`), and an MCP server over the same commands.
- **R35. Measured.** A suite of tasks in which an agent must find a planted hole from a
  description in prose. A baseline is recorded for each agent.

## 5. Phases

| phase | builds | done when |
|---|---|---|
| 1 | relational core and evaluator (R1 to R7) | every operator matches a hand-worked answer, and the evaluator agrees with brute force on tiny universes |
| 2 | translation, solver, run and check (R8 to R18) | the first ten corpus models agree with Alloy, and each planted hole in a static model is found |
| 3 | time (R19 to R22) | the sharing example's hole is found as a three-step trace, and the temporal corpus agrees with Alloy 6 |
| 4 | the Rust front and output (R23 to R26), results as data (R30 to R33) | the README example is under fifty lines and its failure reads as a short story |
| 5 | the agent door: reading `.als` files, the command line, MCP (R34, R35) | Alloy's example models run unmodified, and an agent suite baseline is recorded |

## 6. Out of scope for now

- The visualizer and themes.
- Unbounded checking of temporal properties.
- Higher-order quantification beyond what skolemization removes.
- A language server or editor support.

## 7. Open decisions

Decisions and their reasons are recorded in
[docs/DESIGN.md section 13](docs/DESIGN.md#13-decisions-and-open-questions). All six initial
decisions below are now settled.

1. **Licence.** Decided 2026-11-28: MIT OR Apache-2.0. Alloy's repository says its code is
   under the MIT licence for now, and Kodkod and Pardinus are MIT. Code that follows their
   source keeps their copyright notices.
2. **How close to Kodkod.** Decided 2026-11-28: a fresh design in Rust, inspired by Alloy
   and Kodkod and tested against Alloy, not a class-by-class translation. Open within
   that: how much of Kodkod's source is read. Code that follows it keeps its notices
   (open 1).
3. **The default solver.** Decided 2026-11-28: Elinvar's own pure-Rust CDCL solver
   (`sat::Cdcl`), behind the pluggable `Solver` trait, rather than an external pre-1.0
   crate.
4. **Whether to read `.als` at all** (phase 5). Decided 2026-11-28: yes, a documented
   subset of Alloy 6, as the text form of a model. It makes Alloy's whole example and test
   suite usable as the corpus with no hand translation, at the cost of a parser and a type
   checker.
5. **Time: which translation.** Settled 2026-11-28 (and refined 2026-11-29): bounded
   unrolling in the circuit with variable loop targets, extended to past operators by
   unrolling `(past_depth + 1) * L` positions so a single solve covers every loop target.
6. **One crate or several.** Decided 2026-11-28: `elinvar-logic` and `elinvar`, split so
   that the evaluator cannot depend on the solver, with `elinvar-als` and `elinvar-cli` in
   phase 5. On 2026-12-03 the engine became `elinvar-engine` and the command line the
   `elinvar` facade ([DESIGN.md section 13](docs/DESIGN.md#13-decisions-and-open-questions)).

## 8. Where Elinvar goes past Alloy

Already built: models in Rust (R23), the smallest counterexample (R25), checks inside
`cargo test` (R26), a helper for what a step leaves unchanged (R22), reading a SQL DDL
database schema (`elinvar import`), explaining `holds` and `vacuous` via minimal
unsatisfiable cores (`check --explain`), comparing two revisions of a design
(`elinvar diff`), and Graphviz `dot` / Mermaid rendering (`elinvar render`).

Kept for later:

- **Check as you type.** Incremental solving, so a changed rule re-checks in milliseconds.

## 9. References

- Alloy: <https://alloytools.org/> and its source,
  <https://github.com/AlloyTools/org.alloytools.alloy>
- Alloy 6 and time: <https://alloytools.org/alloy6.html>
- Practical Alloy, a free book for Alloy 6: <https://practicalalloy.github.io/>
- Kodkod: <https://github.com/emina/kodkod>, and Emina Torlak's thesis, "A Constraint
  Solver for Software Engineering: Finding Models and Cores of Large Relational
  Specifications" (MIT, 2009)
- Pardinus, the engine behind Alloy 6's time: <https://github.com/haslab/Pardinus>
- Daniel Jackson, "Software Abstractions: Logic, Language, and Analysis" (MIT Press)
