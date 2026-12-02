-- Number literals (Alloy.lex at 59ba203): hex digits in pairs after `0x`,
-- binary digits after `0b`, and `_` passed over in those two. A decimal
-- number followed by `_` is "Name cannot start with a number".
sig A {}

run Hex { #A = 0x03 } for 3
run HexTooMany { #A = 0x04 } for 3
run Binary { #A = 0b11 } for 3
run BinaryTooMany { #A = 0b100 } for 3
run BinaryUnderscore { #A = 0b1_1 } for 3
run HexUnderscore { #A = 0x_02 } for 3
