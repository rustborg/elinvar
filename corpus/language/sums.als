-- `sum disj` (ExprQt.desugar at 59ba203): `sum disj x, y: e | n` is
-- `sum x, y: e | (x != y) => n else 0`.
sig A {}

check Pairs { #A = 3 implies (sum disj x, y: A | 1) = 6 } for 3 but 5 int
run NotSix { #A = 3 and (sum disj x, y: A | 1) != 6 } for 3 but 5 int
check Single { #A = 1 implies (sum disj x, y: A | 1) = 0 } for 3 but 5 int
