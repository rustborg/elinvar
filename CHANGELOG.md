# Changelog

All notable changes to Elinvar are documented in this file.

## [0.1.0] - 2026-12-03

### Added

- **Relational core (`elinvar-logic`):** finite ordered universes, relations,
  bounds, relational expressions and formulas, temporal operators, bounded
  wrapping integers, an independent direct evaluator (the referee for every
  answer), and brute-force enumeration.
- **Engine (`elinvar-engine`):** skolemization, boolean circuit with structural
  sharing, symmetry breaking, in-tree deterministic pure-Rust CDCL solver
  behind a pluggable `Solver` trait with conflict and wall-clock time budgets
  (`BudgetExhausted` distinguishing time vs. conflict exhaustion), bounded
  lasso-trace unrolling for future and past temporal formulas, k-induction
  proofs for both state invariants and 1-step transition invariants
  (`by induction [k] [using Q]`, `Verdict::Proved`, `prove_by_induction`), sound cone-of-influence
  reduction (including constant-relation isolation, single-state unread-table and
  unread-column relaxation with CEGAR refinement and empty-scope chain propagation,
  diff-aware frame stripping, zero-SAT lower-bound and connected-component dropped
  witnesses, and COI inside k-induction, `explain_holds`, and `holds_warnings`), `run` and `check` with `holds` vs `vacuous` vs `unknown`,
  globally minimal budgeted unsatisfiable core extraction (`explain_holds`,
  down to individual step guards), deterministic counterexample shrinking with
  unused-signature fast-skip, 1-state tuple-shrink tightening, deadline enforcement, and witness reporting (`broken_witness`), plain-text and compact (`--brief`)
  stories, model-based test generation (`generate_tests` /
  `generate_tests_with` / `generate_tests_for_tables` with witness `args`,
  trigger-aware SQL rendering, table filtering, and `not_reached` distinguished
  from proved `dead_step` / `unreachable_guard`), parallel design and function diff
  (`diff_models`, `diff_functions`, with one-step transition reduction, syntactic
  arm implication, and iterative scope probing), Graphviz DOT, Mermaid, model-structure,
  and executable SQL replay rendering (`render_instance`, `render_trace`,
  `render_states`, `render_report`, `render_model`), structured versioned JSON
  results (`docs/schema/result-v1.json`), scope/step validation
  (`model.invalid_steps`, `model.scope_too_large`), and `assert_holds` for
  `cargo test`.
- **Alloy 6 text reader and SQL importer (`elinvar-als`):** iterative
  precedence-climbing parser with nesting depth limit and flat `and`/`or`
  chains, type checker for the documented subset of Alloy 6 (agreeing with
  Alloy 6.2.0 on all 224 corpus commands it answers, including `*r` restricted to
  `univ`, ordered `enum`s, and `always` temporal signature facts), Alloy
  sequences (`seq T`, `seq/Int`, `for N seq`, `util/sequniv`), `util/ordering`,
  `util/relation`, `util/graph`, `util/boolean`, `util/integer`, `util/history`,
  diagnostic warnings (`als.int_wrap`, `als.unframed_var`, `als.empty_by_type`,
  `model.trivial_holds`, `model.vacuous_premise`), and SQL DDL schema import
  (`import_sql`, `import_sql_with`, `import_sql_pair`, `changed_sql_tables`,
  `diff_sql_plan`) supporting 3-valued
  `CHECK` constraints (including `GLOB`, `length`, `length(trim(...))`, `lower`,
  `upper`, and `trim` text-shape checks via `eval_sql_text_check`), automatic
  schema integer bitwidth propagation (`SqlImport::bitwidth`), column `DEFAULT` literals, composite foreign keys,
  partial unique indexes, `CREATE TYPE ... AS ENUM`, `ALTER TABLE` migrations
  (`ADD COLUMN`, `ADD CONSTRAINT`, `RENAME`, `DROP`, `ALTER COLUMN`, `ONLY`),
  `DROP TRIGGER`/`INDEX`/`TABLE`, `pg_dump` DDL dialect (`::type` casts,
  `= ANY (ARRAY[...])`, `USING btree`, `SET`/`set_config`/`SEQUENCE`/`OWNER TO`
  ignored), `CREATE VIEW` and parameterized named `-- name:` / `-- query:`
  `SELECT` queries (`:param`, `$1`, `?1`, `?`) imported as Alloy `fun`s (`views`)
  with cross-table time/date comparisons and automatic expansion of view references
  (including `UNION` views and view-over-view chains) in `FROM`/`JOIN` across triggers,
  queries, other views, `--tables` slices, and `diff`, `--temporal` / `--from-empty` stateful
  tables with retired-row non-reuse (`T_retired`) and `CREATE TRIGGER`
  translation (including `AFTER` writing triggers, `JOIN`, subqueries, derived
  `FROM (SELECT ...)` tables, `ORDER BY ... LIMIT 1`, `min`/`max`,
  `coalesce`/`ifnull`, `CASE WHEN`, `strftime`/`date` with monotone `SqlDateFn`,
  looked-up date shifts, and plain `time_ord`/`date_ord` names, and `OR`-split guards), `--tables` / `--with-referencing` /
  `--only-ruled` slicing with dropped-rule reporting, string-shape sample
  synthesis, and `--strict` mode.
- **Command line and MCP server (`elinvar`):** single binary `elinvar` with
  directory migration reading (`import migrations/`, etc.), repeatable `--with FILE`
  sidecars (`.als` promises and `.sql` views/queries), `--timeout DUR` wall-clock
  limits alongside `--budget` plus a stderr progress heartbeat for long runs,
  `check` (`--explain`, `--induction`, `--climb`, `--summary`, `--brief`,
  `--from-any`, `--tables`, `expect`-aware exit codes), `run` (`--all` with canonical
  isomorphism deduplication, `--shrink`, `--brief`, `--from-any`, `--tables`), `tests`
  (`--sql`, `--tables`, `--with-referencing`, `--values`, `--allow-dead`,
  streaming output, FK-depth default `--steps`), `accepts` (trace JSON and SQL
  DML script verification with sorted ordered values, real calendar date shifts,
  `AFTER` triggers, FK validation, `DEFAULT`
  application, closed enum checks, `SET` arithmetic, `BEFORE UPDATE OF` no-op
  triggers, unread-rule warnings, `sql.script` errors, rollback on refusal, and
  line/guard pinpointing), `fuzz` (dependency-ordered, CHECK-aware seeded differential SQL testing via
  `--against CMD` against `sqlite3`, `psql`, or custom runners with greedy
  shrinking, `--require-coverage`, `explained_by_unread` accounting, per-table/per-rule coverage
  reporting, tight `--timeout` enforcement, and `sql.database` errors),
  `discover` (parallel COI-accelerated induction-only discovery of proved SQL schema invariants in plain
  English with `StartEmpty`-free supporting rules, composite partial-unique
  invariants, and `--show-rejected` counterexamples), `audit` (direct
  single-state SQL dump and promise verification with real calendar dates and
  without the SAT solver), `ci`
  (repository manifest runner under one shared timeout with Markdown, `--junit`,
  `--sarif`, and `--json`), `diff` (`--of FUN`, `--migration FILE`,
  `--ignore-unread`, `--from-any` default / `--from-empty`, SQL schema diff with
  triggers, views, aligned merged time orders, changed-rule reachability checks,
  automatic changed-table slicing, `--tables`, and unchanged skipped rule listing),
  `import` (including `--with FILE.als` sidecars), `render` (`--dot`, `--mermaid`, `--sql`, model diagrams), `eval`
  (including integer expressions on integer-free results), `explain` (error
  codes, versioned JSON Schemas `schema:result` / `schema:diff` /
  `schema:import` / `schema:render` / `schema:eval` / `schema:tests` /
  `schema:accepts` / `schema:fuzz` / `schema:discover` / `schema:ci` /
  `schema:audit` under `docs/schema/`, and embedded `skill`), stdin (`-`)
  support, `--json`, and stateless MCP server (`elinvar serve --mcp`, exposing
  `discover`, `audit`, and all schemas as MCP resources).
- `CITATION.cff`, so GitHub offers a citation for the repository.
- Coded refusals before a verb starts (`cli.usage`, `cli.input`) and
  `schema:usage`; `schema:results` for every shape `check` and `run` print.
- Warnings for what was not used or not settled: `audit.dropped_rows`,
  `audit.ignored_statement`, `audit.no_rows`, `als.default_command`,
  `cli.steps_ignored`, `cli.state_past_end`, and `model.premise_unknown`.
- `int2elem` and `elem2int` of `util/integer`.
- Alloy text: `;` (`F and after G`), macros (`let m[a] { ... }`), defined
  fields (`g = e`), `disj[a, b, ...]`, `sum disj`, hex and binary numbers,
  `private`, and string names of facts and assertions, each checked against
  Alloy 6.2.0 by a new language case in `corpus/language/`.
- The integer shifts `<<`, `>>`, and `>>>`, in the library (`IntOp`,
  `IntExpr::shift_left` and the others) and in Alloy text, with Alloy
  6.2.0's reading of the amount. `IntOp` is now `#[non_exhaustive]`.
- `open util/sequniv`, with or without `as`.
- `sig C in A + B`, a subset of a union of signatures.
- Overloaded predicates and functions (`pred A.p`, `pred B.p`), told apart
  by the types of the arguments, and `util/ternary` and `util/natural`.
- `open util/ordering[S]` where `S` extends or is `in` another signature.
- `util/time`, and a predicate or function passed to a macro by name.
- `run --explain`: the rules that, with the run's predicate, allow no
  instance.
- `String` and string literals, each command's `String` being the
  literals it reads, as in Alloy.
- `open util/ordering[C]` where `C` is a subset of a union of signatures,
  `sig C in A + B`.
- `util/sequence` and `util/seqrel`. The ordering a library module opens
  for itself no longer makes an unqualified `first` or `next` of the
  model's own ordering ambiguous.
- `docs/SQL.md`, the specification of SQL import and the verbs that use it.
- `cargo x oracle --only FILE`, and Alloy's reason when it gives no answer.
- SQL on the MCP tools `check`, `run`, `eval`, and `accepts` (`is_sql`,
  `promises`, `views`, `tables`).

### Changed

- The repository moved to `rustborg/elinvar`: the crates' `repository` and
  `homepage`, the install command, the book's links, and the `$id` of every
  result schema (`https://github.com/rustborg/elinvar/docs/schema/...`)
  name it.
- `elinvar` is the one crate to depend on and to install: the engine is now
  `elinvar-engine`, and `elinvar-cli` became `elinvar`, which re-exports the
  engine (`use elinvar::prelude::*` is unchanged), the Alloy reader as
  `elinvar::als`, and builds the `elinvar` binary, so the install command
  ends in `elinvar`.

### Fixed

- Slicing (cone of influence) took some frames for frames of a whole field:
  one over part of a field's domain, one row (`p.f' = p.f`), or one over a
  set that itself changes. Each could make a broken promise `holds`, and
  the last could make one `proved`. Four planted holes keep them found, and
  `--no-slicing` (MCP `no_slicing`) gives the reference answer
  (DESIGN.md section 7.9).
- `diff` missed the `one` sets a model declares through its bounds, and
  `diff --of` over two models that allow no case now says `vacuous`.
- A growing scope (`for 1..3 A`) was read as its first number; it is now
  `als.unsupported`.
- `cargo x oracle` stopped at the first command Alloy left unanswered, so
  five commands of `temporal/trash` were never compared; all 224 answered
  commands now agree.
- SQL tables and columns named like a variable the generated model binds
  (`r`, `x`, `a`, ...) were captured by it; they are renamed with `_sql`.
- A scope whose relations have more than 2^24 possible tuples exhausted
  memory before any budget applied; it is `model.scope_too_large`.
- The MCP server dropped batches and unknown arguments without a word, and
  gave the wrong JSON-RPC codes for malformed requests.
- SQL import: an `EXCLUDE` constraint was read as a column, `DROP VIEW` left
  the view, a trigger it could not read had the rest of its body read as
  statements, and `ON DELETE SET DEFAULT`, a `DEFAULT` that is not a
  literal, and unknown column clauses were dropped in silence; each is now
  read or listed as skipped (docs/SQL.md).
- `audit` reported the model's own errors as `audit.parse`, `discover`
  counted a candidate the solver could not judge as rejected, and whether a
  SQL import was temporal was decided by substrings (a table named
  `trigger_log`, a field `afterwards`).
- A `CASCADE` delete reached only the rows that refer to the deleted row
  directly, so `accepts` refused a three-table cascade SQLite performs; it
  now reaches every depth. A trigger static import skipped stayed skipped
  after `DROP TRIGGER` removed it.
- `fuzz --timeout` let the clock decide which rows and aimed scripts were
  planned and how far a disagreement was shrunk, and reported an empty
  script when shrinking failed. Time now only stops the work: planning is
  whole or the run is `unknown`, and a disagreement is shrunk fully or
  reported unshrunk with `shrunk: false` and the reason.
- Shrinking stopped when the command's time limit ran out, so a slower
  machine could return a less shrunk instance. It is bounded by its own
  conflict budget only, as LOGIC.md 14.3 says.
- A place in a migrations directory named the directory and a line of the
  joined text; it names the migration file and its own line.
- An ordering on a signature `in` another always made the signature's size
  exact, where Alloy does so only when the parent's atoms are
  interchangeable: beside a `one` extension of the parent, a `run` found no
  instance that Alloy finds, and a `check` could say `holds` where Alloy
  finds a counterexample. Of two orderings over the same atoms, the one
  Alloy settles first is now the one made exact.
- A generated model's comment on a rule it does not read, and the reason in
  it, gave a line of a migrations directory's joined text; they now name
  the migration file and its own line, as `-- not read: FILE:LINE: SQL --
  reason`.
- A signature that extends a subset signature was read; Alloy refuses it,
  and so does Elinvar now (`als.syntax`).
