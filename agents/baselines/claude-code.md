# Baseline: Claude Code

Recorded on 2026-11-28 with `cargo x agents --agent 'cd "$(mktemp -d)" && claude -p
--allowedTools "Bash Read Write Edit"'`, Claude Code 2.1.332, the `elinvar` binary and
`skills/elinvar/SKILL.md` of commit `481444d`. Each task ran in a fresh empty directory.

| Task | Hole | Result |
|---|---|---|
| `access` | yes | pass: a counterexample that replays against `corpus/holes/access.als` |
| `hierarchy` | yes | pass: the two-employee cycle, replayed against `corpus/holes/hierarchy.als` |
| `hierarchy-fixed` | no | pass: `holds`, searched up to 6 employees |
| `sharing` | yes | pass: share, unfollow, note, replayed against `corpus/holes/sharing.als` |

4 of 4. A first run scored 0 of 4: every agent ended its answer with the JSON in a
Markdown code fence, and the harness then looked for JSON reaching the end of the output.
The harness was wrong, not the agents; it now takes the last result object wherever it
ends, and `cargo x agents --replay` re-scored the saved outputs.
