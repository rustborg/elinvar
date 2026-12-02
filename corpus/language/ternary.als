-- LOGIC.md 15.1: util/ternary, opened beside util/relation, whose dom and
-- ran take one argument too: each call is told apart by its arity.
open util/ternary
open util/relation
sig A { r: A -> A, s: set A }

run Dom { dom[s] = s.A and some dom[r] and dom[r] != dom[s] } for 3
run Mid { some mid[r] - dom[r] } for 3
check Ran { ran[r] = A.r[A] } for 3
check Select { select13[r] in dom[r] -> ran[r] and select12[r] = r.A } for 3
check Flip { flip12[flip12[r]] = r and flip13[flip13[r]] = r } for 3
check Swap { all a, b, c: A | a->b->c in r iff b->a->c in flip12[r] } for 3
check Swap23 { all a, b, c: A | a->b->c in r iff a->c->b in flip23[r] } for 3
check NotSo { flip23[r] = r } for 3
