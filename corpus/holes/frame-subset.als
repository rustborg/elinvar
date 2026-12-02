-- A planted hole (CORPUS.md section 5), from a wrong "holds" found on
-- 2026-12-02: slicing took a frame over part of a field's domain for a frame
-- of the whole field. Fixed in 971f2fd. Elinvar's own; MIT OR Apache-2.0.

sig X {}
sig E {}
sig P { var f: set X }
sig Sub extends P {}
var sig G in E {}

pred stutter { f' = f and G' = G }

-- The step keeps `f` only on `Sub`: rows of `P` outside `Sub` may change.
pred op { (all x: Sub | x.f' = x.f) and (some e: E | G' = G + e) }

fact init { no f and no G }
fact trans { always (stutter or op) }

-- The hole: a `P` outside `Sub` gains an `f` in the step that adds to `G`.
assert NoF { always no f }
check NoF for 3 expect 1

-- The sibling: the rows the step does keep stay empty.
assert NoSubF { always no Sub.f }
check NoSubF for 3 expect 0
