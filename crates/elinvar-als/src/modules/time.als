-- util/time as Elinvar reads it (LOGIC.md 15.1): Elinvar's own statement
-- of an ordered signature of times and macros over it, with the names and
-- parameters Alloy's module of that name uses. MIT OR Apache-2.0.
open util/ordering[Time]
sig Time {}
-- A field that has one value, or a set of values, at each time.
let dynamic[x] = x one -> Time
let dynamicSet[x] = x -> Time
-- `a` from `t` to some time, then `b` from there to `u`.
let then[a, b, t, u] { some x: Time | a[t, x] and b[x, u] }
-- `body` while `cond` holds, from `t` to `u`, at most n times for whileN.
let while0[cond, body, t, u] { not cond[t] and t = u }
let while1[cond, body, t, u] { some x: Time | (cond[t] => body[t, x] else t = x) and while0[cond, body, x, u] }
let while2[cond, body, t, u] { some x: Time | (cond[t] => body[t, x] else t = x) and while1[cond, body, x, u] }
let while3[cond, body, t, u] { some x: Time | (cond[t] => body[t, x] else t = x) and while2[cond, body, x, u] }
let while4[cond, body, t, u] { some x: Time | (cond[t] => body[t, x] else t = x) and while3[cond, body, x, u] }
let while5[cond, body, t, u] { some x: Time | (cond[t] => body[t, x] else t = x) and while4[cond, body, x, u] }
let while6[cond, body, t, u] { some x: Time | (cond[t] => body[t, x] else t = x) and while5[cond, body, x, u] }
let while7[cond, body, t, u] { some x: Time | (cond[t] => body[t, x] else t = x) and while6[cond, body, x, u] }
let while8[cond, body, t, u] { some x: Time | (cond[t] => body[t, x] else t = x) and while7[cond, body, x, u] }
let while9[cond, body, t, u] { some x: Time | (cond[t] => body[t, x] else t = x) and while8[cond, body, x, u] }
let while[cond, body, t, u] { while3[cond, body, t, u] }
