# Elinvar

Find the holes in a design before you build it. A relational model finder in Rust,
inspired by [Alloy](https://alloytools.org/).

**Status: phases 1 to 5 are built: the library, Alloy text, the command line, and MCP.**
Not yet released. What is owed is in [FOCUS.md](FOCUS.md), and the plan in the
[documents](#documents) below.

## What it is

Elinvar checks designs, not code. You describe the things in your system, the links between
them, and the rules. You state a promise that must always hold. Elinvar searches every small
case and either finds none that breaks the promise, or shows you the exact steps that do.

It is built for coding agents first. An agent that is asked to change a design writes
the rules and the promise, runs one command, and reads back a verdict as data and, when
the promise breaks, a short story of how. People use the same doors.

It takes its ideas from Alloy and its engine, Kodkod: rules over sets and relations, turned
into a satisfiability problem and handed to a solver. It is not a line-by-line port. The
core follows theirs, so its answers can be checked against Alloy's, and it is meant to go
further: models written in Rust that live beside the code and run in `cargo test`, the
smallest failing example instead of the first, and a model read straight from a database
schema.

## What it does

- Models things, links and rules as sets and relations.
- Checks an "always" promise over every case up to a size you choose.
- Follows steps through time, so it catches "share, leave, then write".
- Shows a small failing example, not just "failed".

## What it does not do

- It does not prove a rule for every size, only up to the size you set.
- It does not check your code. It checks the design you described.

## An example of a hole it should find

Three rules of a sharing app:

1. A reader shares an item with a follower.
2. The reader can end the follow.
3. Someone an item is shared with can leave a note on it.

The promise: nobody leaves a note on an item they can no longer open.

The hole: share, end the follow, leave a note. Rule 3 forgot to ask whether the follow is
still on. Two people, one item, and three steps are enough to show it, which is why
searching small cases works.

## Using it

From a model in Alloy 6 text (the subset of [LOGIC.md section 15](docs/LOGIC.md#15-model-text)):

```
cargo install --path crates/elinvar-cli

elinvar check corpus/holes/sharing.als            every check in the file, as stories
elinvar check corpus/holes/sharing.als --json     the same, as data
elinvar check corpus/holes/sharing.als --explain  minimal unsat-core facts on holds/vacuous
elinvar eval corpus/holes/sharing.als result.json 'Item.canOpen' --state 2
elinvar diff old.als new.als --json               compare two design revisions
elinvar import schema.sql                         turn SQL DDL into an Alloy 6 model
elinvar render result.json --mermaid              render an instance or trace as Mermaid or dot
elinvar explain arity.mismatch                    an error code, in full
elinvar serve --mcp                               the same verbs as MCP tools
```

From Rust, beside the code, in `cargo test`: the README's example is
[crates/elinvar/tests/readme.rs](crates/elinvar/tests/readme.rs), 32 lines, and
`assert_holds` fails with the story:

```
check NotesNeedAccess: COUNTEREXAMPLE in 4 states, with Person: 2, Item: 1
  start
    owner = {Item0 -> Person1}
    follows = {Person0 -> Person1}
  step 1  share(Item0, Person0)  shared gains {Item0 -> Person0}
  step 2  unfollow(Person0, Person1)  follows loses {Person0 -> Person1}
  step 3  note(Item0, Person0)  notes gains {Item0 -> Person0}
  broken at state 2, as step 3 begins
```

Agents start from [skills/elinvar/SKILL.md](skills/elinvar/SKILL.md).

## Documents

| Document | Contents |
|---|---|
| [REQUIREMENTS.md](REQUIREMENTS.md) | what Elinvar must do, by phase, and what is out of scope |
| [docs/DESIGN.md](docs/DESIGN.md) | vision, principles, crates, the core, finding, time, front doors, verification, roadmap, decisions |
| [docs/LOGIC.md](docs/LOGIC.md) | the relational logic: every operator's meaning, the error codes, worked examples |
| [docs/CORPUS.md](docs/CORPUS.md) | the models checked against Alloy, and planted holes |
| [docs/CODES.md](docs/CODES.md) | every error code, with when it is raised and how to fix it |
| [AGENTS.md](AGENTS.md) | the laws for changing Elinvar, and the `cargo x` verbs |
| [docs/introduction.md](docs/introduction.md) | the book: a guide for newcomers, with the documents above; `cargo x docs` serves it |

## The name

Elinvar is an alloy whose springiness stays the same as it warms and cools. The name is
short for the French for "invariable elasticity". This tool checks what must stay the same:
invariants.

## Credit

Alloy is by Daniel Jackson and the Alloy team at MIT. Kodkod is by Emina Torlak. The time
extension of Alloy 6 comes from the Electrum project and its engine, Pardinus. Elinvar is
not affiliated with any of them.

## License

Elinvar is licensed under either of [Apache-2.0](LICENSE-APACHE) or [MIT](LICENSE-MIT) at
your option. See [NOTICES.md](NOTICES.md).
