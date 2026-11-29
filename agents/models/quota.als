// Reference model for the `quota` agent task (DESIGN.md section 9.8).
// Hole: a global file cap does not stop one account from exceeding its own quota.

sig Account {
  quota: one Int
}

sig File {
  owner: one Account
}

fact GlobalCapOnly {
  all a: Account | int[a.quota] >= 1 and int[a.quota] =< 2
  #File =< 2
}

assert QuotaRespected {
  all a: Account | #(owner.a) =< int[a.quota]
}

check QuotaRespected for 3 Account, 3 File, 4 Int
