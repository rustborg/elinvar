-- LOGIC.md 12.9: an ordering on a subset of a union of signatures.
open util/ordering[C] as oc
open util/ordering[R] as orr
sig A {}
sig B {}
sig C in A + B {}
sig P {}
sig Q extends P {}
sig S extends P {}
sig R in Q + S {}

run Four { #C = 4 } for 2
run Three { #C = 3 } for 2
run Two { #C = 2 } for 2
run Mixed { some C & A and some C & B } for 2
run Uneven { #C = 4 } for 3 but 1 A
run Uneven3 { #C = 3 } for 3 but 1 A
run Common { #R = 3 } for 3
run Common2 { #R = 2 } for 3
run CommonQ { #R = 3 and #Q = 3 } for 3
check Total { all disj x, y: C | oc/lt[x, y] or oc/gt[x, y] } for 2
check Chain { C = oc/first.*oc/next and R = orr/first.*orr/next } for 3
check NotSo { oc/first in A } for 2
check FirstIn { oc/first in C } for 2
