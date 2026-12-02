-- `private` on opens, fields, predicates, and functions, and a string as the
-- name of a fact (Alloy.cup at 59ba203). A model is one module, so `private`
-- changes nothing in it.
private open util/ordering[A] as ord

sig A { private f: set A }

private pred linked { some f }

private fun targets: set A { A.f }

fact "every A but the last points forward" {
  all a: A - ord/last | a.f = a.ord/next
}

run Linked { linked and some targets } for 3

run NoneLinked { no f and #A > 1 } for 3
