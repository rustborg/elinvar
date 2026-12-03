-- LOGIC.md 12.9: an ordering on a signature `in` another whose atoms are
-- not one symmetry class, here beside a `one` extension of the parent.
open util/ordering[D] as od
sig P {}
one sig X extends P {}
sig D in P {}

run Three { #D = 3 } for 3
run Two { #D = 2 } for 3
run One { #D = 1 } for 3
check Chain { D = od/first.*od/next } for 3
