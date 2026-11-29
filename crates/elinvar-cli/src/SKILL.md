---
name: elinvar
description: Find the holes in a design before it is built. Describe the things, the links between them, the rules, and a promise; Elinvar searches every small case and returns the steps that break the promise, or says it holds up to a size. Use it for data models, permissions, workflows, protocols, and any rules that interact.
---

# Elinvar

Elinvar checks designs, not code. A design has things (sets), links (relations), rules
(facts), and promises (assertions). Elinvar tries every case up to a size and either
finds one that breaks a promise, a counterexample, or says the promise holds up to
that size.

Reach for it when rules interact: a permission and a revocation, a state machine and
its steps, a hierarchy and its invariants. A hole there is in how rules meet, which
reading them one at a time does not find.

## The loop

1. Write the design as an Alloy 6 model (`.als`), in the subset Elinvar reads (below).
   Or turn a SQL schema into a model with `elinvar import schema.sql` (add `--temporal`
   for stateful `var` tables, insert/update/delete steps, and triggers; `--strict` to
   fail on any unread rule; `--tables a,b` and `--only-ruled` to narrow large schemas).
2. `elinvar check model.als --json` (pass `-` as any single file argument to read from
   stdin without writing a temp file). One call per check; nothing is kept between calls.
   Add `--explain` to get the minimal unsatisfiable core of named facts when a check
   gives `holds` or `vacuous`, or `--brief` to omit empty and ordering relations in text.
3. Read the verdict and any `warnings` (`als.int_wrap`, `als.unframed_var`). On a
   counterexample, read its `story`: the steps that break the promise, already shrunk to
   the fewest atoms. Render it with `elinvar render result.json --mermaid` or replay a
   schema counterexample on SQLite with `elinvar render result.json --sql`.
4. Fix the design, or the model if it says something the design does not, and check
   again. Compare two revisions directly with `elinvar diff old.als new.als --json`, or
   two SQL schemas with `elinvar diff old.sql new.sql`.

Ask questions about a counterexample without solving again:
`elinvar eval model.als result.json 'Item.shared' --state 2`.

## Verdicts

| Verdict | Means | Exit status |
|---|---|---|
| `holds` | no counterexample up to the scope searched. Evidence, not proof: a larger case might break it | 0 |
| `found` | `run` found an instance | 0 |
| `counterexample` | a case that breaks the promise, refereed and shrunk | 1 |
| `none` | `run` found no instance up to the scope | 1 |
| `vacuous` | the rules allow no case at all, so nothing can break the promise. The rules are wrong, not the promise right. Never report this as "holds" | 2 |
| `unknown` | the budget ran out; `note` says what is known | 2 |
| errors | the model has errors; each has `code`, `place`, and `fix` | 3 |

`elinvar explain CODE` explains any error code; `elinvar explain schema:result` prints
the JSON Schema of a result; `elinvar explain skill` prints this guide directly from
the binary.

## Writing a model

```alloy
sig Person { var follows: set Person }
sig Item { owner: one Person, var shared: set Person }

fun canOpen: Item -> Person { owner + (shared & owner.~follows) }

pred share[i: Item, p: Person] {
  i.owner in p.follows
  shared' = shared + i->p
  follows' = follows                 -- say what stays the same
}

fact { no shared  always (share or ...) }

assert NoLeak { always all i: Item | i.shared in i.canOpen }
check NoLeak for 3 but 6 steps
```

- A step must say what it leaves unchanged (`follows' = follows`). Forgetting that is
  the most common mistake: an unconstrained relation can change to anything.
- `var` marks what changes; facts hold in the first state unless wrapped in `always`.
- Scope: `for 3` is at most 3 of each signature; `but 6 steps` limits traces to 6
  states. Small scopes find most holes.
- Give commands names, or use `name: check {...}`, to call one with
  `elinvar check model.als NAME`.

The subset: signatures (`abstract`, `one`, `lone`, `some`, `extends`, `in`, `var`,
`enum`), fields with multiplicities, arrows, sequences (`seq T`, `seq/Int`, `for N seq`),
and type-resolved overloading, facts, predicates and functions, assertions, `run` and
`check` with scopes, bitwidths (`for 5 Int`), steps, and `expect`; the operators of
relational logic (`. -> + - & ++ <: :> ~ ^ * []`), bounded wrapping integers (`#`, `Int`,
`int`, `sum`, comparisons, `int/max`, `int/min`, `int/next`, `int/prev`, `prevs`,
`nexts`, and `util/integer`), sequences (`util/sequniv` operations: `elems`, `inds`,
`first`, `last`, `rest`, `butlast`, `add`, `delete`, `insert`, `setAt`, `subseq`,
`append`, `hasDups`, `isEmpty`, `idxOf`, `lastIdxOf`, `indsOf`, `afterLastIdx`,
`maxIdx`, `minIdx`), quantifiers, `let`, comprehension, `open` (`util/ordering`,
`util/relation`, `util/graph`, `util/boolean`, `util/sequniv`, and local `.als` modules
beside the file), and the temporal operators (`always eventually after before
historically once until releases since triggered` and `'`).
Not read: strings, unbounded `1.. steps`, `sum disj`, recursive predicates or functions,
and other `util/` library modules. Each is an `als.unsupported` error with its line,
never a wrong answer.

## What not to claim

- "Holds" holds up to the scope. Say "no counterexample up to 3 of each and 6 steps".
- A vacuous check proves nothing. Report the contradiction in the rules.
- An unknown verdict is not a pass. Raise `--budget`, or shrink the scope.
