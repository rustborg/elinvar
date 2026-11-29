//! From the syntax tree to a model of the builder (LOGIC.md section 15).

use crate::parse::{CommandT, DeclT, FileT, Node, ParamsT, Pos, SigT, Term};
use elinvar::logic::{
    BinaryOp, Decl, DeclMult, Error, Expr, Formula, Multiplicity, Place, Quantifier,
    TemporalBinaryOp, TemporalOp, UnaryOp, Variable,
};
use elinvar::{Command, Model};

/// The codes of `elinvar-als` (LOGIC.md 15.3).
pub const ALS_CODES: &[elinvar::logic::Code] = &[
    elinvar::logic::Code::new(
        "als.syntax",
        "text that is not Alloy, or not this subset's grammar",
        "write the model in the subset of Alloy 6 that LOGIC.md section 15 lists",
    ),
    elinvar::logic::Code::new(
        "als.unknown_name",
        "a name that is no signature, field, predicate, function, parameter, or variable in scope",
        "declare the name, or fix its spelling",
    ),
    elinvar::logic::Code::new(
        "als.unsupported",
        "a construct outside the subset of LOGIC.md section 15.2",
        "rewrite the model without it; LOGIC.md section 15.2 lists what is not read",
    ),
    elinvar::logic::Code::new(
        "als.sort",
        "a formula where an expression belongs, or the other way round",
        "write an expression where a set or relation is wanted, and a formula where true or false is",
    ),
    elinvar::logic::Code::new(
        "als.duplicate",
        "two declarations of one name",
        "give each signature, field, predicate, function, and assertion its own name",
    ),
    elinvar::logic::Code::new(
        "als.arguments",
        "a predicate or function called with the wrong number of arguments",
        "pass one argument per parameter",
    ),
    elinvar::logic::Code::new(
        "als.no_command",
        "a command name the file does not have",
        "name a command of the file, or give none to run them all",
    ),
    elinvar::logic::Code::new(
        "eval.result",
        "`elinvar eval` is given a result it cannot read as an instance or trace of the model",
        "give the JSON of one result of `elinvar check --json` or `elinvar run --json` for this model",
    ),
];

fn als_error(code: &'static str, message: String, place: Place) -> Error {
    let fix = ALS_CODES
        .iter()
        .find(|c| c.code == code)
        .map(|c| c.fix)
        .expect("every als code is listed in ALS_CODES");
    Error::with_fix(code, message, fix).at(place)
}

/// One command of the file, ready to run.
#[derive(Clone, Debug)]
pub struct CommandSpec {
    /// Its label, or the predicate or assertion it names, or `run$k`.
    pub name: String,
    /// `check` or `run`.
    pub check: bool,
    formula: Formula,
    default_scope: usize,
    scopes: Vec<(Expr, usize, bool)>,
    steps: Option<usize>,
    /// The file's `expect` for it.
    pub expect: Option<u64>,
}

/// A model read from text, with its commands.
#[derive(Clone, Debug)]
pub struct AlsModel {
    /// The model.
    pub model: Model,
    /// The commands, in the order of the file.
    pub commands: Vec<CommandSpec>,
}

impl AlsModel {
    /// The command, ready to run.
    pub fn command(&self, spec: &CommandSpec) -> Command<'_> {
        let mut cmd = if spec.check {
            self.model.check(&spec.formula)
        } else {
            self.model.run(&spec.formula)
        };
        cmd = cmd.named(&spec.name).scope(spec.default_scope);
        for (set, k, exact) in &spec.scopes {
            cmd = if *exact {
                cmd.exactly(set, *k)
            } else {
                cmd.scope_of(set, *k)
            };
        }
        if let Some(n) = spec.steps {
            cmd = cmd.steps(n);
        }
        cmd
    }

    /// The command with this name.
    pub fn find(&self, name: &str) -> Option<&CommandSpec> {
        self.commands.iter().find(|c| c.name == name)
    }
}

/// The one multiplicity a field's arrow may carry, as the operator
/// (`->lone`, `one->`) and the number of columns to its left.
type Arrow = Option<(&'static str, usize)>;

/// The functions and predicates of `util/ordering`, with their numbers of
/// parameters.
const ORDERING_FNS: [(&str, usize); 14] = [
    ("first", 0),
    ("last", 0),
    ("next", 0),
    ("prev", 0),
    ("prevs", 1),
    ("nexts", 1),
    ("lt", 2),
    ("gt", 2),
    ("lte", 2),
    ("gte", 2),
    ("larger", 2),
    ("smaller", 2),
    ("max", 1),
    ("min", 1),
];

#[derive(Clone)]
enum Val {
    E(Expr),
    F(Formula),
}

#[derive(Clone, Default)]
struct Env {
    vars: Vec<(String, Val)>,
    /// In a signature's fact, the fields read as `this.f`.
    this_fields: Vec<String>,
}

struct Reader<'t> {
    file: &'t str,
    m: Model,
    /// Open orderings: alias and ordering (LOGIC.md 15.1).
    orderings: Vec<(String, elinvar::Ordering)>,
    sigs: Vec<(String, Expr)>,
    fields: Vec<(String, Expr)>,
    preds: Vec<&'t ParamsT>,
    funs: Vec<&'t ParamsT>,
    asserts: Vec<(&'t str, &'t Node)>,
    calls: Vec<String>,
    errors: Vec<Error>,
}

/// An expression or a formula read in a model's context.
#[derive(Clone, Debug)]
pub enum Evaluable {
    /// An expression.
    Expr(Expr),
    /// A formula.
    Formula(Formula),
}

/// Reads model text and then `expression` in its context, as `elinvar
/// eval` does.
pub fn read_with_expression(
    file: &str,
    text: &str,
    expression: &str,
) -> Result<(AlsModel, Evaluable), Vec<Error>> {
    let tokens = crate::parse::Lexer::tokens("expression", expression).map_err(|e| vec![e])?;
    let mut parser = crate::parse::Parser::new("expression", tokens);
    let node = parser.expr(0).map_err(|e| vec![e])?;
    parser.at_end().map_err(|e| vec![e])?;
    read_inner(file, text, Some(&node), ReadOptions::default())
        .map(|(m, t)| (m, t.expect("an expression was given")))
}

/// How model text is read.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct ReadOptions {
    /// Put Alloy's 16 integer atoms, a set `Int` of exactly 16 atoms, in
    /// every command's universe, so `univ`, `iden`, and `*` range over what
    /// they range over in Alloy (LOGIC.md 10 and 15.1). Off by default.
    pub alloy_int_atoms: bool,
}

impl ReadOptions {
    /// With or without Alloy's integer atoms.
    #[must_use]
    pub fn alloy_int_atoms(mut self, on: bool) -> ReadOptions {
        self.alloy_int_atoms = on;
        self
    }
}

/// Reads model text.
///
/// Errors: every error of LOGIC.md 15.3 the text has, together.
pub fn read(file: &str, text: &str) -> Result<AlsModel, Vec<Error>> {
    read_with(file, text, ReadOptions::default())
}

/// Reads model text with options.
pub fn read_with(file: &str, text: &str, options: ReadOptions) -> Result<AlsModel, Vec<Error>> {
    read_inner(file, text, None, options).map(|(m, _)| m)
}

fn read_inner(
    file: &str,
    text: &str,
    expression: Option<&Node>,
    options: ReadOptions,
) -> Result<(AlsModel, Option<Evaluable>), Vec<Error>> {
    let tokens = crate::parse::Lexer::tokens(file, text).map_err(|e| vec![e])?;
    let tree = crate::parse::Parser::new(file, tokens)
        .file()
        .map_err(|e| vec![e])?;
    let mut r = Reader {
        file,
        m: Model::new(),
        orderings: Vec::new(),
        sigs: Vec::new(),
        fields: Vec::new(),
        preds: tree.preds.iter().collect(),
        funs: tree.funs.iter().collect(),
        asserts: tree
            .asserts
            .iter()
            .map(|(n, _, b)| (n.as_str(), b))
            .collect(),
        calls: Vec::new(),
        errors: Vec::new(),
    };
    for (what, pos) in &tree.unsupported {
        let place = r.place(*pos);
        r.errors.push(als_error(
            "als.unsupported",
            format!("{what} is not read (LOGIC.md 15.2)"),
            place,
        ));
    }
    r.duplicates(&tree);
    r.signatures(&tree.sigs);
    if options.alloy_int_atoms {
        // Alloy's default bitwidth of 4 gives 16 integers (ScopeComputer.java).
        r.m.fixed_set("Int", 16);
    }
    for (alias, (elem, pos)) in &tree.orderings {
        match r.sig(elem) {
            Some(set) => {
                let o = r.m.ordering(&set);
                r.orderings.push((alias.clone(), o));
            }
            None => r.err(
                "als.unknown_name",
                format!("`{elem}` is not a signature"),
                *pos,
            ),
        }
    }
    r.field_decls(&tree.sigs);
    for f in &tree.facts {
        if let Some(f) = r.formula(f, &Env::default()) {
            r.m.fact(f);
        }
    }
    r.sig_facts(&tree.sigs);
    let mut commands = r.commands(&tree.commands);
    // A file without commands has Alloy's default, `run {}`, named Default.
    if tree.commands.is_empty() {
        commands.push(CommandSpec {
            name: "Default".to_string(),
            check: false,
            formula: Formula::truth(),
            default_scope: 3,
            scopes: Vec::new(),
            steps: None,
            expect: None,
        });
    }
    let term = expression.and_then(|n| match r.val(n, &Env::default())? {
        Val::E(e) => Some(Evaluable::Expr(e)),
        Val::F(f) => Some(Evaluable::Formula(f)),
    });
    if r.errors.is_empty() {
        Ok((
            AlsModel {
                model: r.m,
                commands,
            },
            term,
        ))
    } else {
        Err(r.errors)
    }
}

fn mult(m: &str) -> Multiplicity {
    match m {
        "one" => Multiplicity::One,
        "lone" => Multiplicity::Lone,
        "no" => Multiplicity::No,
        _ => Multiplicity::Some,
    }
}

impl<'t> Reader<'t> {
    fn place(&self, pos: Pos) -> Place {
        Place::new(self.file, pos.line, pos.column)
    }

    fn err(&mut self, code: &'static str, message: String, pos: Pos) {
        let place = self.place(pos);
        self.errors.push(als_error(code, message, place));
    }

    fn duplicates(&mut self, tree: &FileT) {
        let mut seen: Vec<String> = Vec::new();
        let mut names: Vec<(String, Pos)> = Vec::new();
        for s in &tree.sigs {
            names.extend(s.names.iter().cloned());
        }
        // Predicates and functions are told apart by their numbers of
        // parameters, as Alloy tells overloads apart.
        for p in tree.preds.iter().chain(&tree.funs) {
            let count: usize = p.params.iter().map(|d| d.names.len()).sum();
            names.push((format!("{}/{count}", p.name), p.pos));
        }
        for (n, p, _) in &tree.asserts {
            names.push((n.clone(), *p));
        }
        for (n, p) in names {
            if seen.contains(&n) {
                let shown = n.split('/').next().unwrap_or(&n).to_string();
                self.err("als.duplicate", format!("`{shown}` is declared twice"), p);
            } else {
                seen.push(n);
            }
        }
    }

    fn sig(&self, name: &str) -> Option<Expr> {
        self.sigs
            .iter()
            .find(|(n, _)| n == name)
            .map(|(_, e)| e.clone())
    }

    /// Signatures, each after the one it extends or is in.
    fn signatures(&mut self, sigs: &'t [SigT]) {
        let mut pending: Vec<(&SigT, &(String, Pos))> = sigs
            .iter()
            .flat_map(|s| s.names.iter().map(move |n| (s, n)))
            .collect();
        let mut abstract_subs: Vec<String> = Vec::new();
        while !pending.is_empty() {
            let before = pending.len();
            let mut rest = Vec::new();
            for (s, (name, pos)) in pending {
                let parent = s.extends.as_ref().or(s.inside.as_ref());
                let parent_expr = match parent {
                    None => None,
                    Some((p, _)) => match self.sig(p) {
                        Some(e) => Some(e),
                        None => {
                            rest.push((
                                s,
                                &s.names[s.names.iter().position(|x| &x.0 == name).unwrap_or(0)],
                            ));
                            continue;
                        }
                    },
                };
                let e = match (&parent_expr, s.extends.is_some(), s.var) {
                    (None, _, false) if s.is_abstract => self.m.abstract_set(name),
                    (None, _, false) if s.mult == Some("one") => self.m.one(name),
                    (None, _, false) => self.m.set(name),
                    (None, _, true) => self.m.changing_set(name),
                    (Some(p), true, false) => {
                        if s.is_abstract {
                            abstract_subs.push(name.clone());
                        }
                        if s.mult == Some("one") {
                            self.m.one_extends(name, p)
                        } else {
                            self.m.extends(name, p)
                        }
                    }
                    (Some(p), false, false) => self.m.subset(name, p),
                    (Some(p), false, true) => self.m.changing_subset(name, p),
                    (Some(_), true, true) => {
                        self.err(
                            "als.unsupported",
                            format!("`var sig {name} extends ...`"),
                            *pos,
                        );
                        continue;
                    }
                };
                // `one` is the builder's own for a top-level set and for an
                // extension; it is a fact only for a subset.
                let top_one =
                    s.mult == Some("one") && (parent_expr.is_none() || s.extends.is_some());
                match s.mult {
                    Some(m) if !top_one => {
                        let f = e.apply_multiplicity(mult(m));
                        self.m.fact(if s.var { f.always() } else { f });
                    }
                    _ => {}
                }
                self.sigs.push((name.clone(), e));
            }
            if rest.len() == before {
                for (s, _) in rest {
                    let (p, ppos) = s
                        .extends
                        .as_ref()
                        .or(s.inside.as_ref())
                        .expect("pending only with a parent");
                    self.err(
                        "als.unknown_name",
                        format!("`{p}` is not a signature, or its declarations form a cycle"),
                        *ppos,
                    );
                }
                break;
            }
            pending = rest;
        }
        // An abstract signature that extends another is the union of its
        // own extensions; the builder does this for top-level ones.
        for name in abstract_subs {
            let parent = self.sig(&name).expect("added above");
            let children: Vec<Expr> = sigs
                .iter()
                .filter(|s| s.extends.as_ref().is_some_and(|(p, _)| p == &name))
                .flat_map(|s| s.names.iter())
                .filter_map(|(n, _)| self.sig(n))
                .collect();
            if let Some(first) = children.first() {
                let union = children[1..].iter().fold(first.clone(), |a, b| a.union(b));
                self.m.fact(parent.equals(&union));
            }
        }
    }

    /// The columns of a field's type: signature names joined by arrows,
    /// with at most one multiplicity on an arrow.
    fn columns(&mut self, n: &Node) -> Option<(Vec<Expr>, Arrow)> {
        match &n.term {
            Term::Name(name) => match self.sig(name) {
                Some(e) => Some((vec![e], None)),
                None => {
                    self.err(
                        "als.unknown_name",
                        format!("`{name}` is not a signature"),
                        n.pos,
                    );
                    None
                }
            },
            Term::Infix(op, a, b) if op.contains("->") => {
                let (mut left, la) = self.columns(a)?;
                let (right, ra) = self.columns(b)?;
                let here = if *op == "->" {
                    None
                } else {
                    Some((*op, left.len()))
                };
                let arrow = match (la, ra, here) {
                    (x, None, None) => x,
                    (None, None, h) => h,
                    _ => {
                        self.err(
                            "als.unsupported",
                            "more than one multiplicity in a field's type".to_string(),
                            n.pos,
                        );
                        return None;
                    }
                };
                left.extend(right);
                Some((left, arrow))
            }
            _ => {
                self.err(
                    "als.unsupported",
                    "a field whose type is not a signature or a product of signatures".to_string(),
                    n.pos,
                );
                None
            }
        }
    }

    fn field_decls(&mut self, sigs: &'t [SigT]) {
        for s in sigs {
            for (sig_name, _) in &s.names {
                let Some(owner) = self.sig(sig_name) else {
                    continue;
                };
                for d in &s.fields {
                    let mut declared_here = Vec::new();
                    for (fname, fpos) in &d.names {
                        if self.fields.iter().any(|(n, _)| n == fname) {
                            self.err(
                                "als.unsupported",
                                format!("a second field named `{fname}` (field overloading)"),
                                *fpos,
                            );
                            continue;
                        }
                        let Some((cols, arrow)) = self.columns(&d.expr) else {
                            continue;
                        };
                        let e = if cols.len() == 1 {
                            let m = match d.mult {
                                None | Some("one") => Some(Multiplicity::One),
                                Some("lone") => Some(Multiplicity::Lone),
                                Some("some") => Some(Multiplicity::Some),
                                _ => None,
                            };
                            match (m, d.var) {
                                (Some(m), false) => self.m.field_with(fname, &owner, m, &cols[0]),
                                (Some(m), true) => {
                                    self.m.changing_field_with(fname, &owner, m, &cols[0])
                                }
                                (None, false) => self.m.field(fname, &owner, &cols[0]),
                                (None, true) => self.m.changing_field(fname, &owner, &cols[0]),
                            }
                        } else {
                            if !matches!(d.mult, None | Some("set")) {
                                self.err(
                                    "als.unsupported",
                                    "a multiplicity before a field's arrow type".to_string(),
                                    *fpos,
                                );
                                continue;
                            }
                            let mut all_cols = vec![&owner];
                            all_cols.extend(cols.iter());
                            let e = if d.var {
                                self.m.changing_relation(fname, &all_cols)
                            } else {
                                self.m.relation(fname, &all_cols)
                            };
                            if let Some((op, at)) = arrow {
                                self.arrow_fact(&owner, &e, &cols, op, at, d.var, *fpos);
                            }
                            e
                        };
                        declared_here.push(e.clone());
                        self.fields.push((fname.clone(), e));
                    }
                    // `disj f, g: e`: for each atom, the fields are disjoint.
                    if d.disj && declared_here.len() > 1 {
                        let this = Variable::new("this");
                        let te = Expr::variable(&this);
                        let mut parts = Vec::new();
                        for i in 0..declared_here.len() {
                            for j in i + 1..declared_here.len() {
                                parts.push(
                                    te.join(&declared_here[i])
                                        .intersection(&te.join(&declared_here[j]))
                                        .no(),
                                );
                            }
                        }
                        let f =
                            Formula::all(vec![Decl::new(&this, &owner)], &Formula::and_all(parts));
                        self.m.fact(if d.var { f.always() } else { f });
                    }
                }
            }
        }
    }

    /// LOGIC.md 15.1: `f: A m -> n B` in signature `S`.
    #[allow(clippy::too_many_arguments)]
    fn arrow_fact(
        &mut self,
        owner: &Expr,
        field: &Expr,
        cols: &[Expr],
        op: &str,
        at: usize,
        var: bool,
        pos: Pos,
    ) {
        if cols.len() != 2 || at != 1 {
            self.err(
                "als.unsupported",
                "a multiplicity on an arrow of more than two columns".to_string(),
                pos,
            );
            return;
        }
        let this = Variable::new("this");
        let x = Variable::new("a");
        let (te, xe) = (Expr::variable(&this), Expr::variable(&x));
        let rel = te.join(field);
        let (m, over, image) = if let Some(m) = op.strip_prefix("->") {
            (m, &cols[0], xe.join(&rel))
        } else {
            (op.trim_end_matches("->"), &cols[1], rel.join(&xe))
        };
        let f = Formula::all(
            vec![Decl::new(&this, owner), Decl::new(&x, over)],
            &image.apply_multiplicity(mult(m)),
        );
        self.m.fact(if var { f.always() } else { f });
    }

    fn sig_facts(&mut self, sigs: &'t [SigT]) {
        // A signature's fields, and its ancestors': in its fact each is
        // read as `this.f`, as Alloy reads it.
        let own_fields = |name: &str| -> Vec<String> {
            sigs.iter()
                .filter(|s| s.names.iter().any(|(n, _)| n == name))
                .flat_map(|s| {
                    s.fields
                        .iter()
                        .flat_map(|d| d.names.iter().map(|(n, _)| n.clone()))
                })
                .collect()
        };
        let parent_of = |name: &str| -> Option<String> {
            sigs.iter()
                .find(|s| s.names.iter().any(|(n, _)| n == name))
                .and_then(|s| s.extends.as_ref().or(s.inside.as_ref()))
                .map(|(p, _)| p.clone())
        };
        for s in sigs {
            let Some(body) = &s.fact else { continue };
            let Some((first, _)) = s.names.first() else {
                continue;
            };
            let mut field_names = Vec::new();
            let mut at = Some(first.clone());
            let mut seen = Vec::new();
            while let Some(name) = at {
                if seen.contains(&name) {
                    break;
                }
                field_names.extend(own_fields(&name));
                at = parent_of(&name);
                seen.push(name);
            }
            for (name, _) in &s.names {
                let Some(owner) = self.sig(name) else {
                    continue;
                };
                let this = Variable::new("this");
                let env = Env {
                    vars: vec![("this".to_string(), Val::E(Expr::variable(&this)))],
                    this_fields: field_names.clone(),
                };
                if let Some(f) = self.formula(body, &env) {
                    self.m
                        .fact(Formula::all(vec![Decl::new(&this, &owner)], &f));
                }
            }
        }
    }

    fn commands(&mut self, cmds: &'t [CommandT]) -> Vec<CommandSpec> {
        let mut out = Vec::new();
        for (k, c) in cmds.iter().enumerate() {
            let (name, formula) = match &c.target {
                Err(block) => (
                    c.label.clone().unwrap_or_else(|| {
                        format!("{}${}", if c.check { "check" } else { "run" }, k + 1)
                    }),
                    self.formula(block, &Env::default()),
                ),
                Ok((target, tpos)) => {
                    let name = c.label.clone().unwrap_or_else(|| target.clone());
                    let f = if c.check {
                        match self.asserts.iter().find(|(n, _)| n == target) {
                            Some((_, body)) => self.formula(body, &Env::default()),
                            None => {
                                self.err(
                                    "als.unknown_name",
                                    format!("`{target}` is not an assertion"),
                                    *tpos,
                                );
                                None
                            }
                        }
                    } else {
                        self.run_pred(target, *tpos)
                    };
                    (name, f)
                }
            };
            let mut scopes = Vec::new();
            for (set, n, exact, pos) in &c.scope.sets {
                if matches!(set.as_str(), "Int" | "int" | "seq" | "String") {
                    self.err("als.unsupported", format!("a scope on `{set}`"), *pos);
                    continue;
                }
                match self.sig(set) {
                    Some(e) => scopes.push((e, *n as usize, *exact)),
                    None => self.err(
                        "als.unknown_name",
                        format!("`{set}` is not a signature"),
                        *pos,
                    ),
                }
            }
            if let Some(f) = formula {
                out.push(CommandSpec {
                    name,
                    check: c.check,
                    formula: f.placed(self.place(c.pos)),
                    default_scope: c.scope.default.unwrap_or(3) as usize,
                    scopes,
                    steps: c.scope.steps.map(|s| s as usize),
                    expect: c.expect,
                });
            }
        }
        out
    }

    /// `run p`: the predicate, its parameters quantified by `some`.
    fn run_pred(&mut self, name: &str, pos: Pos) -> Option<Formula> {
        let Some(p) = self.preds.iter().find(|p| p.name == name).copied() else {
            self.err(
                "als.unknown_name",
                format!("`{name}` is not a predicate"),
                pos,
            );
            return None;
        };
        let mut env = Env::default();
        let mut decls = Vec::new();
        let mut typed = Vec::new();
        for d in &p.params {
            for (n, _) in &d.names {
                let (range, mult) = self.declared(d, &env)?;
                let v = Self::variable(n, &range, mult);
                if let Some(c) = self.arrow_constraint(&Expr::variable(&v), &d.expr, &env)? {
                    typed.push(c);
                }
                decls.push(Decl::with(&v, mult, &range));
                env.vars.push((n.clone(), Val::E(Expr::variable(&v))));
            }
        }
        let body = self.formula(&p.body, &env)?;
        typed.push(body);
        let body = Formula::and_all(typed);
        Some(if decls.is_empty() {
            body
        } else {
            Formula::some(decls, &body)
        })
    }

    fn expr(&mut self, n: &Node, env: &Env) -> Option<Expr> {
        match self.val(n, env)? {
            Val::E(e) => Some(e),
            Val::F(_) => {
                self.err(
                    "als.sort",
                    "a formula where an expression belongs".to_string(),
                    n.pos,
                );
                None
            }
        }
    }

    fn formula(&mut self, n: &Node, env: &Env) -> Option<Formula> {
        match self.val(n, env)? {
            Val::F(f) => Some(f),
            Val::E(_) => {
                self.err(
                    "als.sort",
                    "an expression where a formula belongs".to_string(),
                    n.pos,
                );
                None
            }
        }
    }

    fn val(&mut self, n: &Node, env: &Env) -> Option<Val> {
        let place = self.place(n.pos);
        Some(match self.val_unplaced(n, env)? {
            Val::E(e) => Val::E(e.placed(place)),
            Val::F(f) => Val::F(f.placed(place)),
        })
    }

    /// The most parameters a predicate, function, or ordering function of
    /// this name takes; `None` if there is none.
    fn param_count(&self, name: &str) -> Option<usize> {
        self.preds
            .iter()
            .chain(&self.funs)
            .filter(|p| p.name == name)
            .map(|p| p.params.iter().map(|d| d.names.len()).sum())
            .max()
            .or_else(|| self.ordering_fn(name).map(|(_, f)| ORDERING_FNS[f].1))
    }

    fn callable(&self, name: &str) -> bool {
        self.preds.iter().any(|p| p.name == name)
            || self.funs.iter().any(|p| p.name == name)
            || self.ordering_fn(name).is_some()
    }

    /// A function of `util/ordering`: `o/next` for the ordering with alias
    /// `o`, or `next` when one ordering is open (LOGIC.md 15.1).
    fn ordering_fn(&self, name: &str) -> Option<(usize, usize)> {
        let (alias, f) = match name.split_once('/') {
            Some((a, f)) => (Some(a), f),
            None => (None, name),
        };
        let k = ORDERING_FNS.iter().position(|(n, _)| *n == f)?;
        let o = match alias {
            Some(a) => self.orderings.iter().position(|(x, _)| x == a)?,
            None if self.orderings.len() == 1 => 0,
            None => return None,
        };
        Some((o, k))
    }

    /// LOGIC.md 15.1: the definitions of `util/ordering.als` at the pinned
    /// commit, with `first` and `next` fixed by the bounds.
    fn ordering_call(&mut self, o: usize, k: usize, args: &[Expr]) -> Val {
        let ord = &self.orderings[o].1;
        let (elem, first, next) = (ord.set.clone(), ord.first.clone(), ord.next.clone());
        let prev = next.transpose();
        let lt = |a: &Expr, b: &Expr| a.is_in(&b.join(&prev.closure()));
        let gt = |a: &Expr, b: &Expr| a.is_in(&b.join(&next.closure()));
        match ORDERING_FNS[k].0 {
            "first" => Val::E(first),
            "last" => Val::E(elem.difference(&next.join(&elem))),
            "next" => Val::E(next.clone()),
            "prev" => Val::E(prev.clone()),
            "prevs" => Val::E(args[0].join(&prev.closure())),
            "nexts" => Val::E(args[0].join(&next.closure())),
            "lt" => Val::F(lt(&args[0], &args[1])),
            "gt" => Val::F(gt(&args[0], &args[1])),
            "lte" => Val::F(args[0].equals(&args[1]).or(&lt(&args[0], &args[1]))),
            "gte" => Val::F(args[0].equals(&args[1]).or(&gt(&args[0], &args[1]))),
            "larger" => Val::E(Expr::if_then_else(
                &lt(&args[0], &args[1]),
                &args[1],
                &args[0],
            )),
            "smaller" => Val::E(Expr::if_then_else(
                &lt(&args[0], &args[1]),
                &args[0],
                &args[1],
            )),
            "max" => Val::E(args[0].difference(&args[0].join(&prev.closure()))),
            _ => Val::E(args[0].difference(&args[0].join(&next.closure()))),
        }
    }

    /// Inlines a call (LOGIC.md 15.1).
    fn call(&mut self, name: &str, args: Vec<Val>, pos: Pos) -> Option<Val> {
        let declared = self.preds.iter().chain(&self.funs).any(|p| p.name == name);
        if !declared && let Some((o, k)) = self.ordering_fn(name) {
            let want = ORDERING_FNS[k].1;
            if args.len() != want {
                self.err(
                    "als.arguments",
                    format!(
                        "`{name}` takes {want} arguments and is given {}",
                        args.len()
                    ),
                    pos,
                );
                return None;
            }
            let mut exprs = Vec::new();
            for a in args {
                match a {
                    Val::E(e) => exprs.push(e),
                    Val::F(_) => {
                        self.err("als.sort", format!("a formula given to `{name}`"), pos);
                        return None;
                    }
                }
            }
            return Some(self.ordering_call(o, k, &exprs));
        }
        // Among overloads, the one with as many parameters as arguments.
        let count = |p: &&ParamsT| p.params.iter().map(|d| d.names.len()).sum::<usize>();
        let pred = self
            .preds
            .iter()
            .find(|p| p.name == name && count(p) == args.len());
        let fun = self
            .funs
            .iter()
            .find(|p| p.name == name && count(p) == args.len());
        let (p, is_fun) = match (pred, fun) {
            (Some(p), _) => (*p, false),
            (None, Some(f)) => (*f, true),
            (None, None) => match self.preds.iter().find(|p| p.name == name) {
                Some(p) => (*p, false),
                None => (*self.funs.iter().find(|p| p.name == name)?, true),
            },
        };
        let params: Vec<&String> = p
            .params
            .iter()
            .flat_map(|d| d.names.iter().map(|(n, _)| n))
            .collect();
        if params.len() != args.len() {
            self.err(
                "als.arguments",
                format!(
                    "`{name}` takes {} arguments and is given {}",
                    params.len(),
                    args.len()
                ),
                pos,
            );
            return None;
        }
        if self.calls.iter().any(|c| c == name) {
            self.err("als.unsupported", format!("`{name}` calls itself"), pos);
            return None;
        }
        let env = Env {
            vars: params.into_iter().cloned().zip(args).collect(),
            this_fields: Vec::new(),
        };
        self.calls.push(name.to_string());
        let out = if is_fun {
            match &p.body.term {
                Term::Block(items) if items.len() == 1 => self.expr(&items[0], &env).map(Val::E),
                _ => self.expr(&p.body, &env).map(Val::E),
            }
        } else {
            self.formula(&p.body, &env).map(Val::F)
        };
        self.calls.pop();
        out
    }

    fn name(&mut self, name: &str, pos: Pos, env: &Env) -> Option<Val> {
        if let Some(raw) = name.strip_prefix('@') {
            let plain = Env {
                vars: env.vars.clone(),
                this_fields: Vec::new(),
            };
            return self.name(raw, pos, &plain);
        }
        if let Some((_, v)) = env.vars.iter().rev().find(|(n, _)| n == name) {
            return Some(v.clone());
        }
        if let Some(e) = self.sig(name) {
            return Some(Val::E(e));
        }
        if let Some((_, f)) = self.fields.iter().find(|(n, _)| n == name) {
            let f = f.clone();
            if env.this_fields.iter().any(|n| n == name)
                && let Some((_, Val::E(this))) = env.vars.iter().find(|(n, _)| n == "this")
            {
                return Some(Val::E(this.join(&f)));
            }
            return Some(Val::E(f));
        }
        if self.callable(name) {
            return self.call(name, Vec::new(), pos);
        }
        if matches!(name, "Int" | "int" | "String" | "seq") {
            self.err("als.unsupported", format!("`{name}` (LOGIC.md 15.2)"), pos);
            return None;
        }
        self.err("als.unknown_name", format!("`{name}` is not declared"), pos);
        None
    }

    /// The range and multiplicity of a declaration (LOGIC.md 5): `x: e` is
    /// one atom when `e` has arity 1 and `set` otherwise, as in Alloy.
    fn declared(&mut self, d: &DeclT, env: &Env) -> Option<(Expr, DeclMult)> {
        let range = self.expr(&d.expr, env)?;
        let unary = range.arity() == Some(1);
        let mult = match d.mult {
            None if unary => DeclMult::One,
            None => DeclMult::Set,
            Some("one") => DeclMult::One,
            Some("lone") => DeclMult::Lone,
            Some("some") => DeclMult::Some,
            Some(_) => DeclMult::Set,
        };
        Some((range, mult))
    }

    /// A variable for a declaration: of arity 1 for an atom, else of the
    /// range's arity.
    fn variable(name: &str, range: &Expr, mult: DeclMult) -> Variable {
        let k = range.arity().unwrap_or(1);
        if mult == DeclMult::One && k == 1 {
            Variable::new(name)
        } else {
            Variable::with_arity(name, k)
        }
    }

    /// LOGIC.md 15.1: what an arrow with a multiplicity, `A ->m B` or
    /// `A m-> B`, says of a relation `r` it types: each atom of `A` maps to
    /// `m` of `B`, or each of `B` is mapped to by `m` of `A`. `None` for an
    /// arrow without one; an error for one this reader cannot constrain.
    fn arrow_constraint(&mut self, r: &Expr, ty: &Node, env: &Env) -> Option<Option<Formula>> {
        fn has_mult(n: &Node) -> bool {
            match &n.term {
                Term::Infix(op, a, b) if op.contains("->") => {
                    *op != "->" || has_mult(a) || has_mult(b)
                }
                _ => false,
            }
        }
        let Term::Infix(op, a, b) = &ty.term else {
            return Some(None);
        };
        if !op.contains("->") || !has_mult(ty) {
            return Some(None);
        }
        if has_mult(a) || has_mult(b) || *op == "->" {
            self.err(
                "als.unsupported",
                "a multiplicity on an arrow of more than two columns".to_string(),
                ty.pos,
            );
            return None;
        }
        let left = self.expr(a, env)?;
        let right = self.expr(b, env)?;
        if left.arity() != Some(1) || right.arity() != Some(1) {
            self.err(
                "als.unsupported",
                "a multiplicity on an arrow of more than two columns".to_string(),
                ty.pos,
            );
            return None;
        }
        let x = Variable::new("a");
        let xe = Expr::variable(&x);
        let f = if let Some(m) = op.strip_prefix("->") {
            Formula::all(
                vec![Decl::new(&x, &left)],
                &xe.join(r).apply_multiplicity(mult(m)),
            )
        } else {
            let m = op.trim_end_matches("->");
            Formula::all(
                vec![Decl::new(&x, &right)],
                &r.join(&xe).apply_multiplicity(mult(m)),
            )
        };
        Some(Some(f))
    }

    fn decls(&mut self, decls: &[DeclT], env: &mut Env) -> Option<(Vec<Decl>, Vec<Formula>)> {
        let mut out = Vec::new();
        let mut distinct = Vec::new();
        for d in decls {
            let (range, mult) = self.declared(d, env)?;
            let mut these = Vec::new();
            for (n, _) in &d.names {
                let v = Self::variable(n, &range, mult);
                if let Some(c) = self.arrow_constraint(&Expr::variable(&v), &d.expr, env)? {
                    distinct.push(c);
                }
                out.push(Decl::with(&v, mult, &range));
                let e = Expr::variable(&v);
                these.push(e.clone());
                env.vars.push((n.clone(), Val::E(e)));
            }
            if d.disj {
                for i in 0..these.len() {
                    for j in i + 1..these.len() {
                        distinct.push(these[i].equals(&these[j]).not());
                    }
                }
            }
        }
        Some((out, distinct))
    }

    fn val_unplaced(&mut self, n: &Node, env: &Env) -> Option<Val> {
        Some(match &n.term {
            Term::Name(name) => return self.name(name, n.pos, env),
            Term::Number(k) => {
                self.err(
                    "als.unsupported",
                    format!("the integer {k} (LOGIC.md 15.2)"),
                    n.pos,
                );
                return None;
            }
            Term::Cardinality => {
                self.err("als.unsupported", "`#` (LOGIC.md 15.2)".to_string(), n.pos);
                return None;
            }
            Term::None => Val::E(Expr::none()),
            Term::Univ => Val::E(self.m.univ()),
            Term::Iden => Val::E(self.m.iden()),
            Term::Prime(a) => match self.val(a, env)? {
                Val::E(e) => Val::E(e.prime()),
                Val::F(_) => {
                    self.err("als.sort", "a prime on a formula".to_string(), n.pos);
                    return None;
                }
            },
            Term::Prefix(op, a) => match *op {
                "!" => Val::F(self.formula(a, env)?.not()),
                "~" => Val::E(self.expr(a, env)?.apply_unary(UnaryOp::Transpose)),
                "^" => Val::E(self.expr(a, env)?.apply_unary(UnaryOp::Closure)),
                "*" => Val::E(self.expr(a, env)?.apply_unary(UnaryOp::ReflexiveClosure)),
                "no" | "some" | "one" | "lone" => {
                    Val::F(self.expr(a, env)?.apply_multiplicity(mult(op)))
                }
                t => {
                    let op = match t {
                        "always" => TemporalOp::Always,
                        "eventually" => TemporalOp::Eventually,
                        "after" => TemporalOp::After,
                        "before" => TemporalOp::Before,
                        "historically" => TemporalOp::Historically,
                        _ => TemporalOp::Once,
                    };
                    Val::F(self.formula(a, env)?.temporal(op))
                }
            },
            Term::Infix(op, a, b) => match *op {
                "." => {
                    // `a.p` calls `p` with `a` when `p` has parameters; a
                    // function without parameters is joined, as a relation.
                    if let Term::Name(f) = &b.term
                        && self.param_count(f).is_some_and(|k| k > 0)
                        && !env.vars.iter().any(|(n, _)| n == f)
                    {
                        let recv = self.val(a, env)?;
                        return self.call(f, vec![recv], b.pos);
                    }
                    Val::E(self.expr(a, env)?.join(&self.expr(b, env)?))
                }
                "+" | "-" | "&" | "++" | "<:" | ":>" => {
                    let bop = match *op {
                        "+" => BinaryOp::Union,
                        "-" => BinaryOp::Difference,
                        "&" => BinaryOp::Intersection,
                        "++" => BinaryOp::Override,
                        "<:" => BinaryOp::DomainRestriction,
                        _ => BinaryOp::RangeRestriction,
                    };
                    let x = self.expr(a, env)?;
                    let y = self.expr(b, env)?;
                    Val::E(x.apply_binary(bop, &y))
                }
                "in" | "=" | "!=" | "!in" => {
                    let x = self.expr(a, env)?;
                    let y = self.expr(b, env)?;
                    // `r in A -> lone B` also says what the arrow's
                    // multiplicity says of `r`.
                    let typed = if matches!(*op, "in" | "!in") {
                        self.arrow_constraint(&x, b, env)?
                    } else {
                        None
                    };
                    Val::F(match (*op, typed) {
                        ("in", Some(c)) => x.is_in(&y).and(&c),
                        ("!in", Some(c)) => x.is_in(&y).and(&c).not(),
                        ("in", None) => x.is_in(&y),
                        ("=", _) => x.equals(&y),
                        ("!=", _) => x.equals(&y).not(),
                        _ => x.is_in(&y).not(),
                    })
                }
                "&&" | "||" | "=>" | "<=>" => {
                    let x = self.formula(a, env)?;
                    let y = self.formula(b, env)?;
                    Val::F(match *op {
                        "&&" => x.and(&y),
                        "||" => x.or(&y),
                        "=>" => x.implies(&y),
                        _ => x.iff(&y),
                    })
                }
                "until" | "releases" | "since" | "triggered" => {
                    let top = match *op {
                        "until" => TemporalBinaryOp::Until,
                        "releases" => TemporalBinaryOp::Releases,
                        "since" => TemporalBinaryOp::Since,
                        _ => TemporalBinaryOp::Triggered,
                    };
                    let x = self.formula(a, env)?;
                    let y = self.formula(b, env)?;
                    Val::F(x.temporal_binary(top, &y))
                }
                // `->` and the arrows with multiplicities: outside a field's
                // type, a product.
                _ => Val::E(self.expr(a, env)?.product(&self.expr(b, env)?)),
            },
            Term::IfElse(c, a, b) => {
                let cond = self.formula(c, env)?;
                match (self.val(a, env)?, self.val(b, env)?) {
                    (Val::E(x), Val::E(y)) => Val::E(Expr::if_then_else(&cond, &x, &y)),
                    (Val::F(x), Val::F(y)) => Val::F(cond.implies(&x).and(&cond.not().implies(&y))),
                    _ => {
                        self.err(
                            "als.sort",
                            "`else` with a formula on one side and an expression on the other"
                                .to_string(),
                            n.pos,
                        );
                        return None;
                    }
                }
            }
            Term::Box(e, args) => {
                // `f[x]` calls `f` when it has parameters; a function with
                // none is a relation, and `f[x]` joins it: `x.f`.
                if let Term::Name(f) = &e.term
                    && self.param_count(f).is_some_and(|k| k > 0)
                    && !env.vars.iter().any(|(n, _)| n == f)
                {
                    let mut vals = Vec::new();
                    for a in args {
                        vals.push(self.val(a, env)?);
                    }
                    return self.call(f, vals, e.pos);
                }
                if let Term::Infix(".", recv, name) = &e.term
                    && let Term::Name(f) = &name.term
                    && self.param_count(f).is_some_and(|k| k > 0)
                    && !env.vars.iter().any(|(n, _)| n == f)
                {
                    let mut vals = vec![self.val(recv, env)?];
                    for a in args {
                        vals.push(self.val(a, env)?);
                    }
                    return self.call(f, vals, name.pos);
                }
                // e[a, b] is b.(a.e).
                let mut out = self.expr(e, env)?;
                for a in args {
                    out = self.expr(a, env)?.join(&out);
                }
                Val::E(out)
            }
            Term::Quant(q, decls, body) => {
                let mut inner = env.clone();
                let (ds, distinct) = self.decls(decls, &mut inner)?;
                let f = self.formula(body, &inner)?;
                let q = match *q {
                    "all" => Quantifier::All,
                    "some" => Quantifier::Some,
                    "no" => Quantifier::No,
                    "one" => Quantifier::One,
                    _ => Quantifier::Lone,
                };
                let f = if distinct.is_empty() {
                    f
                } else if q == Quantifier::All {
                    Formula::and_all(distinct).implies(&f)
                } else {
                    Formula::and_all(distinct).and(&f)
                };
                Val::F(Formula::quantified(q, ds, &f))
            }
            Term::Comprehension(decls, body) => {
                let mut inner = env.clone();
                let (ds, distinct) = self.decls(decls, &mut inner)?;
                let f = self.formula(body, &inner)?;
                let f = if distinct.is_empty() {
                    f
                } else {
                    Formula::and_all(distinct).and(&f)
                };
                Val::E(Expr::comprehension(ds, &f))
            }
            Term::Block(items) if items.len() == 1 => return self.val(&items[0], env),
            Term::Block(items) => {
                let mut fs = Vec::new();
                for i in items {
                    fs.push(self.formula(i, env)?);
                }
                Val::F(Formula::and_all(fs))
            }
            Term::Let(binds, body) => {
                let mut inner = env.clone();
                for (name, e) in binds {
                    let v = self.val(e, &inner)?;
                    inner.vars.push((name.clone(), v));
                }
                return self.val(body, &inner);
            }
        })
    }
}
