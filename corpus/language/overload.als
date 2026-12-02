-- LOGIC.md 15.1: predicates and functions of one name and number of
-- parameters are overloads, told apart by the types of the arguments.
sig A { f: set A }
sig B { g: set B }

pred A.big { #this.f > 1 }
pred B.big { some this.g }
fun A.next : set A { this.f }
fun B.next : set B { this.g - this }
pred same[x, y: A] { x.f = y.f }
pred same[x, y: B] { x.g = y.g }

run ReceiverA { some a: A | a.big } for 3
run ReceiverB { some b: B | b.big } for 3
run Fun { some a: A, b: B | some a.next and some b.next } for 3
run SameA { some disj x, y: A | same[x, y] and some x.f } for 3
check SameB { all x, y: B | same[x, y] implies x.g = y.g } for 3
check NotSo { all b: B | b.big implies b in b.next } for 3
-- A's big needs two of f; B's needs one of g.
check Apart { all b: B | some b.g implies b.big } for 3
