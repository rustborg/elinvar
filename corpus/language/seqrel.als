-- LOGIC.md 15.1: `open util/seqrel`, sequences as relations from ordered
-- indexes to elements, read through its functions.
open util/seqrel[E]

sig E {}
one sig S { r, q: SeqIdx -> E }

run IsSeq { isSeq[S.r] and #S.r = 2 } for 3
run NotSeq { not isSeq[S.r] and some S.r } for 3
run Insert { isSeq[S.r] and #insert[S.r, firstIdx, E] = 3 } for 3
run Append { isSeq[S.r] and isSeq[S.q] and not isEmpty[S.r] and #append[S.r, S.q] = 3 } for 3
check AddLast { all e: E | isSeq[S.r] and some afterLastIdx[S.r] => last[add[S.r, e]] = e } for 3
check RestFirst { isSeq[S.r] and #S.r > 1 => first[rest[S.r]] = S.r[firstIdx.next] } for 3
check Butlast { isSeq[S.r] => isSeq[butlast[S.r]] } for 3
check Delete { all i: SeqIdx | isSeq[S.r] and i in inds[S.r] => #delete[S.r, i] = minus[#S.r, 1] } for 3
check SetAt { all i: SeqIdx, e: E | setAt[S.r, i, e][i] = e } for 3
check Subseq { all i: SeqIdx | isSeq[S.r] => subseq[S.r, firstIdx, i] in S.r } for 3
check IdxOf { all e: E | some indsOf[S.r, e] => idxOf[S.r, e] = min[indsOf[S.r, e]] and lastIdxOf[S.r, e] = max[indsOf[S.r, e]] } for 3
check Dups { isSeq[S.r] => not hasDups[S.r] } for 3
check AppendEmpty { isEmpty[S.r] and isSeq[S.q] => isSeq[append[S.r, S.q]] } for 3
check Elems { elems[S.r] = SeqIdx.(S.r) } for 3
