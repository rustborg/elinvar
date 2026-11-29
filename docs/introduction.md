# Introduction

Elinvar finds the holes in a design before it is built. You describe the
things in a system, the links between them, and the rules. You state a
promise that must always hold. Elinvar searches every small case and either
finds none that breaks the promise, or shows the exact steps that do.

It is a relational model finder in Rust, inspired by
[Alloy](https://alloytools.org/), and built for coding agents first: one
command, a verdict as data, and a short story when a promise breaks.

Every phase is built: the relational core, finding with a SAT solver, time,
integers, answers as data and stories, Alloy text, the command line, and MCP. It is not
released yet.
The rest of this book explains how to use Elinvar and specifies how it works.

## Reading this book

- **New to all of this?** Start with
  [Finding holes in a design](guide/finding-holes.md), which needs no
  background.
- **Know Alloy?** Read
  [Alloy, and what Elinvar takes from it](guide/alloy.md).
- **Want to change Elinvar?** Read the [overview](guide/architecture.md),
  then the [design](DESIGN.md), and the laws in
  [AGENTS.md](../AGENTS.md).
- **Want to know exactly what an operator means?** [The logic](LOGIC.md).

This guide explains; the specifications decide. Chapters link to the
sections they summarize, and where the two disagree, the specification wins.

## Status

| Phase | Builds | State |
|---|---|---|
| 0 | workspace, verbs, laws, the design | done, but for a first CI run |
| 1 | the relational core and the evaluator | done |
| 2 | finding: translation, solver, `run` and `check` | done |
| 3 | time: changing relations, traces | done |
| 4 | answers: results as data, stories, the smallest counterexample | done |
| 5 | the agent door: Alloy text, the command line, MCP | done |

The plan by phase, with what closes each, is the
[roadmap](DESIGN.md#11-roadmap).
