-- Macros, `let` at the top of a file (`Macro` in Alloy.cup at 59ba203):
-- untyped parameters, a body that is a formula or an expression, and calls
-- as `m[a, b]`, `a.m[b]`, `a.m`, and `m`.
sig A { f: set A }

let reach[x] = x.^f
let prior[a, b] { a in reach[b] }
let allTo[y] { all x: A | x in y.f }
let implies2[p, q] { p => q }
let loopFree { no iden & ^f }

-- The arguments are bound at once: swapping them is not a second binding.
check Swap { all a, b: A | prior[b, a] iff b in a.^f } for 3

-- The body's `x` does not capture the caller's.
check Capture { all x: A | allTo[x] implies A in x.f } for 3

run Receiver { some a, b: A | a.prior[b] and a.reach = b.f } for 3

run Formula { implies2[some f, some A] and loopFree and some f } for 3

check NoLoop { loopFree implies no a: A | a in a.reach } for 3
