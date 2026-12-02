-- LOGIC.md 12.9: an ordering on a signature that extends or is `in`
-- another. util/ordering's parameter is `exactly elem`, so the ordered set
-- has exactly its own scope, or else its top-level signature's.
open util/ordering[B] as ob
open util/ordering[D] as od
sig A {}
sig B extends A {}
sig C extends A {}
sig P {}
sig D in P {}

run Ext3 { #B = 3 } for 3
run Ext2 { #B = 2 } for 3
run Sibling { some C } for 3
run But { #B = 2 and #A = 4 } for 4 but 2 B
run But1 { #B = 1 } for 4 but 2 B
run In3 { #D = 3 } for 3
run In2 { #D = 2 } for 3
check Total { all disj x, y: B | ob/lt[x, y] or ob/gt[x, y] } for 4 but 3 B
check FirstIn { ob/first in B and od/first in D } for 3
check Chain { B = ob/first.*ob/next } for 4 but 3 B
check NoLoop { no b: B | b in b.^ob/next } for 4 but 3 B
check NotSo { all b: B | some ob/next[b] } for 4 but 3 B
run Lasts { some ob/last and ob/last != ob/first } for 4 but 2 B
