---
model: corpus/holes/hierarchy.als
command: check$2
hole: false
---
A company keeps a reporting hierarchy. Each employee has at most one manager, and
the system enforces that nobody is above themselves: following managers upward from
anyone never comes back to them.

The promise is that following managers upward from anyone always reaches someone at
the top, who has no manager.

Model it with a signature `Employee` and a field `manager`. Find out whether the
promise can break, and if it can, give the counterexample.
