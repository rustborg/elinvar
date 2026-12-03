-- LOGIC.md 15.1: `open util/sequence`, sequences as atoms over ordered
-- indexes, read through its predicates and functions.
open util/sequence[E]

sig E {}

run AllExist { allExist } for 3 but 4 Seq, 2 SeqIdx, 1 E
run TooFew { allExist } for 3 but 2 Seq, 2 SeqIdx, exactly 1 E
run AllExistNoDups { allExistNoDuplicates and some s: Seq | #s.inds = 2 } for 3 but 5 Seq, 2 SeqIdx, 2 E
run Add { some s, t: Seq, e: E | s.add[e, t] and #t.inds = 2 } for 3
run Insert { some s, t: Seq, i: SeqIdx, e: E | s.insert[i, e, t] and i != firstIdx } for 3
run Append { some a, b, c: Seq | append[a, b, c] and not a.isEmpty and not b.isEmpty } for 3 but 4 Seq
run Subseq { some s, t: Seq, i, j: SeqIdx | s.subseq[t, i, j] and i != j } for 3
run Dups { some s: Seq | s.hasDups } for 3
run NoDups { noDuplicates and some s: Seq | #s.inds = 3 } for 3
check Canonical { all disj s, t: sequence/Seq | s.seqElems != t.seqElems } for 3
check Prefix { all s: Seq, i: SeqIdx - firstIdx | some s.at[i] => some s.at[i.prev] } for 3
check FirstAt { all s: Seq | s.first = s.at[firstIdx] and s.last = s.at[s.lastIdx] } for 3
check AfterLast { all s: Seq | not s.isEmpty => s.afterLastIdx = s.lastIdx.next } for 3
check IdxOf { all s: Seq, e: E | some s.idxOf[e] => s.at[s.idxOf[e]] = e and lte[s.idxOf[e], s.lastIdxOf[e]] } for 3
check AddGrows { all s, t: Seq, e: E | s.add[e, t] => t.last = e and t.startsWith[s] } for 3
check RestShrinks { all s, r: Seq | s.rest[r] => #r.inds = minus[#s.inds, 1] } for 3
check SetAt { all s, t: Seq, i: SeqIdx, e: E | s.setAt[i, e, t] => t.at[i] = e } for 3
check NotSo { all s: Seq | not s.hasDups } for 3
check FinalIdx { all s: Seq | s.lastIdx in finalIdx.*prev } for 3
