-- A planted hole (CORPUS.md section 5), the README's example: share an
-- item with a follower, end the follow, leave a note. Rule 3 forgot to ask
-- whether the follow is still on. The same text is in DESIGN.md section
-- 9.4. Elinvar's own; MIT OR Apache-2.0.

sig Person { var follows: set Person }
sig Item {
  owner: one Person,
  var shared: set Person,
  var notes: set Person
}

fun canOpen: Item -> Person { owner + (shared & owner.~follows) }

pred share[i: Item, p: Person] {
  i.owner in p.follows
  shared' = shared + i->p
  follows' = follows
  notes' = notes
}
pred unfollow[p, q: Person] {
  q in p.follows
  follows' = follows - p->q
  shared' = shared
  notes' = notes
}
pred note[i: Item, p: Person] {
  p in i.shared                 // rule 3 forgot the follow
  notes' = notes + i->p
  follows' = follows
  shared' = shared
}
pred nothing { follows' = follows and shared' = shared and notes' = notes }

fact {
  no shared and no notes
  always (nothing
    or (some i: Item, p: Person | share[i, p] or note[i, p])
    or (some p, q: Person | unfollow[p, q]))
}

assert NotesNeedAccess {
  always all i: Item, p: Person | note[i, p] implies p in i.canOpen
}
check NotesNeedAccess for 3 but 6 steps expect 1

-- The sibling: rule 3 asks for access, and the promise holds.
pred noteFixed[i: Item, p: Person] {
  p in i.canOpen
  notes' = notes + i->p
  follows' = follows
  shared' = shared
}
assert FixedNotesNeedAccess {
  (always (nothing
    or (some i: Item, p: Person | share[i, p] or noteFixed[i, p])
    or (some p, q: Person | unfollow[p, q])))
  implies always all i: Item, p: Person | noteFixed[i, p] implies p in i.canOpen
}
check FixedNotesNeedAccess for 3 but 6 steps expect 0
