//! The model builder (LOGIC.md section 12.9, R11): sets with a scope,
//! subsets, relations and fields, facts, and commands.

use crate::solve::{Options, Outcome, check, run};
use elinvar_logic::{
    Bounds, Code, Decl, Error, Expr, ExprKind, Formula, Multiplicity, Relation, TupleSet, Universe,
    Variable,
};

/// The engine's own error codes, beside those of the logic.
pub const MODEL_CODES: &[Code] = &[
    Code::new(
        "model.no_scope",
        "a command leaves a top-level set without a scope",
        "give the set a scope with `scope`, `scope_of`, or `exactly`",
    ),
    Code::new(
        "model.not_a_set",
        "a scope is given for something that is not a top-level set of the model",
        "give scopes only to the model's top-level sets",
    ),
];

fn model_error(code: &'static str, message: String) -> Error {
    let fix = MODEL_CODES
        .iter()
        .find(|c| c.code == code)
        .map(|c| c.fix)
        .expect("every model error code is listed in MODEL_CODES");
    Error::with_fix(code, message, fix)
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum SetKind {
    Top,
    One,
    Sub { parent: usize, extends: bool },
}

#[derive(Clone, Debug)]
struct SetDecl {
    relation: Relation,
    kind: SetKind,
    is_abstract: bool,
}

#[derive(Clone, Debug)]
struct RelationDecl {
    relation: Relation,
    columns: Vec<usize>,
    multiplicity: Option<Multiplicity>,
}

/// A model: sets, relations, and facts.
#[derive(Clone, Debug, Default)]
pub struct Model {
    sets: Vec<SetDecl>,
    relations: Vec<RelationDecl>,
    facts: Vec<Formula>,
}

impl Model {
    /// An empty model.
    pub fn new() -> Model {
        Model::default()
    }

    fn add_set(&mut self, name: &str, kind: SetKind, is_abstract: bool) -> Expr {
        let relation = Relation::unary(name);
        let e = Expr::relation(&relation);
        self.sets.push(SetDecl {
            relation,
            kind,
            is_abstract,
        });
        e
    }

    fn index_of(&self, e: &Expr) -> Option<usize> {
        match e.kind() {
            ExprKind::Relation(r) => self.sets.iter().position(|s| &s.relation == r),
            _ => None,
        }
    }

    /// A top-level set: its own atoms, as many as the command's scope.
    pub fn set(&mut self, name: &str) -> Expr {
        self.add_set(name, SetKind::Top, false)
    }

    /// A top-level set that is the union of the sets that extend it.
    pub fn abstract_set(&mut self, name: &str) -> Expr {
        self.add_set(name, SetKind::Top, true)
    }

    /// A top-level set of exactly one atom.
    pub fn one(&mut self, name: &str) -> Expr {
        self.add_set(name, SetKind::One, false)
    }

    fn parent(&self, parent: &Expr) -> usize {
        self.index_of(parent)
            .expect("the parent of a subset is a set of this model")
    }

    /// A subset of `parent`.
    ///
    /// # Panics
    ///
    /// If `parent` is not a set of this model: a mistake in the Rust that
    /// builds the model, found the first time it runs.
    pub fn subset(&mut self, name: &str, parent: &Expr) -> Expr {
        let parent = self.parent(parent);
        self.add_set(
            name,
            SetKind::Sub {
                parent,
                extends: false,
            },
            false,
        )
    }

    /// A subset of `parent`, disjoint from the parent's other extensions.
    ///
    /// # Panics
    ///
    /// As [`Model::subset`].
    pub fn extends(&mut self, name: &str, parent: &Expr) -> Expr {
        let parent = self.parent(parent);
        self.add_set(
            name,
            SetKind::Sub {
                parent,
                extends: true,
            },
            false,
        )
    }

    fn add_relation(
        &mut self,
        name: &str,
        columns: &[&Expr],
        multiplicity: Option<Multiplicity>,
    ) -> Expr {
        let columns: Vec<usize> = columns.iter().map(|c| self.parent(c)).collect();
        let relation = Relation::new(name, columns.len());
        let e = Expr::relation(&relation);
        self.relations.push(RelationDecl {
            relation,
            columns,
            multiplicity,
        });
        e
    }

    /// A relation over the given columns, each a set of this model.
    ///
    /// # Panics
    ///
    /// If a column is not a set of this model.
    pub fn relation(&mut self, name: &str, columns: &[&Expr]) -> Expr {
        self.add_relation(name, columns, None)
    }

    /// A field from `domain` to `range`: each `x` of the domain is related
    /// to any number of the range.
    pub fn field(&mut self, name: &str, domain: &Expr, range: &Expr) -> Expr {
        self.add_relation(name, &[domain, range], None)
    }

    /// A field with a multiplicity: each `x` of the domain is related to
    /// `one`, `lone`, or `some` of the range.
    pub fn field_with(
        &mut self,
        name: &str,
        domain: &Expr,
        multiplicity: Multiplicity,
        range: &Expr,
    ) -> Expr {
        self.add_relation(name, &[domain, range], Some(multiplicity))
    }

    /// A fact: true in every instance.
    pub fn fact(&mut self, f: Formula) {
        self.facts.push(f);
    }

    /// The union of the top-level sets (LOGIC.md 12.9).
    pub fn univ(&self) -> Expr {
        let mut tops = self
            .sets
            .iter()
            .filter(|s| !matches!(s.kind, SetKind::Sub { .. }))
            .map(|s| Expr::relation(&s.relation));
        let first = tops.next().unwrap_or_else(Expr::none);
        tops.fold(first, |acc, s| acc.union(&s))
    }

    /// `iden` restricted to the builder's `univ`.
    pub fn iden(&self) -> Expr {
        self.univ().domain_restriction(&Expr::iden())
    }

    /// A command that looks for an instance of the facts and `f`.
    pub fn run(&self, f: &Formula) -> Command<'_> {
        Command::new(self, f.clone(), false)
    }

    /// A command that looks for a counterexample to `assertion` under the
    /// facts.
    pub fn check(&self, assertion: &Formula) -> Command<'_> {
        Command::new(self, assertion.clone(), true)
    }

    /// The facts the declarations imply, then the model's own.
    fn all_facts(&self) -> Formula {
        let mut fs = Vec::new();
        for (i, s) in self.sets.iter().enumerate() {
            let e = Expr::relation(&s.relation);
            if let SetKind::Sub { parent, .. } = s.kind {
                fs.push(e.is_in(&Expr::relation(&self.sets[parent].relation)));
            }
            let extensions: Vec<Expr> = self
                .sets
                .iter()
                .filter(|t| {
                    t.kind
                        == SetKind::Sub {
                            parent: i,
                            extends: true,
                        }
                })
                .map(|t| Expr::relation(&t.relation))
                .collect();
            for a in 0..extensions.len() {
                for b in a + 1..extensions.len() {
                    fs.push(extensions[a].intersection(&extensions[b]).no());
                }
            }
            if s.is_abstract && !extensions.is_empty() {
                let union = extensions[1..]
                    .iter()
                    .fold(extensions[0].clone(), |acc, x| acc.union(x));
                fs.push(e.equals(&union));
            }
        }
        for r in &self.relations {
            let e = Expr::relation(&r.relation);
            let cols: Vec<Expr> = r
                .columns
                .iter()
                .map(|&c| Expr::relation(&self.sets[c].relation))
                .collect();
            let product = cols[1..]
                .iter()
                .fold(cols[0].clone(), |acc, c| acc.product(c));
            fs.push(e.is_in(&product));
            if let Some(m) = r.multiplicity {
                let x = Variable::new("x");
                fs.push(Formula::all(
                    vec![Decl::new(&x, &cols[0])],
                    &Expr::variable(&x).join(&e).apply_multiplicity(m),
                ));
            }
        }
        fs.extend(self.facts.iter().cloned());
        Formula::and_all(fs)
    }

    /// The top-level set a set's atoms come from.
    fn top(&self, mut i: usize) -> usize {
        while let SetKind::Sub { parent, .. } = self.sets[i].kind {
            i = parent;
        }
        i
    }
}

/// A `run` or `check` with its scope.
#[derive(Clone, Debug)]
#[must_use]
pub struct Command<'m> {
    model: &'m Model,
    formula: Formula,
    is_check: bool,
    default_scope: Option<usize>,
    scopes: Vec<(Expr, usize, bool)>,
    options: Options,
}

impl<'m> Command<'m> {
    fn new(model: &'m Model, formula: Formula, is_check: bool) -> Command<'m> {
        Command {
            model,
            formula,
            is_check,
            default_scope: None,
            scopes: Vec::new(),
            options: Options::default(),
        }
    }

    /// At most `k` atoms in every top-level set without its own scope.
    pub fn scope(mut self, k: usize) -> Command<'m> {
        self.default_scope = Some(k);
        self
    }

    /// At most `k` atoms in `set`.
    pub fn scope_of(mut self, set: &Expr, k: usize) -> Command<'m> {
        self.scopes.push((set.clone(), k, false));
        self
    }

    /// Exactly `k` atoms in `set`.
    pub fn exactly(mut self, set: &Expr, k: usize) -> Command<'m> {
        self.scopes.push((set.clone(), k, true));
        self
    }

    /// Search options: symmetry breaking and the budget.
    pub fn options(mut self, options: Options) -> Command<'m> {
        self.options = options;
        self
    }

    /// The bounds the scopes give (LOGIC.md 12.9).
    ///
    /// Errors: `model.no_scope`, `model.not_a_set`.
    pub fn bounds(&self) -> Result<Bounds, Vec<Error>> {
        let m = self.model;
        let mut errors = Vec::new();
        let mut sizes: Vec<(usize, bool)> = Vec::new();
        for (i, s) in m.sets.iter().enumerate() {
            let own = self
                .scopes
                .iter()
                .rev()
                .find(|(e, _, _)| m.index_of(e) == Some(i));
            let size = match (&s.kind, own, self.default_scope) {
                (SetKind::One, _, _) => (1, true),
                (SetKind::Sub { .. }, _, _) => (0, false),
                (SetKind::Top, Some((_, k, exact)), _) => (*k, *exact),
                (SetKind::Top, None, Some(k)) => (k, false),
                (SetKind::Top, None, None) => {
                    errors.push(model_error(
                        "model.no_scope",
                        format!("`{}` has no scope", s.relation),
                    ));
                    (0, false)
                }
            };
            sizes.push(size);
        }
        for (e, _, _) in &self.scopes {
            let top = m
                .index_of(e)
                .is_some_and(|i| !matches!(m.sets[i].kind, SetKind::Sub { .. }));
            if !top {
                errors.push(model_error(
                    "model.not_a_set",
                    format!("`{e}` is given a scope but is not a top-level set of the model"),
                ));
            }
        }
        if !errors.is_empty() {
            return Err(errors);
        }
        let mut names = Vec::new();
        let mut ranges = Vec::new();
        for (s, &(k, _)) in m.sets.iter().zip(&sizes) {
            let start = names.len() as u64;
            if !matches!(s.kind, SetKind::Sub { .. }) {
                for j in 0..k {
                    names.push(format!("{}{j}", s.relation.name()));
                }
            }
            ranges.push(start..names.len() as u64);
        }
        if names.is_empty() {
            names.push("unused".to_string());
        }
        let u = Universe::new(names).map_err(|e| vec![e])?;
        let atoms_of = |i: usize| -> Result<TupleSet, Error> {
            let mut t = TupleSet::empty(&u, 1)?;
            for a in ranges[m.top(i)].clone() {
                t.insert_index(a)?;
            }
            Ok(t)
        };
        let mut b = Bounds::new(&u);
        let one = |e: Error| vec![e];
        for (i, s) in m.sets.iter().enumerate() {
            let upper = atoms_of(i).map_err(one)?;
            if sizes[i].1 {
                b.bound_exactly(&s.relation, upper).map_err(one)?;
            } else {
                b.bound_upper(&s.relation, upper).map_err(one)?;
            }
        }
        let n = u.size() as u64;
        for r in &m.relations {
            let mut upper = TupleSet::empty(&u, r.columns.len()).map_err(one)?;
            let mut indices = vec![0u64];
            for &c in &r.columns {
                let atoms: Vec<u64> = ranges[m.top(c)].clone().collect();
                indices = indices
                    .iter()
                    .flat_map(|&i| atoms.iter().map(move |&a| i * n + a))
                    .collect();
            }
            for i in indices {
                upper.insert_index(i).map_err(one)?;
            }
            b.bound_upper(&r.relation, upper).map_err(one)?;
        }
        Ok(b)
    }

    /// Runs the command.
    ///
    /// Errors: those of [`Command::bounds`], then every error of the
    /// formulas.
    pub fn solve(&self) -> Result<Outcome, Vec<Error>> {
        let bounds = self.bounds()?;
        let facts = self.model.all_facts();
        if self.is_check {
            check(&bounds, &facts, &self.formula, &self.options)
        } else {
            run(&bounds, &facts.and(&self.formula), &self.options)
        }
    }
}
