-- `disj[a, b, ...]` (Alloy.cup at 59ba203, and TranslateAlloyToKodkod.java
-- `visit(ExprList)`): no two of the arguments share a tuple. `disjoint` is a
-- name like any other in Alloy 6.2.0, though Alloy.lex lists it.
sig A { f: set A }

pred disjoint[a, b: set A] { some a & b }

run Three {
  some disj a, b, c: A | disj[a.f, b.f, c.f] and some a.f and some b.f and some c.f
} for 3

run Overlap { some a, b: A | disj[a.f, b.f] and some a.f & b.f } for 3

check FirstAndLast {
  all a, b, c: A | disj[a.f, b.f, c.f] implies no a.f & c.f
} for 3

run Named { some a: A | disjoint[a.f, a.f] and some a.f } for 3
