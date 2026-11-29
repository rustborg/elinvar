-- A planted hole (CORPUS.md section 5): access to a document that outlives
-- the user's membership of the group the document was granted to.
-- Elinvar's own; MIT OR Apache-2.0.

sig Group { grants: set Doc }
sig User { member: set Group, access: set Doc }
sig Doc {}

-- The rule as written: every access comes from some group's grant. It
-- forgot to ask that the user is in that group.
pred Granted { all u: User, d: u.access | some grants.d }

-- The rule as meant.
pred GrantedToMember { all u: User, d: u.access | some (u.member & grants.d) }

-- The promise: users reach only what their groups grant.
assert OnlyThroughGroups { access in member.grants }

-- The hole: a user with access to a document granted to a group they are
-- not in.
check { Granted => OnlyThroughGroups } for 3 expect 1

-- The sibling: with the rule as meant, the promise holds.
check { GrantedToMember => OnlyThroughGroups } for 3 expect 0
