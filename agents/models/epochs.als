// Reference model for the `epochs` agent task (DESIGN.md section 9.8).
// Hole: banning back-to-back leases does not stop a client from re-acquiring a lease
// after a gap epoch.

open util/ordering[Epoch]

sig Client {}

sig Epoch {
  holder: lone Client
}

fact NoConsecutiveHold {
  all e: Epoch - last | no (e.holder & e.next.holder)
}

assert HeldAtMostOnce {
  all c: Client | lone holder.c
}

check HeldAtMostOnce for 3 Epoch, 2 Client
