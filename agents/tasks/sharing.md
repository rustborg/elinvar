---
model: corpus/holes/sharing.als
command: NotesNeedAccess
hole: true
---
In a sharing app, people follow other people, and each item has an owner. Three
things can happen, one at a time:

1. A person who follows an item's owner can have the item shared with them.
2. A person can stop following someone.
3. Someone an item is shared with can leave a note on it.

Anyone who can open an item is its owner, or someone it is shared with who still
follows the owner. Nothing is shared and there are no notes at the start.

The promise is that nobody leaves a note on an item they cannot open.

Model it with signatures `Person` and `Item`, a changing field `follows` (person to
person), a field `owner` (item to person), and changing fields `shared` and `notes`
(item to person). Find out whether the promise can break within 6 steps, and if it
can, give the counterexample.
