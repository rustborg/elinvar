-- LOGIC.md 15.1: `open util/sequniv`, with and without `as`, names the
-- sequence functions a model with `seq` has anyway.
open util/sequniv
open util/sequniv as sq

sig A { s: seq A }

run Default { some x: A | sequniv/first[x.s] != sequniv/last[x.s] } for 3
run Alias { some x: A | #sq/elems[x.s] = 3 } for 3
run Bare { some x: A | x.s.first = x and x.s.lastIdx = 2 } for 3
check SameFirst { all x: A | sq/first[x.s] = sequniv/first[x.s] } for 3
check NotSo { all x: A | sq/first[x.s] = sq/last[x.s] } for 3
