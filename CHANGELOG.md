# Changelog

All notable changes to Elinvar are documented in this file.

## [0.1.0] - Unreleased

### Added

- **Relational core (`elinvar-logic`):** finite ordered universes, relations,
  bounds, relational expressions and formulas, temporal operators, bounded
  wrapping integers, an independent direct evaluator (the referee for every
  answer), and brute-force enumeration.
- **Engine (`elinvar`):** skolemization, boolean circuit with structural
  sharing, symmetry breaking, in-tree deterministic pure-Rust CDCL solver
  behind a pluggable `Solver` trait with conflict and wall-clock time budgets
  (`BudgetExhausted` distinguishing time vs. conflict exhaustion), bounded
  lasso-trace unrolling for future and past temporal formulas, k-induction
  proofs for both state invariants and 1-step transition invariants
  (`by induction [k] [using Q]`, `Verdict::Proved`), sound cone-of-influence
  reduction (including constant-relation isolation and diff-aware frame
  stripping), `run` and `check` with `holds` vs `vacuous` vs `unknown`,
  globally minimal budgeted unsatisfiable core extraction (`explain_holds`,
  down to individual step guards), deterministic counterexample shrinking with
  witness reporting (`broken_witness`), plain-text and compact (`--brief`)
  stories, model-based test generation (`generate_tests` /
  `generate_tests_with` / `generate_tests_for_tables` with witness `args`,
  trigger-aware SQL rendering, table filtering, and `not_reached` distinguished
  from proved `dead_step` / `unreachable_guard`), design and function diff
  (`diff_models`, `diff_functions`), Graphviz DOT, Mermaid, model-structure,
  and executable SQL replay rendering (`render_instance`, `render_trace`,
  `render_states`, `render_report`, `render_model`), structured versioned JSON
  results (`docs/schema/result-v1.json`), scope/step validation
  (`model.invalid_steps`, `model.scope_too_large`), and `assert_holds` for
  `cargo test`.
- **Alloy 6 text reader and SQL importer (`elinvar-als`):** iterative
  precedence-climbing parser with nesting depth limit and flat `and`/`or`
  chains, type checker for the documented subset of Alloy 6 (agreeing with
  Alloy 6.2.0 on all 212 bounded corpus commands, including `*r` restricted to
  `univ`, ordered `enum`s, and `always` temporal signature facts), Alloy
  sequences (`seq T`, `seq/Int`, `for N seq`, `util/sequniv`), `util/ordering`,
  `util/relation`, `util/graph`, `util/boolean`, `util/integer`, `util/history`,
  diagnostic warnings (`als.int_wrap`, `als.unframed_var`, `als.empty_by_type`,
  `model.trivial_holds`, `model.vacuous_premise`), and SQL DDL schema import
  (`import_sql`, `import_sql_with`, `changed_sql_tables`) supporting 3-valued
  `CHECK` constraints, column `DEFAULT` literals, composite foreign keys,
  partial unique indexes, `CREATE VIEW` and named `-- name:` / `-- query:`
  `SELECT` queries imported as Alloy `fun`s (`views`), `--temporal` /
  `--from-empty` stateful tables and `CREATE TRIGGER` translation (including
  `AFTER` writing triggers, `JOIN`, subqueries, derived `FROM (SELECT ...)`
  tables, `ORDER BY ... LIMIT 1`, `min`/`max`, `coalesce`/`ifnull`,
  `CASE WHEN`, and `OR`-split guards), `--tables` / `--with-referencing` /
  `--only-ruled` slicing with dropped-rule reporting, string-shape sample
  synthesis, and `--strict` mode.
- **Command line and MCP server (`elinvar-cli`):** single binary `elinvar` with
  repeatable `--with FILE` sidecars (`.als` promises and `.sql` views/queries),
  `--timeout DUR` wall-clock limits alongside `--budget` plus a stderr progress
  heartbeat for long runs, `check` (`--explain`, `--induction`, `--climb`,
  `--summary`, `--brief`, `--tables`, `expect`-aware exit codes), `run` (`--all`
  with canonical isomorphism deduplication, `--shrink`, `--brief`, `--tables`),
  `tests` (`--sql`, `--tables`, `--with-referencing`, `--values`,
  `--allow-dead`, streaming output, FK-depth default `--steps`), `accepts`
  (trace JSON and SQL DML script verification with `AFTER` triggers, FK
  validation, `DEFAULT` application, closed enum checks, `SET` arithmetic,
  `BEFORE UPDATE OF` no-op triggers, unread-rule warnings, `sql.script` errors,
  rollback on refusal, and line/guard pinpointing), `fuzz` (seeded differential
  SQL testing via `--against CMD` against `sqlite3`, `psql`, or custom runners
  with greedy shrinking and `sql.database` errors), `discover` (k-induction
  discovery of proved SQL schema invariants in plain English with supporting
  rules), `diff` (`--of FUN`, SQL schema diff with triggers and views, automatic
  changed-table slicing, `--tables`, and unchanged skipped rule listing),
  `import`, `render` (`--dot`, `--mermaid`, `--sql`, model diagrams), `eval`
  (including integer expressions on integer-free results), `explain` (error
  codes, versioned JSON Schemas `schema:result` / `schema:diff` /
  `schema:import` / `schema:render` / `schema:eval` / `schema:tests` /
  `schema:accepts` / `schema:fuzz` / `schema:discover` under `docs/schema/`,
  and embedded `skill`), stdin (`-`) support, `--json`, and stateless MCP server
  (`elinvar serve --mcp`, exposing `discover` and all schemas as MCP resources).
