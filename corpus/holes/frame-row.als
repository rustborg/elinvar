-- A planted hole (CORPUS.md section 5), from a wrong "holds" found on
-- 2026-12-02: slicing took a frame of one row, `p.f' = p.f`, for a frame of
-- the whole field. Fixed in 971f2fd. Elinvar's own; MIT OR Apache-2.0.

sig X {}
sig E {}
sig P { var f: set X }
var sig G in E {}

pred stutter { f' = f and G' = G }

-- The step keeps `f` on one row `p` and says nothing of the others.
pred op { some p: P, e: E | p.f' = p.f and G' = G + e }

fact init { no f and no G }
fact trans { always (stutter or op) }

-- The hole: another row gains an `f`.
assert NoF { always no f }
check NoF for 3 expect 1

-- The sibling: `G` only grows, so what it holds stays.
assert GrowsOnly { always (G in G') }
check GrowsOnly for 3 expect 0
