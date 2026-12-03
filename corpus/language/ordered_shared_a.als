-- LOGIC.md 12.9: two orderings whose sets lie in one part of the universe.
-- Pardinus fixes the one whose relation's name, `ALIAS/Ord.Next`, comes
-- first; here `P`'s alias, `ap`, sorts before `od`.
open util/ordering[P] as ap
open util/ordering[D] as od
sig P {}
sig D in P {}

run Two { #D = 2 } for 3
run Three { #D = 3 } for 3
check Same { D = P } for 3
