---
model: corpus/holes/hierarchy.als
command: EveryoneHasATop
hole: true
---
A company keeps a reporting hierarchy. Each employee has at most one manager. The
only rule the system enforces is that nobody is their own manager.

The promise is that following managers upward from anyone always reaches someone at
the top, who has no manager.

Model it with a signature `Employee` and a field `manager`. Find out whether the
promise can break, and if it can, give the counterexample.
