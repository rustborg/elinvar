-- util/relation as Elinvar reads it (LOGIC.md 15.1): Elinvar's own
-- statement of the usual properties of a binary relation, with the names
-- and parameters Alloy's module of that name uses. MIT OR Apache-2.0.
fun dom [r: univ->univ] : set univ { r.univ }
fun ran [r: univ->univ] : set univ { univ.r }
pred total [r: univ->univ, s: set univ] { all x: s | some x.r }
pred functional [r: univ->univ, s: set univ] { all x: s | lone x.r }
pred function [r: univ->univ, s: set univ] { all x: s | one x.r }
pred surjective [r: univ->univ, s: set univ] { all x: s | some r.x }
pred injective [r: univ->univ, s: set univ] { all x: s | lone r.x }
pred bijective [r: univ->univ, s: set univ] { all x: s | one r.x }
pred bijection [r: univ->univ, d, c: set univ] { function[r, d] && bijective[r, c] }
pred reflexive [r: univ->univ, s: set univ] { s <: iden in r }
pred irreflexive [r: univ->univ] { no iden & r }
pred symmetric [r: univ->univ] { ~r in r }
pred antisymmetric [r: univ->univ] { ~r & r in iden }
pred transitive [r: univ->univ] { r.r in r }
pred acyclic [r: univ->univ, s: set univ] { all x: s | x !in x.^r }
pred complete [r: univ->univ, s: univ] { all x, y: s | x != y => x->y in r + ~r }
pred preorder [r: univ->univ, s: set univ] { reflexive[r, s] && transitive[r] }
pred equivalence [r: univ->univ, s: set univ] { preorder[r, s] && symmetric[r] }
pred partialOrder [r: univ->univ, s: set univ] { preorder[r, s] && antisymmetric[r] }
pred totalOrder [r: univ->univ, s: set univ] { partialOrder[r, s] && complete[r, s] }
