-- LOGIC.md 15.1: a name passed to a macro stands for itself, and the
-- macro's own bound names never capture it.
sig A { f: set A }
let has[a] { some x: A | x in a.f }
let sub[a, b] { a in b }
let call[p, a] { p[a] }
pred loop[x: A] { x in x.f }

-- x passed where the body binds an x of its own.
run Capture { some x: A | has[x] and no x.f.f } for 3
check NoCapture { all x: A | has[x] iff some x.f } for 3
-- parameters passed each other's names.
check Swap { all a, b: A | sub[b, a] iff b in a } for 3
run SwapSat { some a, b: A | sub[b.f, a.f] and not sub[a.f, b.f] } for 3
-- a predicate passed by name.
check Pass { all a: A | call[loop, a] iff a in a.f } for 3
