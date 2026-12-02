-- A planted hole (CORPUS.md section 5), from a wrong "holds" and a wrong
-- "proved" found on 2026-12-02: slicing took a frame over a changing set,
-- `all x: D | x.f' = x.f`, as a frame of `D` itself. Fixed in 971f2fd.
-- Elinvar's own; MIT OR Apache-2.0.

sig X {}
sig E {}
var sig D { var f: set X }
var sig G in E {}

pred stutter { D' = D and f' = f and G' = G }

-- The step keeps `f` on the members of `D`, and leaves `D` free.
pred op { (all x: D | x.f' = x.f) and (some e: E | G' = G + e) }

fact init { no D and no G }
fact trans { always (stutter or op) }

-- The hole: `D` gains a member in the step that adds to `G`.
assert NoD { always no D }
check NoD for 3 expect 1

-- The sibling: `G` only grows.
assert GrowsOnly { always (G in G') }
check GrowsOnly for 3 expect 0
