-- LOGIC.md 15.1: String and string literals. Each command's String is
-- exactly the literals it reads, facts included, or its exact scope.
sig Person { name: String, nick: lone String }
fact { all p: Person | p.name in "ann" + "bob" }

run Two { #Person = 2 and Person.name = "ann" + "bob" } for 3
run Three { #Person.name = 3 } for 3
run Count { #String = 2 } for 3
run Count3 { #String = 3 } for 3
run Padded { #String = 4 } for 3 but exactly 4 String
run Other { some p: Person | p.nick = "cat" } for 3
run OtherCount { #String = 3 and "cat" in String } for 3
check Distinct { "ann" != "bob" } for 3
check NotSo { all p: Person | p.name = "ann" } for 3
check NickOff { no Person.nick or Person.nick in "ann" + "bob" } for 3
run Empty { no String } for 3
