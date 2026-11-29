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
  behind a pluggable `Solver` trait, bounded lasso-trace unrolling for future
  and past temporal formulas, `run` and `check` with `holds` vs `vacuous` vs
  `unknown`, minimal unsatisfiable core extraction (`explain_holds`),
  deterministic counterexample shrinking, plain-text stories, design diff
  (`diff_models`), Graphviz DOT and Mermaid rendering (`render_instance`,
  `render_trace`, `render_states`, `render_report`), structured versioned JSON
  results (`docs/schema/result-v1.json`), and `assert_holds` for `cargo test`.
- **Alloy 6 text reader and SQL importer (`elinvar-als`):** parser and type
  checker for the documented subset of Alloy 6 (agreeing with Alloy 6.2.0 on
  all 212 bounded corpus commands), Alloy sequences (`seq T`, `seq/Int`,
  `util/sequniv`), `util/ordering`, `util/relation`, `util/graph`,
  `util/boolean`, `util/integer`, and SQL DDL schema import (`import_sql`).
- **Command line and MCP server (`elinvar-cli`):** single binary `elinvar` with
  `check`, `run`, `diff`, `import`, `render`, `eval`, `explain` (error codes,
  `schema:result`, and embedded `skill`), stdin (`-`) support, `--json`, and
  stateless MCP server (`elinvar serve --mcp`).
