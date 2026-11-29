---
model: agents/models/epochs.als
command: HeldAtMostOnce
hole: true
---
A lease service divides time into totally ordered epochs (`open util/ordering[Epoch]`).
Each epoch has at most one holder (a client). The service enforces that no client holds
two consecutive epochs: for every epoch other than the last, that epoch and the next
epoch do not share the same holder.

The promise is that each client holds at most one epoch overall.

Model it with `open util/ordering[Epoch]`, signatures `Client` and `Epoch`, and field
`holder` (`lone Client` on `Epoch`). Find out whether the promise can break, and if it
can, give the counterexample.
