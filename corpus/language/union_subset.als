-- LOGIC.md 15.1: `sig C in A + B`, a subset of a union of signatures,
-- with its own field and a subset of it.
sig A { a: lone B }
sig B {}
sig C in A + B { tag: lone C }
sig D in C {}

run Both { some C & A and some C & B } for 3
run OnlyA { C in A and some C } for 3
-- C's field ranges over C, and a subset of C is in A + B.
run Field { some c: C & B | some c.tag & A } for 3
check Inside { C in A + B and D in C } for 3
check Tag { all c: C | c.tag in C } for 3
check NotAll { A + B in C } for 3
-- A's field joined with a member of C that is an A.
run Joined { some (C & A).a } for 3
