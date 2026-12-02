-- `;` (Alloy.cup at 59ba203): `a ; b` is `a and after b`. The grammar
-- leaves two questions to its conflict resolution: whether `{ a ; b c }` is
-- `(a ; b) and c` or `a ; (b and c)`, which Block and Block2 tell apart, and
-- whether a `|` body reaches past `;`, which BodyStops tells.
var sig S {}

run Block {
  no S ; some S
  no S
} for 2

run Block2 {
  no S ; some S
  some S
} for 2

run Chain { no S ; some S ; no S } for 2

run ChainNever { no S ; some S ; some S and no S } for 2

-- `(all x: S | some x) ; (some S and no S)` has no instance; were the body
-- `some x ; (some S and no S)`, an empty S would be one.
run BodyStops { all x: S | some x ; some S and no S } for 2

run Inside { no S ; some x: S | x in S } for 2

-- `;` is looser than `or`: `(false ; some S) or no S` would be an instance.
run Loosest { some S and no S ; some S or no S } for 2
