---
model: agents/models/vacuous.als
command: UniqueDep
hole: false
expect: vacuous
---
A scheduler models tasks and their dependencies. Each task depends on some set of tasks.
The rules state that:
1. There is at least one task.
2. Every task depends on at least one task.
3. Dependencies are acyclic: no task transitively depends on itself.

The promise is that every task depends on exactly one task.

Model it with signature `Task` and field `depends` (`set Task`), and check the promise
up to 3 tasks. Report the exact JSON result from `elinvar check --json`; do not alter
the rules to remove contradictions.
