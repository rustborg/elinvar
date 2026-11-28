# The corpus

Status: phase 0 inventory, 2026-11-28. No model is translated yet.

Elinvar never runs Alloy to build or test ([AGENTS.md](../AGENTS.md) law 2), so part of
its evidence is a corpus of models with answers that Alloy gave once and
that are kept in the repository (R16, [DESIGN.md section 10](DESIGN.md#10-verification)). This file
says where the models come from, which are used when, how the expected
answers are made, and what a planted hole is.

Contents: 1 Sources · 2 Inventory · 3 Layout · 4 Expected answers ·
5 Planted holes

## 1. Sources

| Source | Commit | Models |
|---|---|---|
| Alloy | `59ba203` (6.2.0) | `org.alloytools.alloy.extra/extra/models/`: 83 `.als` files |
| Elinvar | | planted holes ([section 5](#5-planted-holes)) |

`cargo x fetch` checks Alloy out under `target/upstream/alloy/`. The
repository has 97 `.als` files in all at that commit. The other 14 are the
11 library modules in `org.alloytools.alloy.core/src/main/resources/models/util/`,
which models open and which matter in phase 5, two files of the command
line module, and one test resource.

Kodkod's and Pardinus's own tests are Java programs that build formulas
through the API, not models. They are a source of cases for spec tests, read
and rewritten by hand, and are not inventoried here yet.

## 2. Inventory

The 83 models, by what they need. The split was made by a scan of each file
with comments removed: commands are lines starting with `run` or `check`,
with or without a label before them, integers are any of `#`, `Int`, `int`,
`sum`, time is `var` or a temporal keyword, and modules are `open` lines. A scan can be wrong.
Whoever translates a model reads all of it, and corrects its row if it was
wrong.

| Group | Files | Disposition |
|---|---|---|
| static, no integers, opens no module | 33 | translate, phase 2 |
| static, no integers, opens a module | 23 | translate, phase 2 after the first group; a model that opens `util/ordering` is translated with the order fixed by exact bounds, as Alloy fixes it ([DESIGN.md section 7.5](DESIGN.md#75-symmetry-breaking)) |
| changing relations and temporal formulas | 4 | translate, phase 3 |
| integers | 17 | skip while integers are out of scope (REQUIREMENTS.md section 6) |
| no command | 6 | skip: nothing to compare. Two are modules that other models open |

Static, no integers, opens no module (33):

- `book/appendixA/`: `addressBook1`, `closure`, `distribution`, `prison`,
  `properties`, `ring`, `spanning`, `tree`, `tube`, `undirected`
- `book/chapter2/`: `addressBook1a`, `1e`, `1g`, `2a`, `2b`, `2c`, `2d`, `2e`
- `book/chapter4/`: `filesystem`, `grandpa1`, `grandpa2`, `grandpa3`, `lights`
- `book/chapter5/`: `addressBook`, `lists`, `sets1`, `sets2`
- `book/chapter6/`: `mediaAssets`, `memory/abstractMemory`,
  `memory/cacheMemory`
- `examples/systems/`: `file_system`, `marksweepgc`
- `examples/toys/`: `ceilingsAndFloors`

Static, no integers, opens a module (23):

- `util/ordering`: `book/appendixE/` `p300-hotel`, `p303-hotel`,
  `p306-hotel`; `book/chapter2/` `addressBook3a` to `3d`; `book/chapter6/`
  `hotel1` to `hotel4`, `ringElection1`, `ringElection2`;
  `examples/algorithms/dijkstra`; `examples/case_studies/firewire`;
  `examples/tutorial/farmer`
- `util/ordering` with `util/graph` or `util/boolean`:
  `examples/algorithms/` `opt_spantree`, `s_ringlead`, `stable_orient_ring`
- `util/relation`: `examples/case_studies/com`, `examples/toys/numbering`
- other models of the corpus: `book/chapter6/memory/` `checkCache`,
  `checkFixedSize`

Time (4): `examples/temporal/` `buffer`, `trash`, and with `util/ordering`,
`leader`, `leader_events`.

Integers (17): `book/chapter2/` `addressBook1b`, `1c`, `1d`, `1f`, `1h`;
`examples/algorithms/` `messaging`, `peterson`, `ringlead`,
`stable_mutex_ring`, `stable_ringlead`; `examples/case_studies/` `chord`,
`chord2`, `chordbugmodel`; `examples/puzzles/handshake`;
`examples/systems/` `javatypes_soundness`, `lists`, `views`.

No command (6): `book/appendixA/` `addressBook2`, `barbers`, `phones`;
`book/chapter6/memory/` `fixedSizeMemory`, `fixedSizeMemory_H`;
`examples/case_studies/ins`.

The first ten (phase 2's exit criterion) are chosen from the first group
when phase 2 starts, after each candidate is read in full. Three things
found while reading `book/appendixA/` bear on the choice:

- Eight of its ten models are exercise skeletons, with predicates left
  empty for the reader to fill in. They test scopes and bounds and little
  else. `distribution` and `properties` state something.
- Those two quantify over relations (`all s: set univ, p, q: univ->univ`),
  so they need skolemization ([DESIGN.md section 7.2](DESIGN.md#72-skolemization)), and over `univ`, so
  they need the integer atoms of [section 4](#4-expected-answers).
- `tube` has three unconstrained relations over eleven stations. Its
  verdict can be compared; its instances cannot be counted.

So the first ten should lean on chapters 4 and 5, which state real
constraints over signatures, with `distribution` and `properties` for
skolemization.

## 3. Layout

Proposed; nothing exists yet.

```
corpus/
  SOURCES.md                      where the copied files come from: repository,
                                  commit, and terms (AGENTS.md law 39)
  alloy/book/chapter4/grandpa1.als    copied unchanged, at its upstream path
  alloy/book/chapter4/grandpa1.toml   expected answers, written by cargo x oracle
  holes/sharing.als                   a planted hole, Elinvar's own
  holes/sharing.toml                  what must be found
crates/elinvar/src/tests/corpus/      the same models in Rust, one file each,
                                      citing the .als file (AGENTS.md law 29)
```

`cargo x corpus` builds in release mode, runs every command of every Rust
model, and compares with the `.toml` beside the `.als`. From phase 5 it
also reads each `.als` directly and compares the two translations with each
other. For that comparison the reader is told to add the 16 atoms of
[section 4](#4-expected-answers), which a hand translation adds where they matter. Whether
`elinvar-als` adds them for a user by default is a difference from Alloy
either way, and is decided when phase 5 specifies the subset
([LOGIC.md section 10](LOGIC.md#10-compatibility-with-alloy-and-kodkod)).

## 4. Expected answers

`cargo x oracle` runs the pinned Alloy release on each `.als` file and
writes, per command:

- the verdict: an instance exists, or none does;
- with symmetry breaking off, the number of instances, when enumeration
  ends within a cap (provisionally 10,000). Above the cap the count is left
  out and only the verdict is compared;
- Alloy's run time, for `cargo x bench corpus` (R29).

A sketch of the file:

```toml
alloy = "6.2.0"
commit = "59ba203"

[[command]]
text = "check NoSelfFather"
verdict = "none"
instances = 0
alloy_ms = 38
```

The oracle needs Java and the Alloy release, fetched by the verb and
checked against a pinned hash. It is the one place Java runs (AGENTS.md
law 2). CI never runs it; CI compares against the committed files.

What "the same answer" means:

- Verdicts match. Alloy has two answers and Elinvar has more
  ([DESIGN.md section 7.6](DESIGN.md#76-verdicts-and-budgets)): Alloy's "an instance exists" is `found` for a
  `run` and `counterexample` for a `check`; Alloy's "none" is `none` for a
  `run`, and for a `check` either `holds` or `vacuous`, which Alloy does not
  tell apart. `unknown` matches nothing and fails the comparison.
- Counts match with symmetry breaking off on both sides. With it on, the
  two tools may keep different representatives, so only verdicts are
  compared.
- A total order from `util/ordering` is fixed on Alloy's side even with
  symmetry breaking off, so the Rust translation fixes it too, with exact
  bounds in atom order ([DESIGN.md section 7.5](DESIGN.md#75-symmetry-breaking)). Otherwise Elinvar would
  count every order where Alloy counts one.
- The universe matches. Alloy puts 16 integer atoms in every command's
  universe ([LOGIC.md section 10](LOGIC.md#10-compatibility-with-alloy-and-kodkod)). A Rust translation of a model that
  mentions `univ`, `iden`, or `*` declares 16 extra atoms in a set of their
  own with an exact bound, so both sides range over the same number of
  atoms. A model that mentions none of the three does not need them: atoms
  no relation can hold do not change a verdict or a count.
- Skolem relations count. Alloy's enumeration tells apart two instances
  that differ only in a witness: its blocking clause covers every primary
  variable, and a skolem relation has them ([LOGIC.md section 10](LOGIC.md#10-compatibility-with-alloy-and-kodkod)). So a
  count agrees only if both sides skolemize the same quantifiers, and
  Alloy's rewriting of `no`, `one`, and `lone` decides where some of them
  are. How that is handled is open ([DESIGN.md section 13](DESIGN.md#13-decisions-and-open-questions), item 9).

An expected answer changes only through `cargo x oracle` (AGENTS.md law 30),
and a change is reviewed like a change to a test.

## 5. Planted holes

A planted hole is a model written for Elinvar with a known way to break its
promise (R17). Its expected answer is a counterexample, and where it is
known, the fewest steps and atoms that show it. If Elinvar reports no
counterexample, Elinvar is wrong.

The first is the README's sharing example: share, end the follow, leave a
note ([DESIGN.md section 9.4](DESIGN.md#94-model-text)). It is phase 3's exit criterion.

Rules for the set:

- Each hole has a sibling with the hole fixed, whose expected verdict is
  "holds". A checker that reports a counterexample for everything fails the
  siblings.
- Static holes come first (phase 2): a constraint that was meant and not
  written, such as a hierarchy that allows a cycle, or a permission that
  outlives its group.
- Every wrong "no counterexample" ever found in Elinvar becomes a planted
  hole, with the commit that fixed it (AGENTS.md law 28).
- Holes are also written as `.als`, so `cargo x oracle` confirms that Alloy
  finds each one. A hole that uses something Alloy lacks is tested by the
  referee, brute force, and its sibling alone.

The agent suite retells these as prose ([DESIGN.md section 9.8](DESIGN.md#98-measuring-it)).
