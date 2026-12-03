-- util/seqrel as Elinvar reads it (LOGIC.md 15.1): Elinvar's own
-- statement of sequences as relations from ordered indexes to elements,
-- with the names and parameters Alloy's module of that name uses.
-- MIT OR Apache-2.0.
open util/ordering[SeqIdx] as seqrel_ord
sig SeqIdx {}
-- s maps an initial segment of the indexes, each to one element.
pred isSeq [s: SeqIdx -> elem] {
  s in SeqIdx -> lone elem
  inds[s] - seqrel_ord/next[inds[s]] in seqrel_ord/first
}
fun elems [s: SeqIdx -> elem] : set elem { SeqIdx.s }
fun first [s: SeqIdx -> elem] : lone elem { seqrel_ord/first.s }
fun last [s: SeqIdx -> elem] : lone elem { lastIdx[s].s }
fun rest [s: SeqIdx -> elem] : SeqIdx -> elem { seqrel_ord/next.s }
fun butlast [s: SeqIdx -> elem] : SeqIdx -> elem { (SeqIdx - lastIdx[s]) <: s }
pred isEmpty [s: SeqIdx -> elem] { no s }
pred hasDups [s: SeqIdx -> elem] { #elems[s] < #inds[s] }
fun inds [s: SeqIdx -> elem] : set SeqIdx { s.elem }
fun lastIdx [s: SeqIdx -> elem] : lone SeqIdx { seqrel_ord/max[inds[s]] }
-- The first index s does not use: none when s is full.
fun afterLastIdx [s: SeqIdx -> elem] : lone SeqIdx { seqrel_ord/min[SeqIdx - inds[s]] }
fun idxOf [s: SeqIdx -> elem, e: elem] : lone SeqIdx { seqrel_ord/min[indsOf[s, e]] }
fun lastIdxOf [s: SeqIdx -> elem, e: elem] : lone SeqIdx { seqrel_ord/max[indsOf[s, e]] }
fun indsOf [s: SeqIdx -> elem, e: elem] : set SeqIdx { s.e }
-- s with e after its last element, or s itself when s is full.
fun add [s: SeqIdx -> elem, e: elem] : SeqIdx -> elem { setAt[s, afterLastIdx[s], e] }
fun setAt [s: SeqIdx -> elem, i: SeqIdx, e: elem] : SeqIdx -> elem { s ++ i -> e }
fun insert [s: SeqIdx -> elem, i: SeqIdx, e: elem] : SeqIdx -> elem {
  (seqrel_ord/prevs[i] <: s) + (i -> e) + (~seqrel_ord/next).((seqrel_ord/nexts[i] + i) <: s)
}
fun delete [s: SeqIdx -> elem, i: SeqIdx] : SeqIdx -> elem {
  (seqrel_ord/prevs[i] <: s) + seqrel_ord/next.(seqrel_ord/nexts[i] <: s)
}
-- s2 shifted to start one index past s1's last index, as Alloy's module
-- states it, so an empty s1 leaves the first index unused.
fun append [s1, s2: SeqIdx -> elem] : SeqIdx -> elem {
  let shift = { j, i: SeqIdx | #seqrel_ord/prevs[j] = plus[#seqrel_ord/prevs[i], plus[#seqrel_ord/prevs[lastIdx[s1]], 1]] } |
    s1 + shift.s2
}
fun subseq [s: SeqIdx -> elem, from, to: SeqIdx] : SeqIdx -> elem {
  let shift = { j, i: SeqIdx | #seqrel_ord/prevs[j] = minus[#seqrel_ord/prevs[i], #seqrel_ord/prevs[from]] } |
    shift.((SeqIdx - seqrel_ord/nexts[to]) <: s)
}
fun firstIdx : SeqIdx { seqrel_ord/first }
fun finalIdx : SeqIdx { seqrel_ord/last }
