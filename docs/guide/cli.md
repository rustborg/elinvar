# Command-line reference

Every Elinvar command is a verb (`elinvar <verb> ...`). Pass `--json` to any verb for
machine-readable JSON output, or `--help` for full flag details.

## Verbs at a glance

| Command | What it does |
|---|---|
| `elinvar check FILE [NAME]` | Check every assertion in `FILE`, or only the named command |
| `elinvar run FILE [NAME]` | Find a valid example instance for a `run` command |
| `elinvar tests FILE` | Generate step reachability and per-guard refusal tests |
| `elinvar accepts FILE TRACE` | Check whether a model allows a trace JSON or SQL DML script |
| `elinvar fuzz FILE --against CMD` | Run dependency-ordered seeded SQL scripts on both a real database and the model (`--require-coverage`) |
| `elinvar discover FILE` | Discover and prove common invariants of a SQL schema by induction |
| `elinvar audit FILE --data DUMP` | Check table rules and single-state promises directly on a SQL dump (no solver) |
| `elinvar ci [MANIFEST]` | Run a repository manifest under one timeout (Markdown, JUnit, SARIF, JSON) |
| `elinvar diff OLD NEW` | Compare two models or schemas (also `diff BASE --migration MIG.sql`, `--of FUN`, `--ignore-unread`) |
| `elinvar import FILE\|DIR` | Convert SQL DDL (or a `migrations/` directory) into an Alloy 6 model |
| `elinvar render RESULT` | Render a JSON result's instance or trace as Graphviz `dot` or Mermaid |
| `elinvar eval FILE RESULT EXPR` | Evaluate an expression or formula on a saved result without re-solving |
| `elinvar explain [SUBJECT]` | Explain an error code, print a JSON Schema (`schema[:NAME]`), print `skill`, or list all codes |
| `elinvar serve --mcp` | Run the Model Context Protocol (MCP) server over stdio |
| `elinvar --version` | Print the binary version (also `-V`) |

## Reading from stdin (`-`)

Pass `-` for any single input file argument to pipe input without creating temporary files:

```sh
# Check a model inline
cat model.als | elinvar check - --json

# Check and immediately render as Mermaid
elinvar check model.als --json | elinvar render - --mermaid

# Import SQL DDL from stdin
pg_dump --schema-only mydb | elinvar import - > schema.als
```

Two-file commands (`diff`, `eval`) accept `-` for one of the two inputs, not both.

## Common flags

| Flag | Applies to | Meaning |
|---|---|---|
| `--json` | all verbs and `--version` | Output structured JSON (including CLI usage and file errors) |
| `--explain` | `check` | Extract minimal unsatisfiable core of rules on `holds` or `vacuous` |
| `--scope N` | `check`, `run`, `diff` | Override the default atom limit per top-level signature |
| `--steps N` | `check`, `run`, `diff` | Override the maximum trace length in states |
| `--from-any` / `--from-empty` | `check`, `run`, `diff`, `import` | For `.sql` schemas, start from any allowed state (`diff` and `import` default) or empty tables (`check` and `run` default) |
| `--budget N` | `check`, `run`, `diff` | Maximum solver conflicts per solve (default `10000000`) |
| `--no-slicing` | `check`, `diff` | Solve every check whole instead of slicing away what the assertion cannot see first: slower, and the reference answer |
| `--dot` / `--mermaid` / `--format FMT` | `render` | Output format: `dot` (default) or `mermaid` |
| `--state K` | `eval`, `render` | Pick one state `K` (0-indexed) of a trace |

## Exit codes

| Exit code | Meaning |
|---|---|
| `0` | Every promise holds (`check`), instance found (`run`), models are `equivalent` (`diff`), or utility command succeeded |
| `1` | Counterexample found (`check`), no instance (`run`), or models differ (`diff`: `tightened`, `loosened`, `diverged`) |
| `2` | Verdict is `vacuous` (contradictory rules, also `diff --of`) or `unknown` (solver budget reached) |
| `3` | Model error (syntax, unknown name, arity mismatch), bad flag (`cli.usage`), or unreadable input (`cli.input`); with `--json`, a refusal before the verb starts has `code`, `error`, and `help` (`schema:usage`) |

## Names in imported SQL models

A table or column whose name is an Alloy keyword (`marks`, `set`, `sig`, ...) or one of
the names the generated model binds itself (`a`, `b`, `d`, `r`, `w`, `x`, and `q`, `v`,
or `p` followed by digits) is renamed with `_sql` in the model: a column `x` is the
field `x_sql`, and a table `r` the signature `r_sql`. Promises written in Alloy use the renamed name; SQL scripts given to
`accepts`, `fuzz`, and `audit` keep the SQL name, and SQL rendered by `render --sql` and
`tests --sql` uses it too.

## Row identity in SQL temporal models

When importing a SQL schema with `--temporal`, each table `T` has a pool `T_row`, a
changing active set `T`, and a retired set `T_retired`. Deleting a row moves its atom
into `T_retired`, and `insert_T` never reuses a retired atom (just as an autoincrement
rowid is not given out again). Promises quantified over `T_row` (such as "a closed row
never reopens") therefore distinguish a deleted row from a later inserted row. If a
promise is instead about a logical entity identified by a business key column (for
example, `id` or `email`), quantify over that key column across rows rather than over
the row atom alone.

## Self-discovery commands

You never need to look up error codes or JSON formats in the source code:

```sh
elinvar explain                   # list every error code
elinvar explain arity.mismatch    # when a code triggers and how to fix it
elinvar explain schema            # list every verb's JSON Schema
elinvar explain schema:result     # print the JSON Schema (v1) for one check/run result
elinvar explain schema:results    # every shape check/run print: one, several, --summary, run --all
elinvar explain schema:diff       # also: schema:import, schema:render, schema:eval, schema:tests, schema:accepts, schema:fuzz, schema:discover, schema:ci, schema:audit, schema:usage
elinvar explain skill             # print the embedded agent skill guide
```
