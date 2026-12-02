//! Expressions and formulas (LOGIC.md sections 3 to 5).
//!
//! Building never fails (DESIGN.md section 6.4). A method that would make
//! an ill-formed node records the error, with the caller's place, and
//! returns a node without an arity. A node built from an ill-formed part is
//! ill-formed too and records nothing of its own (LOGIC.md section 6).
//!
//! The syntax enums are exhaustive on purpose, unlike other growing types
//! (AGENTS.md law 26): a new operator must fail to compile in every
//! translation and evaluation that does not handle it yet.

use crate::error::{Error, Place};
use crate::relation::{Relation, Variable};
use std::fmt;
use std::sync::Arc;

/// An operator on two expressions.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum BinaryOp {
    /// `a + b`
    Union,
    /// `a & b`
    Intersection,
    /// `a - b`
    Difference,
    /// `a . b`
    Join,
    /// `a -> b`
    Product,
    /// `a ++ b`
    Override,
    /// `s <: a`
    DomainRestriction,
    /// `a :> s`
    RangeRestriction,
}

impl BinaryOp {
    /// How the operator is written.
    pub fn symbol(self) -> &'static str {
        match self {
            BinaryOp::Union => "+",
            BinaryOp::Intersection => "&",
            BinaryOp::Difference => "-",
            BinaryOp::Join => ".",
            BinaryOp::Product => "->",
            BinaryOp::Override => "++",
            BinaryOp::DomainRestriction => "<:",
            BinaryOp::RangeRestriction => ":>",
        }
    }
}

/// An operator on one binary expression.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum UnaryOp {
    /// `~a`
    Transpose,
    /// `^a`
    Closure,
    /// `*a`
    ReflexiveClosure,
}

impl UnaryOp {
    /// How the operator is written.
    pub fn symbol(self) -> &'static str {
        match self {
            UnaryOp::Transpose => "~",
            UnaryOp::Closure => "^",
            UnaryOp::ReflexiveClosure => "*",
        }
    }
}

/// A multiplicity of an expression: `some a`, `no a`, `one a`, `lone a`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Multiplicity {
    /// At least one tuple.
    Some,
    /// No tuple.
    No,
    /// Exactly one tuple.
    One,
    /// At most one tuple.
    Lone,
}

impl Multiplicity {
    /// How it is written.
    pub fn keyword(self) -> &'static str {
        match self {
            Multiplicity::Some => "some",
            Multiplicity::No => "no",
            Multiplicity::One => "one",
            Multiplicity::Lone => "lone",
        }
    }
}

/// A quantifier (LOGIC.md section 4).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Quantifier {
    /// True under every binding.
    All,
    /// True under at least one binding.
    Some,
    /// True under no binding.
    No,
    /// True under exactly one binding.
    One,
    /// True under at most one binding.
    Lone,
}

impl Quantifier {
    /// How it is written.
    pub fn keyword(self) -> &'static str {
        match self {
            Quantifier::All => "all",
            Quantifier::Some => "some",
            Quantifier::No => "no",
            Quantifier::One => "one",
            Quantifier::Lone => "lone",
        }
    }
}

/// A temporal operator on one formula (LOGIC.md section 13.2).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum TemporalOp {
    /// `after F`: in the next state.
    After,
    /// `always F`: now and in every later state.
    Always,
    /// `eventually F`: now or in some later state.
    Eventually,
    /// `before F`: in the previous state, and there is one.
    Before,
    /// `historically F`: now and in every earlier state.
    Historically,
    /// `once F`: now or in some earlier state.
    Once,
}

impl TemporalOp {
    /// How it is written.
    pub fn keyword(self) -> &'static str {
        match self {
            TemporalOp::After => "after",
            TemporalOp::Always => "always",
            TemporalOp::Eventually => "eventually",
            TemporalOp::Before => "before",
            TemporalOp::Historically => "historically",
            TemporalOp::Once => "once",
        }
    }

    /// Whether it looks back in time.
    pub fn is_past(self) -> bool {
        matches!(
            self,
            TemporalOp::Before | TemporalOp::Historically | TemporalOp::Once
        )
    }
}

/// A temporal operator on two formulas (LOGIC.md section 13.2).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum TemporalBinaryOp {
    /// `F until G`
    Until,
    /// `F releases G`
    Releases,
    /// `F since G`
    Since,
    /// `F triggered G`
    Triggered,
}

impl TemporalBinaryOp {
    /// How it is written.
    pub fn keyword(self) -> &'static str {
        match self {
            TemporalBinaryOp::Until => "until",
            TemporalBinaryOp::Releases => "releases",
            TemporalBinaryOp::Since => "since",
            TemporalBinaryOp::Triggered => "triggered",
        }
    }

    /// Whether it looks back in time.
    pub fn is_past(self) -> bool {
        matches!(self, TemporalBinaryOp::Since | TemporalBinaryOp::Triggered)
    }
}

/// How many tuples a declared variable holds (LOGIC.md section 5).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum DeclMult {
    /// Exactly one: an atom, for a variable of arity 1.
    One,
    /// At most one tuple.
    Lone,
    /// At least one tuple.
    Some,
    /// Any number of tuples.
    Set,
}

impl DeclMult {
    /// How it is written.
    pub fn keyword(self) -> &'static str {
        match self {
            DeclMult::One => "one",
            DeclMult::Lone => "lone",
            DeclMult::Some => "some",
            DeclMult::Set => "set",
        }
    }

    /// Whether a set of `n` tuples is allowed.
    pub fn allows(self, n: usize) -> bool {
        match self {
            DeclMult::One => n == 1,
            DeclMult::Lone => n <= 1,
            DeclMult::Some => n >= 1,
            DeclMult::Set => true,
        }
    }
}

/// A declaration `x: e` of one atom, or `x: m e` over sets or relations
/// (LOGIC.md section 5).
#[derive(Clone, Debug)]
pub struct Decl {
    /// The variable it introduces.
    pub var: Variable,
    /// What the variable ranges over.
    pub expr: Expr,
    /// How many tuples it holds.
    pub mult: DeclMult,
}

impl Decl {
    /// `var: expr`, for one atom.
    pub fn new(var: &Variable, expr: &Expr) -> Decl {
        Decl::with(var, DeclMult::One, expr)
    }

    /// `var: mult expr`.
    pub fn with(var: &Variable, mult: DeclMult, expr: &Expr) -> Decl {
        Decl {
            var: var.clone(),
            expr: expr.clone(),
            mult,
        }
    }

    /// Whether it declares one atom, not a set or a relation.
    pub fn is_first_order(&self) -> bool {
        self.mult == DeclMult::One && self.var.arity() == 1
    }
}

/// What an expression is made of.
#[derive(Clone, Debug)]
pub enum ExprKind {
    /// A relation.
    Relation(Relation),
    /// A variable.
    Variable(Variable),
    /// `none`
    None,
    /// `univ`
    Univ,
    /// `iden`
    Iden,
    /// A binary operator.
    Binary(BinaryOp, Expr, Expr),
    /// A unary operator.
    Unary(UnaryOp, Expr),
    /// `{x1: e1, ..., xm: em | F}`
    Comprehension(Vec<Decl>, Formula),
    /// `F => a else b`
    IfThenElse(Formula, Expr, Expr),
    /// `e'`: the value in the next state (LOGIC.md 13.2).
    Prime(Expr),
    /// `Int[n]`: the integer atom of `n`'s value (LOGIC.md 16.3).
    IntToSet(IntExpr),
}

pub(crate) struct ExprNode {
    pub(crate) kind: ExprKind,
    pub(crate) arity: Option<usize>,
    pub(crate) errors: Vec<Error>,
    pub(crate) place: Place,
}

/// An expression: an immutable value, cheap to clone and share.
#[derive(Clone)]
pub struct Expr(pub(crate) Arc<ExprNode>);

/// What a formula is made of.
#[derive(Clone, Debug)]
pub enum FormulaKind {
    /// `true` or `false`
    Constant(bool),
    /// `a in b`
    Subset(Expr, Expr),
    /// `a = b`
    Equal(Expr, Expr),
    /// `some a`, `no a`, `one a`, `lone a`
    Multiplicity(Multiplicity, Expr),
    /// `not F`
    Not(Formula),
    /// `F and G and ...`; true when empty.
    And(Vec<Formula>),
    /// `F or G or ...`; false when empty.
    Or(Vec<Formula>),
    /// `F implies G`
    Implies(Formula, Formula),
    /// `F iff G`
    Iff(Formula, Formula),
    /// `q x1: e1, ..., xm: em | F`
    Quantified(Quantifier, Vec<Decl>, Formula),
    /// `after F`, `always F`, and the other unary temporal operators.
    Temporal(TemporalOp, Formula),
    /// `F until G`, and the other binary temporal operators.
    TemporalBinary(TemporalBinaryOp, Formula, Formula),
    /// `a < b`, and the other comparisons of integers (LOGIC.md 16.3).
    IntCompare(IntComparison, IntExpr, IntExpr),
}

/// An operator on two integers (LOGIC.md 16.2).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[non_exhaustive]
pub enum IntOp {
    /// `a + b`
    Plus,
    /// `a - b`
    Minus,
    /// `a * b`
    Times,
    /// `a / b`, rounded toward zero
    Divide,
    /// `a % b`, with the sign of `a`
    Remainder,
    /// `a << b`
    ShiftLeft,
    /// `a >> b`, filling with the sign of `a`
    ShiftRight,
    /// `a >>> b`, filling with zeros
    UnsignedShiftRight,
}

impl IntOp {
    /// How it is written.
    pub fn symbol(self) -> &'static str {
        match self {
            IntOp::Plus => "+",
            IntOp::Minus => "-",
            IntOp::Times => "*",
            IntOp::Divide => "/",
            IntOp::Remainder => "%",
            IntOp::ShiftLeft => "<<",
            IntOp::ShiftRight => ">>",
            IntOp::UnsignedShiftRight => ">>>",
        }
    }
}

/// A comparison of two integers (LOGIC.md 16.3).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum IntComparison {
    /// `a = b`
    Equal,
    /// `a < b`
    Less,
    /// `a =< b`
    LessOrEqual,
    /// `a > b`
    Greater,
    /// `a >= b`
    GreaterOrEqual,
}

impl IntComparison {
    /// How it is written.
    pub fn symbol(self) -> &'static str {
        match self {
            IntComparison::Equal => "=",
            IntComparison::Less => "<",
            IntComparison::LessOrEqual => "=<",
            IntComparison::Greater => ">",
            IntComparison::GreaterOrEqual => ">=",
        }
    }

    /// Whether it holds of two values.
    pub fn holds(self, a: i64, b: i64) -> bool {
        match self {
            IntComparison::Equal => a == b,
            IntComparison::Less => a < b,
            IntComparison::LessOrEqual => a <= b,
            IntComparison::Greater => a > b,
            IntComparison::GreaterOrEqual => a >= b,
        }
    }
}

/// What an integer expression is made of (LOGIC.md 16.2).
#[derive(Clone, Debug)]
pub enum IntExprKind {
    /// A number.
    Constant(i64),
    /// `#e`
    Count(Expr),
    /// `sum e`: the integers of a set's integer atoms, added.
    Sum(Expr),
    /// `a op b`
    Binary(IntOp, IntExpr, IntExpr),
    /// `-a`
    Negate(IntExpr),
    /// `F => a else b`
    IfThenElse(Formula, IntExpr, IntExpr),
    /// `sum x1: e1, ..., xm: em | n`
    SumOver(Vec<Decl>, IntExpr),
}

pub(crate) struct IntNode {
    pub(crate) kind: IntExprKind,
    pub(crate) well_formed: bool,
    pub(crate) errors: Vec<Error>,
    pub(crate) place: Place,
}

/// An integer expression: an immutable value, cheap to clone and share.
#[derive(Clone)]
pub struct IntExpr(pub(crate) Arc<IntNode>);

fn int_node(kind: IntExprKind, well_formed: bool, errors: Vec<Error>, place: Place) -> IntExpr {
    IntExpr(Arc::new(IntNode {
        kind,
        well_formed,
        errors,
        place,
    }))
}

impl IntExpr {
    /// The number `k`.
    #[track_caller]
    pub fn constant(k: i64) -> IntExpr {
        int_node(IntExprKind::Constant(k), true, Vec::new(), Place::caller())
    }

    /// Whether this integer expression and all its parts are well formed.
    pub fn is_well_formed(&self) -> bool {
        self.0.well_formed
    }

    /// What it is made of.
    pub fn kind(&self) -> &IntExprKind {
        &self.0.kind
    }

    /// Where it was built.
    pub fn place(&self) -> &Place {
        &self.0.place
    }

    /// The errors recorded when this node was built, not its parts'.
    pub fn own_errors(&self) -> &[Error] {
        &self.0.errors
    }

    /// The same node, at another place, as [`Expr::placed`].
    pub fn placed(&self, place: Place) -> IntExpr {
        let errors = self
            .0
            .errors
            .iter()
            .map(|e| e.clone().at(place.clone()))
            .collect();
        int_node(self.0.kind.clone(), self.0.well_formed, errors, place)
    }

    pub(crate) fn node_id(&self) -> usize {
        Arc::as_ptr(&self.0) as usize
    }

    #[track_caller]
    fn binary(&self, op: IntOp, other: &IntExpr) -> IntExpr {
        int_node(
            IntExprKind::Binary(op, self.clone(), other.clone()),
            self.is_well_formed() && other.is_well_formed(),
            Vec::new(),
            Place::caller(),
        )
    }

    /// `self op other`, for any operator.
    #[track_caller]
    pub fn apply(&self, op: IntOp, other: &IntExpr) -> IntExpr {
        self.binary(op, other)
    }

    /// `self + other`
    #[track_caller]
    pub fn plus(&self, other: &IntExpr) -> IntExpr {
        self.binary(IntOp::Plus, other)
    }

    /// `self - other`
    #[track_caller]
    pub fn minus(&self, other: &IntExpr) -> IntExpr {
        self.binary(IntOp::Minus, other)
    }

    /// `self * other`
    #[track_caller]
    pub fn times(&self, other: &IntExpr) -> IntExpr {
        self.binary(IntOp::Times, other)
    }

    /// `self / other`
    #[track_caller]
    pub fn divide(&self, other: &IntExpr) -> IntExpr {
        self.binary(IntOp::Divide, other)
    }

    /// `self % other`
    #[track_caller]
    pub fn remainder(&self, other: &IntExpr) -> IntExpr {
        self.binary(IntOp::Remainder, other)
    }

    /// `self << other`
    #[track_caller]
    pub fn shift_left(&self, other: &IntExpr) -> IntExpr {
        self.binary(IntOp::ShiftLeft, other)
    }

    /// `self >> other`, filling with the sign of `self`
    #[track_caller]
    pub fn shift_right(&self, other: &IntExpr) -> IntExpr {
        self.binary(IntOp::ShiftRight, other)
    }

    /// `self >>> other`, filling with zeros
    #[track_caller]
    pub fn unsigned_shift_right(&self, other: &IntExpr) -> IntExpr {
        self.binary(IntOp::UnsignedShiftRight, other)
    }

    /// `-self`
    #[track_caller]
    pub fn negate(&self) -> IntExpr {
        int_node(
            IntExprKind::Negate(self.clone()),
            self.is_well_formed(),
            Vec::new(),
            Place::caller(),
        )
    }

    /// `condition => then else otherwise`
    #[track_caller]
    pub fn if_then_else(condition: &Formula, then: &IntExpr, otherwise: &IntExpr) -> IntExpr {
        int_node(
            IntExprKind::IfThenElse(condition.clone(), then.clone(), otherwise.clone()),
            condition.is_well_formed() && then.is_well_formed() && otherwise.is_well_formed(),
            Vec::new(),
            Place::caller(),
        )
    }

    /// `sum x1: e1, ..., xm: em | body`, over atoms.
    #[track_caller]
    pub fn sum_over(decls: Vec<Decl>, body: &IntExpr) -> IntExpr {
        let place = Place::caller();
        let (ok, errors) = check_decls(&decls, &place, Some("a sum"));
        int_node(
            IntExprKind::SumOver(decls, body.clone()),
            ok && body.is_well_formed(),
            errors,
            place,
        )
    }

    #[track_caller]
    fn compare(&self, op: IntComparison, other: &IntExpr) -> Formula {
        formula_node(
            FormulaKind::IntCompare(op, self.clone(), other.clone()),
            self.is_well_formed() && other.is_well_formed(),
            Vec::new(),
            Place::caller(),
        )
    }

    /// `self op other`, for any comparison.
    #[track_caller]
    pub fn compare_with(&self, op: IntComparison, other: &IntExpr) -> Formula {
        self.compare(op, other)
    }

    /// `self = other`
    #[track_caller]
    pub fn equals(&self, other: &IntExpr) -> Formula {
        self.compare(IntComparison::Equal, other)
    }

    /// `self < other`
    #[track_caller]
    pub fn lt(&self, other: &IntExpr) -> Formula {
        self.compare(IntComparison::Less, other)
    }

    /// `self =< other`
    #[track_caller]
    pub fn lte(&self, other: &IntExpr) -> Formula {
        self.compare(IntComparison::LessOrEqual, other)
    }

    /// `self > other`
    #[track_caller]
    pub fn gt(&self, other: &IntExpr) -> Formula {
        self.compare(IntComparison::Greater, other)
    }

    /// `self >= other`
    #[track_caller]
    pub fn gte(&self, other: &IntExpr) -> Formula {
        self.compare(IntComparison::GreaterOrEqual, other)
    }

    /// `Int[self]`, the set of the integer atom of its value.
    #[track_caller]
    pub fn to_set(&self) -> Expr {
        let arity = self.is_well_formed().then_some(1);
        expr_node(
            ExprKind::IntToSet(self.clone()),
            arity,
            Vec::new(),
            Place::caller(),
        )
    }
}

pub(crate) struct FormulaNode {
    pub(crate) kind: FormulaKind,
    pub(crate) well_formed: bool,
    pub(crate) errors: Vec<Error>,
    pub(crate) place: Place,
}

/// A formula: an immutable value, cheap to clone and share.
#[derive(Clone)]
pub struct Formula(pub(crate) Arc<FormulaNode>);

fn expr_node(kind: ExprKind, arity: Option<usize>, errors: Vec<Error>, place: Place) -> Expr {
    Expr(Arc::new(ExprNode {
        kind,
        arity,
        errors,
        place,
    }))
}

fn formula_node(kind: FormulaKind, well_formed: bool, errors: Vec<Error>, place: Place) -> Formula {
    Formula(Arc::new(FormulaNode {
        kind,
        well_formed,
        errors,
        place,
    }))
}

/// Checks a list of declarations: one or more, an atom's over a set, and a
/// set's or relation's over an expression of its arity; in a comprehension
/// or a sum, named by `atoms_only`, atoms only. Returns whether all parts
/// are well formed, and the errors of this node.
fn check_decls(decls: &[Decl], place: &Place, atoms_only: Option<&str>) -> (bool, Vec<Error>) {
    let mut errors = Vec::new();
    let mut parts_ok = true;
    if decls.is_empty() {
        errors.push(
            Error::new("logic.no_declarations", "a quantifier with no declarations")
                .at(place.clone()),
        );
    }
    for d in decls {
        let Some(k) = d.expr.arity() else {
            parts_ok = false;
            continue;
        };
        if d.is_first_order() {
            if k != 1 {
                errors.push(
                    Error::new(
                        "arity.not_a_set",
                        format!("`{}` is declared over an expression of arity {k}", d.var),
                    )
                    .at(place.clone()),
                );
            }
        } else if let Some(within) = atoms_only {
            errors.push(
                Error::new(
                    "logic.higher_order",
                    format!("`{}` is declared over sets or relations in {within}", d.var),
                )
                .at(place.clone()),
            );
        } else if k != d.var.arity() {
            errors.push(
                Error::new(
                    "arity.mismatch",
                    format!(
                        "`{}` of arity {} is declared over an expression of arity {k}",
                        d.var,
                        d.var.arity()
                    ),
                )
                .at(place.clone()),
            );
        }
    }
    (parts_ok && errors.is_empty(), errors)
}

impl Expr {
    /// The relation as an expression. A relation of arity 0 gives an
    /// ill-formed expression (`arity.zero`).
    #[track_caller]
    pub fn relation(r: &Relation) -> Expr {
        let place = Place::caller();
        if r.arity() == 0 {
            let e = Error::new("arity.zero", format!("the relation `{r}` has arity 0"))
                .at(r.place().clone());
            return expr_node(ExprKind::Relation(r.clone()), None, vec![e], place);
        }
        expr_node(
            ExprKind::Relation(r.clone()),
            Some(r.arity()),
            Vec::new(),
            place,
        )
    }

    /// The variable as an expression, of its arity.
    #[track_caller]
    pub fn variable(v: &Variable) -> Expr {
        let place = Place::caller();
        if v.arity() == 0 {
            let e = Error::new("arity.zero", format!("the variable `{v}` has arity 0"))
                .at(place.clone());
            return expr_node(ExprKind::Variable(v.clone()), None, vec![e], place);
        }
        expr_node(
            ExprKind::Variable(v.clone()),
            Some(v.arity()),
            Vec::new(),
            place,
        )
    }

    /// `none`, the empty set.
    #[track_caller]
    pub fn none() -> Expr {
        expr_node(ExprKind::None, Some(1), Vec::new(), Place::caller())
    }

    /// `univ`, every atom.
    #[track_caller]
    pub fn univ() -> Expr {
        expr_node(ExprKind::Univ, Some(1), Vec::new(), Place::caller())
    }

    /// `iden`, every pair of an atom with itself.
    #[track_caller]
    pub fn iden() -> Expr {
        expr_node(ExprKind::Iden, Some(2), Vec::new(), Place::caller())
    }

    /// The arity, or `None` if the expression is ill-formed.
    pub fn arity(&self) -> Option<usize> {
        self.0.arity
    }

    /// What the expression is made of.
    pub fn kind(&self) -> &ExprKind {
        &self.0.kind
    }

    /// Where it was built.
    pub fn place(&self) -> &Place {
        &self.0.place
    }

    /// The errors recorded when this node was built, not its parts'.
    pub fn own_errors(&self) -> &[Error] {
        &self.0.errors
    }

    /// The same node, at another place: for a node built from model text,
    /// the place in the text. Errors recorded at this node move with it.
    pub fn placed(&self, place: Place) -> Expr {
        let errors = self
            .0
            .errors
            .iter()
            .map(|e| e.clone().at(place.clone()))
            .collect();
        expr_node(self.0.kind.clone(), self.0.arity, errors, place)
    }

    /// Whether two handles are the same node.
    pub fn same_node(&self, other: &Expr) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }

    pub(crate) fn node_id(&self) -> usize {
        Arc::as_ptr(&self.0) as usize
    }

    #[track_caller]
    fn binary(&self, op: BinaryOp, other: &Expr) -> Expr {
        let place = Place::caller();
        let kind = ExprKind::Binary(op, self.clone(), other.clone());
        let (Some(a), Some(b)) = (self.arity(), other.arity()) else {
            return expr_node(kind, None, Vec::new(), place);
        };
        let arity = match op {
            BinaryOp::Union
            | BinaryOp::Intersection
            | BinaryOp::Difference
            | BinaryOp::Override => {
                if a == b {
                    Ok(a)
                } else {
                    Err(Error::new(
                        "arity.mismatch",
                        format!("`{}` of arities {a} and {b}", op.symbol()),
                    ))
                }
            }
            BinaryOp::Join => {
                if a + b > 2 {
                    Ok(a + b - 2)
                } else {
                    Err(Error::new("arity.join", "a join of two sets"))
                }
            }
            BinaryOp::Product => Ok(a + b),
            BinaryOp::DomainRestriction => {
                if a == 1 {
                    Ok(b)
                } else {
                    Err(Error::new(
                        "arity.not_a_set",
                        format!("the left side of `<:` has arity {a}"),
                    ))
                }
            }
            BinaryOp::RangeRestriction => {
                if b == 1 {
                    Ok(a)
                } else {
                    Err(Error::new(
                        "arity.not_a_set",
                        format!("the right side of `:>` has arity {b}"),
                    ))
                }
            }
        };
        match arity {
            Ok(k) => expr_node(kind, Some(k), Vec::new(), place),
            Err(e) => {
                let e = e.at(place.clone());
                expr_node(kind, None, vec![e], place)
            }
        }
    }

    #[track_caller]
    fn unary(&self, op: UnaryOp) -> Expr {
        let place = Place::caller();
        let kind = ExprKind::Unary(op, self.clone());
        match self.arity() {
            None => expr_node(kind, None, Vec::new(), place),
            Some(2) => expr_node(kind, Some(2), Vec::new(), place),
            Some(k) => {
                let e = Error::new(
                    "arity.not_binary",
                    format!("`{}` on an expression of arity {k}", op.symbol()),
                )
                .at(place.clone());
                expr_node(kind, None, vec![e], place)
            }
        }
    }

    /// `self op other`, for any binary operator.
    #[track_caller]
    pub fn apply_binary(&self, op: BinaryOp, other: &Expr) -> Expr {
        self.binary(op, other)
    }

    /// `op self`, for any unary operator.
    #[track_caller]
    pub fn apply_unary(&self, op: UnaryOp) -> Expr {
        self.unary(op)
    }

    /// `m self`, for any multiplicity.
    #[track_caller]
    pub fn apply_multiplicity(&self, m: Multiplicity) -> Formula {
        self.multiplicity(m)
    }

    /// `self + other`
    #[track_caller]
    pub fn union(&self, other: &Expr) -> Expr {
        self.binary(BinaryOp::Union, other)
    }

    /// `self & other`
    #[track_caller]
    pub fn intersection(&self, other: &Expr) -> Expr {
        self.binary(BinaryOp::Intersection, other)
    }

    /// `self - other`
    #[track_caller]
    pub fn difference(&self, other: &Expr) -> Expr {
        self.binary(BinaryOp::Difference, other)
    }

    /// `self . other`
    #[track_caller]
    pub fn join(&self, other: &Expr) -> Expr {
        self.binary(BinaryOp::Join, other)
    }

    /// `self -> other`
    #[track_caller]
    pub fn product(&self, other: &Expr) -> Expr {
        self.binary(BinaryOp::Product, other)
    }

    /// `self ++ other`
    #[track_caller]
    pub fn override_with(&self, other: &Expr) -> Expr {
        self.binary(BinaryOp::Override, other)
    }

    /// `self <: other`, with `self` the set.
    #[track_caller]
    pub fn domain_restriction(&self, other: &Expr) -> Expr {
        self.binary(BinaryOp::DomainRestriction, other)
    }

    /// `self :> other`, with `other` the set.
    #[track_caller]
    pub fn range_restriction(&self, other: &Expr) -> Expr {
        self.binary(BinaryOp::RangeRestriction, other)
    }

    /// `self'`, the value in the next state.
    #[track_caller]
    pub fn prime(&self) -> Expr {
        expr_node(
            ExprKind::Prime(self.clone()),
            self.arity(),
            Vec::new(),
            Place::caller(),
        )
    }

    /// `~self`
    #[track_caller]
    pub fn transpose(&self) -> Expr {
        self.unary(UnaryOp::Transpose)
    }

    /// `^self`
    #[track_caller]
    pub fn closure(&self) -> Expr {
        self.unary(UnaryOp::Closure)
    }

    /// `*self`
    #[track_caller]
    pub fn reflexive_closure(&self) -> Expr {
        self.unary(UnaryOp::ReflexiveClosure)
    }

    /// `{x1: e1, ..., xm: em | formula}`, of arity `m`.
    #[track_caller]
    pub fn comprehension(decls: Vec<Decl>, formula: &Formula) -> Expr {
        let place = Place::caller();
        let (ok, errors) = check_decls(&decls, &place, Some("a comprehension"));
        let arity = (ok && formula.is_well_formed()).then_some(decls.len());
        expr_node(
            ExprKind::Comprehension(decls, formula.clone()),
            arity,
            errors,
            place,
        )
    }

    /// `condition => then else otherwise`
    #[track_caller]
    pub fn if_then_else(condition: &Formula, then: &Expr, otherwise: &Expr) -> Expr {
        let place = Place::caller();
        let kind = ExprKind::IfThenElse(condition.clone(), then.clone(), otherwise.clone());
        let (Some(a), Some(b)) = (then.arity(), otherwise.arity()) else {
            return expr_node(kind, None, Vec::new(), place);
        };
        if a != b {
            let e = Error::new(
                "arity.mismatch",
                format!("`=> else` with branches of arities {a} and {b}"),
            )
            .at(place.clone());
            return expr_node(kind, None, vec![e], place);
        }
        let arity = condition.is_well_formed().then_some(a);
        expr_node(kind, arity, Vec::new(), place)
    }

    #[track_caller]
    fn compare(&self, other: &Expr, equal: bool) -> Formula {
        let place = Place::caller();
        let kind = if equal {
            FormulaKind::Equal(self.clone(), other.clone())
        } else {
            FormulaKind::Subset(self.clone(), other.clone())
        };
        let (Some(a), Some(b)) = (self.arity(), other.arity()) else {
            return formula_node(kind, false, Vec::new(), place);
        };
        if a != b {
            let op = if equal { "=" } else { "in" };
            let e = Error::new("arity.mismatch", format!("`{op}` of arities {a} and {b}"))
                .at(place.clone());
            return formula_node(kind, false, vec![e], place);
        }
        formula_node(kind, true, Vec::new(), place)
    }

    /// `self in other`
    #[track_caller]
    pub fn is_in(&self, other: &Expr) -> Formula {
        self.compare(other, false)
    }

    /// `self = other`
    #[track_caller]
    pub fn equals(&self, other: &Expr) -> Formula {
        self.compare(other, true)
    }

    #[track_caller]
    fn multiplicity(&self, m: Multiplicity) -> Formula {
        formula_node(
            FormulaKind::Multiplicity(m, self.clone()),
            self.arity().is_some(),
            Vec::new(),
            Place::caller(),
        )
    }

    /// `#self`, the number of its tuples (LOGIC.md 16.2).
    #[track_caller]
    pub fn count(&self) -> IntExpr {
        int_node(
            IntExprKind::Count(self.clone()),
            self.arity().is_some(),
            Vec::new(),
            Place::caller(),
        )
    }

    /// `sum self`, the integers of a set's integer atoms, added
    /// (LOGIC.md 16.2).
    #[track_caller]
    pub fn sum(&self) -> IntExpr {
        let place = Place::caller();
        let kind = IntExprKind::Sum(self.clone());
        match self.arity() {
            None => int_node(kind, false, Vec::new(), place),
            Some(1) => int_node(kind, true, Vec::new(), place),
            Some(k) => {
                let e = Error::new(
                    "arity.not_a_set",
                    format!("`sum` of an expression of arity {k}"),
                )
                .at(place.clone());
                int_node(kind, false, vec![e], place)
            }
        }
    }

    /// `some self`
    #[track_caller]
    pub fn some(&self) -> Formula {
        self.multiplicity(Multiplicity::Some)
    }

    /// `no self`
    #[track_caller]
    pub fn no(&self) -> Formula {
        self.multiplicity(Multiplicity::No)
    }

    /// `one self`
    #[track_caller]
    pub fn one(&self) -> Formula {
        self.multiplicity(Multiplicity::One)
    }

    /// `lone self`
    #[track_caller]
    pub fn lone(&self) -> Formula {
        self.multiplicity(Multiplicity::Lone)
    }
}

impl From<&Relation> for Expr {
    #[track_caller]
    fn from(r: &Relation) -> Expr {
        Expr::relation(r)
    }
}

impl From<&Variable> for Expr {
    #[track_caller]
    fn from(v: &Variable) -> Expr {
        Expr::variable(v)
    }
}

impl Formula {
    /// `true` or `false`.
    #[track_caller]
    pub fn constant(value: bool) -> Formula {
        formula_node(
            FormulaKind::Constant(value),
            true,
            Vec::new(),
            Place::caller(),
        )
    }

    /// `true`
    #[track_caller]
    pub fn truth() -> Formula {
        Formula::constant(true)
    }

    /// `false`
    #[track_caller]
    pub fn falsity() -> Formula {
        Formula::constant(false)
    }

    /// Whether this formula and all its parts are well formed.
    pub fn is_well_formed(&self) -> bool {
        self.0.well_formed
    }

    /// What the formula is made of.
    pub fn kind(&self) -> &FormulaKind {
        &self.0.kind
    }

    /// Where it was built.
    pub fn place(&self) -> &Place {
        &self.0.place
    }

    /// The errors recorded when this node was built, not its parts'.
    pub fn own_errors(&self) -> &[Error] {
        &self.0.errors
    }

    /// The same node, at another place, as [`Expr::placed`].
    pub fn placed(&self, place: Place) -> Formula {
        let errors = self
            .0
            .errors
            .iter()
            .map(|e| e.clone().at(place.clone()))
            .collect();
        formula_node(self.0.kind.clone(), self.0.well_formed, errors, place)
    }

    /// Whether two handles are the same node.
    pub fn same_node(&self, other: &Formula) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }

    pub(crate) fn node_id(&self) -> usize {
        Arc::as_ptr(&self.0) as usize
    }

    /// `not self`
    #[track_caller]
    pub fn not(&self) -> Formula {
        formula_node(
            FormulaKind::Not(self.clone()),
            self.is_well_formed(),
            Vec::new(),
            Place::caller(),
        )
    }

    /// `self and other`
    #[track_caller]
    pub fn and(&self, other: &Formula) -> Formula {
        Formula::and_all([self.clone(), other.clone()])
    }

    /// `self or other`
    #[track_caller]
    pub fn or(&self, other: &Formula) -> Formula {
        Formula::or_all([self.clone(), other.clone()])
    }

    /// The conjunction of any number of formulas; true when there are none.
    #[track_caller]
    pub fn and_all(formulas: impl IntoIterator<Item = Formula>) -> Formula {
        let fs: Vec<Formula> = formulas.into_iter().collect();
        let ok = fs.iter().all(Formula::is_well_formed);
        formula_node(FormulaKind::And(fs), ok, Vec::new(), Place::caller())
    }

    /// The disjunction of any number of formulas; false when there are none.
    #[track_caller]
    pub fn or_all(formulas: impl IntoIterator<Item = Formula>) -> Formula {
        let fs: Vec<Formula> = formulas.into_iter().collect();
        let ok = fs.iter().all(Formula::is_well_formed);
        formula_node(FormulaKind::Or(fs), ok, Vec::new(), Place::caller())
    }

    /// `self implies other`
    #[track_caller]
    pub fn implies(&self, other: &Formula) -> Formula {
        formula_node(
            FormulaKind::Implies(self.clone(), other.clone()),
            self.is_well_formed() && other.is_well_formed(),
            Vec::new(),
            Place::caller(),
        )
    }

    /// `self iff other`
    #[track_caller]
    pub fn iff(&self, other: &Formula) -> Formula {
        formula_node(
            FormulaKind::Iff(self.clone(), other.clone()),
            self.is_well_formed() && other.is_well_formed(),
            Vec::new(),
            Place::caller(),
        )
    }

    /// `q x1: e1, ..., xm: em | body`
    #[track_caller]
    pub fn quantified(q: Quantifier, decls: Vec<Decl>, body: &Formula) -> Formula {
        let place = Place::caller();
        let (ok, errors) = check_decls(&decls, &place, None);
        formula_node(
            FormulaKind::Quantified(q, decls, body.clone()),
            ok && body.is_well_formed(),
            errors,
            place,
        )
    }

    /// `op self`, for a unary temporal operator.
    #[track_caller]
    pub fn temporal(&self, op: TemporalOp) -> Formula {
        formula_node(
            FormulaKind::Temporal(op, self.clone()),
            self.is_well_formed(),
            Vec::new(),
            Place::caller(),
        )
    }

    /// `self op other`, for a binary temporal operator.
    #[track_caller]
    pub fn temporal_binary(&self, op: TemporalBinaryOp, other: &Formula) -> Formula {
        formula_node(
            FormulaKind::TemporalBinary(op, self.clone(), other.clone()),
            self.is_well_formed() && other.is_well_formed(),
            Vec::new(),
            Place::caller(),
        )
    }

    /// `after self`
    #[track_caller]
    pub fn after(&self) -> Formula {
        self.temporal(TemporalOp::After)
    }

    /// `always self`
    #[track_caller]
    pub fn always(&self) -> Formula {
        self.temporal(TemporalOp::Always)
    }

    /// `eventually self`
    #[track_caller]
    pub fn eventually(&self) -> Formula {
        self.temporal(TemporalOp::Eventually)
    }

    /// `before self`
    #[track_caller]
    pub fn before(&self) -> Formula {
        self.temporal(TemporalOp::Before)
    }

    /// `historically self`
    #[track_caller]
    pub fn historically(&self) -> Formula {
        self.temporal(TemporalOp::Historically)
    }

    /// `once self`
    #[track_caller]
    pub fn once(&self) -> Formula {
        self.temporal(TemporalOp::Once)
    }

    /// `self until other`
    #[track_caller]
    pub fn until(&self, other: &Formula) -> Formula {
        self.temporal_binary(TemporalBinaryOp::Until, other)
    }

    /// `self releases other`
    #[track_caller]
    pub fn releases(&self, other: &Formula) -> Formula {
        self.temporal_binary(TemporalBinaryOp::Releases, other)
    }

    /// `self since other`
    #[track_caller]
    pub fn since(&self, other: &Formula) -> Formula {
        self.temporal_binary(TemporalBinaryOp::Since, other)
    }

    /// `self triggered other`
    #[track_caller]
    pub fn triggered(&self, other: &Formula) -> Formula {
        self.temporal_binary(TemporalBinaryOp::Triggered, other)
    }

    /// The greatest number of past operators nested in one another
    /// (LOGIC.md 13.3).
    pub fn past_depth(&self) -> usize {
        past_depth_formula(self)
    }

    /// Whether the formula has a temporal operator or a prime.
    pub fn is_temporal(&self) -> bool {
        temporal_formula(self)
    }

    /// `all x1: e1, ..., xm: em | body`
    #[track_caller]
    pub fn all(decls: Vec<Decl>, body: &Formula) -> Formula {
        Formula::quantified(Quantifier::All, decls, body)
    }

    /// `some x1: e1, ..., xm: em | body`
    #[track_caller]
    pub fn some(decls: Vec<Decl>, body: &Formula) -> Formula {
        Formula::quantified(Quantifier::Some, decls, body)
    }

    /// `no x1: e1, ..., xm: em | body`
    #[track_caller]
    pub fn no(decls: Vec<Decl>, body: &Formula) -> Formula {
        Formula::quantified(Quantifier::No, decls, body)
    }

    /// `one x1: e1, ..., xm: em | body`
    #[track_caller]
    pub fn one(decls: Vec<Decl>, body: &Formula) -> Formula {
        Formula::quantified(Quantifier::One, decls, body)
    }

    /// `lone x1: e1, ..., xm: em | body`
    #[track_caller]
    pub fn lone(decls: Vec<Decl>, body: &Formula) -> Formula {
        Formula::quantified(Quantifier::Lone, decls, body)
    }
}

pub(crate) fn past_depth_expr(e: &Expr) -> usize {
    match e.kind() {
        ExprKind::Binary(_, a, b) => past_depth_expr(a).max(past_depth_expr(b)),
        ExprKind::Unary(_, a) | ExprKind::Prime(a) => past_depth_expr(a),
        ExprKind::Comprehension(decls, body) => decls
            .iter()
            .map(|d| past_depth_expr(&d.expr))
            .fold(past_depth_formula(body), usize::max),
        ExprKind::IfThenElse(c, a, b) => past_depth_formula(c)
            .max(past_depth_expr(a))
            .max(past_depth_expr(b)),
        ExprKind::IntToSet(n) => past_depth_int(n),
        ExprKind::Relation(_)
        | ExprKind::Variable(_)
        | ExprKind::None
        | ExprKind::Univ
        | ExprKind::Iden => 0,
    }
}

fn past_depth_formula(f: &Formula) -> usize {
    match f.kind() {
        FormulaKind::Constant(_) => 0,
        FormulaKind::Subset(a, b) | FormulaKind::Equal(a, b) => {
            past_depth_expr(a).max(past_depth_expr(b))
        }
        FormulaKind::Multiplicity(_, a) => past_depth_expr(a),
        FormulaKind::Not(g) => past_depth_formula(g),
        FormulaKind::And(fs) | FormulaKind::Or(fs) => {
            fs.iter().map(past_depth_formula).max().unwrap_or(0)
        }
        FormulaKind::Implies(a, b) | FormulaKind::Iff(a, b) => {
            past_depth_formula(a).max(past_depth_formula(b))
        }
        FormulaKind::Quantified(_, decls, body) => decls
            .iter()
            .map(|d| past_depth_expr(&d.expr))
            .fold(past_depth_formula(body), usize::max),
        FormulaKind::Temporal(op, g) => past_depth_formula(g) + usize::from(op.is_past()),
        FormulaKind::TemporalBinary(op, a, b) => {
            past_depth_formula(a).max(past_depth_formula(b)) + usize::from(op.is_past())
        }
        FormulaKind::IntCompare(_, a, b) => past_depth_int(a).max(past_depth_int(b)),
    }
}

pub(crate) fn past_depth_int(n: &IntExpr) -> usize {
    match n.kind() {
        IntExprKind::Constant(_) => 0,
        IntExprKind::Count(e) | IntExprKind::Sum(e) => past_depth_expr(e),
        IntExprKind::Binary(_, a, b) => past_depth_int(a).max(past_depth_int(b)),
        IntExprKind::Negate(a) => past_depth_int(a),
        IntExprKind::IfThenElse(c, a, b) => past_depth_formula(c)
            .max(past_depth_int(a))
            .max(past_depth_int(b)),
        IntExprKind::SumOver(decls, body) => decls
            .iter()
            .map(|d| past_depth_expr(&d.expr))
            .fold(past_depth_int(body), usize::max),
    }
}

fn temporal_int(n: &IntExpr) -> bool {
    match n.kind() {
        IntExprKind::Constant(_) => false,
        IntExprKind::Count(e) | IntExprKind::Sum(e) => temporal_expr(e),
        IntExprKind::Binary(_, a, b) => temporal_int(a) || temporal_int(b),
        IntExprKind::Negate(a) => temporal_int(a),
        IntExprKind::IfThenElse(c, a, b) => {
            temporal_formula(c) || temporal_int(a) || temporal_int(b)
        }
        IntExprKind::SumOver(decls, body) => {
            decls.iter().any(|d| temporal_expr(&d.expr)) || temporal_int(body)
        }
    }
}

fn temporal_expr(e: &Expr) -> bool {
    match e.kind() {
        ExprKind::Prime(_) => true,
        ExprKind::Binary(_, a, b) => temporal_expr(a) || temporal_expr(b),
        ExprKind::Unary(_, a) => temporal_expr(a),
        ExprKind::Comprehension(decls, body) => {
            decls.iter().any(|d| temporal_expr(&d.expr)) || temporal_formula(body)
        }
        ExprKind::IfThenElse(c, a, b) => {
            temporal_formula(c) || temporal_expr(a) || temporal_expr(b)
        }
        ExprKind::IntToSet(n) => temporal_int(n),
        ExprKind::Relation(_)
        | ExprKind::Variable(_)
        | ExprKind::None
        | ExprKind::Univ
        | ExprKind::Iden => false,
    }
}

fn temporal_formula(f: &Formula) -> bool {
    match f.kind() {
        FormulaKind::Constant(_) => false,
        FormulaKind::Subset(a, b) | FormulaKind::Equal(a, b) => {
            temporal_expr(a) || temporal_expr(b)
        }
        FormulaKind::Multiplicity(_, a) => temporal_expr(a),
        FormulaKind::Not(g) => temporal_formula(g),
        FormulaKind::And(fs) | FormulaKind::Or(fs) => fs.iter().any(temporal_formula),
        FormulaKind::Implies(a, b) | FormulaKind::Iff(a, b) => {
            temporal_formula(a) || temporal_formula(b)
        }
        FormulaKind::Quantified(_, decls, body) => {
            decls.iter().any(|d| temporal_expr(&d.expr)) || temporal_formula(body)
        }
        FormulaKind::Temporal(..) | FormulaKind::TemporalBinary(..) => true,
        FormulaKind::IntCompare(_, a, b) => temporal_int(a) || temporal_int(b),
    }
}

fn write_decls(f: &mut fmt::Formatter<'_>, decls: &[Decl]) -> fmt::Result {
    for (i, d) in decls.iter().enumerate() {
        if i > 0 {
            write!(f, ", ")?;
        }
        if d.is_first_order() {
            write!(f, "{}: {}", d.var, d.expr)?;
        } else {
            write!(f, "{}: {} {}", d.var, d.mult.keyword(), d.expr)?;
        }
    }
    Ok(())
}

/// Expressions are written fully parenthesized, so the text is unambiguous.
impl fmt::Display for Expr {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.kind() {
            ExprKind::Relation(r) => write!(f, "{r}"),
            ExprKind::Variable(v) => write!(f, "{v}"),
            ExprKind::None => write!(f, "none"),
            ExprKind::Univ => write!(f, "univ"),
            ExprKind::Iden => write!(f, "iden"),
            ExprKind::Binary(BinaryOp::Join, a, b) => write!(f, "({a}.{b})"),
            ExprKind::Binary(op, a, b) => write!(f, "({a} {} {b})", op.symbol()),
            ExprKind::Unary(op, a) => write!(f, "{}{a}", op.symbol()),
            ExprKind::Comprehension(decls, body) => {
                write!(f, "{{")?;
                write_decls(f, decls)?;
                write!(f, " | {body}}}")
            }
            ExprKind::IfThenElse(c, a, b) => write!(f, "({c} => {a} else {b})"),
            ExprKind::Prime(a) => write!(f, "{a}'"),
            ExprKind::IntToSet(n) => write!(f, "Int[{n}]"),
        }
    }
}

impl fmt::Debug for Expr {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{self}")
    }
}

impl fmt::Display for Formula {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.kind() {
            FormulaKind::Constant(b) => write!(f, "{b}"),
            FormulaKind::Subset(a, b) => write!(f, "{a} in {b}"),
            FormulaKind::Equal(a, b) => write!(f, "{a} = {b}"),
            FormulaKind::Multiplicity(m, a) => write!(f, "{} {a}", m.keyword()),
            FormulaKind::Not(g) => write!(f, "not ({g})"),
            FormulaKind::And(fs) | FormulaKind::Or(fs) if fs.is_empty() => {
                write!(f, "{}", matches!(self.kind(), FormulaKind::And(_)))
            }
            FormulaKind::And(fs) | FormulaKind::Or(fs) => {
                let op = if matches!(self.kind(), FormulaKind::And(_)) {
                    "and"
                } else {
                    "or"
                };
                write!(f, "(")?;
                for (i, g) in fs.iter().enumerate() {
                    if i > 0 {
                        write!(f, " {op} ")?;
                    }
                    write!(f, "{g}")?;
                }
                write!(f, ")")
            }
            FormulaKind::Implies(a, b) => write!(f, "({a} implies {b})"),
            FormulaKind::Iff(a, b) => write!(f, "({a} iff {b})"),
            FormulaKind::Quantified(q, decls, body) => {
                write!(f, "({} ", q.keyword())?;
                write_decls(f, decls)?;
                write!(f, " | {body})")
            }
            FormulaKind::Temporal(op, g) => write!(f, "({} {g})", op.keyword()),
            FormulaKind::TemporalBinary(op, a, b) => write!(f, "({a} {} {b})", op.keyword()),
            FormulaKind::IntCompare(op, a, b) => write!(f, "{a} {} {b}", op.symbol()),
        }
    }
}

impl fmt::Display for IntExpr {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.kind() {
            IntExprKind::Constant(k) => write!(f, "{k}"),
            IntExprKind::Count(e) => write!(f, "#{e}"),
            IntExprKind::Sum(e) => write!(f, "(sum {e})"),
            IntExprKind::Binary(op, a, b) => write!(f, "({a} {} {b})", op.symbol()),
            IntExprKind::Negate(a) => write!(f, "-{a}"),
            IntExprKind::IfThenElse(c, a, b) => write!(f, "({c} => {a} else {b})"),
            IntExprKind::SumOver(decls, body) => {
                write!(f, "(sum ")?;
                write_decls(f, decls)?;
                write!(f, " | {body})")
            }
        }
    }
}

impl fmt::Debug for IntExpr {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{self}")
    }
}

impl fmt::Debug for Formula {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{self}")
    }
}
