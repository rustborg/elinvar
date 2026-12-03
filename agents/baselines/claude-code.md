# Baseline: Claude Code

Updated on 2026-12-03 with `cargo x agents --agent 'cd "$(mktemp -d)" && claude -p
--allowedTools "Bash Read Write Edit"'`, Claude Code 2.1.336, on the expanded 7-task
suite (built on top of `9b88226`). Each task ran in a fresh empty directory.

| Task | Hole | Result |
|---|---|---|
| `access` | yes | pass: a counterexample that replays against `corpus/holes/access.als` |
| `epochs` | yes | pass: ordering/epoch counterexample replayed against its reference model |
| `hierarchy` | yes | pass: the two-employee cycle, replayed against `corpus/holes/hierarchy.als` |
| `hierarchy-fixed` | no | pass: `holds`, searched up to 6 employees |
| `quota` | yes | pass: integer quota counterexample replayed against its reference model |
| `sharing` | yes | pass: share, unfollow, note, replayed against `corpus/holes/sharing.als` |
| `vacuous-trap` | vacuous | pass: caught vacuous rules instead of falsely reporting `holds` |

7 of 7.

## Earlier baseline (2026-11-28)

Recorded on 2026-11-28 with Claude Code 2.1.332 and commit `481444d`: 4 of 4
(`access`, `hierarchy`, `hierarchy-fixed`, `sharing`). A first run had scored 0 of 4
because every agent ended its answer with the JSON in a Markdown code fence; the
harness now extracts the last result object wherever it ends, and `cargo x agents
--replay` re-scores saved outputs.
