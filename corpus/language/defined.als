-- Defined fields, `g = e` (`Declb` in Alloy.cup at 59ba203): for each atom
-- `this`, `this.g = e`, with the signature's fields in `e` read on `this`,
-- so `f.@f` is `this.f.f` (CompModule.java at 59ba203, resolution 1).
-- A `one sig` whose field is defined as a signature, `one sig B { h = A }`,
-- is left out: Alloy 6.2.0 does not answer it within the oracle's limit.
sig A { f: set A, g = f.@f }

check Defined { all a: A | a.g = a.f.f } for 3
run Apart { some a: A | some a.g and no a.f.f } for 3
run Reached { some g } for 3
