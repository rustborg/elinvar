# Elinvar: the logic

Status: draft 1, 2026-11-28. Specifies phase 1 (R1 to R7 of
[REQUIREMENTS.md](../REQUIREMENTS.md)): what a model is made of and what every operator
means. What later phases must add here before they are coded is listed in
[section 11](#11-not-yet-specified).

This is the definition the evaluator computes and everything else is judged
by ([DESIGN.md section 6.5](DESIGN.md#65-the-evaluator), [AGENTS.md](../AGENTS.md) law 12). Where it follows Alloy
or Kodkod, and where it does not, is in [section 10](#10-compatibility-with-alloy-and-kodkod).

Contents: 1 Universe, atoms, tuples · 2 Relations, bounds, instances ·
3 Expressions · 4 Formulas · 5 Declarations and variables · 6 Errors ·
7 The evaluator · 8 Counting by brute force · 9 Worked examples ·
10 Compatibility with Alloy and Kodkod · 11 Not yet specified

## 1. Universe, atoms, tuples

A universe is a list of `n` atoms, `n` at least 1, each with a name, the
names distinct. The position of an atom in the list, from 0, is the atom:
two universes with the same names in a different order are different
universes.

A tuple of arity `k`, `k` at least 1, is a sequence of `k` atoms of one
universe. An arity of 0 is an error (`arity.zero`), and so is a tuple that
names an atom the universe lacks (`universe.unknown_atom`). Its index is its
atoms read as digits in base `n`, first atom most significant:

```
index(a1, ..., ak) = a1 * n^(k-1) + a2 * n^(k-2) + ... + ak
```

Tuples of the same arity are ordered by index. A tuple set has an arity and
holds tuples of that arity, in order, each at most once; a tuple of another
arity is an error (`tuples.arity`), and so is one over another universe
(`tuples.other_universe`). Two universes are the same when they have the
same names in the same order.

The number of tuples of an arity in use, `n^k`, is at most `2^64 - 1`, so
that it and every index fit in 64 unsigned bits. A universe and an arity
past that are an error ([section 6](#6-errors), `universe.capacity`). An expression
has no universe of its own, so the check is made where an arity meets a
universe: when a tuple set is built, and when a formula is evaluated, run,
or checked.

## 2. Relations, bounds, instances

A relation has a name and an arity of 1 or more (`arity.zero` otherwise).
Two relations are the same only if they are the same declaration; the name
is for people. A set is a relation of arity 1.

Identity is compared for equality and for nothing else. Whatever it is made
of may differ from one run to the next, so it has no order that means
anything, and nothing on a result path sorts or iterates by it (AGENTS.md
law 16). Order comes from the bounds.

Bounds, over one universe, give each of a list of relations two tuple sets
of its arity: a lower bound and an upper bound, with the lower inside the
upper. The order of the list is the order in which the relations were given
their bounds. That is the declaration order every later section means: the
model builder gives bounds in the order the model declares. A relation is in
the list once (`bounds.duplicate_relation`), and the names in one list are
distinct (`bounds.duplicate_name`). An exact bound is one whose lower and
upper are equal.

An instance, over the same universe, gives each relation a tuple set of its
arity. It is within the bounds when, for every relation, the lower bound is
inside its tuple set and its tuple set is inside the upper bound. An
instance built by hand is checked as bounds are, under the `instance.`
codes of [section 6](#6-errors).

Because names are distinct within one bounds or instance, its serialized
form names each relation by its name, in list order. Reading one back takes
the list of relations it is for and matches them by name; identity itself
is never written.

## 3. Expressions

An expression has an arity and, given an instance and values for its free
variables, denotes a tuple set of that arity. Below, `A` and `B` are the
tuple sets of `a` and `b`, and `|a|` is the arity of `a`.

| Expression | Written | Requires | Arity | Denotes |
|---|---|---|---|---|
| relation | `r` | | that of `r` | the instance's tuple set for `r` |
| variable | `x` | bound ([section 5](#5-declarations-and-variables)) | 1 | the one atom `x` is bound to |
| empty | `none` | | 1 | no tuples |
| everything | `univ` | | 1 | every atom |
| identity | `iden` | | 2 | `(a, a)` for every atom `a` |
| union | `a + b` | `\|a\| = \|b\|` | `\|a\|` | tuples in `A` or in `B` |
| intersection | `a & b` | `\|a\| = \|b\|` | `\|a\|` | tuples in `A` and in `B` |
| difference | `a - b` | `\|a\| = \|b\|` | `\|a\|` | tuples in `A` and not in `B` |
| join | `a . b` | `\|a\| + \|b\| > 2` | `\|a\| + \|b\| - 2` | `(a1, ..., a(i-1), b2, ..., bj)` for every `(a1, ..., ai)` in `A` and `(b1, ..., bj)` in `B` with `ai = b1` |
| product | `a -> b` | | `\|a\| + \|b\|` | `(a1, ..., ai, b1, ..., bj)` for every tuple in `A` and every tuple in `B` |
| transpose | `~a` | `\|a\| = 2` | 2 | `(y, x)` for every `(x, y)` in `A` |
| closure | `^a` | `\|a\| = 2` | 2 | the smallest set `T` with `A` inside `T` and `T . T` inside `T` |
| reflexive closure | `*a` | `\|a\| = 2` | 2 | `^a + iden` |
| override | `a ++ b` | `\|a\| = \|b\|` | `\|a\|` | the tuples of `A` whose first atom is the first atom of no tuple in `B`, and every tuple of `B` |
| domain restriction | `s <: a` | `\|s\| = 1` | `\|a\|` | the tuples of `A` whose first atom is in `S` |
| range restriction | `a :> s` | `\|s\| = 1` | `\|a\|` | the tuples of `A` whose last atom is in `S` |
| comprehension | `{x1: e1, ..., xm: em \| F}` | [section 5](#5-declarations-and-variables) | `m` | `(a1, ..., am)` for every binding of the declarations under which `F` is true |
| if-then-else | `F => a else b` | `\|a\| = \|b\|` | `\|a\|` | `A` if `F` is true, otherwise `B` |

Notes.

- `iden` and `*a` range over the whole universe, not over the atoms some
  relation happens to hold.
- For sets, override is union: every tuple is its own first atom.
- Join has no arity-0 result. `s . t` for two sets is an error, not "is the
  intersection non-empty".

## 4. Formulas

A formula, given an instance and values for its free variables, is true or
false.

| Formula | Written | Requires | True when |
|---|---|---|---|
| constants | `true`, `false` | | always, never |
| subset | `a in b` | `\|a\| = \|b\|` | every tuple of `A` is in `B` |
| equality | `a = b` | `\|a\| = \|b\|` | `A` and `B` hold the same tuples |
| some | `some a` | | `A` has at least one tuple |
| no | `no a` | | `A` has no tuple |
| one | `one a` | | `A` has exactly one tuple |
| lone | `lone a` | | `A` has at most one tuple |
| not | `not F` | | `F` is false |
| and | `F and G` | | both are true |
| or | `F or G` | | at least one is true |
| implies | `F implies G` | | `F` is false or `G` is true |
| iff | `F iff G` | | both are true or both are false |
| all | `all x1: e1, ..., xm: em \| F` | [section 5](#5-declarations-and-variables) | `F` is true under every binding |
| some | `some x1: e1, ..., xm: em \| F` | [section 5](#5-declarations-and-variables) | `F` is true under at least one binding |
| no | `no x1: e1, ..., xm: em \| F` | [section 5](#5-declarations-and-variables) | `F` is true under no binding |
| one | `one x1: e1, ..., xm: em \| F` | [section 5](#5-declarations-and-variables) | `F` is true under exactly one binding |
| lone | `lone x1: e1, ..., xm: em \| F` | [section 5](#5-declarations-and-variables) | `F` is true under at most one binding |

`and` and `or` take any number of formulas. With none, `and` is true and
`or` is false.

## 5. Declarations and variables

A variable has a name and stands for one atom. Two variables are the same
only if they are the same declaration, as with relations.

A declaration `x: e` introduces `x`, where `e` is an expression of arity 1.
A quantifier or a comprehension has a list of one or more declarations
(`logic.no_declarations` for an empty list), and a later declaration's
expression may use an earlier one's variable.

A binding of `x1: e1, ..., xm: em` is a tuple `(a1, ..., am)` of atoms such
that `a1` is in what `e1` denotes, `a2` is in what `e2` denotes with `x1`
bound to `a1`, and so on. The bindings of a list are counted as tuples: in
`one x: s, y: t | F`, "exactly one" means exactly one pair. With no binding
at all, `all`, `no`, and `lone` are true, and `some` and `one` are false.

A variable is bound inside the body of the quantifier or comprehension that
declares it, and in the expressions of later declarations in the same list.
Anywhere else it is free. A formula given to the evaluator, to `run`, or to
`check` has no free variables.

There is no shadowing: a variable is not declared where it is already bound
(`logic.rebound_variable`). That rules out two cases and allows two.

- Twice in one list is an error: `all x: s, x: t | F`.
- Inside the body, or a later declaration, of a quantifier or comprehension
  that declares it is an error: `all x: s | some x: t | F`.
- In two places of which neither is inside the other's scope is fine, and
  each is its own binding: `(all x: s | F) and (all x: t | G)`.
- A declaration's own expression is outside its variable's scope, so
  `all x: {x: s | F} | G` is fine.

A declaration over sets or relations, such as `r: univ -> univ` or
`s: set t`, is not in this phase ([section 11](#11-not-yet-specified)).

## 6. Errors

Arity errors are found when the node is built, and carry the place it was
built ([DESIGN.md section 6.4](DESIGN.md#64-errors-at-build-time)). The others are found where the table says.
Every code is explained by `elinvar explain` ([AGENTS.md](../AGENTS.md) law 21).

An ill-formed node has no arity. A node built from an ill-formed part is
ill-formed too. It keeps the errors of all its parts and records none of
its own, so `(s + r) . r` reports the one `arity.mismatch` and nothing for
the join, and `(s + r) + (r <: r)` reports both of its parts' errors and
nothing for the outer `+`.

The evaluator, `run`, and `check` refuse a formula with any error, and
return all of them together ([section 7](#7-the-evaluator)). The evaluator takes an
expression too, and what this section and the table say of a formula that
is evaluated holds for an expression that is evaluated.

| Code | When | Message carries |
|---|---|---|
| `universe.empty` | a universe with no atoms | |
| `universe.duplicate_atom` | two atoms with one name | the name |
| `universe.unknown_atom` | a tuple names an atom the universe lacks | the name |
| `universe.capacity` | `n^k` is more than `2^64 - 1`, for a tuple set of arity `k` when it is built, or for an expression of arity `k` when its formula is evaluated, run, or checked | `n`, `k` |
| `tuples.arity` | a tuple set is given a tuple of another arity | both arities |
| `tuples.other_universe` | a tuple set is given a tuple, or combined with a tuple set, over a different universe | |
| `bounds.arity` | a bound whose arity is not the relation's | both arities, the relation |
| `bounds.lower_outside_upper` | a lower bound with a tuple the upper bound lacks | the relation, the first such tuple |
| `bounds.other_universe` | a tuple set over a different universe | the relation |
| `bounds.duplicate_relation` | bounds are given for a relation that has them | the relation |
| `bounds.duplicate_name` | two relations of one bounds have one name | the name |
| `instance.arity` | a tuple set whose arity is not the relation's | both arities, the relation |
| `instance.other_universe` | a tuple set over a different universe | the relation |
| `instance.duplicate_relation` | a tuple set is given for a relation that has one | the relation |
| `instance.duplicate_name` | two relations of one instance have one name | the name |
| `arity.zero` | a relation or a tuple of arity 0 | |
| `arity.mismatch` | `+`, `&`, `-`, `++`, `in`, `=`, if-then-else with unequal arities | the operator, both arities |
| `arity.join` | a join of two expressions of arity 1 | |
| `arity.not_binary` | `~`, `^`, `*` on an expression of arity other than 2 | the operator, the arity |
| `arity.not_a_set` | the set side of `<:` or `:>`, or a declaration's expression, of arity other than 1 | the arity |
| `logic.free_variable` | a formula with a free variable is evaluated, run, or checked | the variable |
| `logic.no_declarations` | a quantifier or a comprehension with an empty list of declarations | |
| `logic.rebound_variable` | a formula is evaluated, run, or checked, and declares a variable where it is already bound ([section 5](#5-declarations-and-variables)) | the variable |
| `logic.unbound_relation` | a formula is run or checked and uses a relation the bounds lack | the relation |
| `instance.missing_relation` | a formula is evaluated and uses a relation the instance lacks | the relation |
| `enumerate.too_large` | brute-force enumeration over more free tuples than its cap | the count, the cap |

## 7. The evaluator

The evaluator takes an instance and an expression or a formula with no free
variables, and returns the tuple set or the truth value that sections 3 to 5
define. It keeps an environment that maps each bound variable to an atom.

Before it computes anything it checks the whole expression or formula: the
errors recorded when its nodes were built, free and rebound variables, relations
the instance lacks, and capacity. It returns every error it finds,
together, and computes only when there is none. So an error is never hidden
by a part the computation would not reach, as in `false and F` or
`all x: none | F`.

It computes each definition as written:

- Set operators work on sorted tuple sets.
- Join and product build each result tuple from a pair of tuples.
- Closure starts from `T = A` and replaces `T` by `T + T . A` until `T`
  stops growing.
- A quantifier or a comprehension enumerates the bindings of its
  declarations, first declaration outermost, each in tuple order, and
  evaluates the body under each. `one` and `lone` count the bindings under
  which the body is true.

It does not cache, reorder, or stop early in a way that could change an
answer or hide an error. Its cost is whatever the definitions cost.

## 8. Counting by brute force

Given bounds, the free tuples are the tuples in some relation's upper bound
and not in its lower bound, listed relation by relation in declaration
order and by index within a relation: `t0, t1, ..., t(m-1)`. Instance
number `j`, for `j` from 0 to `2^m - 1`, gives every relation its lower
bound plus those `ti` of its own for which bit `i` of `j` is set.
Enumeration goes through `j` in increasing order. The caller gives a cap on
`m` (`enumerate.too_large`). Whatever the cap, `m` above 63 is
`enumerate.too_large`, so that `j` and the count fit in 64 bits.

The count of a formula under bounds is the number of those instances under
which the evaluator finds it true.

These counts are known, and are phase 1's test that the evaluator and the
enumeration are right together. The universe has `n` atoms, and `r` is one
relation of arity 2 with an empty lower bound and every pair in its upper
bound.

| `r` is | Formula | n = 1 | 2 | 3 | 4 |
|---|---|---|---|---|---|
| anything | `true` | 2 | 16 | 512 | 65536 |
| reflexive | `iden in r` | 1 | 4 | 64 | 4096 |
| symmetric | `~r in r` | 2 | 8 | 64 | 1024 |
| a function | `all x: univ \| one x.r` | 1 | 4 | 27 | 256 |
| a bijection | a function, and `all x: univ \| one r.x` | 1 | 2 | 6 | 24 |
| transitive | `r.r in r` | 2 | 13 | 171 | 3994 |
| an equivalence | reflexive, symmetric, and transitive | 1 | 2 | 5 | 15 |
| a strict partial order | `no iden & r`, and transitive | 1 | 3 | 19 | 219 |
| a strict total order | a strict partial order, and `all x, y: univ \| x = y or x->y in r or y->x in r` | 1 | 2 | 6 | 24 |
| acyclic | `no ^r & iden` | 1 | 3 | 25 | 543 |

The first three rows and the two with factorials are `2^(n*n)`,
`2^(n*n - n)`, `2^(n*(n+1)/2)`, `n^n`, and `n!`. The others are the
sequences A006905 (transitive relations), A000110 (Bell numbers), A001035
(partial orders), and A003024 (acyclic digraphs) of the OEIS.

## 9. Worked examples

Each line is a test (AGENTS.md law 29). The universe is `(A, B, C)`, and
the instance is

```
s = {A, B}        t = {B, C}        r = {(A,B), (B,C)}        q = {(A,C)}
```

Expressions:

| Expression | Denotes |
|---|---|
| `none` | `{}` |
| `univ` | `{A, B, C}` |
| `iden` | `{(A,A), (B,B), (C,C)}` |
| `s + t` | `{A, B, C}` |
| `s & t` | `{B}` |
| `s - t` | `{A}` |
| `s -> t` | `{(A,B), (A,C), (B,B), (B,C)}` |
| `s . r` | `{B, C}` |
| `r . t` | `{A, B}` |
| `r . r` | `{(A,C)}` |
| `r . univ` | `{A, B}` |
| `univ . r` | `{B, C}` |
| `~r` | `{(B,A), (C,B)}` |
| `^r` | `{(A,B), (A,C), (B,C)}` |
| `*r` | `{(A,A), (A,B), (A,C), (B,B), (B,C), (C,C)}` |
| `r ++ q` | `{(A,C), (B,C)}` |
| `s ++ t` | `{A, B, C}` |
| `t <: r` | `{(B,C)}` |
| `r :> s` | `{(A,B)}` |
| `{x: univ \| some x.r}` | `{A, B}` |
| `{x: s, y: x.r \| y in t}` | `{(A,B), (B,C)}` |
| `{x: s, y: t \| x->y in r}` | `{(A,B), (B,C)}` |
| `(some s - t) => s else t` | `{A, B}` |
| `(no s) => s else t` | `{B, C}` |

Formulas:

| Formula | Value |
|---|---|
| `r in s -> t` | true |
| `s = t` | false |
| `s + t = univ` | true |
| `some s & t` | true |
| `no s - univ` | true |
| `one s` | false |
| `one s & t` | true |
| `lone s` | false |
| `lone s - univ` | true |
| `all x: s \| some x.r` | true |
| `all x: univ \| some x.r` | false |
| `all x: none \| false` | true |
| `some x: univ \| no x.r` | true |
| `some x: none \| true` | false |
| `one x: univ \| no x.r` | true |
| `lone x: univ \| some x.r` | false |
| `no x: univ \| x in x.r` | true |
| `one x: s, y: t \| x->y in r` | false |
| `some x: univ, y: x.r \| no y.r` | true |
| `r.r in r` | false |
| `^r . ^r in ^r` | true |

Errors, with `s` and `r` as above:

| Built | Code |
|---|---|
| `s + r` | `arity.mismatch` |
| `s . t` | `arity.join` |
| `~s` | `arity.not_binary` |
| `r <: r` | `arity.not_a_set` |
| `all x: r \| some x` | `arity.not_a_set` |
| `(s + r) . r` | `arity.mismatch`, once |
| `(s + r) + (r <: r)` | `arity.mismatch` and `arity.not_a_set`, once each |

Checked before evaluation ([section 7](#7-the-evaluator)), with `x` and `y` variables:

| Evaluated | Result |
|---|---|
| `x in s` | `logic.free_variable` |
| `false and x in s` | `logic.free_variable` |
| `all x: none \| y in s` | `logic.free_variable` |
| `all x: s, x: t \| x in s` | `logic.rebound_variable` |
| `all x: s \| some x: t \| x in s` | `logic.rebound_variable` |
| `(all x: s \| x in s) and (all x: t \| x in t)` | true |
| `all x: {x: s \| x in t} \| x in s` | true |

## 10. Compatibility with Alloy and Kodkod

Where Elinvar's logic differs from upstream, or depends on a fact about it
(AGENTS.md laws 3 and 5). Files are at the pinned commits (`cargo x fetch`).

| Topic | Upstream | Elinvar |
|---|---|---|
| which engine | Alloy 6.2.0 does not solve through the Kodkod repository. It uses the copy of Pardinus in its own tree, a fork of Kodkod (`org.alloytools.pardinus.core`, reached from `A4Solution.java` as `PardinusSolver`) | a claim about what Alloy answers is checked in that copy. The Kodkod repository is cited for the design the two share |
| expression operators | Kodkod has union, intersection, override, product, difference, join, transpose, closure, and reflexive closure (`kodkod/ast/operator/ExprOperator.java`), and no restriction operators. Alloy builds `s <: a` as `a` intersected with `s -> univ -> ...`, and `a :> s` as `a` intersected with `... -> univ -> s`, for any arity of `a` (`TranslateAlloyToKodkod.java`, `visit(ExprBinary)`, cases `DOMAIN` and `RANGE`) | the same nine with the same meaning, and domain and range restriction as operators of the core, with the meaning Alloy gives them |
| override | a tuple of the left operand is kept when the right has none in the same row, a row being the tuples that share a first atom (`kodkod/engine/bool/BooleanMatrix.java`, `override`) | the same ([section 3](#3-expressions)) |
| quantifiers | Kodkod has `all` and `some` (`kodkod/ast/operator/Quantifier.java`). Alloy rewrites the others: `no` as `all` of the negated body; `one` and `lone` as the multiplicity of a comprehension when every declaration ranges over a set, and otherwise through `all` over two copies of the declarations (`TranslateAlloyToKodkod.java`, `visit_qt`) | all five are core, counting bindings as [section 5](#5-declarations-and-variables) says, which is what both of Alloy's forms count. The rewriting still matters to instance counts, through skolemization ([CORPUS.md section 4](CORPUS.md#4-expected-answers)) |
| multiplicity of an expression | `no`, `lone`, `one`, `some` (`kodkod/ast/operator/Multiplicity.java`) | the same four |
| integer atoms | Alloy gives every command an integer bitwidth of 4 unless told otherwise, and so 16 integer atoms in the universe, whether or not the model uses integers (`ScopeComputer.java`: `shouldUseInts = true`, then `bitwidth = 4` and `1 << bitwidth` atoms) | no integers (REQUIREMENTS.md section 6). `univ`, `iden`, and `*` therefore range over fewer atoms than Alloy's. A corpus model whose answer depends on that is translated with 16 extra plain atoms ([CORPUS.md section 4](CORPUS.md#4-expected-answers)) |
| empty universe | Kodkod rejects one (`kodkod/instance/Universe.java`, both constructors) | rejected (`universe.empty`) |
| the same variable in two quantifiers | from memory, unchecked: Kodkod allows one `Variable` in quantifiers that do not enclose each other | allowed; rebinding where it is already bound is an error ([section 5](#5-declarations-and-variables)) |
| instances told apart | enumeration rules out the last instance with a clause over every primary variable, and skolem relations have primary variables (`ExtendedSolver.java`, `nextNonTrivialSolution`; `Skolemizer.java` adds each skolem relation to the bounds) | the same ([DESIGN.md section 7.7](DESIGN.md#77-more-instances)), so two instances that differ only in a witness count as two on both sides |

## 11. Not yet specified

Each item is written here, with its tests, before its code (AGENTS.md
law 1). The design for each is in DESIGN.md.

Phase 2 ([DESIGN.md section 7](DESIGN.md#7-finding)):

- Declarations over sets and relations, and the skolemization that removes
  a `some` over them; what is rejected, and under which code.
- The model builder: sets with a size limit, subsets, fields with a
  multiplicity, and how a scope becomes bounds.
- The circuit: the table of a relation, each operator on tables, grounding
  of quantifiers, the gate simplifications, and the numbering of variables.
- Clauses: the encoding of each gate and the order of clauses.
- Symmetry: the partition of the universe, and the predicate.
- Verdicts, budgets, and the `vacuous` check.
- The next instance: which variables the blocking clause covers.
- Refereeing: within bounds, and the formula true as the user wrote it.

Phase 3 ([DESIGN.md section 8](DESIGN.md#8-time)):

- Changing relations, traces, and the meaning of each temporal operator on
  a lasso; the evaluator on traces.
- The time translation, and the trace lengths tried.
- Actions and frames.

Phase 4 ([DESIGN.md section 9](DESIGN.md#9-front-doors)):

- Shrinking: the order of candidates, and its budget.
- The result format and its schema; the story rendering.

Phase 5:

- The subset of Alloy 6 that `elinvar-als` reads, construct by construct,
  and the error code for each construct outside it.
