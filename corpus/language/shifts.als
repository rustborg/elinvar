-- LOGIC.md 16.2: the shifts, at bitwidth 4. Each command's answer would
-- change under a wrong reading of the amount, the fill, or the precedence.

run Left { 3 << 2 = -4 } for 4 int
-- Only the 2 low bits of the amount count at bitwidth 4 (Pardinus).
run Wraps { 1 << 4 = 1 } for 4 int
-- -1's 2 low bits are 3.
run Negative { 1 << -1 = -8 } for 4 int
run Arith { -8 >> 1 = -4 } for 4 int
run ArithOut { -1 >> 7 = -1 } for 4 int
run Logical { -8 >>> 1 = 4 } for 4 int
run LogicalWraps { -8 >>> 4 = -8 } for 4 int
-- At bitwidth 5 the amount has 3 bits, so it can reach 5 to 7, and then
-- every bit is shifted out.
run LeftOut { 1 << 5 = 0 } for 5 int
run LeftWraps { 1 << 8 = 1 } for 5 int
run LogicalOut { -16 >>> 6 = 0 } for 5 int
run ArithPast { -16 >> 7 = -1 } for 5 int
-- Looser than +, which is union: ({1} + {2}) << 1 is 3 << 1, 6, where
-- {1} + (2 << 1) is {1, 4}, whose sum is 5.
run Precedence { 1 + 2 << 1 = 6 } for 5 int
run PrecedenceNot { 1 + 2 << 1 = 5 } for 5 int
-- Left to right: (8 >>> 1) >>> 1 is 2 at bitwidth 5.
run LeftToRight { 8 >>> 1 >>> 1 = 2 } for 5 int
-- Every x: x << 1 is x + x, wrapped.
check Double { all x: Int | x << 1 = x.plus[x] } for 4 int
check SignKept { all x: Int, n: Int | (x >> n) < 0 iff x < 0 } for 4 int
check NotSo { all x: Int | x >>> 1 = x >> 1 } for 4 int
