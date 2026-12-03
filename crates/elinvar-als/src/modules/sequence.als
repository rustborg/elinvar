-- util/sequence as Elinvar reads it (LOGIC.md 15.1): Elinvar's own
-- statement of sequences as atoms, each mapping an initial segment of the
-- ordered indexes to elements, with the names and parameters Alloy's
-- module of that name uses. MIT OR Apache-2.0.
open util/ordering[SeqIdx] as sequence_ord
sig SeqIdx {}
sig Seq {
  seqElems: SeqIdx -> lone elem
} {
  -- An index is used only if the one before it is.
  all i: SeqIdx - sequence_ord/first | some i.seqElems => some sequence_ord/prev[i].seqElems
}
-- No two sequences have the same elements at the same indexes.
fact canonicalizeSeqs {
  all disj s1, s2: Seq | s1.seqElems != s2.seqElems
}
pred noDuplicates { all s: Seq | not hasDups[s] }
pred allExist {
  some s: Seq | isEmpty[s]
  all s: Seq | SeqIdx !in inds[s] => (all e: elem | some s2: Seq | add[s, e, s2])
}
pred allExistNoDuplicates {
  some s: Seq | isEmpty[s]
  all s: Seq {
    not hasDups[s]
    SeqIdx !in inds[s] => (all e: elem - elems[s] | some s2: Seq | add[s, e, s2])
  }
}
fun at [s: Seq, i: SeqIdx] : lone elem { i.(s.seqElems) }
fun elems [s: Seq] : set elem { SeqIdx.(s.seqElems) }
fun first [s: Seq] : lone elem { at[s, sequence_ord/first] }
fun last [s: Seq] : lone elem { at[s, lastIdx[s]] }
-- r is s without its first element; false when s is empty.
pred rest [s, r: Seq] {
  not isEmpty[s]
  all i: SeqIdx | at[r, i] = at[s, sequence_ord/next[i]]
}
pred isEmpty [s: Seq] { no elems[s] }
pred hasDups [s: Seq] { #elems[s] < #inds[s] }
fun inds [s: Seq] : set SeqIdx { (s.seqElems).elem }
fun lastIdx [s: Seq] : lone SeqIdx { sequence_ord/max[inds[s]] }
-- The first index s does not use: none when s is full.
fun afterLastIdx [s: Seq] : lone SeqIdx { sequence_ord/min[SeqIdx - inds[s]] }
fun idxOf [s: Seq, e: elem] : lone SeqIdx { sequence_ord/min[indsOf[s, e]] }
fun lastIdxOf [s: Seq, e: elem] : lone SeqIdx { sequence_ord/max[indsOf[s, e]] }
fun indsOf [s: Seq, e: elem] : set SeqIdx { (s.seqElems).e }
pred startsWith [s, prefix: Seq] {
  all i: inds[prefix] | at[s, i] = at[prefix, i]
}
-- added is s with e after its last element.
pred add [s: Seq, e: elem, added: Seq] {
  startsWith[added, s]
  afterLastIdx[s].(added.seqElems) = e
  #inds[added] = plus[#inds[s], 1]
}
pred setAt [s: Seq, idx: SeqIdx, e: elem, setted: Seq] {
  setted.seqElems = s.seqElems ++ idx -> e
}
pred insert [s: Seq, idx: SeqIdx, e: elem, inserted: Seq] {
  at[inserted, idx] = e
  all i: sequence_ord/prevs[idx] | at[inserted, i] = at[s, i]
  all i: sequence_ord/nexts[idx] | at[inserted, i] = at[s, sequence_ord/prev[i]]
  #inds[inserted] = plus[#inds[s], 1]
}
-- dest holds source's elements from destStart on.
pred copy [source, dest: Seq, destStart: SeqIdx] {
  all sourceIdx: inds[source] | some destIdx: SeqIdx {
    sequence_ord/gte[destIdx, destStart]
    at[dest, destIdx] = at[source, sourceIdx]
    #sequence_ord/prevs[sourceIdx] = #(sequence_ord/prevs[destIdx] - sequence_ord/prevs[destStart])
  }
}
pred append [s1, s2, appended: Seq] {
  startsWith[appended, s1]
  copy[s2, appended, afterLastIdx[s1]]
  #inds[appended] = plus[#inds[s1], #inds[s2]]
}
-- sub is s from index from to index to, both included.
pred subseq [s, sub: Seq, from, to: SeqIdx] {
  sequence_ord/lte[from, to]
  copy[sub, s, from]
  #inds[sub] = #(to + sequence_ord/prevs[to] - sequence_ord/prevs[from])
}
fun firstIdx : SeqIdx { sequence_ord/first }
fun finalIdx : SeqIdx { sequence_ord/last }
