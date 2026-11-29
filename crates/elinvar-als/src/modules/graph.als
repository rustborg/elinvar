-- util/graph[node] as Elinvar reads it (LOGIC.md 15.1): Elinvar's own
-- statement of the usual properties of a graph over `node`, with the
-- names and parameters Alloy's module of that name uses. It uses
-- util/relation. MIT OR Apache-2.0.
pred undirected [r: node->node] { symmetric[r] }
pred noSelfLoops [r: node->node] { irreflexive[r] }
pred weaklyConnected [r: node->node] { all n1, n2: node | n1 in n2.*(r + ~r) }
pred stronglyConnected [r: node->node] { all n1, n2: node | n1 in n2.*r }
pred rootedAt [r: node->node, root: node] { node in root.*r }
pred ring [r: node->node] { all n: node | one n.r && rootedAt[r, n] }
pred dag [r: node->node] { acyclic[r, node] }
pred forest [r: node->node] { dag[r] && (all n: node | lone r.n) }
pred tree [r: node->node] { forest[r] && (lone root: node | no r.root) }
pred treeRootedAt [r: node->node, root: node] { forest[r] && rootedAt[r, root] }
fun roots [r: node->node] : set node { node - node.^r }
fun leaves [r: node->node] : set node { node - node.^~r }
fun innerNodes [r: node->node] : set node { node - leaves[r] }
