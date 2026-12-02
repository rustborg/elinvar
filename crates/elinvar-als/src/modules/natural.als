-- util/natural as Elinvar reads it (LOGIC.md 15.1): Elinvar's own
-- statement of natural numbers as an ordered signature, with the names and
-- parameters Alloy's module of that name uses. MIT OR Apache-2.0.
open util/ordering[Natural] as natural_ord
sig Natural {}
one sig Zero in Natural {}
lone sig One in Natural {}
fact { natural_ord/first in Zero and natural_ord/next[natural_ord/first] in One }
fun inc [n: Natural] : lone Natural { natural_ord/next[n] }
fun dec [n: Natural] : lone Natural { natural_ord/prev[n] }
-- A natural is the number of naturals before it.
fun add [n1, n2: Natural] : lone Natural {
  { n: Natural | #natural_ord/prevs[n] = plus[#natural_ord/prevs[n1], #natural_ord/prevs[n2]] }
}
fun sub [n1, n2: Natural] : lone Natural {
  { n: Natural | #natural_ord/prevs[n1] = plus[#natural_ord/prevs[n2], #natural_ord/prevs[n]] }
}
fun mul [n1, n2: Natural] : lone Natural {
  { n: Natural | #natural_ord/prevs[n] = #(natural_ord/prevs[n1] -> natural_ord/prevs[n2]) }
}
fun div [n1, n2: Natural] : lone Natural {
  { n: Natural | #natural_ord/prevs[n1] = #(natural_ord/prevs[n2] -> natural_ord/prevs[n]) }
}
pred gt [n1, n2: Natural] { natural_ord/gt[n1, n2] }
pred lt [n1, n2: Natural] { natural_ord/lt[n1, n2] }
pred gte [n1, n2: Natural] { natural_ord/gte[n1, n2] }
pred lte [n1, n2: Natural] { natural_ord/lte[n1, n2] }
fun max [ns: set Natural] : lone Natural { natural_ord/max[ns] }
fun min [ns: set Natural] : lone Natural { natural_ord/min[ns] }
