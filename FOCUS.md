# Focus

What Elinvar is working on now, and in what order. One page, kept current: it changes in
the same commit as any change of focus. The reasons and the full record are in
[DESIGN.md section 13](docs/DESIGN.md#13-decisions-and-open-questions); the plan by phase is in
[section 11](docs/DESIGN.md#11-roadmap).

Updated 2026-12-03.

## Now

Every phase of the roadmap is built, plus bounded integers and a pluggable `Solver`
API. CI is green on three platforms. What remains is a tagged release with binary
archives, MSRV 1.94 (AGENTS.md law 9). The crates are not published on crates.io
([DESIGN.md section 13](docs/DESIGN.md#13-decisions-and-open-questions)).

## Owed

- Nothing.

## Next, in order

1. The first release.

## Not now

- An interactive theme visualizer, unbounded checking (REQUIREMENTS.md section 6), and
  check-as-you-type incremental IDE support (REQUIREMENTS.md section 8).

## Done lately

- 2026-12-03: the repository moved to `rustborg/elinvar` and is public; the book is
  deployed at <https://rustborg.github.io/elinvar/>.

- 2026-12-03: CI green on Linux, macOS, and Windows, golden first instances included
  (run 47008296191). The Windows runner installs `sqlite3` for the fuzz tests, and the
  engine crate is optimized in dev builds so the tests' speed bounds hold on CI runners.

- 2026-12-01: closed all four Pass 17 items in `ISSUES.md` (`B62`, `B69`, `B73`, `W30`):
  - `B73`: filtered `*_ord_*` and `util/ordering` helper signatures (`time_ord_2`, etc.) from
    SQL replay in `render.rs`, and stripped full `{sig}_` enum prefixes before short prefixes
    so shared enums render `'assent'` instead of `'enum_assent'`.
  - `B69`: added periodic wall-clock deadline checks inside `Translator::formula` and
    `Search::new`, subtracted translation time from `solve_fixed_states` solver budgets, and
    handled expired deadlines cleanly across `discover`'s worker loops.
  - `W30`: skipped O(N^2)/O(N^3) structural Alloy facts in `audit` that `check_structural_rules`
    already verified in O(N) (and `SqlDateFn`/`SqlOrdFn` population when no active single-state
    fact or promise references them), dropping 1,800-row dumps from >30s to ~1s.
  - `B62`: fixed Alloy keyword `_sql` suffix matching and exact sig-header matching in
    `solve_row_templates`, raised static template budget, populated up to 3 diverse parent rows
    during `fuzz` setup, and prioritized templates introducing novel enum values.
- 2026-12-01: deep 4-subsystem audit fixes across engine, SQL import/diff, SQL runtime/fuzz, and CLI:
  - Core engine (`elinvar`): fixed COI arm framing soundness (refuse dropping unframed non-stutter
    arms), restricted `unfold_membership` to singleton `One` variables and substituted dependent
    comprehension decls, enforced Law 13 `full_bounds.admits` checks in COI/relaxed witness
    extension, separated assertion premises from model init and added deadlocking-state checks in
    `try_inductive`, guarded `explain_core_budgeted` and `tests_gen` probe timeouts cleanly
    (Law 14), and fixed `render --format sql` helper filtering (`SqlOrdFn`), `--values` precedence
    over ordered-rank fallbacks, and non-`id` PK resolution.
  - SQL import and diff (`elinvar-als`): restricted view `LIMIT 1` to constant-literal projections,
    primed `AFTER` trigger `WHEN` subqueries to observe post-state, guarded `ScalarSubquery`
    `ORDER BY ... LIMIT 1` against `NULL`, scanned `ifnull` fallbacks in peer schema scanning,
    demoted one-sided `CHECK (col IN (...))` to open domains in `import_sql_with_peer` so `diff`
    never claims false `equivalent`, and fixed composite FK `ON DELETE SET NULL` and mixed
    `CASCADE` + `SET NULL` actions.
  - SQL runtime, `accepts`, `audit`, `dates`, `fuzz`, `discover` (`elinvar-cli`): passed
    `imp.bitwidth` in `accepts`, `audit`, and `fuzz`; rejected `INSERT OR IGNORE`/`OR REPLACE`
    explicitly; fixed `SqlIntRegion` + `BEFORE UPDATE` stutter bypass; upgraded `WHERE` parsing
    to support `!=`, `<>`, `<`, `<=`, `>`, `>=`, `IS NULL`, `IS NOT NULL`, and SQL 3VL; guarded
    empty ordered-sig tables in `audit`; raised date shift cap and handled `0` / negative shifts
    in `dates`; fixed temporal template synthesis in `fuzz`; and
    started `discover` deadline at function entry.
  - CLI, docs, and error codes (`elinvar-cli`, `xtask`, `SKILL.md`): fixed `eval` on SQL
    migration directories, rejected silent flag drops (`--with-referencing` without `--tables`,
    `import --from-empty`/`--from-any` without `--temporal`, `ci --junit`/`--sarif` with
    `--json`, `run --limit`/`--sql` without `--all`), registered `audit.parse` and `ci.manifest`
    in `CLI_CODES` and `docs/CODES.md`, dynamically listed schemas in `explain`, and synced
    `RENDER_HELP`, `EVAL_HELP`, `SERVE_HELP`, and `SKILL.md`.
- 2026-11-30: closed every fifteenth-pass item in `ISSUES.md` (`B62`, `B64`-`B72`):
  - `B64`: exported unconditional `BEFORE UPDATE` triggers alongside `BEFORE UPDATE OF`
    so `accepts` refuses no-op `UPDATE` statements just as SQLite does.
  - `B65`: normalized absent (`None`) and explicit `DmlVal::Null` cells when evaluating
    `NewNeqOld` in `trigger_when_holds` so `NEW.col IS NOT OLD.col` is false on `NULL -> NULL`.
  - `B66`: parsed SQLite hex `BLOB` literals (`x'...'` / `X'...'`) in both `accepts` and `audit`.
  - `B67`: bound empty tuple sets for `SqlOrdFn` shift relations in `populate_sql_ord_fn`
    when the table using the ordered domain has 0 rows in the dump.
  - `B68`: merged peer `CHECK (col IN (...))` enum values (sorted) in `import_sql_with_peer`
    so `diff` compares schemas cleanly when an enum `CHECK` gains or loses values.
  - `B69`: shared a single wall-clock deadline across every solver call inside `tests`
    (`generate_tests_for_tables`), `try_inductive`, `explain_core_budgeted`, and `discover`.
  - `B70`: decoded `_int_enum` atoms into concrete SQL integers and hex-encoded W26 shape
    samples on `_chk_` subset sigs so `render --format sql` emits replayable SQL.
  - `B71`: enabled `.sql` schemas, `--tables`, `--with-referencing`, and `--with` on `eval`.
  - `B72`: stepped multi-row `UPDATE` and `DELETE` row-by-row inside an atomic statement
    transaction in `accepts`.
  - `B62`: preserved ordered time/date column ranks (`TemplateCell::OrdRank`) in
    `solve_row_templates`, solved static `CHECK`-valid role templates first with a larger
    per-role budget, and fixed ordered-timestamp `NULL` fallbacks in `fuzz`.
- 2026-11-30: closed every fourteenth-pass item in `ISSUES.md` (`B62`, `W29`):
  - `W29`: added layered per-obligation relaxation in `try_check_single_state_relaxed`
    (Tier 1 bounds-only, Tier 2 structural typing/FK/PK facts only, Tier 3 per-obligation
    read-column closure, Tier 4 full relaxed facts), extended `decompose_check_obligations`
    for `Intersection`, `Difference`, and `(some d | A or B) implies Q`, and decomposed
    `holds_warnings` rule-free checks so view equivalence checks at scope 3 stay fast
    regardless of unrelated tables, columns, enums, or guards.
  - `B62`: diversified `solve_row_templates` across every enum value on a table's primary
    enum column (e.g. every `accounts.role`, preferring bootstrap NULL self-FK rows first
    with static fallback per role) and added `synthesize_aimed_scripts` using
    `generate_tests_for_tables` so `fuzz` plays solver-aimed allowed/refused seed scripts
    first and mutates around their live database states.
- 2026-11-30: closed every thirteenth-pass item in `ISSUES.md` (`B63`, `B62`):
  - `B63`: abstracted non-arithmetic integer columns compared against large constants
    (outside 6-bit `Int`, e.g. `keep_idle_days BETWEEN 90 AND 3650`) into finite
    ordered interval `enum`s (`SqlIntRegion`, exported on `SqlImport::int_regions`)
    so one large literal never forces 13-bit `Int` (8,192 atoms) or `universe.capacity`
    errors, while `accepts`, `fuzz`, and `audit` map concrete 64-bit integers to their
    exact interval atoms.
  - `B62`: fixed overloaded field matching in `solve_row_templates` (matching only
    the table's own `owner_sig.col` / `col` instead of `.ends_with(".col")`, which
    had turned `created_at` into `NULL` and caused 200 `field created_at` refusals),
    handled `SqlIntRegion` atoms in templates, never forced `NULL` on `NOT NULL`
    columns, and solved temporal 2-step `insert_T[r]` templates when a table has
    `BEFORE INSERT` triggers so synthesized rows satisfy both multi-column checks
    and insert guards.

- 2026-11-30: closed `B62` and `W27` (twelfth pass) in `ISSUES.md`:
  - `B62`: added solver-guided row template synthesis (`solve_row_templates`) in
    `elinvar fuzz`, using a tiny static 1-table slice per checked table (up to 6
    diverse templates including a NULL-self-FK bootstrap template) so tables with
    multi-column `CHECK` constraints accept rows reliably and fuzz reaches child
    tables and guards below them.
  - `W27`: added `decompose_check_obligations` in `try_check_single_state_relaxed`
    to split set equalities (`A = B`), `iff`, and `UNION`-arm implications over
    `Comprehension`s into Skolemizable per-arm obligations without building an
    `N^k` comprehension grid.

- 2026-11-30: closed `B61` in `ISSUES.md`:
  - `B61`: read constant integer offsets on ordered columns (`col + N` / `col - N`,
    including `CHECK (remove_after BETWEEN asked_at AND asked_at + 2419200)`) as
    monotone shift functions on `SqlOrdFn` (`fact SqlOrdFn_monotone`, with closed-form
    non-vacuity witness in `coi.rs`) and populated exact 64-bit integer shifts in
    `accepts`, `fuzz`, and `audit` (`populate_sql_ord_fn`).

- 2026-11-30: closed every eleventh-pass item in `ISSUES.md` (`B60`, `W27`):
  - `B60`: excluded W26 text-check subset signatures (`meta.text_checks` /
    `imp.text_checks`) from `singleton_rel_names` and `sig_children` in `accepts`,
    `fuzz`, and `audit` so ordered date columns with `GLOB`/`LIKE`/`substr` checks
    stay classified as ordered signatures instead of empty enum signatures.
  - `W27`: rendered `AlloyF::True` in SQL import as `no none` instead of `univ = univ`
    (which expanded to the union of every top-level signature in the schema and
    defeated cone-of-influence slicing), checked stutter-admitting transition
    disjunctions before `has_univ_or_iden` in `try_check_single_state_relaxed`, and
    unwrapped static-domain `all x: S | always P` assertions into `always (all x: S | P)`.

- 2026-11-30: closed every tenth-pass item in `ISSUES.md` (`B56`-`B59`, `W27`, `W28`):
  - `B56`: propagated the first arm's resolved column names (or explicit view column
    list) positionally to later `UNION` / `UNION ALL` arms in `view_branches` so bare
    later arms expand cleanly in triggers, queries, and outer views.
  - `B57`: unified connected text/enum columns joined by composite foreign keys or
    equality into one shared Alloy `enum` (union of declared `IN` lists, or shared
    open domain when mixed with open text) while keeping each column's own `CHECK`
    fact and per-column `enum_values` metadata.
  - `B58`: fixed inverted `IsNull` / `Is` polarity in `expr_to_trigger_when` so
    `AFTER` writing triggers with `WHEN NEW.col IS NOT NULL` (or `IS NOT OLD.col`)
    fire in `accepts` and `fuzz` on the exact same rows as SQLite and the Alloy model.
  - `B59`: allowed `INSERT INTO t VALUES (...)` without an explicit column list in
    `accepts` by falling back to `SqlImport::table_columns` declaration order.
  - `W27`: projected `holds_warnings` (`model.trivial_holds` to formula-only relations
    in 1 step; `model.vacuous_premise` via `try_check_coi`), prevented double-wrapped
    `always` in `split_and_forall`, handled conjunctions of `always` in
    `try_check_single_state_relaxed`, and added an empty-tables fast witness for
    static SQL schemas.
  - `W28`: read `LIKE`, `substr(...) BETWEEN ... AND ...` / comparisons as W26 text
    checks (with SQLite evaluation in `eval_sql_text_check` and sample synthesis for
    `LIKE`), and read `ifnull(col, lit)` / `coalesce(col, lit)` columns in
    `CREATE UNIQUE INDEX`.

- 2026-11-30: closed the follow-up items in `ISSUES.md` (`B55`, `W27`):
  - `B55`: expanded `CREATE VIEW` and named `SELECT` views referenced in `FROM` and
    `JOIN` clauses across triggers, parameterized named queries, and other views
    (including view-over-view chains, `SELECT *`, optional view column lists, and
    `UNION` views distributed over `EXISTS`, `IN`, and outer queries), unified derived
    column types and parameter inference through expanded views, avoided parameter-name
    shadowing of table columns, pulled view base tables into `--tables` slices, and
    flagged triggers referencing edited views in `diff`.
  - `W27`: added sound single-state unread-table and unread-column cone-of-influence
    relaxation (`try_check_single_state_relaxed`) for single-state and `always P`
    (non-temporal `P`) checks, distributing `always` and universal conjunctions,
    collapsing stutter-admitting transition arms to 1 state, propagating forced-empty
    foreign-key/domain chains, verifying non-vacuity via refereed component witnesses
    (including closed-form monotone defaults for `SqlDateFn`), extending counterexamples
    with 1-atom dropped-table capping and CEGAR refinement refereed against the full
    model (law 13), and tightening `shrink_tuples` on 1-state traces with `--timeout`
    enforcement.

- 2026-11-30: closed every ninth-pass item in `ISSUES.md` (`B52`-`B54`, `W25`, `W26`):
  - `B53`: propagated the integer bitwidth computed by `import` (`SqlImport::bitwidth`)
    through `ReadOptions::default_bitwidth` into `check`, `run`, `diff`, `diff --of`,
    `tests`, `discover`, and `ci` on `.sql` files so literals such as `age BETWEEN 13 AND 18`
    never silently wrap at 4 bits.
  - `B54`: kept `SqlDateFn` evaluation millisecond-fast on column date shifts by shifting
    only real date-string column values and skipping redundant re-evaluation of synthetic
    `SqlDateFn` monotonicity facts when constructed directly, and enforced `--timeout`
    between DB/model steps and during shrinking in `fuzz`.
  - `B52`: built `fuzz` scripts in foreign-key dependency order with CHECK-valid setup
    rows (integer bounds/lists, same-table column order and distinctness, non-cyclic
    trigger-read soft prerequisites, `ON DELETE CASCADE`/`SET NULL` tracking), biased
    post-setup mutations toward trigger columns and unfired rules, normalized check rule
    names in `rules_never_fired`, and added `fuzz --require-coverage` (exit `2` if any
    table gets 0 rows or any read rule never fires).
  - `W25`: sped up schema `diff` and `discover` on large schemas via exact one-step
    transition reduction and syntactic arm-implication folding in `diff`, iterative scope
    probing (`1 -> 2 -> scope`), parallel `OnlyInOld`/`OnlyInNew` solving, COI inside
    `try_inductive`, `explain_holds`, and `holds_warnings`, zero-SAT lower-bound and
    connected-component dropped-COI witnesses, unused-signature fast-skip in `shrink_with`,
    linear adjacent-step `SqlDateFn_monotone` over `Int`, and parallel candidate chains
    in `discover`.
  - `W26`: read simple text-shape `CHECK` constraints (`GLOB`, `NOT GLOB`, `length`,
    `length(trim(...))`, `lower`, `upper`, `trim`) as allowed-subset signatures in Alloy
    (`import`, `check`, `diff`) and evaluated them directly against concrete strings in
    `accepts`, `audit`, and `fuzz` (`eval_sql_text_check`), while preserving sample-string
    synthesis for `tests --sql`, `render --sql`, and `fuzz`.

- 2026-11-30: closed every eighth-pass item in `ISSUES.md` (`B47`-`B51`, `N30`,
  `N33`, `W22`-`W24`):
  - `B47`, `B48`: replaced fixed-scope bounds construction in `accepts`, `fuzz`,
    and `audit` with a tight direct universe preserving natural sorted order on
    ordered columns (`DmlVal` / `Ord`) and evaluating real Gregorian calendar
    dates, Unix-epoch conversions, and date shifts for `SqlDateFn`.
  - `N30`, `W24`: supported complex looked-up integer expressions (`ifnull`,
    `coalesce`, scalar subqueries, `CASE`, parameters) as `strftime` date shifts
    with full dependency traversal in `--tables` slicing, and named shared
    multi-column ordered groups `time_ord` / `date_ord` instead of whichever
    column happened to be first.
  - `B51`, `N33`: appended `.als` sidecars passed via `import --with FILE.als`
    (matching `check`), added `--from-any` and `--from-empty` on `check`, `run`,
    and `diff` (and MCP), and documented each verb's default start state.
  - `B49`, `B50`: removed 160-character truncation in SQL statement comparison so
    rewritten triggers are never dropped from `diff`'s auto-slice, defaulted SQL
    `diff` to `--from-any` (2 steps), printed searched step counts in temporal
    `diff` verdicts, verified reachability of every changed trigger step before
    returning `equivalent` (returning `unknown` with exit `2` and
    `unreached_rules` when unreached), and aligned both sides of SQL `diff` with
    the union of cross-column comparisons (`import_sql_pair`) so merged time
    orders share matching signatures.
  - `W22`: reported per-side allowed/refused statement counts, per-table inserted
    row counts, per-rule refusal counts, and `rules_never_fired` in `fuzz` text
    output and `docs/schema/fuzz-v1.json`.
  - `W23`: added `Command::prove_by_induction` so `discover` skips bounded trace
    fallback and counterexample shrinking unless `--show-rejected` is set, ran
    inductive steps before non-vacuity witness checks, and extracted unsat cores
    at scope `<= 2` with a `50_000` conflict cap.

- 2026-11-30: closed every remaining sixth- and seventh-pass item in `ISSUES.md`
  (`B41`-`B46`, `W21`, `N24`, `N28`-`N32`):
  - `B41`: matched database refusals against unread schema rules in `fuzz` (counted
    under `explained_by_unread` instead of stopping on unread rules, with synthesized
    sample strings for shape checks).
  - `B42`, `B43`, `W21`: extracted `discover` minimal unsat cores without `fact StartEmpty`,
    discovered composite `at_most_one_open` invariants from `CREATE UNIQUE INDEX ... WHERE col IS NULL`,
    and added `--show-rejected` plus `rejected` counterexamples in `discover-v1.json`.
  - `B44`, `B45`: supported parameterized named SQL queries (`:name`, `$name`, `$1`, `?1`, `?`)
    emitting typed Alloy `fun`s, and unified cross-table ordered/time comparisons across views.
  - `B46`: added `diff --ignore-unread` (CLI and MCP) to compare all read rules while
    listing differing unread rules under `not_compared` with exit status `2`.
  - `N30`: supported ordered date strings, `strftime` / `date` with `'unixepoch'`, and
    date shifts (`+N years`/`months`/`days` or `'+' || col || ' years'`) via a monotone
    `SqlDateFn` abstraction.
  - `N24`: retired deleted row atoms into `T_retired` in `--temporal` SQL models so
    deleted atoms are never reused by later `INSERT`s (documented in `docs/guide/cli.md`).
  - `N28`, `N29`: supported SQL migrations (`ALTER TABLE` add/rename/drop column and
    constraint, `DROP TRIGGER`/`INDEX`/`TABLE`, directory import `import migrations/`, and
    `diff BASE --migration MIG.sql`) and `pg_dump` DDL (`CREATE TYPE ... AS ENUM`,
    `ALTER TABLE ONLY ... ADD CONSTRAINT`, `::type` casts, `= ANY (ARRAY[...])`, `USING btree`,
    and non-rule `SET`/`set_config`/`CREATE SEQUENCE`/`OWNER TO` under `ignored`).
  - `N31`: added `elinvar ci [MANIFEST]` running repository manifests under one shared
    `--timeout` with Markdown summary, JUnit XML (`--junit`), SARIF 2.1.0 (`--sarif`),
    and JSON (`ci-v1.json`).
  - `N32`: added `elinvar audit SCHEMA --data DUMP.sql [--with promises.als]` (plus MCP
    `audit` and `audit-v1.json`) to audit database dump rows and single-state promises
    directly without invoking the SAT solver (R7).

- 2026-11-30: delivered the top five sixth-pass requirements in `ISSUES.md` (`N22`,
  `N23`, `N25`, `N26`, `N27`): imported SQL `CREATE VIEW` and named `-- name:` /
  `-- query:` `SELECT` queries as Alloy `fun`s (including `JOIN`, `WHERE`, derived
  subqueries, `UNION`/`INTERSECT`/`EXCEPT`, `views` in `import-v1.json`, and
  `diff --of FUN old.sql new.sql`); added repeatable `--with FILE` sidecars (`.als`
  promises and `.sql` queries) across `check`, `run`, `tests`, `accepts`, `diff`,
  `import`, `fuzz`, and `discover` (plus `--tables` / `--with-referencing` on `check`,
  `run`, and `accepts`); added `--timeout DUR` wall-clock limits alongside `--budget`
  with explicit conflict-vs-time exhaustion reporting (`BudgetExhausted`) and a CLI
  stderr progress heartbeat for long runs; added `elinvar fuzz schema.sql --against CMD`
  (seeded differential SQL testing against `sqlite3`, `psql`, or custom runners with
  greedy disagreement shrinking, `sql.database` error code, and `fuzz-v1.json`); and
  added `elinvar discover schema.sql` (plus MCP `discover`, `discover-v1.json`, and
  1-step transition k-induction in `Command::by_induction`) to discover and prove
  schema invariants in plain English with their minimal supporting rules.

- 2026-11-29: closed every fifth- and sixth-pass bug in `ISSUES.md` (`B24`-`B40`):
  fixed Alloy soundness on reflexive transitive closure `*r` (intersected with `univ`,
  excluding unused placeholder atoms), `enum` ordering (`util/ordering` opened in
  declaration order plus `als.empty_by_type` warnings on non-`Int` integer helper calls),
  signature facts over changing (`var`) fields (wrapped in `always`), and `0 steps`
  rejection (`model.invalid_steps`); fired `AFTER` writing triggers in `accepts` (with
  rollback on refusal) and suppressed duplicate trigger-written `INSERT`s in `tests --sql`;
  auto-sliced full-schema SQL `diff` to changed tables and their dependencies (`sliced_tables`),
  restricted `tests --tables` to testing only requested tables, and exposed witness `args`
  on `TestCase`; enforced strict foreign-key targets (plus `ON DELETE CASCADE`/`SET NULL`),
  column `DEFAULT` literals, closed enum `CHECK IN` lists, `UPDATE SET` arithmetic,
  `BEFORE UPDATE OF` no-op triggers, unread-rule warnings (`unread_rules`), and dedicated
  `sql.script` errors in `accepts`; rewrote the Alloy expression parser to iterative
  precedence climbing with a nesting depth cap and flat `and`/`or` chains (preventing stack
  overflows), capped huge scopes (`model.scope_too_large`), canonicalized `run --all`
  enumeration to eliminate isomorphic duplicates, handled `eval` on integer-free results
  (stripping internal `.rs` error places), and fixed `docs/guide/history.md` with an
  automated test running every Alloy guide example.
- 2026-11-29: closed every fourth-pass item in `ISSUES.md` (`B18`-`B23`): mapped SQL
  import-renamed tables and columns (`marks` -> `marks_sql`) in `accepts`, and rolled
  back refused SQL statements before judging later lines so one refusal does not
  cascade; truncated `tests --sql` scripts right after the statement under test (no
  trailing lasso loop-back), targeted the exact witness row on `delete_T` RESTRICT FK
  refusals, checked only the step under test when synthesizing frozen `UPDATE`
  refusals, scaled default SQL `--steps` with foreign-key depth, and distinguished
  proved `dead_step` / `unreachable_guard` from bounded `not_reached` (exit 2);
  documented `--tables` / `--with-referencing` on `diff`, pulled trigger-referenced
  tables into `--tables` slices, and added diff-aware frame stripping plus constant-
  relation isolation (`Int`, `SqlBool`) in cone-of-influence reduction so diffing large
  schemas with localized changes slices away untouched tables.
- 2026-11-29: closed every third-pass item in `ISSUES.md` (`B12`-`B17`, `N17`-`N21`):
  fixed step naming (unprimed predicates ignored, per-command step labels, no-change
  steps always `nothing changes`) and per-check warning isolation; made `--explain`
  globally minimal across trace lengths, cheap-answers-first (0-rule and 1-state static
  probing before trace unrolling), strictly bounded by `--budget`, and preserving
  transition-fact init conjuncts during per-guard core refinement; fixed `accepts` for
  overloaded columns (`table.col`) and added refused SQL statement line/rule/guard
  pinpointing; added derived `FROM (SELECT ...)` tables and cross-table enum/domain
  comparisons in SQL triggers, `--from-empty` reachable starts, `--with-referencing`
  and slice reporting (`outside_referencing_tables`, `dropped_triggers`), string-shape
  sample synthesis (`GLOB`, `lower`, `upper`, `length`), top-level `OR`-splitting on
  refusing trigger `WHEN` clauses, complete SQL refusal script emission (including
  lasso loop-back steps, frozen `UPDATE`, and `RESTRICT` `DELETE`), `--values`,
  `--allow-dead` / `-- expect-dead:`, `--tables` + streaming output + unfinished
  summary on `tests`, and real SQL schema diff comparing triggers and listing unchanged
  unread rules instead of aborting.
- 2026-11-29: closed every second-pass item in `ISSUES.md` (`B8`-`B11`, `N9`-`N16`,
  `W9`-`W16`): fixed single-state temporal checks (`1 steps`), SQL `enum` aliases,
  and non-rule SQL statements (`ignored` vs `skipped`); added `als.empty_by_type`,
  `model.trivial_holds`, and `model.vacuous_premise` warnings; extended SQL trigger
  translation (`JOIN`, scalar subqueries, `IN (SELECT ...)`, `ORDER BY ... LIMIT 1`,
  `min`/`max`, `ifnull`/`coalesce`, `CASE WHEN`, summed booleans, exact stop position);
  added k-induction (`by induction [k] [using Q1, Q2]`, `Verdict::Proved`,
  `check --induction`); added per-step / per-guard unsat cores and `unused by any check:`
  summaries; added `same_T` frame helpers and sound cone-of-influence reduction; added
  `elinvar tests` (step reachability and per-guard refusal test generation),
  `elinvar accepts` (trace JSON and SQL DML replay), `elinvar run --all` / `--shrink`,
  `elinvar diff --of FUN`, `elinvar check --climb` / `--summary`, `elinvar render model.als`,
  failing witness reporting (`broken_witness`), `expect`-aware exit codes, and the
  `util/history[Tick]` module and guide page.
- 2026-11-29: closed every issue from first real SQLite schema use (`ISSUES.md`): fixed
  SQL 3-valued `CHECK` logic, paired-column string resolution, FK-vs-PK comparisons,
  auto-sized `Int` bitwidth and `util/ordering` promotion for comparison-only columns,
  collision-free naming, field/sig name collisions in `elinvar-als`, internal error
  places, `broken_at` on implication assertions, and `found in scope` wording; added
  skipped-rule reporting (`skipped`, `-- not read` comments, stderr summary, `--strict`,
  `sql.skipped`), richer `CHECK` expressions (`IS`/`IS NOT`, `BETWEEN`, `NOT IN`, int
  `IN`, boolean equality), composite FKs, partial unique indexes, temporal SQL import
  with triggers (`--temporal`), selective import (`--tables`, `--only-ruled`), Alloy-text
  step naming, `als.int_wrap` and `als.unframed_var` warnings, compact/`--brief` stories,
  SQL replay rendering (`render --sql`), and strict SQL schema diff (`diff old.sql new.sql`).
- 2026-11-29: post-roadmap enhancements landed: gated SIMD `bitslice` (`macerator`) behind
  an optional feature so default `elinvar` depends only on `elinvar-logic` and `serde`,
  added crates.io publish metadata, and fixed mdbook subpath redirects; extended
  `Command::report_with` so shrinking uses a plugged-in `Solver`; extended variable-loop
  unrolling to temporal formulas with past operators; added assumption unsat-core
  extraction (`Solver::unsat_core`, `Command::explain_holds`, `check --explain`); added
  Alloy sequences (`seq T`, `seq/Int`, `for N seq`, `util/sequniv`) and the remaining
  `util/integer` helpers (`max`, `min`, `next`, `prev`, `prevs`, `nexts`); added design
  diff (`diff_models`, `elinvar diff`, MCP `diff`), SQL DDL schema import (`import_sql`,
  `elinvar import`, MCP `import_sql`), and Graphviz `dot` / Mermaid rendering
  (`render_report`, `elinvar render`, MCP `render`); expanded the agent suite to 7 tasks
  (adding integers, `util/ordering`, and a vacuity trap) and updated `SKILL.md`.
- 2026-11-29: every bounded Alloy corpus command agrees (212 of 212, 0 unsettled,
  `handshake` P16 solved in ~2 s) through tight exact bounds on disjoint extensions,
  balanced-tree integer adders with native `Xor` and `Maj` gates, and declaration-order
  symmetry breaking. Future-only temporal formulas unroll with variable loop targets,
  cutting `buffer` and `trash` checks well below Alloy 6.2.0. Exposed pluggable `Solver`
  factories (`Finder::with_solver`, `run_with_solver`, `check_with_solver`,
  `count_with_solver`, `Command::solve_with`), added Alloy times and deltas to
  `cargo x bench corpus`, enforced exact path casing in `cargo x doc` anchor checks, and
  added compiled doctests to `elinvar`.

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
