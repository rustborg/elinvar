-- util/boolean as Elinvar reads it (LOGIC.md 15.1): Elinvar's own
-- statement of two truth values as atoms, with the names Alloy's module of
-- that name uses. MIT OR Apache-2.0.
abstract sig Bool {}
one sig True, False extends Bool {}
pred isTrue [b: Bool] { b in True }
pred isFalse [b: Bool] { b in False }
fun Not [b: Bool] : Bool { Bool - b }
fun And [b1, b2: Bool] : Bool { (b1 + b2 in True) => True else False }
fun Or [b1, b2: Bool] : Bool { (True in b1 + b2) => True else False }
fun Xor [b1, b2: Bool] : Bool { (Bool in b1 + b2) => True else False }
fun Nand [b1, b2: Bool] : Bool { (False in b1 + b2) => True else False }
fun Nor [b1, b2: Bool] : Bool { (b1 + b2 in False) => True else False }
