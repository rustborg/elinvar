-- A planted hole (CORPUS.md section 5): a reporting hierarchy that was
-- meant to have no cycles, but whose rule only forbids managing yourself.
-- Elinvar's own; MIT OR Apache-2.0.

sig Employee { manager: lone Employee }

-- The rule as written: nobody is their own manager.
fact NoSelfManager { no e: Employee | e.manager = e }

-- The rule as meant: nobody is above themselves.
pred Acyclic { no e: Employee | e in e.^manager }

-- The promise: following managers up from anyone reaches someone with no
-- manager.
pred everyoneHasATop { all e: Employee | some t: e.*manager | no t.manager }
assert EveryoneHasATop { everyoneHasATop }

-- The hole: two people managing each other.
check EveryoneHasATop for 3 expect 1

-- The sibling: with the rule as meant, the promise holds.
check { Acyclic => everyoneHasATop } for 3 expect 0
