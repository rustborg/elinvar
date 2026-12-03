-- LOGIC.md 15.1: a model's own ordering beside the orderings that
-- util/sequence and util/natural open; an unqualified `first` or `next`
-- is the model's, as a module's own opens are its own.
open util/ordering[A] as ord
open util/sequence[A]
open util/natural

sig A {}

run Bare { some s: Seq | s.first = first and #s.inds = 2 } for 3
check Same { first = ord/first and next = ord/next } for 3
check NotSo { all s: Seq | s.first = first } for 3
run Nat { inc[Zero] = One and some s: Seq | s.last = next[first] } for 3
check Last { no s: Seq | s.last = last and #s.inds = 1 } for 3
