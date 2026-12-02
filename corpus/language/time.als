-- LOGIC.md 15.1: util/time, an ordered Time with macros that take
-- predicates: a counter that steps until it reaches a limit.
open util/time
sig Val { up: lone Val }
one sig C { v: dynamic[Val] }
fact { no x: Val | x in x.^up }

pred inc[t, u: Time] { C.v.u = (C.v.t).up }
pred below[t: Time] { some (C.v.t).up }
pred hold[t, u: Time] { C.v.u = C.v.t }

run Then { some t, u: Time | then[inc, inc, t, u] } for 3
run Loop { some u: Time | while[below, inc, first, u] } for 4
check Twice { all t, u: Time | then[inc, inc, t, u] implies C.v.u = C.v.t.up.up } for 4
check Stops { all u: Time | while[below, inc, first, u] implies no (C.v.u).up } for 4
check NotSo { all t, u: Time | then[hold, inc, t, u] implies C.v.u = C.v.t } for 3
run Sets { some s: dynamicSet[Val] | some s } for 3
run Nine { some u: Time | while9[below, hold, first, u] } for 3
run Zero { while0[below, inc, first, first] and no (C.v.first).up } for 3
