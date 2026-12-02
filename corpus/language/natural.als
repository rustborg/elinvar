-- LOGIC.md 15.1: util/natural, naturals as an ordered signature, beside the
-- integers whose add, gt, and max share their names.
open util/natural

run Count { #Natural = 4 } for 4
run Inc { inc[Zero] = One } for 3
check AddZero { all n: Natural | add[n, Zero] = n } for 4
check AddComm { all a, b: Natural | add[a, b] = add[b, a] } for 4
check MulOne { all n: Natural | mul[n, One] = n } for 4
check SubSelf { all n: Natural | sub[n, n] = Zero } for 4
check DivOne { all n: Natural | div[n, One] = n } for 4
check Order { all a, b: Natural | lt[a, b] iff gt[b, a] } for 4
check MaxIn { all s: set Natural | some s implies max[s] in s and min[s] in s } for 4
check NotSo { all n: Natural | some inc[n] } for 4
run Ints { add[1, 2] = 3 and gt[2, 1] } for 4
