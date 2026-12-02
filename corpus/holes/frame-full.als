-- The fixed sibling of `frame-subset.als` (CORPUS.md section 5): the step
-- keeps `f` on every row of `P`, the set `f` is declared on, so slicing may
-- treat it as a frame of all of `f`, and the promise holds. Elinvar's own;
-- MIT OR Apache-2.0.

sig X {}
sig E {}
sig P { var f: set X }
sig Sub extends P {}
var sig G in E {}

pred stutter { f' = f and G' = G }
pred op { (all x: P | x.f' = x.f) and (some e: E | G' = G + e) }

fact init { no f and no G }
fact trans { always (stutter or op) }

assert NoF { always no f }
check NoF for 3 expect 0
