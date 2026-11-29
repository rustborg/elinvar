// Reference model for the `vacuous-trap` agent task (DESIGN.md section 9.8).
// Trap: a non-empty finite set where every task depends on another cannot be acyclic,
// so the rules allow no case at all and the check is vacuous, not holds.

sig Task {
  depends: set Task
}

fact ContradictoryRules {
  some Task
  all t: Task | some t.depends
  no t: Task | t in t.^depends
}

assert UniqueDep {
  all t: Task | one t.depends
}

check UniqueDep for 3 Task
