---
model: agents/models/quota.als
command: QuotaRespected
hole: true
---
A storage service has accounts and files. Each account has a quota (one integer, at
least 1 and at most 2), and each file has one owner (an account). The service enforces
only a global cap: there are at most 2 files in total across all accounts.

The promise is that every account owns at most as many files as its own quota.

Model it with signatures `Account` and `File`, and fields `quota` (account to `one Int`)
and `owner` (file to `one Account`). Check with scope at least 3 for `Account` and
`File` and `4 Int`. Find out whether the promise can break, and if it can, give the
counterexample.
