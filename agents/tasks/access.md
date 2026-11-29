---
model: corpus/holes/access.als
command: check$1
hole: true
---
A document system has groups, users, and documents. A group grants access to some
documents; a user is a member of some groups and has access to some documents. The
system's rule is that every document a user can access is granted by some group.

The promise is that users reach only what their own groups grant.

Model it with signatures `Group`, `User`, and `Doc`, and fields `grants` (group to
document), `member` (user to group), and `access` (user to document). Find out
whether the promise can break, and if it can, give the counterexample.
