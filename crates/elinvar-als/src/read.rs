//! From the syntax tree to a model of the builder (LOGIC.md section 15).

use crate::parse::{DeclT, FileT, Node, ParamsT, Pos, SigT, Term};
use elinvar::logic::{
    BinaryOp, Decl, DeclMult, Error, Expr, Formula, IntComparison, IntExpr, IntOp, Multiplicity,
    Place, Quantifier, TemporalBinaryOp, TemporalOp, UnaryOp, Variable,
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
        "a predicate or function called with the wrong number of arguments, or with arguments whose types fit none or more than one of its overloads",
        "pass one argument per parameter, of the types of the declaration meant",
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
    elinvar::logic::Code::new(
        "sql.skipped",
        "SQL import with `--strict` encountered a statement or constraint it does not read",
        "rewrite or remove the unsupported SQL rule, or drop `--strict` to inspect the skipped comments",
    ),
    elinvar::logic::Code::new(
        "sql.script",
        "`elinvar accepts` is given a SQL DML script containing a statement or expression it cannot read",
        "use single-row `INSERT INTO t (cols) VALUES (...)`, `UPDATE t SET ... WHERE ...`, and `DELETE FROM t WHERE ...` statements with literal or simple arithmetic values",
    ),
    elinvar::logic::Code::new(
        "sql.database",
        "`elinvar fuzz` could not run the external database command given to `--against` or the database rejected the schema",
        "check that `--against` names an installed database CLI (for example `--against sqlite3`) and that the schema loads without error",
    ),
    elinvar::logic::Code::new(
        "als.int_wrap",
        "warning: an integer literal written in the model does not fit the command's `Int` bitwidth and wraps",
        "increase the command's `Int` bitwidth (for example `but 6 Int`), or use a smaller literal",
    ),
    elinvar::logic::Code::new(
        "als.unframed_var",
        "warning: a step predicate updates some changing (`var`) relations while leaving others unconstrained",
        "add `r' = r` (or another constraint) in the step predicate for each changing relation it should leave unchanged",
    ),
    elinvar::logic::Code::new(
        "als.default_command",
        "warning: the file has no `run` or `check` command, so Alloy's default command, `run {}` named Default, was run, which only shows the rules allow some case",
        "add the command meant, such as `check Name for 4` for a promise or `run Name for 4` for an example",
    ),
    elinvar::logic::Code::new(
        "als.empty_by_type",
        "warning: a join, intersection, or comparison combines expressions whose column types never overlap",
        "check the column types on both sides; the join or intersection is always empty, or the comparison is trivially decided by types",
    ),
];

pub(crate) fn als_error(code: &'static str, message: String, place: Place) -> Error {
    let fix = ALS_CODES
        .iter()
        .find(|c| c.code == code)
        .map(|c| c.fix)
        .expect("every als code is listed in ALS_CODES");
    Error::with_fix(code, message, fix).at(place)
}

/// One command of the file, ready to run.
#[derive(Clone, Debug)]
#[non_exhaustive]
pub struct CommandSpec {
    /// Its label, or the predicate or assertion it names, or `run$k`.
    pub name: String,
    /// `check` or `run`.
    pub check: bool,
    formula: Formula,
    default_scope: usize,
    scopes: Vec<(Expr, usize, bool)>,
    steps: Option<usize>,
    /// `for 5 Int`: the bitwidth (LOGIC.md 16.1).
    bitwidth: Option<u32>,
    /// `for 4 seq`: the length limit of `seq/Int` (LOGIC.md 15.1).
    seq_scope: Option<usize>,
    /// The file's `expect` for it.
    pub expect: Option<u64>,
    /// Optional k-induction depth (`by induction [k]`, N9).
    inductive: Option<usize>,
    /// Helper invariants from `using Q1, Q2` (N9).
    using_invariants: Vec<Formula>,
    /// Warnings raised specifically while reading this command (B17).
    warnings: Vec<Error>,
    /// Integer literals written specifically inside this command (B17).
    int_literals: Vec<(i64, Place)>,
    /// Step labels extracted from this command's own trace formula (B12).
    step_labels: Vec<(String, Vec<Variable>, Vec<Expr>, Formula)>,
    /// Why the command cannot run, when the file asks for what Elinvar
    /// does not do (LOGIC.md 15.2).
    error: Option<Error>,
}

impl CommandSpec {
    /// The explicit `Int` bitwidth requested by the command, if any.
    #[must_use]
    pub fn bitwidth(&self) -> Option<u32> {
        self.bitwidth
    }

    /// The command's default scope for top-level signatures.
    #[must_use]
    pub fn default_scope(&self) -> usize {
        self.default_scope
    }
}

/// A model read from text, with its commands.
#[derive(Clone, Debug)]
#[non_exhaustive]
pub struct AlsModel {
    /// The model.
    pub model: Model,
    /// The commands, in the order of the file.
    pub commands: Vec<CommandSpec>,
    /// `Int` and `seq/Int` when the model uses sequences.
    seq_int: Option<(Expr, Expr)>,
    /// Integer literals written in the model, for warning when a command's
    /// bitwidth wraps one (`als.int_wrap`).
    int_literals: Vec<(i64, Place)>,
    /// Model-wide warnings (such as `als.unframed_var`).
    warnings: Vec<Error>,
    /// Default `Int` bitwidth for commands that do not specify `N Int` (B53).
    default_bitwidth: Option<u32>,
}

fn wrap_signed(k: i64, bw: u32) -> i64 {
    let shift = 64 - bw.clamp(1, 32);
    (k << shift) >> shift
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
        let effective_bw = spec.bitwidth.or(self.default_bitwidth);
        if let Some(w) = effective_bw {
            cmd = cmd.bitwidth(w);
        }
        if let Some(e) = spec.expect {
            cmd = cmd.expect(e);
        }
        if let Some(k) = spec.inductive {
            cmd = cmd.by_induction(k);
        }
        for inv in &spec.using_invariants {
            cmd = cmd.using_invariant(inv.clone());
        }
        for (sname, vars, ranges, formula) in &spec.step_labels {
            cmd = cmd.with_step_label(sname, vars.clone(), ranges.clone(), formula.clone());
        }
        let bw = effective_bw.unwrap_or(elinvar::logic::DEFAULT_BITWIDTH);
        if let Some((ints, seq_int)) = &self.seq_int {
            let max_pos = (1i64 << (bw.max(1) - 1)) as usize;
            let limit = spec.seq_scope.unwrap_or(4).min(max_pos) as i64;
            let i = Variable::new("seq_i");
            let ie = Expr::variable(&i);
            let iv = ie.sum();
            let in_range = iv
                .gte(&IntExpr::constant(0))
                .and(&iv.lt(&IntExpr::constant(limit)));
            let def = Formula::all(vec![Decl::new(&i, ints)], &ie.is_in(seq_int).iff(&in_range));
            cmd = cmd.with_fact("seq/Int", def);
        }
        // B4 & B17: warn if any integer literal in the model or this command
        // wraps at this command's bitwidth.
        if (1..=32).contains(&bw) {
            let min = -(1i64 << (bw - 1));
            let max = (1i64 << (bw - 1)) - 1;
            let mut seen = Vec::new();
            for (k, place) in self.int_literals.iter().chain(&spec.int_literals) {
                if (*k < min || *k > max) && !seen.contains(&(*k, place.line, place.column)) {
                    seen.push((*k, place.line, place.column));
                    let wrapped = wrap_signed(*k, bw);
                    cmd = cmd.with_warning(als_error(
                        "als.int_wrap",
                        format!(
                            "integer literal {k} does not fit {bw}-bit Int ({min}..{max}) and wraps to {wrapped}"
                        ),
                        place.clone(),
                    ));
                }
            }
        }
        for w in self.warnings.iter().chain(&spec.warnings) {
            cmd = cmd.with_warning(w.clone());
        }
        if let Some(e) = &spec.error {
            cmd = cmd.with_error(e.clone());
        }
        cmd
    }

    /// The command with this name.
    pub fn find(&self, name: &str) -> Option<&CommandSpec> {
        self.commands.iter().find(|c| c.name == name)
    }
}

/// The functions and predicates of `util/ordering`, with their numbers of
/// parameters.
/// The functions and predicates of util/integer read, with their number of
/// parameters (LOGIC.md 15.1).
const INT_BUILTINS: [(&str, usize); 27] = [
    ("add", 2),
    ("plus", 2),
    ("sub", 2),
    ("minus", 2),
    ("mul", 2),
    ("div", 2),
    ("rem", 2),
    ("negate", 1),
    ("eq", 2),
    ("gt", 2),
    ("lt", 2),
    ("gte", 2),
    ("lte", 2),
    ("zero", 1),
    ("pos", 1),
    ("neg", 1),
    ("nonpos", 1),
    ("nonneg", 1),
    ("signum", 1),
    ("larger", 2),
    ("smaller", 2),
    ("max", 1),
    ("min", 1),
    ("prevs", 1),
    ("nexts", 1),
    ("int2elem", 3),
    ("elem2int", 2),
];

/// Sequence functions and predicates (`util/sequniv.als` at `59ba203`,
/// LOGIC.md 15.1), with their number of parameters.
const SEQ_BUILTINS: [(&str, usize); 20] = [
    ("isSeq", 1),
    ("elems", 1),
    ("first", 1),
    ("last", 1),
    ("rest", 1),
    ("butlast", 1),
    ("isEmpty", 1),
    ("hasDups", 1),
    ("inds", 1),
    ("lastIdx", 1),
    ("afterLastIdx", 1),
    ("idxOf", 2),
    ("lastIdxOf", 2),
    ("indsOf", 2),
    ("add", 2),
    ("delete", 2),
    ("append", 2),
    ("setAt", 3),
    ("insert", 3),
    ("subseq", 3),
];

/// The aliases of the orderings Elinvar's library modules open. As in
/// Alloy, where a module's own opens are its own, an unqualified `first`
/// or `next` in the model means the model's ordering before one of these
/// (LOGIC.md 15.1).
const MODULE_ORDERINGS: [&str; 3] = ["natural_ord", "sequence_ord", "seqrel_ord"];

/// The orderings in the order Pardinus visits them, which decides which
/// of two orderings over one part of the universe fixes its set (LOGIC.md
/// 12.9): by the name of the ordering's `Next` relation
/// (`SymmetryBreaker.sort` at `d3e7aea`), which Alloy names
/// `alias/Ord.Next` (`BoundsComputer` and `CompUtil.parseRecursively` at
/// `59ba203`), a library module's own ordering being `module/ord`.
fn pardinus_order(orderings: &[(String, (String, Pos))]) -> Vec<(&String, &(String, Pos))> {
    let key = |alias: &str| match alias.strip_suffix("_ord") {
        Some(module) if MODULE_ORDERINGS.contains(&alias) => format!("{module}/ord/Ord.Next"),
        _ => format!("{alias}/Ord.Next"),
    };
    let mut out: Vec<(&String, &(String, Pos))> = orderings.iter().map(|(a, e)| (a, e)).collect();
    out.sort_by_key(|(a, _)| key(a));
    out
}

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
    /// An integer (LOGIC.md 16.2).
    I(IntExpr),
}

#[derive(Clone, Default)]
struct Env {
    vars: Vec<(String, Val)>,
    /// In a signature's fact or field, its fields and its ancestors',
    /// each read as `this.f`.
    this_fields: Vec<(String, Expr)>,
}

struct Reader<'t> {
    file: &'t str,
    m: Model,
    /// Open orderings: alias, ordering, and whether opened implicitly, by an
    /// `enum` or inside a library module (LOGIC.md 15.1, B27).
    orderings: Vec<(String, elinvar::Ordering, bool)>,
    /// With several orderings open, the one an unqualified `first` or
    /// `next` means where the context's type says so.
    prefer: Option<usize>,
    sigs: Vec<(String, Expr)>,
    /// Fields: name, relation, and the signature that declares it.
    fields: Vec<(String, Expr, String)>,
    /// The top-level sets each variable's columns range over, for telling
    /// overloaded fields apart and for typing fields (LOGIC.md 15.1).
    var_types: Vec<(Variable, Vec<Vec<String>>)>,
    /// Each signature's parent, for its ancestors' fields.
    parents: Vec<(String, String)>,
    /// Signatures declared `in` another: a scope cannot be given to them.
    subset_sigs: Vec<String>,
    /// Subsets of a union, `sig C in A + B`, and of those: relations, not
    /// sets of the builder, with the sets their atoms come from.
    union_subsets: Vec<(String, Vec<Expr>)>,
    preds: Vec<&'t ParamsT>,
    funs: Vec<&'t ParamsT>,
    asserts: Vec<(&'t str, &'t Node)>,
    /// `seq/Int` subset of `Int`, created lazily when a model uses `seq`.
    seq_int: Option<Expr>,
    /// Each string literal of the file, with its set (LOGIC.md 15.1).
    strings: Vec<(String, Expr)>,
    /// `String`, when the file names it or has a string literal.
    string_set: Option<Expr>,
    /// The string literals read so far, in order.
    strings_read: Vec<String>,
    calls: Vec<String>,
    int_literals: Vec<(i64, Place)>,
    warnings: Vec<Error>,
    errors: Vec<Error>,
}

/// An expression or a formula read in a model's context.
#[derive(Clone, Debug)]
#[non_exhaustive]
pub enum Evaluable {
    /// An expression.
    Expr(Expr),
    /// A formula.
    Formula(Formula),
    /// An integer expression.
    Int(IntExpr),
}

/// Reads model text and then `expression` in its context, as `elinvar
/// eval` does, using `loader` for local modules.
pub fn read_with_expression_loader(
    file: &str,
    text: &str,
    expression: &str,
    loader: Loader<'_>,
) -> Result<(AlsModel, Evaluable), Vec<Error>> {
    let tokens = crate::parse::Lexer::tokens("expression", expression).map_err(|e| vec![e])?;
    let mut parser = crate::parse::Parser::new("expression", tokens);
    let node = parser.expr(0).map_err(|e| vec![e])?;
    parser.at_end().map_err(|e| vec![e])?;
    read_inner(file, text, Some(&node), ReadOptions::default(), loader)
        .map(|(m, t)| (m, t.expect("an expression was given")))
}

/// Reads model text and then `expression` in its context, as `elinvar
/// eval` does.
pub fn read_with_expression(
    file: &str,
    text: &str,
    expression: &str,
) -> Result<(AlsModel, Evaluable), Vec<Error>> {
    read_with_expression_loader(file, text, expression, &no_modules)
}

/// Reads model text and resolves a named function, parameterized predicate,
/// or expression to a single relational `Expr`, as `elinvar diff --of FUN`
/// does (W10). Parameterized functions `fun f[x: S, ...]: ...` are lifted to
/// their graph `{ x: S, ..., $ret0: univ, ... | $ret in f[x, ...] }`.
pub fn read_with_function_loader(
    file: &str,
    text: &str,
    fun_name: &str,
    loader: Loader<'_>,
) -> Result<(AlsModel, Expr), Vec<Error>> {
    let tokens = crate::parse::Lexer::tokens(file, text).map_err(|e| vec![e])?;
    let mut tree = crate::parse::Parser::new(file, tokens)
        .file()
        .map_err(|e| vec![e])?;
    merge_local_modules(&mut tree, loader, &mut Vec::new())?;
    main_module_params(&mut tree);
    merge_modules(&mut tree).map_err(|e| vec![e])?;
    let mut r = Reader {
        file,
        m: Model::new(),
        orderings: Vec::new(),
        prefer: None,
        sigs: Vec::new(),
        fields: Vec::new(),
        var_types: Vec::new(),
        union_subsets: Vec::new(),
        subset_sigs: tree
            .sigs
            .iter()
            .filter(|s| s.inside.is_some())
            .flat_map(|s| s.names.iter().map(|(n, _)| n.clone()))
            .collect(),
        parents: tree
            .sigs
            .iter()
            .flat_map(|s| {
                let parent = s
                    .extends
                    .as_ref()
                    .or(s.inside.as_ref())
                    .map(|(p, _)| p.clone());
                s.names
                    .iter()
                    .filter_map(move |(n, _)| parent.clone().map(|p| (n.clone(), p)))
            })
            .collect(),
        preds: tree.preds.iter().collect(),
        funs: tree.funs.iter().collect(),
        asserts: tree
            .asserts
            .iter()
            .map(|(n, _, b)| (n.as_str(), b))
            .collect(),
        seq_int: None,
        calls: Vec::new(),
        int_literals: Vec::new(),
        strings: Vec::new(),
        string_set: None,
        strings_read: Vec::new(),
        warnings: Vec::new(),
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
    r.strings(&tree);
    for (alias, (elem, pos)) in pardinus_order(&tree.orderings) {
        if r.union_cols(elem).is_some() {
            // LOGIC.md 15.2: an ordering on a subset of a union.
            r.err(
                "als.unsupported",
                format!("`open util/ordering[{elem}]`: an ordering on a subset of a union of signatures is not read (LOGIC.md 15.2)"),
                *pos,
            );
            continue;
        }
        match r.sig(elem) {
            Some(set) => {
                let o = match r.orderings.iter().find(|(_, o, _)| o.set.same_node(&set)) {
                    Some((_, o, _)) => o.clone(),
                    None => r.m.ordering(&set),
                };
                r.orderings
                    .push((alias.clone(), o, MODULE_ORDERINGS.contains(&alias.as_str())));
            }
            None => r.err(
                "als.unknown_name",
                format!("`{elem}` is not a signature"),
                *pos,
            ),
        }
    }
    for (elem, _) in &tree.enum_orderings {
        if let Some(set) = r.sig(elem) {
            let o = match r.orderings.iter().find(|(_, o, _)| o.set.same_node(&set)) {
                Some((_, o, _)) => o.clone(),
                None => r.m.enum_ordering(&set),
            };
            if !r.orderings.iter().any(|(_, x, _)| x.set.same_node(&set)) {
                r.orderings.push((format!("{elem}/ord"), o, true));
            }
        }
    }
    r.field_decls(&tree.sigs);
    for (idx, (name, f)) in tree.facts.iter().enumerate() {
        if let Some(f) = r.formula(f, &Env::default()) {
            let label = match name {
                Some(n) => format!("fact {n}"),
                None => format!("fact {}", idx + 1),
            };
            r.m.fact_named(label, f);
        }
    }
    r.sig_facts(&tree.sigs);
    r.analyze_steps(&tree);
    let mut commands = r.commands(&tree);
    if tree.commands.is_empty() {
        commands.push(CommandSpec {
            name: "Default".to_string(),
            check: false,
            formula: Formula::truth(),
            default_scope: 3,
            scopes: Vec::new(),
            steps: None,
            bitwidth: None,
            seq_scope: None,
            expect: None,
            inductive: None,
            using_invariants: Vec::new(),
            // LOGIC.md 15.1: said, so a forgotten command is not a quiet "found".
            warnings: vec![als_error(
                "als.default_command",
                "the file has no command, so Alloy's default, `run {} for 3` named Default, was run"
                    .to_string(),
                r.place(Pos { line: 1, column: 1 }),
            )],
            int_literals: Vec::new(),
            step_labels: Vec::new(),
            error: None,
        });
    }

    let expr = r.resolve_function_graph(fun_name);
    if r.errors.is_empty() {
        let seq_int = r.seq_int.clone().map(|si| {
            let ints = r.sig("Int").expect("seq_int creates Int");
            (ints, si)
        });
        let expr = expr.ok_or_else(|| {
            vec![als_error(
                "als.unknown_name",
                format!("`{fun_name}` is not a function or expression in `{file}`"),
                Place::new(file, 1, 1),
            )]
        })?;
        Ok((
            AlsModel {
                model: r.m,
                commands,
                seq_int,
                int_literals: r.int_literals,
                warnings: r.warnings,
                default_bitwidth: None,
            },
            expr,
        ))
    } else {
        Err(r.errors)
    }
}

/// Reads model text and resolves `fun_name` to a relational `Expr`, without
/// reading local modules from disk.
pub fn read_with_function(
    file: &str,
    text: &str,
    fun_name: &str,
) -> Result<(AlsModel, Expr), Vec<Error>> {
    read_with_function_loader(file, text, fun_name, &no_modules)
}

/// The modules Elinvar reads besides `util/ordering` (LOGIC.md 15.1), in
/// its own words, with their parameter.
/// Calls `f` on every node of `tree`.
fn each_node(tree: &FileT, f: &mut dyn FnMut(&Node)) {
    fn walk(n: &Node, f: &mut dyn FnMut(&Node)) {
        f(n);
        match &n.term {
            Term::Name(_)
            | Term::Number(_)
            | Term::Str(_)
            | Term::None
            | Term::Univ
            | Term::Iden => {}
            Term::Prefix(_, a) | Term::Prime(a) => walk(a, f),
            Term::Infix(_, a, b) => {
                walk(a, f);
                walk(b, f);
            }
            Term::Chain(_, items) | Term::Block(items) => items.iter().for_each(|i| walk(i, f)),
            Term::IfElse(a, b, c) => {
                walk(a, f);
                walk(b, f);
                walk(c, f);
            }
            Term::Box(a, args) => {
                walk(a, f);
                args.iter().for_each(|i| walk(i, f));
            }
            Term::Quant(_, decls, body) | Term::Comprehension(decls, body) => {
                decls.iter().for_each(|d| walk(&d.expr, f));
                walk(body, f);
            }
            Term::Let(binds, body) => {
                binds.iter().for_each(|(_, e)| walk(e, f));
                walk(body, f);
            }
        }
    }
    for s in &tree.sigs {
        s.fields.iter().for_each(|d| walk(&d.expr, f));
        if let Some(fact) = &s.fact {
            walk(fact, f);
        }
    }
    tree.facts.iter().for_each(|(_, n)| walk(n, f));
    for p in tree.preds.iter().chain(&tree.funs) {
        p.params.iter().for_each(|d| walk(&d.expr, f));
        walk(&p.body, f);
    }
    tree.asserts.iter().for_each(|(_, _, n)| walk(n, f));
    for c in &tree.commands {
        if let Err(n) = &c.target {
            walk(n, f);
        }
    }
}

pub(crate) fn module_text(name: &str) -> Option<(&'static str, Option<&'static str>)> {
    match name {
        "util/relation" => Some((include_str!("modules/relation.als"), None)),
        "util/graph" => Some((include_str!("modules/graph.als"), Some("node"))),
        "util/boolean" => Some((include_str!("modules/boolean.als"), None)),
        "util/ternary" => Some((include_str!("modules/ternary.als"), None)),
        "util/natural" => Some((include_str!("modules/natural.als"), None)),
        "util/time" => Some((include_str!("modules/time.als"), None)),
        "util/sequence" => Some((include_str!("modules/sequence.als"), Some("elem"))),
        "util/seqrel" => Some((include_str!("modules/seqrel.als"), Some("elem"))),
        "util/history" => Some((include_str!("modules/history.als"), Some("Tick"))),
        _ => None,
    }
}

/// Opens the file's modules: their signatures, predicates, and functions
/// join the file's, each under its own name and `alias/name`, a
/// declaration of the file winning over a module's of the same name and
/// number of parameters.
fn merge_modules(tree: &mut FileT) -> Result<(), Error> {
    let mut queue: Vec<(String, Vec<String>, String)> = tree.opens.clone();
    let mut done: Vec<(String, Vec<String>)> = Vec::new();
    let mut aliases: Vec<String> = Vec::new();
    // A module opened with two lists of arguments is two modules, as Alloy
    // makes one for each list (LOGIC.md 15.1): each copy's declarations are
    // named `alias/name`, and `alias/name` is kept, not read as `name`.
    let mut separate: Vec<String> = Vec::new();
    for (name, args, _) in &tree.opens {
        let other = tree.opens.iter().any(|(n, a, _)| n == name && a != args);
        if other && !separate.contains(name) {
            separate.push(name.clone());
        }
    }
    let own: Vec<(String, usize)> = tree
        .preds
        .iter()
        .chain(&tree.funs)
        .map(|p| (p.name.clone(), p.params.iter().map(|d| d.names.len()).sum()))
        .collect();
    while let Some((name, args, alias)) = queue.pop() {
        if separate.contains(&name) {
            let (text, param) = module_text(&name).expect("the parser opens only modules it knows");
            let header = match param {
                Some(p) => format!("module {name} [{p}]\n{text}"),
                None => format!("module {name}\n{text}"),
            };
            let module = load_module(&name, &header, &args, &alias).map_err(|mut e| e.remove(0))?;
            tree.preds.extend(module.preds);
            tree.funs.extend(module.funs);
            let mut sigs = module.sigs;
            sigs.append(&mut tree.sigs);
            tree.sigs = sigs;
            if name == "util/graph" {
                queue.push((
                    "util/relation".to_string(),
                    Vec::new(),
                    "relation".to_string(),
                ));
            }
            continue;
        }
        aliases.push(alias);
        if done.contains(&(name.clone(), args.clone())) {
            continue;
        }
        done.push((name.clone(), args.clone()));
        let (text, param) = module_text(&name).expect("the parser opens only modules it knows");
        let mut toks = crate::parse::Lexer::tokens(&name, text)?;
        if let (Some(p), Some(a)) = (param, args.first()) {
            crate::parse::Parser::rename(&mut toks, p, a);
        }
        let module = crate::parse::Parser::new(&name, toks).file()?;
        // util/graph uses util/relation.
        if name == "util/graph" {
            queue.push((
                "util/relation".to_string(),
                Vec::new(),
                "relation".to_string(),
            ));
        }
        let count = |p: &ParamsT| p.params.iter().map(|d| d.names.len()).sum::<usize>();
        for (mine, theirs) in [
            (&mut tree.preds, module.preds),
            (&mut tree.funs, module.funs),
        ] {
            for p in theirs {
                // The model's own declaration wins; two modules' declarations
                // of one name are overloads (`relation/dom`, `ternary/dom`).
                if !own.iter().any(|(n, c)| *n == p.name && *c == count(&p)) {
                    mine.push(p);
                }
            }
        }
        let mut sigs = module.sigs;
        sigs.append(&mut tree.sigs);
        tree.sigs = sigs;
        // util/natural's facts and its ordering of `Natural`.
        tree.facts.extend(module.facts);
        tree.orderings.extend(module.orderings);
    }
    // `alias/name` for a module's declaration is `name`.
    fn unqualify(n: &mut Node, aliases: &[String]) {
        match &mut n.term {
            Term::Name(name) => {
                if let Some((a, rest)) = name.split_once('/')
                    && aliases.iter().any(|x| x == a)
                {
                    *name = rest.to_string();
                }
            }
            Term::Prefix(_, a) | Term::Prime(a) => unqualify(a, aliases),
            Term::Infix(_, a, b) => {
                unqualify(a, aliases);
                unqualify(b, aliases);
            }
            Term::Chain(_, items) => {
                for it in items {
                    unqualify(it, aliases);
                }
            }
            Term::IfElse(a, b, c) => {
                unqualify(a, aliases);
                unqualify(b, aliases);
                unqualify(c, aliases);
            }
            Term::Box(a, args) => {
                unqualify(a, aliases);
                for x in args {
                    unqualify(x, aliases);
                }
            }
            Term::Quant(_, decls, body) | Term::Comprehension(decls, body) => {
                for d in decls {
                    unqualify(&mut d.expr, aliases);
                }
                unqualify(body, aliases);
            }
            Term::Block(items) => {
                for x in items {
                    unqualify(x, aliases);
                }
            }
            Term::Let(binds, body) => {
                for (_, x) in binds {
                    unqualify(x, aliases);
                }
                unqualify(body, aliases);
            }
            Term::Number(_) | Term::Str(_) | Term::None | Term::Univ | Term::Iden => {}
        }
    }
    if aliases.is_empty() {
        return Ok(());
    }
    for (_, f) in &mut tree.facts {
        unqualify(f, &aliases);
    }
    for p in tree.preds.iter_mut().chain(tree.funs.iter_mut()) {
        for d in &mut p.params {
            unqualify(&mut d.expr, &aliases);
        }
        unqualify(&mut p.body, &aliases);
    }
    for (_, _, a) in &mut tree.asserts {
        unqualify(a, &aliases);
    }
    for s in &mut tree.sigs {
        for d in &mut s.fields {
            unqualify(&mut d.expr, &aliases);
        }
        if let Some(f) = &mut s.fact {
            unqualify(f, &aliases);
        }
    }
    for c in &mut tree.commands {
        if let Err(b) = &mut c.target {
            unqualify(b, &aliases);
        }
    }
    Ok(())
}

/// How model text is read.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct ReadOptions {
    /// Put Alloy's 16 integer atoms, a set `Int` of exactly 16 atoms, in
    /// every command's universe, so `univ`, `iden`, and `*` range over what
    /// they range over in Alloy (LOGIC.md 10 and 15.1). Off by default.
    pub alloy_int_atoms: bool,
    /// Default `Int` bitwidth for commands that do not explicitly write `N Int`
    /// (used when checking `.sql` schemas with sidecar `.als` promises, B53).
    pub default_bitwidth: Option<u32>,
}

impl ReadOptions {
    /// With or without Alloy's integer atoms.
    #[must_use]
    pub fn alloy_int_atoms(mut self, on: bool) -> ReadOptions {
        self.alloy_int_atoms = on;
        self
    }

    /// Sets the default `Int` bitwidth for commands that omit `N Int` (B53).
    #[must_use]
    pub fn default_bitwidth(mut self, bits: u32) -> ReadOptions {
        self.default_bitwidth = Some(bits);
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
    read_inner(file, text, None, options, &no_modules).map(|(m, _)| m)
}

/// Reads model text with options, finding the model's own modules with
/// `loader`.
pub fn read_with_loader(
    file: &str,
    text: &str,
    options: ReadOptions,
    loader: Loader<'_>,
) -> Result<AlsModel, Vec<Error>> {
    read_inner(file, text, None, options, loader).map(|(m, _)| m)
}

/// Finds a model's own module by its path, as in `open chapter6/memory/a`;
/// `None` when there is none.
pub type Loader<'l> = &'l dyn Fn(&str) -> Option<String>;

fn no_modules(_: &str) -> Option<String> {
    None
}

/// The file a module path names, relative to the directory of the file
/// that opens it, as Alloy finds it: the opening file's own module name
/// says how deep it sits below the root of the paths.
pub fn module_file(opening_file: &str, opening_text: &str, module: &str) -> String {
    let declared = opening_text
        .lines()
        .map(str::trim)
        .find(|l| !l.is_empty() && !l.starts_with("--") && !l.starts_with("//"))
        .and_then(|l| l.strip_prefix("module "))
        .and_then(|l| l.split_whitespace().next())
        .map(|m| m.split('[').next().unwrap_or(m).to_string());
    let sep = if opening_file.contains('\\') && !opening_file.contains('/') {
        '\\'
    } else {
        '/'
    };
    let mut dir: Vec<&str> = opening_file.split(['/', '\\']).collect();
    dir.pop();
    if let Some(m) = declared {
        for _ in 1..m.split('/').count() {
            dir.pop();
        }
    }
    let sep_s = sep.to_string();
    let mut path = dir.join(&sep_s);
    if !path.is_empty() {
        path.push(sep);
    }
    let module_path = if sep == '\\' {
        module.replace('/', "\\")
    } else {
        module.to_string()
    };
    format!("{path}{module_path}.als")
}

/// The parameters of the main module become signatures when nothing
/// declares them, as in Alloy.
fn main_module_params(tree: &mut FileT) {
    for p in tree.module_params.clone() {
        if !tree
            .sigs
            .iter()
            .any(|s| s.names.iter().any(|(n, _)| *n == p))
        {
            tree.sigs.push(SigT {
                names: vec![(p, Pos { line: 1, column: 1 })],
                is_abstract: false,
                mult: None,
                var: false,
                extends: None,
                inside: None,
                also_in: Vec::new(),
                fields: Vec::new(),
                fact: None,
            });
        }
    }
}

/// Opens a model's own modules (LOGIC.md 15.1): each declaration of a
/// module opened as `a` is named `a/name`, its parameters are the
/// arguments it is opened with, and a module it opens as `b` is `a/b`.
fn merge_local_modules(
    tree: &mut FileT,
    loader: Loader<'_>,
    open: &mut Vec<String>,
) -> Result<(), Vec<Error>> {
    let opens = std::mem::take(&mut tree.local_opens);
    for (name, args, alias, pos) in opens {
        let place = Place::new(name.clone(), pos.line, pos.column);
        let Some(text) = loader(&name) else {
            return Err(vec![als_error(
                "als.unsupported",
                format!("`open {name}`: the module's file is not found"),
                place,
            )]);
        };
        if open.contains(&alias) {
            continue;
        }
        open.push(alias.clone());
        let mut module = load_module(&name, &text, &args, &alias)?;
        let nested = std::mem::take(&mut module.local_opens);
        let mut inner = FileT {
            local_opens: nested
                .into_iter()
                .map(|(n, a, al, p)| (n, a, format!("{alias}/{al}"), p))
                .collect(),
            ..FileT::default()
        };
        merge_local_modules(&mut inner, loader, open)?;
        for part in [inner, module] {
            tree.sigs.extend(part.sigs);
            tree.facts.extend(part.facts);
            tree.preds.extend(part.preds);
            tree.funs.extend(part.funs);
            tree.asserts.extend(part.asserts);
            tree.opens.extend(part.opens);
            tree.orderings.extend(part.orderings);
            tree.enum_orderings.extend(part.enum_orderings);
            tree.unsupported.extend(part.unsupported);
        }
    }
    Ok(())
}

/// Parses a module with its declarations named `alias/name` and its
/// parameters replaced by `args`.
fn load_module(name: &str, text: &str, args: &[String], alias: &str) -> Result<FileT, Vec<Error>> {
    use crate::parse::{Lexer, Parser, Tok};
    let toks = Lexer::tokens(name, text).map_err(|e| vec![e])?;
    let first = Parser::new(name, toks.clone())
        .file()
        .map_err(|e| vec![e])?;
    let mut declared: Vec<String> = Vec::new();
    for s in &first.sigs {
        declared.extend(s.names.iter().map(|(n, _)| n.clone()));
        for d in &s.fields {
            declared.extend(d.names.iter().map(|(n, _)| n.clone()));
        }
    }
    for p in first.preds.iter().chain(&first.funs) {
        declared.push(p.name.clone());
    }
    declared.extend(first.asserts.iter().map(|(n, _, _)| n.clone()));
    let aliases: Vec<String> = first
        .local_opens
        .iter()
        .map(|(_, _, a, _)| a.clone())
        .collect();
    let params = first.module_params.clone();
    let mut toks = toks;
    for i in 0..toks.len() {
        let after_slash = i > 0 && matches!(toks[i - 1].0, Tok::Sym("/"));
        let before_slash = matches!(toks.get(i + 1), Some((Tok::Sym("/"), _)));
        let Tok::Name(n) = &toks[i].0 else { continue };
        if after_slash {
            continue;
        }
        let renamed = if before_slash && aliases.contains(n) {
            Some(format!("{alias}/{n}"))
        } else if let Some(k) = params.iter().position(|p| p == n) {
            args.get(k).cloned()
        } else if declared.contains(n) && !before_slash {
            Some(format!("{alias}/{n}"))
        } else {
            None
        };
        if let Some(r) = renamed {
            toks[i].0 = Tok::Name(r);
        }
    }
    let mut module = Parser::new(name, toks).file().map_err(|e| vec![e])?;
    // A module's own commands are not the model's.
    module.commands.clear();
    module.module_params.clear();
    Ok(module)
}

fn read_inner(
    file: &str,
    text: &str,
    expression: Option<&Node>,
    options: ReadOptions,
    loader: Loader<'_>,
) -> Result<(AlsModel, Option<Evaluable>), Vec<Error>> {
    let tokens = crate::parse::Lexer::tokens(file, text).map_err(|e| vec![e])?;
    let mut tree = crate::parse::Parser::new(file, tokens)
        .file()
        .map_err(|e| vec![e])?;
    merge_local_modules(&mut tree, loader, &mut Vec::new())?;
    main_module_params(&mut tree);
    merge_modules(&mut tree).map_err(|e| vec![e])?;
    let mut r = Reader {
        file,
        m: Model::new(),
        orderings: Vec::new(),
        prefer: None,
        sigs: Vec::new(),
        fields: Vec::new(),
        var_types: Vec::new(),
        union_subsets: Vec::new(),
        subset_sigs: tree
            .sigs
            .iter()
            .filter(|s| s.inside.is_some())
            .flat_map(|s| s.names.iter().map(|(n, _)| n.clone()))
            .collect(),
        parents: tree
            .sigs
            .iter()
            .flat_map(|s| {
                let parent = s
                    .extends
                    .as_ref()
                    .or(s.inside.as_ref())
                    .map(|(p, _)| p.clone());
                s.names
                    .iter()
                    .filter_map(move |(n, _)| parent.clone().map(|p| (n.clone(), p)))
            })
            .collect(),
        preds: tree.preds.iter().collect(),
        funs: tree.funs.iter().collect(),
        asserts: tree
            .asserts
            .iter()
            .map(|(n, _, b)| (n.as_str(), b))
            .collect(),
        seq_int: None,
        calls: Vec::new(),
        int_literals: Vec::new(),
        strings: Vec::new(),
        string_set: None,
        strings_read: Vec::new(),
        warnings: Vec::new(),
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
    r.strings(&tree);
    if options.alloy_int_atoms {
        // Alloy's integer atoms are in every universe (ScopeComputer.java).
        r.ints();
    }
    for (alias, (elem, pos)) in pardinus_order(&tree.orderings) {
        if r.union_cols(elem).is_some() {
            // LOGIC.md 15.2: an ordering on a subset of a union.
            r.err(
                "als.unsupported",
                format!("`open util/ordering[{elem}]`: an ordering on a subset of a union of signatures is not read (LOGIC.md 15.2)"),
                *pos,
            );
            continue;
        }
        match r.sig(elem) {
            Some(set) => {
                // One ordering per set: Alloy makes one instance of a module
                // for each list of arguments, so two opens of
                // util/ordering[S] share theirs (LOGIC.md 15.1).
                let o = match r.orderings.iter().find(|(_, o, _)| o.set.same_node(&set)) {
                    Some((_, o, _)) => o.clone(),
                    None => r.m.ordering(&set),
                };
                r.orderings
                    .push((alias.clone(), o, MODULE_ORDERINGS.contains(&alias.as_str())));
            }
            None => r.err(
                "als.unknown_name",
                format!("`{elem}` is not a signature"),
                *pos,
            ),
        }
    }
    for (elem, _) in &tree.enum_orderings {
        if let Some(set) = r.sig(elem) {
            let o = match r.orderings.iter().find(|(_, o, _)| o.set.same_node(&set)) {
                Some((_, o, _)) => o.clone(),
                None => r.m.enum_ordering(&set),
            };
            if !r.orderings.iter().any(|(_, x, _)| x.set.same_node(&set)) {
                r.orderings.push((format!("{elem}/ord"), o, true));
            }
        }
    }
    r.field_decls(&tree.sigs);
    for (idx, (name, f)) in tree.facts.iter().enumerate() {
        if let Some(f) = r.formula(f, &Env::default()) {
            let label = match name {
                Some(n) => format!("fact {n}"),
                None => format!("fact {}", idx + 1),
            };
            r.m.fact_named(label, f);
        }
    }
    r.sig_facts(&tree.sigs);
    r.analyze_steps(&tree);
    let mut commands = r.commands(&tree);
    // A file without commands has Alloy's default, `run {}`, named Default.
    if tree.commands.is_empty() {
        commands.push(CommandSpec {
            name: "Default".to_string(),
            check: false,
            formula: Formula::truth(),
            default_scope: 3,
            scopes: Vec::new(),
            steps: None,
            bitwidth: None,
            seq_scope: None,
            expect: None,
            inductive: None,
            using_invariants: Vec::new(),
            // LOGIC.md 15.1: said, so a forgotten command is not a quiet "found".
            warnings: vec![als_error(
                "als.default_command",
                "the file has no command, so Alloy's default, `run {} for 3` named Default, was run"
                    .to_string(),
                r.place(Pos { line: 1, column: 1 }),
            )],
            int_literals: Vec::new(),
            step_labels: Vec::new(),
            error: None,
        });
    }
    let term = expression.and_then(|n| match r.val(n, &Env::default())? {
        Val::E(e) => Some(Evaluable::Expr(e)),
        Val::F(f) => Some(Evaluable::Formula(f)),
        Val::I(i) => Some(Evaluable::Int(i)),
    });
    if r.errors.is_empty() {
        let seq_int = r.seq_int.clone().map(|si| {
            let ints = r.sig("Int").expect("seq_int creates Int");
            (ints, si)
        });
        Ok((
            AlsModel {
                model: r.m,
                commands,
                seq_int,
                int_literals: r.int_literals,
                warnings: r.warnings,
                default_bitwidth: options.default_bitwidth,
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

    /// Resolves a function name, parameterized predicate name, or arbitrary
    /// Alloy expression into a single relational `Expr` (W10).
    fn resolve_function_graph(&mut self, fun_name: &str) -> Option<Expr> {
        let name = fun_name.trim();
        if let Some(f) = self.funs.iter().copied().find(|f| f.name == name) {
            if f.params.is_empty() {
                return match self.val(&f.body, &Env::default())? {
                    Val::E(e) => Some(e),
                    Val::I(i) => Some(i.to_set()),
                    Val::F(_) => {
                        self.err(
                            "als.sort",
                            format!("function `{name}` produces a formula, not a relation"),
                            f.pos,
                        );
                        None
                    }
                };
            }
            let mut inner = Env::default();
            let (mut ds, distinct) = self.decls(&f.params, &mut inner)?;
            let body = match self.val(&f.body, &inner)? {
                Val::E(e) => e,
                Val::I(i) => i.to_set(),
                Val::F(_) => {
                    self.err(
                        "als.sort",
                        format!("function `{name}` produces a formula, not a relation"),
                        f.pos,
                    );
                    return None;
                }
            };
            let ret_arity = body.arity().unwrap_or(1).max(1);
            let mut ret_expr: Option<Expr> = None;
            for j in 0..ret_arity {
                let v = Variable::new(format!("$ret{j}"));
                ds.push(Decl::new(&v, &Expr::univ()));
                let ve = Expr::variable(&v);
                ret_expr = Some(match ret_expr {
                    None => ve,
                    Some(acc) => acc.product(&ve),
                });
            }
            let membership = ret_expr.expect("ret_arity >= 1").is_in(&body);
            let cond = if distinct.is_empty() {
                membership
            } else {
                Formula::and_all(distinct).and(&membership)
            };
            return Some(Expr::comprehension(ds, &cond));
        }
        if let Some(p) = self
            .preds
            .iter()
            .copied()
            .find(|p| p.name == name && !p.params.is_empty())
        {
            let mut inner = Env::default();
            let (ds, distinct) = self.decls(&p.params, &mut inner)?;
            let body = self.formula(&p.body, &inner)?;
            let cond = if distinct.is_empty() {
                body
            } else {
                Formula::and_all(distinct).and(&body)
            };
            return Some(Expr::comprehension(ds, &cond));
        }
        let tokens = match crate::parse::Lexer::tokens("expression", name) {
            Ok(t) => t,
            Err(e) => {
                self.errors.push(e);
                return None;
            }
        };
        let mut parser = crate::parse::Parser::new("expression", tokens);
        let node = match parser.expr(0) {
            Ok(n) => n,
            Err(e) => {
                self.errors.push(e);
                return None;
            }
        };
        if let Err(e) = parser.at_end() {
            self.errors.push(e);
            return None;
        }
        match self.val(&node, &Env::default())? {
            Val::E(e) => Some(e),
            Val::I(i) => Some(i.to_set()),
            Val::F(_) => {
                self.err(
                    "als.sort",
                    format!("`{name}` is a formula, not a relation or function"),
                    Pos { line: 1, column: 1 },
                );
                None
            }
        }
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
        // Predicates and functions of one name are overloads, told apart
        // at each call (`call`): Alloy keeps a list of them per name
        // (`CompModule.addFunc` at 59ba203), so they are not checked here.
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
        let name = self.resolve(name);
        self.sigs
            .iter()
            .find(|(n, _)| *n == name)
            .map(|(_, e)| e.clone())
    }

    /// A name as declared: itself, or the one declaration of a module whose
    /// name ends in `/name` (LOGIC.md 15.1). With several, unchanged.
    fn resolve(&self, name: &str) -> String {
        let declared = self
            .sigs
            .iter()
            .map(|(n, _)| n.as_str())
            .chain(self.fields.iter().map(|(n, _, _)| n.as_str()))
            .chain(self.preds.iter().chain(&self.funs).map(|p| p.name.as_str()));
        let mut found: Vec<&str> = Vec::new();
        for d in declared {
            if d == name {
                return name.to_string();
            }
            if d.contains('/') && d.rsplit('/').next() == Some(name) && !found.contains(&d) {
                found.push(d);
            }
        }
        match found.as_slice() {
            [one] => (*one).to_string(),
            _ => name.to_string(),
        }
    }

    /// Signatures, each after the one it extends or is in.
    /// LOGIC.md 15.1: `String`, and for each string literal of the file a
    /// set that extends it, named by the literal in quotes, as Alloy names
    /// its atom. Each command makes the set exactly one atom if the command
    /// reads the literal and none otherwise (`commands`).
    fn strings(&mut self, tree: &FileT) {
        // Alloy 6.2.0 refuses `sig String` as a syntax error at the name.
        if let Some((_, pos)) = tree
            .sigs
            .iter()
            .flat_map(|s| &s.names)
            .find(|(n, _)| n == "String")
        {
            self.err(
                "als.syntax",
                "`String` is a built-in signature and cannot be declared".to_string(),
                *pos,
            );
            return;
        }
        let mut lits: Vec<String> = Vec::new();
        let mut named = false;
        each_node(tree, &mut |n: &Node| match &n.term {
            Term::Str(s) if !lits.contains(s) => lits.push(s.clone()),
            Term::Name(x) if x == "String" => named = true,
            _ => {}
        });
        named |= tree
            .commands
            .iter()
            .any(|c| c.scope.sets.iter().any(|(s, ..)| s == "String"));
        if lits.is_empty() && !named {
            return;
        }
        let set = self.m.set("String");
        for s in lits {
            let e = self.m.extends(&format!("\"{s}\""), &set);
            self.strings.push((s, e));
        }
        self.sigs.push(("String".to_string(), set.clone()));
        self.string_set = Some(set);
    }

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
                // LOGIC.md 15.1: a subset of a union, or of such a subset,
                // is a relation over its parents' sets, inside their union.
                if let Some((first, _)) = &s.inside
                    && (!s.also_in.is_empty() || self.union_cols(first).is_some())
                {
                    let parents: Vec<&String> = std::iter::once(first)
                        .chain(s.also_in.iter().map(|(p, _)| p))
                        .collect();
                    let exprs: Option<Vec<Expr>> = parents.iter().map(|p| self.sig(p)).collect();
                    let Some(exprs) = exprs else {
                        rest.push((
                            s,
                            &s.names[s.names.iter().position(|x| &x.0 == name).unwrap_or(0)],
                        ));
                        continue;
                    };
                    let mut cols: Vec<Expr> = Vec::new();
                    for (p, e) in parents.iter().zip(&exprs) {
                        for c in self.union_cols(p).unwrap_or_else(|| vec![e.clone()]) {
                            if !cols.iter().any(|x| x.to_string() == c.to_string()) {
                                cols.push(c);
                            }
                        }
                    }
                    let col_refs: Vec<&Expr> = cols.iter().collect();
                    let e = self.m.relation_over_unions(name, &[col_refs], s.var);
                    let union = exprs[1..].iter().fold(exprs[0].clone(), |a, b| a.union(b));
                    let mut f = e.is_in(&union);
                    if let Some(m) = s.mult {
                        f = f.and(&e.apply_multiplicity(mult(m)));
                    }
                    self.m
                        .fact_named(format!("sig {name}"), if s.var { f.always() } else { f });
                    self.m.set_place(&e, self.place(*pos));
                    self.sigs.push((name.clone(), e));
                    self.union_subsets.push((name.clone(), cols));
                    continue;
                }
                // CompModule.java at 59ba203: only a top-level signature or
                // an extension can be extended.
                if let Some((p, ppos)) = &s.extends
                    && self.subset_sigs.contains(&self.resolve(p))
                {
                    self.err(
                        "als.syntax",
                        format!("cannot extend the subset signature `{p}`: a signature can only extend a top-level signature or an extension"),
                        *ppos,
                    );
                    continue;
                }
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
                        self.m
                            .fact_named(format!("sig {name}"), if s.var { f.always() } else { f });
                    }
                    _ => {}
                }
                self.m.set_place(&e, self.place(*pos));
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
                self.m
                    .fact_named(format!("sig {name}"), parent.equals(&union));
            }
        }
    }

    /// The signature and its ancestors, nearest first.
    fn lineage(&self, name: &str) -> Vec<String> {
        let mut out = vec![name.to_string()];
        while let Some((_, p)) = self
            .parents
            .iter()
            .find(|(c, _)| c == out.last().expect("not empty"))
        {
            if out.contains(p) {
                break;
            }
            out.push(p.clone());
        }
        out
    }

    /// The fields read as `this.f` in a signature's fact or field types.
    fn fields_of(&self, sig: &str) -> Vec<(String, Expr)> {
        let line = self.lineage(sig);
        self.fields
            .iter()
            .filter(|(_, _, owner)| line.contains(owner))
            .map(|(n, e, _)| (n.clone(), e.clone()))
            .collect()
    }

    /// The name of the top-level set a set of the model is inside.
    /// The sets a subset of a union ranges over (`union_subsets`).
    fn union_cols(&self, name: &str) -> Option<Vec<Expr>> {
        let name = self.resolve(name);
        self.union_subsets
            .iter()
            .find(|(n, _)| *n == name)
            .map(|(_, c)| c.clone())
    }

    /// A signature's own column: its set and top-level set, or, for a
    /// subset of a union, the sets and top-level sets it ranges over.
    fn owner_column(&self, name: &str, owner: &Expr) -> Option<(Vec<Expr>, Vec<String>)> {
        match self.union_cols(name) {
            Some(cols) => {
                let mut tops = Vec::new();
                for c in &cols {
                    let t = self.top_name(c)?;
                    if !tops.contains(&t) {
                        tops.push(t);
                    }
                }
                Some((cols, tops))
            }
            None => Some((vec![owner.clone()], vec![self.top_name(owner)?])),
        }
    }

    fn top_name(&self, set: &Expr) -> Option<String> {
        self.m.top_of(set).map(|e| e.to_string())
    }

    /// The top-level sets each of an expression's columns ranges over, by
    /// name, a column of a union having several; `None` when they cannot be
    /// told, as for `univ`.
    fn col_types(&self, e: &Expr) -> Option<Vec<Vec<String>>> {
        use elinvar::logic::ExprKind as K;
        let merge = |a: Vec<Vec<String>>, b: Vec<Vec<String>>| -> Option<Vec<Vec<String>>> {
            if a.len() != b.len() {
                return None;
            }
            Some(
                a.into_iter()
                    .zip(b)
                    .map(|(mut x, y)| {
                        for t in y {
                            if !x.contains(&t) {
                                x.push(t);
                            }
                        }
                        x
                    })
                    .collect(),
            )
        };
        match e.kind() {
            K::Relation(r) => self.m.column_sets(r),
            K::Variable(v) => self
                .var_types
                .iter()
                .rev()
                .find(|(w, _)| w == v)
                .map(|(_, t)| t.clone()),
            K::Binary(op, a, b) => match op {
                BinaryOp::Join => {
                    let (ta, tb) = (self.col_types(a)?, self.col_types(b)?);
                    if ta.len() + tb.len() < 3 {
                        return None;
                    }
                    Some(ta[..ta.len() - 1].iter().chain(&tb[1..]).cloned().collect())
                }
                BinaryOp::Product => {
                    let mut t = self.col_types(a)?;
                    t.extend(self.col_types(b)?);
                    Some(t)
                }
                BinaryOp::Union | BinaryOp::Override => {
                    merge(self.col_types(a)?, self.col_types(b)?)
                }
                BinaryOp::Intersection | BinaryOp::Difference | BinaryOp::RangeRestriction => {
                    self.col_types(a)
                }
                BinaryOp::DomainRestriction => self.col_types(b),
            },
            K::Unary(UnaryOp::Transpose, a) => {
                let mut t = self.col_types(a)?;
                t.reverse();
                Some(t)
            }
            K::Unary(_, a) | K::Prime(a) => self.col_types(a),
            K::IfThenElse(_, a, b) => merge(self.col_types(a)?, self.col_types(b)?),
            K::Comprehension(decls, _) => {
                let mut t = Vec::new();
                for d in decls {
                    t.extend(self.col_types(&d.expr)?);
                }
                Some(t)
            }
            // An integer as a set is its atom, of `Int` (LOGIC.md 15.1).
            K::IntToSet(_) => Some(vec![vec!["Int".to_string()]]),
            K::None | K::Univ | K::Iden => None,
        }
    }

    fn note_type(&mut self, v: &Variable, range: &Expr) {
        if let Some(t) = self.col_types(range) {
            self.var_types.push((v.clone(), t));
        }
    }

    /// The unary expressions an arrow type is a product of, in order.
    fn leaves<'n>(n: &'n Node, out: &mut Vec<&'n Node>) {
        match &n.term {
            Term::Infix(op, a, b) if op.contains("->") => {
                Self::leaves(a, out);
                Self::leaves(b, out);
            }
            _ => out.push(n),
        }
    }

    fn has_mult(n: &Node) -> bool {
        match &n.term {
            Term::Infix(op, a, b) if op.contains("->") => {
                *op != "->" || Self::has_mult(a) || Self::has_mult(b)
            }
            _ => false,
        }
    }

    /// One variable per column of an arrow type's part, each over its
    /// unary leaf.
    fn tuple_vars(&mut self, part: &Node, env: &Env) -> Option<(Vec<Decl>, Vec<Expr>)> {
        let mut leaves = Vec::new();
        Self::leaves(part, &mut leaves);
        let mut decls = Vec::new();
        let mut vars = Vec::new();
        for (i, leaf) in leaves.into_iter().enumerate() {
            let e = self.expr(leaf, env)?;
            if e.arity() != Some(1) {
                self.err(
                    "als.unsupported",
                    "a multiplicity on an arrow between columns that are not sets".to_string(),
                    leaf.pos,
                );
                return None;
            }
            let v = Variable::new(format!("c{i}"));
            decls.push(Decl::new(&v, &e));
            vars.push(Expr::variable(&v));
        }
        Some((decls, vars))
    }

    /// LOGIC.md 15.1: what the multiplicities of an arrow type `A m->n B`
    /// say of a relation `r` it types. For each tuple of `A`, `n` tuples of
    /// `B`; for each tuple of `B`, `m` of `A`; and, nested, the same of the
    /// part of `r` each tuple of the other side picks out.
    fn constrain(&mut self, r: &Expr, ty: &Node, env: &Env) -> Option<Vec<Formula>> {
        let Term::Infix(op, a, b) = &ty.term else {
            return Some(Vec::new());
        };
        let Some((m, n)) = op.split_once("->") else {
            return Some(Vec::new());
        };
        let mut out = Vec::new();
        if !n.is_empty() || Self::has_mult(b) {
            let (decls, vars) = self.tuple_vars(a, env)?;
            let image = vars.iter().fold(r.clone(), |acc, v| v.join(&acc));
            let mut inner = Vec::new();
            if !n.is_empty() {
                inner.push(image.apply_multiplicity(mult(n)));
            }
            inner.extend(self.constrain(&image, b, env)?);
            out.push(Formula::all(decls, &Formula::and_all(inner)));
        }
        if !m.is_empty() || Self::has_mult(a) {
            let (decls, vars) = self.tuple_vars(b, env)?;
            let image = vars.iter().rev().fold(r.clone(), |acc, v| acc.join(v));
            let mut inner = Vec::new();
            if !m.is_empty() {
                inner.push(image.apply_multiplicity(mult(m)));
            }
            inner.extend(self.constrain(&image, a, env)?);
            out.push(Formula::all(decls, &Formula::and_all(inner)));
        }
        Some(out)
    }

    /// Fields (LOGIC.md 15.1): a relation of the signature and the columns
    /// of the field's type, which may name other fields, with the facts
    /// that it is inside the type and keeps its multiplicities.
    fn field_decls(&mut self, sigs: &'t [SigT]) {
        for s in sigs {
            for (sig_name, _) in &s.names {
                let Some(owner) = self.sig(sig_name) else {
                    continue;
                };
                let Some((owner_cols, owner_tops)) = self.owner_column(sig_name, &owner) else {
                    continue;
                };
                for d in &s.fields {
                    let mut declared_here = Vec::new();
                    for (fname, fpos) in &d.names {
                        let this = Variable::new("this");
                        self.var_types
                            .push((this.clone(), vec![owner_tops.clone()]));
                        let te = Expr::variable(&this);
                        let env = Env {
                            vars: vec![("this".to_string(), Val::E(te.clone()))],
                            this_fields: self.fields_of(sig_name),
                        };
                        let Some(ty) = self.expr(&d.expr, &env) else {
                            continue;
                        };
                        let Some(tops) = self.col_types(&ty) else {
                            self.err(
                                "als.unsupported",
                                format!("the columns of the type of `{fname}` cannot be told apart by signature"),
                                *fpos,
                            );
                            continue;
                        };
                        // Each column over the signatures of its type; a union
                        // of signatures has several.
                        let mut cols: Vec<Vec<Expr>> = vec![owner_cols.clone()];
                        if d.mult == Some("seq") {
                            if ty.arity() != Some(1) {
                                self.err(
                                    "als.unsupported",
                                    "`seq` requires a unary element type".to_string(),
                                    *fpos,
                                );
                                continue;
                            }
                            cols.push(vec![self.ints()]);
                        }
                        for column in &tops {
                            cols.push(column.iter().filter_map(|t| self.sig(t)).collect());
                        }
                        if cols.iter().any(Vec::is_empty) {
                            continue;
                        }
                        // A second field of one name, or a field sharing a
                        // signature's name, is named after its signature too,
                        // so relations keep distinct names.
                        let rel_name = if self.fields.iter().any(|(n, _, _)| n == fname)
                            || self.sigs.iter().any(|(n, _)| n == fname)
                        {
                            format!("{sig_name}.{fname}")
                        } else {
                            fname.clone()
                        };
                        let col_refs: Vec<Vec<&Expr>> =
                            cols.iter().map(|c| c.iter().collect()).collect();
                        let rel = self.m.relation_over_unions(&rel_name, &col_refs, d.var);
                        self.m.set_place(&rel, self.place(*fpos));
                        let tf = te.join(&rel);
                        let facts = if d.mult == Some("seq") {
                            vec![self.is_seq_formula(&tf, &ty)]
                        } else if d.mult == Some("=") {
                            // `isIn` in TranslateAlloyToKodkod.java at 59ba203:
                            // a defined field equals its expression.
                            vec![tf.equals(&ty)]
                        } else {
                            let mut fs = vec![tf.is_in(&ty)];
                            if ty.arity() == Some(1) {
                                match d.mult {
                                    None | Some("one") => fs.push(tf.one()),
                                    Some("lone") => fs.push(tf.lone()),
                                    Some("some") => fs.push(tf.some()),
                                    _ => {}
                                }
                            } else if !matches!(d.mult, None | Some("set")) {
                                self.err(
                                    "als.unsupported",
                                    "a multiplicity before a field's arrow type".to_string(),
                                    *fpos,
                                );
                                continue;
                            }
                            let Some(more) = self.constrain(&tf, &d.expr, &env) else {
                                continue;
                            };
                            fs.extend(more);
                            fs
                        };
                        let f =
                            Formula::all(vec![Decl::new(&this, &owner)], &Formula::and_all(facts));
                        self.m.fact_named(
                            format!("field {fname}"),
                            if d.var { f.always() } else { f },
                        );
                        declared_here.push(rel.clone());
                        self.fields.push((fname.clone(), rel, sig_name.clone()));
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
                        self.m.fact_named(
                            format!("sig {sig_name} disj fields"),
                            if d.var { f.always() } else { f },
                        );
                    }
                }
            }
        }
    }

    /// `x.f` for an overloaded field: the one whose first column is the
    /// last of `x`'s.
    /// Whether a field declared as `declared` is named by `name`: the same
    /// name, or a module's field `a/name` named without its module.
    fn names_field(declared: &str, name: &str) -> bool {
        declared == name
            || (!name.contains('/') && declared.rsplit('/').next() == Some(name))
            || declared.rsplit('.').next() == Some(name)
    }

    /// How many fields `name` could mean.
    fn same_named_fields(&self, name: &str) -> usize {
        if self.fields.iter().filter(|(n, _, _)| n == name).count() == 1 {
            return 1;
        }
        self.fields
            .iter()
            .filter(|(n, _, _)| Self::names_field(n, name))
            .count()
    }

    /// Whether `n` names a function of `util/ordering` without its alias
    /// while several orderings are open, and nothing else has the name.
    fn ambiguous_ordering(&self, n: &Node, env: &Env) -> bool {
        let Term::Name(f) = &n.term else {
            return false;
        };
        self.orderings.len() > 1
            && !f.contains('/')
            && ORDERING_FNS.iter().any(|(x, _)| x == f)
            && !env.vars.iter().any(|(v, _)| v == f)
            && self.sig(f).is_none()
            && self.same_named_fields(f) == 0
            && !self.preds.iter().chain(&self.funs).any(|p| &p.name == f)
    }

    /// The ordering of one of `sigs`, if exactly one is.
    fn ordering_of(&self, sigs: &[String]) -> Option<usize> {
        let found: Vec<usize> = self
            .orderings
            .iter()
            .enumerate()
            .filter(|(_, (_, o, _))| self.top_name(&o.set).is_some_and(|t| sigs.contains(&t)))
            .map(|(i, _)| i)
            .collect();
        match found.as_slice() {
            [one] => Some(*one),
            _ => None,
        }
    }

    /// Argument `i` of `args` to a call of `f`. An unqualified `first` or
    /// `last` with several orderings open means the ordering of the
    /// parameter's signature (LOGIC.md 15.1).
    fn argument(&mut self, f: &str, i: usize, args: usize, a: &Node, env: &Env) -> Option<Val> {
        if self.prefer.is_some() || !self.ambiguous_ordering(a, env) {
            return self.val(a, env);
        }
        let name = self.resolve(f);
        let param = self
            .preds
            .iter()
            .chain(&self.funs)
            .filter(|p| p.name == name)
            .find(|p| p.params.iter().map(|d| d.names.len()).sum::<usize>() == args)
            .and_then(|p| {
                p.params
                    .iter()
                    .flat_map(|d| d.names.iter().map(move |_| &d.expr))
                    .nth(i)
            })
            .cloned();
        let sig = match param.map(|n| n.term) {
            Some(Term::Name(t)) => self.sig(&t).and_then(|e| self.top_name(&e)),
            _ => None,
        };
        let Some(o) = sig.and_then(|t| self.ordering_of(&[t])) else {
            return self.val(a, env);
        };
        let old = self.prefer.replace(o);
        let out = self.val(a, env);
        self.prefer = old;
        out
    }

    /// LOGIC.md 15.1: with several orderings open, an unqualified `first`
    /// or `next` beside an expression means the ordering of that side's
    /// type: its last column after a join, its first otherwise. `None`
    /// when no operand is such a name, or the type does not settle it.
    fn infix_ordering(&mut self, op: &str, a: &Node, b: &Node, env: &Env) -> Option<usize> {
        if self.prefer.is_some() {
            return None;
        }
        let other = if self.ambiguous_ordering(b, env) {
            a
        } else if self.ambiguous_ordering(a, env) {
            b
        } else {
            return None;
        };
        self.ordering_by_type(other, op == ".", env)
    }

    /// The ordering of the signature of `n`'s last column (or first), if
    /// exactly one ordering is of it.
    fn ordering_by_type(&mut self, n: &Node, last: bool, env: &Env) -> Option<usize> {
        // Elaborated only for its type; its errors come again when it is
        // elaborated for real.
        let errors = self.errors.len();
        let e = self.expr(n, env);
        self.errors.truncate(errors);
        let t = self.col_types(&e?)?;
        let column = if last { t.last() } else { t.first() };
        self.ordering_of(column?)
    }

    /// The field named `f` whose first column (or last, when `first` is
    /// false) ranges over one of `sigs`.
    fn pick_field(&mut self, f: &str, sigs: &[String], first: bool, pos: Pos) -> Option<Expr> {
        let candidates: Vec<Expr> = self
            .fields
            .iter()
            .filter(|(n, _, _)| Self::names_field(n, f))
            .map(|(_, e, _)| e.clone())
            .collect();
        let chosen: Vec<&Expr> = candidates
            .iter()
            .filter(|e| {
                self.col_types(e)
                    .and_then(|t| {
                        if first {
                            t.first().cloned()
                        } else {
                            t.last().cloned()
                        }
                    })
                    .is_some_and(|t| t.iter().any(|x| sigs.contains(x)))
            })
            .collect();
        match chosen.as_slice() {
            [one] => Some((*one).clone()),
            _ => {
                self.err(
                    "als.unsupported",
                    format!(
                        "which of the fields named `{f}` is meant cannot be told from the type"
                    ),
                    pos,
                );
                None
            }
        }
    }

    /// `f`, `^f`, `*f`, or `~f` for an overloaded field `f`, if `n` is one.
    fn overloaded_term<'n>(
        &self,
        n: &'n Node,
        env: &Env,
    ) -> Option<(&'n str, Option<&'static str>)> {
        // `@f` is the field itself, as an overloaded field after a join is.
        let (name, op) = match &n.term {
            Term::Name(f) => (f.strip_prefix('@').unwrap_or(f), None),
            Term::Prefix(op @ ("^" | "*" | "~"), inner) => match &inner.term {
                Term::Name(f) => (f.strip_prefix('@').unwrap_or(f), Some(*op)),
                _ => return None,
            },
            _ => return None,
        };
        let shadowed = env.vars.iter().any(|(v, _)| v == name)
            || env.this_fields.iter().any(|(v, _)| v == name);
        (self.same_named_fields(name) > 1 && !shadowed).then_some((name, op))
    }

    fn sig_facts(&mut self, sigs: &'t [SigT]) {
        for s in sigs {
            let Some(body) = &s.fact else { continue };
            for (name, _) in &s.names {
                let Some(owner) = self.sig(name) else {
                    continue;
                };
                let this = Variable::new("this");
                if let Some((_, tops)) = self.owner_column(name, &owner) {
                    self.var_types.push((this.clone(), vec![tops]));
                }
                // A signature's fields, and its ancestors': in its fact each
                // is read as `this.f`, as Alloy reads it.
                let env = Env {
                    vars: vec![("this".to_string(), Val::E(Expr::variable(&this)))],
                    this_fields: self.fields_of(name),
                };
                if let Some(f) = self.formula(body, &env) {
                    let f = Formula::all(vec![Decl::new(&this, &owner)], &f);
                    // TranslateAlloyToKodkod.java (lines 303-309): a signature
                    // fact mentioning a changing relation or temporal operator
                    // holds in every state (`always`), not just the first (B28).
                    let f = if f.is_temporal() || Self::formula_mentions_changing(&f) {
                        f.always()
                    } else {
                        f
                    };
                    self.m.fact_named(format!("sig {name} fact"), f);
                }
            }
        }
    }

    /// W1 & W4: finds step predicates used inside `always (...)` step
    /// disjunctions, registers them as trace step labels, and warns when a
    /// step predicate updates some `var` relations while leaving others
    /// unconstrained.
    fn analyze_steps(&mut self, tree: &'t FileT) {
        use std::collections::BTreeSet;

        struct StepArm<'a> {
            pred_name: &'a str,
            decls: Vec<&'a DeclT>,
            args: Vec<&'a Node>,
            pos: Pos,
        }

        fn unwrap_single_block(mut n: &Node) -> &Node {
            while let Term::Block(items) = &n.term {
                if items.len() == 1 {
                    n = &items[0];
                } else {
                    break;
                }
            }
            n
        }

        fn collect_or_arms<'a>(
            node: &'a Node,
            outer_decls: &[&'a DeclT],
            out: &mut Vec<StepArm<'a>>,
        ) {
            let n = unwrap_single_block(node);
            match &n.term {
                Term::Infix("||", a, b) => {
                    collect_or_arms(a, outer_decls, out);
                    collect_or_arms(b, outer_decls, out);
                }
                Term::Chain("||", items) => {
                    for it in items {
                        collect_or_arms(it, outer_decls, out);
                    }
                }
                Term::Quant("some", decls, body) => {
                    let mut combined = outer_decls.to_vec();
                    combined.extend(decls.iter());
                    collect_or_arms(body, &combined, out);
                }
                Term::Name(pname) => {
                    out.push(StepArm {
                        pred_name: pname.as_str(),
                        decls: outer_decls.to_vec(),
                        args: Vec::new(),
                        pos: n.pos,
                    });
                }
                Term::Box(callee, args) => {
                    if let Term::Name(pname) = &callee.term {
                        out.push(StepArm {
                            pred_name: pname.as_str(),
                            decls: outer_decls.to_vec(),
                            args: args.iter().collect(),
                            pos: n.pos,
                        });
                    }
                }
                _ => {}
            }
        }

        fn collect_always_steps<'a>(
            node: &'a Node,
            preds: &'a [ParamsT],
            visited: &mut BTreeSet<&'a str>,
            out: &mut Vec<StepArm<'a>>,
        ) {
            match &node.term {
                Term::Block(items) => {
                    for item in items {
                        collect_always_steps(item, preds, visited, out);
                    }
                }
                Term::Infix("&&" | "=>", a, b) => {
                    collect_always_steps(a, preds, visited, out);
                    collect_always_steps(b, preds, visited, out);
                }
                Term::Chain("&&", items) => {
                    for it in items {
                        collect_always_steps(it, preds, visited, out);
                    }
                }
                Term::Prefix("always", body) => {
                    collect_or_arms(body, &[], out);
                }
                Term::Name(pname) if visited.insert(pname.as_str()) => {
                    if let Some(p) = preds
                        .iter()
                        .find(|p| p.name == *pname && p.params.is_empty())
                    {
                        collect_always_steps(&p.body, preds, visited, out);
                    }
                }
                _ => {}
            }
        }

        fn scan_vars<'a>(
            node: &'a Node,
            preds: &'a [ParamsT],
            var_set: &BTreeSet<&str>,
            in_prime: bool,
            visited: &mut BTreeSet<&'a str>,
            primed: &mut BTreeSet<String>,
            mentioned: &mut BTreeSet<String>,
        ) {
            match &node.term {
                Term::Name(n) => {
                    if var_set.contains(n.as_str()) {
                        mentioned.insert(n.clone());
                        if in_prime {
                            primed.insert(n.clone());
                        }
                    } else if visited.insert(n.as_str())
                        && let Some(p) = preds.iter().find(|p| p.name == *n && p.params.is_empty())
                    {
                        scan_vars(
                            &p.body, preds, var_set, in_prime, visited, primed, mentioned,
                        );
                    }
                }
                Term::Prime(inner) => {
                    scan_vars(inner, preds, var_set, true, visited, primed, mentioned);
                }
                Term::Prefix(_, a) => {
                    scan_vars(a, preds, var_set, in_prime, visited, primed, mentioned);
                }
                Term::Infix(_, a, b) => {
                    scan_vars(a, preds, var_set, in_prime, visited, primed, mentioned);
                    scan_vars(b, preds, var_set, in_prime, visited, primed, mentioned);
                }
                Term::Chain(_, items) => {
                    for it in items {
                        scan_vars(it, preds, var_set, in_prime, visited, primed, mentioned);
                    }
                }
                Term::IfElse(c, t, e) => {
                    scan_vars(c, preds, var_set, in_prime, visited, primed, mentioned);
                    scan_vars(t, preds, var_set, in_prime, visited, primed, mentioned);
                    scan_vars(e, preds, var_set, in_prime, visited, primed, mentioned);
                }
                Term::Box(f, args) => {
                    if let Term::Name(n) = &f.term
                        && visited.insert(n.as_str())
                        && let Some(p) = preds.iter().find(|p| p.name == *n)
                    {
                        scan_vars(
                            &p.body, preds, var_set, in_prime, visited, primed, mentioned,
                        );
                    } else {
                        scan_vars(f, preds, var_set, in_prime, visited, primed, mentioned);
                    }
                    for a in args {
                        scan_vars(a, preds, var_set, in_prime, visited, primed, mentioned);
                    }
                }
                Term::Block(items) => {
                    for i in items {
                        scan_vars(i, preds, var_set, in_prime, visited, primed, mentioned);
                    }
                }
                Term::Quant(_, decls, body) | Term::Comprehension(decls, body) => {
                    for d in decls {
                        scan_vars(
                            &d.expr, preds, var_set, in_prime, visited, primed, mentioned,
                        );
                    }
                    scan_vars(body, preds, var_set, in_prime, visited, primed, mentioned);
                }
                Term::Let(binds, body) => {
                    for (_, e) in binds {
                        scan_vars(e, preds, var_set, in_prime, visited, primed, mentioned);
                    }
                    scan_vars(body, preds, var_set, in_prime, visited, primed, mentioned);
                }
                Term::Number(_) | Term::Str(_) | Term::None | Term::Univ | Term::Iden => {}
            }
        }

        let mut arms: Vec<(Option<String>, StepArm<'t>)> = Vec::new();
        for (idx, (fname, f)) in tree.facts.iter().enumerate() {
            let label = match fname {
                Some(n) => format!("fact {n}"),
                None => format!("fact {}", idx + 1),
            };
            let mut visited = BTreeSet::new();
            let mut fact_arms = Vec::new();
            collect_always_steps(f, &tree.preds, &mut visited, &mut fact_arms);
            for a in fact_arms {
                arms.push((Some(label.clone()), a));
            }
        }

        fn flatten_term_conjuncts<'a>(node: &'a Node, out: &mut Vec<&'a Node>) {
            match &node.term {
                Term::Block(items) => {
                    for it in items {
                        flatten_term_conjuncts(it, out);
                    }
                }
                Term::Infix("&&", a, b) => {
                    flatten_term_conjuncts(a, out);
                    flatten_term_conjuncts(b, out);
                }
                Term::Chain("&&", items) => {
                    for it in items {
                        flatten_term_conjuncts(it, out);
                    }
                }
                _ => out.push(node),
            }
        }

        fn node_has_prime<'a>(
            node: &'a Node,
            preds: &'a [ParamsT],
            visited: &mut BTreeSet<&'a str>,
        ) -> bool {
            match &node.term {
                Term::Prime(_) => true,
                Term::Name(n) => {
                    if visited.insert(n.as_str())
                        && let Some(p) = preds.iter().find(|p| p.name == *n && p.params.is_empty())
                    {
                        return node_has_prime(&p.body, preds, visited);
                    }
                    false
                }
                Term::Prefix(_, a) => node_has_prime(a, preds, visited),
                Term::Infix(_, a, b) => {
                    node_has_prime(a, preds, visited) || node_has_prime(b, preds, visited)
                }
                Term::Chain(_, items) => items.iter().any(|i| node_has_prime(i, preds, visited)),
                Term::IfElse(c, t, e) => {
                    node_has_prime(c, preds, visited)
                        || node_has_prime(t, preds, visited)
                        || node_has_prime(e, preds, visited)
                }
                Term::Box(f, args) => {
                    let callee_primed = if let Term::Name(n) = &f.term
                        && visited.insert(n.as_str())
                        && let Some(p) = preds.iter().find(|p| p.name == *n)
                    {
                        node_has_prime(&p.body, preds, visited)
                    } else {
                        node_has_prime(f, preds, visited)
                    };
                    callee_primed || args.iter().any(|a| node_has_prime(a, preds, visited))
                }
                Term::Block(items) => items.iter().any(|i| node_has_prime(i, preds, visited)),
                Term::Quant(_, decls, body) | Term::Comprehension(decls, body) => {
                    decls
                        .iter()
                        .any(|d| node_has_prime(&d.expr, preds, visited))
                        || node_has_prime(body, preds, visited)
                }
                Term::Let(binds, body) => {
                    binds.iter().any(|(_, e)| node_has_prime(e, preds, visited))
                        || node_has_prime(body, preds, visited)
                }
                Term::Number(_) | Term::Str(_) | Term::None | Term::Univ | Term::Iden => false,
            }
        }

        fn render_node_text(node: &Node) -> String {
            match &node.term {
                Term::Name(n) => n.clone(),
                Term::Number(n) => n.to_string(),
                Term::Str(s) => format!("{s:?}"),
                Term::None => "none".to_string(),
                Term::Univ => "univ".to_string(),
                Term::Iden => "iden".to_string(),
                Term::Prime(a) => format!("{}'", render_node_text(a)),
                Term::Prefix("!", inner) => {
                    if let Term::Infix("in", a, b) = &inner.term {
                        format!("{} not in {}", render_node_text(a), render_node_text(b))
                    } else {
                        format!("not {}", render_node_text(inner))
                    }
                }
                Term::Prefix(op, a) => {
                    let inner = render_node_text(a);
                    if matches!(*op, "~" | "^" | "*" | "#" | "-") {
                        format!("{op}{inner}")
                    } else {
                        format!("{op} {inner}")
                    }
                }
                Term::Infix(".", a, b) => {
                    format!("{}.{}", render_node_text(a), render_node_text(b))
                }
                Term::Infix(op, a, b) => {
                    let sym = match *op {
                        "&&" => "and",
                        "||" => "or",
                        "=>" => "implies",
                        "<=>" => "iff",
                        other => other,
                    };
                    format!("{} {sym} {}", render_node_text(a), render_node_text(b))
                }
                Term::Chain(op, items) => {
                    let sep = if *op == "&&" { " and " } else { " or " };
                    items
                        .iter()
                        .map(render_node_text)
                        .collect::<Vec<_>>()
                        .join(sep)
                }
                Term::Box(f, args) => {
                    let args_s: Vec<String> = args.iter().map(render_node_text).collect();
                    format!("{}[{}]", render_node_text(f), args_s.join(", "))
                }
                Term::Block(items) => {
                    let parts: Vec<String> = items.iter().map(render_node_text).collect();
                    parts.join(" and ")
                }
                Term::Quant(q, decls, body) => {
                    let ds: Vec<String> = decls
                        .iter()
                        .map(|d| {
                            let ns: Vec<&str> = d.names.iter().map(|(n, _)| n.as_str()).collect();
                            format!("{}: {}", ns.join(", "), render_node_text(&d.expr))
                        })
                        .collect();
                    format!("{q} {} | {}", ds.join(", "), render_node_text(body))
                }
                Term::Comprehension(decls, body) => {
                    let ds: Vec<String> = decls
                        .iter()
                        .map(|d| {
                            let ns: Vec<&str> = d.names.iter().map(|(n, _)| n.as_str()).collect();
                            format!("{}: {}", ns.join(", "), render_node_text(&d.expr))
                        })
                        .collect();
                    format!("{{ {} | {} }}", ds.join(", "), render_node_text(body))
                }
                Term::IfElse(c, t, e) => format!(
                    "{} => {} else {}",
                    render_node_text(c),
                    render_node_text(t),
                    render_node_text(e)
                ),
                Term::Let(binds, body) => {
                    let bs: Vec<String> = binds
                        .iter()
                        .map(|(n, e)| format!("{n} = {}", render_node_text(e)))
                        .collect();
                    format!("let {} | {}", bs.join(", "), render_node_text(body))
                }
            }
        }

        let mut step_pred_names: BTreeSet<&str> = BTreeSet::new();
        let mut registered: BTreeSet<String> = BTreeSet::new();
        let mut registered_specs: BTreeSet<(String, String)> = BTreeSet::new();
        for (fact_name, arm) in &arms {
            let Some(pred_def) = tree.preds.iter().find(|p| p.name == arm.pred_name) else {
                continue;
            };
            // B12: a predicate with no prime (e.g. a one-state invariant like
            // `pred shaped`) is not a step transition and must never name a step.
            let mut prime_vis = BTreeSet::new();
            if !node_has_prime(&pred_def.body, &tree.preds, &mut prime_vis) {
                continue;
            }
            step_pred_names.insert(arm.pred_name);
            let is_stutter = arm.pred_name.eq_ignore_ascii_case("nothing")
                || arm.pred_name.eq_ignore_ascii_case("stutter");
            // W1/N11/N14: evaluate arm without polluting errors/literals/warnings.
            let saved_err = self.errors.len();
            let saved_lits = self.int_literals.len();
            let saved_vt = self.var_types.len();
            let saved_warn = self.warnings.len();
            let mut env = Env::default();
            let mut vars = Vec::new();
            let mut ranges = Vec::new();
            let mut ok = true;
            for d in &arm.decls {
                if d.disj {
                    ok = false;
                    break;
                }
                let Some(range) = self.expr(&d.expr, &env) else {
                    ok = false;
                    break;
                };
                if range.arity() != Some(1) {
                    ok = false;
                    break;
                }
                for (vname, _) in &d.names {
                    let v = Variable::new(vname);
                    self.note_type(&v, &range);
                    let ve = Expr::variable(&v);
                    vars.push(v);
                    ranges.push(range.clone());
                    env.vars.push((vname.clone(), Val::E(ve)));
                }
            }
            if ok {
                let mut arg_vals = Vec::with_capacity(arm.args.len());
                for a in &arm.args {
                    if let Some(v) = self.val(a, &env) {
                        arg_vals.push(v);
                    } else {
                        ok = false;
                        break;
                    }
                }
                if ok
                    && let Some(Val::F(formula)) =
                        self.call(arm.pred_name, arg_vals.clone(), arm.pos)
                    && self.errors.len() == saved_err
                {
                    if is_stutter {
                        if let Some(fnm) = fact_name {
                            self.m.register_transition_extra(fnm, formula);
                        }
                    } else {
                        if !registered.contains(arm.pred_name) {
                            self.m.register_step_label(
                                arm.pred_name,
                                vars.clone(),
                                ranges.clone(),
                                formula.clone(),
                            );
                            registered.insert(arm.pred_name.to_string());
                        }
                        // N14/N11: decompose step predicate body into guards + effect.
                        if let Some(fnm) = fact_name
                            && registered_specs.insert((fnm.clone(), arm.pred_name.to_string()))
                            && let Some(pred_def) =
                                tree.preds.iter().find(|p| p.name == arm.pred_name)
                        {
                            let mut penv = Env::default();
                            let mut pi = 0usize;
                            let mut bind_ok = true;
                            for d in &pred_def.params {
                                for (pname, _) in &d.names {
                                    if let Some(av) = arg_vals.get(pi) {
                                        penv.vars.push((pname.clone(), av.clone()));
                                        pi += 1;
                                    } else {
                                        bind_ok = false;
                                    }
                                }
                            }
                            if bind_ok && pi == arg_vals.len() {
                                let mut raw_conj = Vec::new();
                                flatten_term_conjuncts(&pred_def.body, &mut raw_conj);
                                let mut guards = Vec::new();
                                let mut effects = Vec::new();
                                for c in raw_conj {
                                    let Some(cf) = self.formula(c, &penv) else {
                                        bind_ok = false;
                                        break;
                                    };
                                    let is_trigger_call = match &c.term {
                                        Term::Box(f, _) => matches!(
                                            &f.term,
                                            Term::Name(cname)
                                                if !cname.starts_with("same_")
                                                    && tree.preds.iter().any(|tp| tp.name == *cname)
                                        ),
                                        _ => false,
                                    };
                                    let mut vis = BTreeSet::new();
                                    let has_p = node_has_prime(c, &tree.preds, &mut vis);
                                    // B16/N24: for SQL-generated `insert_T`/`update_T`/`delete_T`,
                                    // `r in T`, `r not in T`, and `r not in T_retired` are the
                                    // verb's structural row selectors, not user refusal guards.
                                    let is_sql_row_selector = matches!(
                                        arm.pred_name.split_once('_'),
                                        Some(("insert" | "update" | "delete", tbl))
                                            if {
                                                let txt = render_node_text(c);
                                                txt == format!("r in {tbl}")
                                                    || txt == format!("r not in {tbl}")
                                                    || txt == format!("r not in {tbl}_retired")
                                            }
                                    );
                                    if is_trigger_call {
                                        let label = match &c.term {
                                            Term::Box(f, _) => render_node_text(f),
                                            _ => render_node_text(c),
                                        };
                                        guards.push(elinvar::StepGuard::new(label, cf));
                                    } else if !has_p && !is_sql_row_selector {
                                        guards
                                            .push(elinvar::StepGuard::new(render_node_text(c), cf));
                                    } else {
                                        effects.push(cf);
                                    }
                                }
                                if bind_ok && self.errors.len() == saved_err {
                                    self.m.register_step_spec(elinvar::StepSpec::new(
                                        arm.pred_name,
                                        vars,
                                        ranges,
                                        guards,
                                        Formula::and_all(effects),
                                        fnm.clone(),
                                    ));
                                } else {
                                    self.m.register_transition_extra(fnm, formula);
                                }
                            } else {
                                self.m.register_transition_extra(fnm, formula);
                            }
                        }
                    }
                }
            }
            self.errors.truncate(saved_err);
            self.int_literals.truncate(saved_lits);
            self.var_types.truncate(saved_vt);
            self.warnings.truncate(saved_warn);
        }

        // W4: warn when a step predicate primes some `var` relations while
        // leaving others completely unconstrained.
        let mut var_names: Vec<String> = Vec::new();
        for s in &tree.sigs {
            if s.var {
                for (n, _) in &s.names {
                    if !var_names.contains(n) {
                        var_names.push(n.clone());
                    }
                }
            }
            for f in &s.fields {
                if f.var {
                    for (n, _) in &f.names {
                        if !var_names.contains(n) {
                            var_names.push(n.clone());
                        }
                    }
                }
            }
        }
        if var_names.len() >= 2 {
            let var_set: BTreeSet<&str> = var_names.iter().map(String::as_str).collect();
            for p in &tree.preds {
                if !step_pred_names.contains(p.name.as_str()) {
                    continue;
                }
                let mut primed = BTreeSet::new();
                let mut mentioned = BTreeSet::new();
                let mut visited = BTreeSet::new();
                visited.insert(p.name.as_str());
                scan_vars(
                    &p.body,
                    &tree.preds,
                    &var_set,
                    false,
                    &mut visited,
                    &mut primed,
                    &mut mentioned,
                );
                if !primed.is_empty() {
                    let missing: Vec<&str> = var_names
                        .iter()
                        .map(String::as_str)
                        .filter(|v| !mentioned.contains(*v))
                        .collect();
                    if !missing.is_empty() {
                        self.warnings.push(als_error(
                            "als.unframed_var",
                            format!(
                                "step predicate `{}` updates changing relations but leaves {} unconstrained",
                                p.name,
                                missing.join(", ")
                            ),
                            self.place(p.pos),
                        ));
                    }
                }
            }
        }
    }

    fn commands(&mut self, tree: &'t FileT) -> Vec<CommandSpec> {
        let mut out = Vec::new();
        // The literals of the facts and fields, which every command reads.
        let in_facts = self.strings_read.len();
        for (k, c) in tree.commands.iter().enumerate() {
            // B17: isolate warnings and integer literals raised inside this
            // command's own assertion/predicate so they do not bleed into other commands.
            let warn_before = self.warnings.len();
            let lit_before = self.int_literals.len();
            let str_before = self.strings_read.len();
            let target_node: Option<&'t Node> = match &c.target {
                Err(block) => Some(block),
                Ok((target, _)) => {
                    if c.check {
                        self.asserts
                            .iter()
                            .find(|(n, _)| n == target)
                            .map(|(_, body)| *body)
                    } else {
                        self.preds
                            .iter()
                            .find(|p| p.name == *target)
                            .map(|p| &p.body)
                    }
                }
            };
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
            let mut bitwidth = None;
            let mut seq_scope = None;
            let mut string_scope: Option<usize> = None;
            let mut unsupported = None;
            for (set, n, exact, pos) in &c.scope.sets {
                // `for 5 Int` is the bitwidth (LOGIC.md 15.1).
                if matches!(set.as_str(), "Int" | "int") {
                    bitwidth = Some(*n as u32);
                    continue;
                }
                if set == "seq" {
                    seq_scope = Some(*n as usize);
                    continue;
                }
                if set == "String" {
                    // ScopeComputer.java at 59ba203: "Sig String must have
                    // an exact scope."
                    if *exact {
                        string_scope = Some(*n as usize);
                    } else {
                        self.err(
                            "als.syntax",
                            "`String` must have an exact scope: `exactly N String`".to_string(),
                            *pos,
                        );
                    }
                    continue;
                }
                match self.sig(set) {
                    // LOGIC.md 15.2: a scope on a signature declared `in`
                    // another is an error of this command alone.
                    Some(_) if self.subset_sigs.contains(&self.resolve(set)) => {
                        unsupported.get_or_insert_with(|| {
                            als_error(
                                "als.unsupported",
                                format!(
                                    "a scope on `{set}`, which is declared `in` another signature"
                                ),
                                self.place(*pos),
                            )
                        });
                    }
                    Some(e) => scopes.push((e, *n as usize, *exact)),
                    None => self.err(
                        "als.unknown_name",
                        format!("`{set}` is not a signature"),
                        *pos,
                    ),
                }
            }
            let mut using_invariants = Vec::new();
            for (uname, upos) in &c.using {
                if let Some((_, node)) = self.asserts.iter().find(|(n, _)| *n == uname.as_str()) {
                    if let Some(uf) = self.formula(node, &Env::default()) {
                        using_invariants.push(uf);
                    }
                } else if let Some(p) = self
                    .preds
                    .iter()
                    .find(|p| p.name == *uname && p.params.is_empty())
                    .cloned()
                {
                    if let Some(uf) = self.formula(&p.body, &Env::default()) {
                        using_invariants.push(uf);
                    }
                } else {
                    self.err(
                        "als.unknown_name",
                        format!("`{uname}` is not an assertion or parameterless predicate"),
                        *upos,
                    );
                }
            }
            // LOGIC.md 15.1: the literals this command reads are one atom
            // each, the others none, and `String` is exactly its literals,
            // or its exact scope if that is more, as Alloy's
            // ScopeComputer.compute gives it.
            let read: Vec<String> = self.strings_read.drain(str_before..).collect();
            if let Some(string) = &self.string_set {
                let mut used = 0;
                for (s, e) in &self.strings {
                    let here = self.strings_read[..in_facts].contains(s) || read.contains(s);
                    used += usize::from(here);
                    scopes.push((e.clone(), usize::from(here), true));
                }
                scopes.push((string.clone(), used.max(string_scope.unwrap_or(0)), true));
            }
            let cmd_warnings: Vec<Error> = self.warnings.drain(warn_before..).collect();
            let cmd_int_literals: Vec<(i64, Place)> =
                self.int_literals.drain(lit_before..).collect();
            let cmd_step_labels = target_node
                .map(|node| self.extract_command_step_labels(node, &tree.preds))
                .unwrap_or_default();
            if let Some(f) = formula {
                out.push(CommandSpec {
                    name,
                    check: c.check,
                    formula: f.placed(self.place(c.pos)),
                    default_scope: c.scope.default.unwrap_or(3) as usize,
                    scopes,
                    steps: c.scope.steps.map(|s| s as usize),
                    bitwidth,
                    seq_scope,
                    expect: c.expect,
                    inductive: c.inductive,
                    using_invariants,
                    warnings: cmd_warnings,
                    int_literals: cmd_int_literals,
                    step_labels: cmd_step_labels,
                    error: c
                        .scope
                        .unbounded
                        .map(|p| {
                            als_error(
                                "als.unsupported",
                                "an unbounded number of steps (`1..`)".to_string(),
                                self.place(p),
                            )
                        })
                        .or_else(|| {
                            c.scope.growing.as_ref().map(|(p, sig)| {
                                als_error(
                                    "als.unsupported",
                                    format!(
                                        "a growing scope on `{sig}`, which Alloy grows \
                                         greedily from solve to solve; give one number, \
                                         the largest scope to search"
                                    ),
                                    self.place(*p),
                                )
                            })
                        })
                        .or(unsupported),
                });
            }
        }
        out
    }

    /// B12: extracts primed step predicate labels from a single command's own
    /// trace formula so two designs in one file never steal each other's step names.
    fn extract_command_step_labels(
        &mut self,
        node: &'t Node,
        preds: &'t [ParamsT],
    ) -> Vec<(String, Vec<Variable>, Vec<Expr>, Formula)> {
        use std::collections::BTreeSet;
        struct Arm<'a> {
            pred_name: &'a str,
            decls: Vec<&'a DeclT>,
            args: Vec<&'a Node>,
            pos: Pos,
        }
        fn unwrap_single(mut n: &Node) -> &Node {
            while let Term::Block(items) = &n.term {
                if items.len() == 1 {
                    n = &items[0];
                } else {
                    break;
                }
            }
            n
        }
        fn collect_or<'a>(node: &'a Node, outer: &[&'a DeclT], out: &mut Vec<Arm<'a>>) {
            let n = unwrap_single(node);
            match &n.term {
                Term::Infix("||", a, b) => {
                    collect_or(a, outer, out);
                    collect_or(b, outer, out);
                }
                Term::Chain("||", items) => {
                    for it in items {
                        collect_or(it, outer, out);
                    }
                }
                Term::Quant("some", decls, body) => {
                    let mut combined = outer.to_vec();
                    combined.extend(decls.iter());
                    collect_or(body, &combined, out);
                }
                Term::Name(pname) => out.push(Arm {
                    pred_name: pname.as_str(),
                    decls: outer.to_vec(),
                    args: Vec::new(),
                    pos: n.pos,
                }),
                Term::Box(callee, args) => {
                    if let Term::Name(pname) = &callee.term {
                        out.push(Arm {
                            pred_name: pname.as_str(),
                            decls: outer.to_vec(),
                            args: args.iter().collect(),
                            pos: n.pos,
                        });
                    }
                }
                _ => {}
            }
        }
        fn collect_always<'a>(
            node: &'a Node,
            preds: &'a [ParamsT],
            visited: &mut BTreeSet<&'a str>,
            out: &mut Vec<Arm<'a>>,
        ) {
            match &node.term {
                Term::Block(items) => {
                    for it in items {
                        collect_always(it, preds, visited, out);
                    }
                }
                Term::Infix("&&" | "=>", a, b) => {
                    collect_always(a, preds, visited, out);
                    collect_always(b, preds, visited, out);
                }
                Term::Chain("&&", items) => {
                    for it in items {
                        collect_always(it, preds, visited, out);
                    }
                }
                Term::Prefix("always", body) => collect_or(body, &[], out),
                Term::Name(pname) if visited.insert(pname.as_str()) => {
                    if let Some(p) = preds
                        .iter()
                        .find(|p| p.name == *pname && p.params.is_empty())
                    {
                        collect_always(&p.body, preds, visited, out);
                    }
                }
                _ => {}
            }
        }
        fn has_prime<'a>(
            node: &'a Node,
            preds: &'a [ParamsT],
            visited: &mut BTreeSet<&'a str>,
        ) -> bool {
            match &node.term {
                Term::Prime(_) => true,
                Term::Name(n) => {
                    if visited.insert(n.as_str())
                        && let Some(p) = preds.iter().find(|p| p.name == *n && p.params.is_empty())
                    {
                        return has_prime(&p.body, preds, visited);
                    }
                    false
                }
                Term::Prefix(_, a) => has_prime(a, preds, visited),
                Term::Infix(_, a, b) => {
                    has_prime(a, preds, visited) || has_prime(b, preds, visited)
                }
                Term::Chain(_, items) => items.iter().any(|i| has_prime(i, preds, visited)),
                Term::IfElse(c, t, e) => {
                    has_prime(c, preds, visited)
                        || has_prime(t, preds, visited)
                        || has_prime(e, preds, visited)
                }
                Term::Box(f, args) => {
                    let callee = if let Term::Name(n) = &f.term
                        && visited.insert(n.as_str())
                        && let Some(p) = preds.iter().find(|p| p.name == *n)
                    {
                        has_prime(&p.body, preds, visited)
                    } else {
                        has_prime(f, preds, visited)
                    };
                    callee || args.iter().any(|a| has_prime(a, preds, visited))
                }
                Term::Block(items) => items.iter().any(|i| has_prime(i, preds, visited)),
                Term::Quant(_, decls, body) | Term::Comprehension(decls, body) => {
                    decls.iter().any(|d| has_prime(&d.expr, preds, visited))
                        || has_prime(body, preds, visited)
                }
                Term::Let(binds, body) => {
                    binds.iter().any(|(_, e)| has_prime(e, preds, visited))
                        || has_prime(body, preds, visited)
                }
                Term::Number(_) | Term::Str(_) | Term::None | Term::Univ | Term::Iden => false,
            }
        }

        let mut visited = BTreeSet::new();
        let mut arms = Vec::new();
        collect_always(node, preds, &mut visited, &mut arms);
        let mut out = Vec::new();
        let mut seen = BTreeSet::new();
        for arm in arms {
            let is_stutter = arm.pred_name.eq_ignore_ascii_case("nothing")
                || arm.pred_name.eq_ignore_ascii_case("stutter");
            if is_stutter || !seen.insert(arm.pred_name) {
                continue;
            }
            let Some(pred_def) = preds.iter().find(|p| p.name == arm.pred_name) else {
                continue;
            };
            let mut pvis = BTreeSet::new();
            if !has_prime(&pred_def.body, preds, &mut pvis) {
                continue;
            }
            let saved_err = self.errors.len();
            let saved_lits = self.int_literals.len();
            let saved_vt = self.var_types.len();
            let saved_warn = self.warnings.len();
            let mut env = Env::default();
            let mut vars = Vec::new();
            let mut ranges = Vec::new();
            let mut ok = true;
            for d in &arm.decls {
                if d.disj {
                    ok = false;
                    break;
                }
                let Some(range) = self.expr(&d.expr, &env) else {
                    ok = false;
                    break;
                };
                if range.arity() != Some(1) {
                    ok = false;
                    break;
                }
                for (vname, _) in &d.names {
                    let v = Variable::new(vname);
                    self.note_type(&v, &range);
                    let ve = Expr::variable(&v);
                    vars.push(v);
                    ranges.push(range.clone());
                    env.vars.push((vname.clone(), Val::E(ve)));
                }
            }
            if ok {
                let mut arg_vals = Vec::with_capacity(arm.args.len());
                for a in &arm.args {
                    if let Some(v) = self.val(a, &env) {
                        arg_vals.push(v);
                    } else {
                        ok = false;
                        break;
                    }
                }
                if ok
                    && let Some(Val::F(formula)) = self.call(arm.pred_name, arg_vals, arm.pos)
                    && self.errors.len() == saved_err
                {
                    out.push((arm.pred_name.to_string(), vars, ranges, formula));
                }
            }
            self.errors.truncate(saved_err);
            self.int_literals.truncate(saved_lits);
            self.var_types.truncate(saved_vt);
            self.warnings.truncate(saved_warn);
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
                self.note_type(&v, &range);
                typed.extend(self.constrain(&Expr::variable(&v), &d.expr, &env)?);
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

    /// The values of a call's arguments, the receiver of `recv.f[args]`
    /// first.
    fn call_vals(&mut self, recv: Option<&Node>, args: &[Node], env: &Env) -> Option<Vec<Val>> {
        let mut vals = Vec::with_capacity(args.len() + 1);
        if let Some(r) = recv {
            vals.push(self.val(r, env)?);
        }
        for a in args {
            vals.push(self.val(a, env)?);
        }
        Some(vals)
    }

    fn expr(&mut self, n: &Node, env: &Env) -> Option<Expr> {
        let v = self.val(n, env)?;
        self.as_expr(v, n.pos)
    }

    fn int(&mut self, n: &Node, env: &Env) -> Option<IntExpr> {
        let v = self.val(n, env)?;
        self.as_int(v, n.pos)
    }

    /// `Int`, the set of integer atoms, made the first time a model uses an
    /// integer (LOGIC.md 15.1).
    fn ints(&mut self) -> Expr {
        let e = self.m.ints();
        if !self.sigs.iter().any(|(n, _)| n == "Int") {
            self.sigs.push(("Int".to_string(), e.clone()));
        }
        e
    }

    /// A value as a set: an integer is its atom, as Alloy's toSet makes it
    /// (TranslateAlloyToKodkod).
    fn as_expr(&mut self, v: Val, pos: Pos) -> Option<Expr> {
        match v {
            Val::E(e) => Some(e),
            Val::I(i) => Some(i.to_set()),
            Val::F(_) => {
                self.err(
                    "als.sort",
                    "a formula where an expression belongs".to_string(),
                    pos,
                );
                None
            }
        }
    }

    /// A value as an integer: a set is the sum of its integer atoms, as
    /// Alloy's toInt makes it (TranslateAlloyToKodkod).
    fn as_int(&mut self, v: Val, pos: Pos) -> Option<IntExpr> {
        match v {
            Val::I(i) => Some(i),
            Val::E(e) => Some(e.sum()),
            Val::F(_) => {
                self.err(
                    "als.sort",
                    "a formula where an integer belongs".to_string(),
                    pos,
                );
                None
            }
        }
    }

    /// `seq/Int`, the valid sequence indices `{0, ..., k - 1}` (LOGIC.md 15.1).
    fn seq_int(&mut self) -> Expr {
        if let Some(e) = &self.seq_int {
            return e.clone();
        }
        let ints = self.ints();
        let si = self.m.subset("seq/Int", &ints);
        self.sigs.push(("seq/Int".to_string(), si.clone()));
        self.parents
            .push(("seq/Int".to_string(), "Int".to_string()));
        self.seq_int = Some(si.clone());
        si
    }

    /// `int/next`: maps each integer atom (except max) to the integer after it.
    fn int_next(&mut self) -> Expr {
        let ints = self.ints();
        let i = Variable::new("in_i");
        let j = Variable::new("in_j");
        let iv = Expr::variable(&i).sum();
        let jv = Expr::variable(&j).sum();
        let body = jv.equals(&iv.plus(&IntExpr::constant(1))).and(&iv.lt(&jv));
        Expr::comprehension(vec![Decl::new(&i, &ints), Decl::new(&j, &ints)], &body)
    }

    fn int_prev(&mut self) -> Expr {
        self.int_next().transpose()
    }

    fn int_max_const(&mut self) -> Expr {
        let ints = self.ints();
        let next = self.int_next();
        let i = Variable::new("im_i");
        let ie = Expr::variable(&i);
        Expr::comprehension(vec![Decl::new(&i, &ints)], &ie.join(&next).no())
    }

    fn int_min_const(&mut self) -> Expr {
        let ints = self.ints();
        let next = self.int_next();
        let i = Variable::new("im_i");
        let ie = Expr::variable(&i);
        Expr::comprehension(vec![Decl::new(&i, &ints)], &next.join(&ie).no())
    }

    /// `util/sequniv.als` `isSeq`: `s in seq/Int -> lone elem_ty` and its
    /// indices form a contiguous prefix of `seq/Int` starting at `0`.
    fn is_seq_formula(&mut self, s: &Expr, elem_ty: &Expr) -> Formula {
        let si = self.seq_int();
        let next = self.int_next();
        let i = Variable::new("sq_i");
        let ie = Expr::variable(&i);
        let typed = s.is_in(&si.product(elem_ty));
        let functional = Formula::all(vec![Decl::new(&i, &si)], &ie.join(s).lone());
        let inds = s.join(elem_ty);
        let zero = IntExpr::constant(0).to_set();
        let contiguous = inds.difference(&inds.join(&next)).is_in(&zero);
        Formula::and_all([typed, functional, contiguous])
    }

    /// A function or predicate of util/integer (`util/integer.als` at
    /// `59ba203`), in Elinvar's own statement of it (LOGIC.md 15.1).
    fn int_builtin(&mut self, name: &str, args: &[Val], pos: Pos) -> Option<Val> {
        let qualified = name.starts_with("int/") || name.starts_with("integer/");
        let bare = name
            .strip_prefix("int/")
            .or_else(|| name.strip_prefix("integer/"))
            .unwrap_or(name);
        // `int2elem` and `elem2int` take an order and its elements, not integers.
        if !qualified && !matches!(bare, "int2elem" | "elem2int") {
            for a in args {
                if let Val::E(e) = a
                    && let Some(cols) = self.col_types(e)
                    && cols.len() == 1
                    && !cols[0].is_empty()
                    && !cols[0].iter().any(|t| t == "Int")
                {
                    let place = self.place(pos);
                    self.warnings.push(als_error(
                        "als.empty_by_type",
                        format!(
                            "integer helper `{name}` given expression of type {}; did you mean `util/ordering` or an `enum` ordering?",
                            cols[0].join("+")
                        ),
                        place,
                    ));
                }
            }
        }
        self.ints();
        if matches!(bare, "max" | "min" | "prevs" | "nexts") && args.len() == 1 {
            let es = self.as_expr(args[0].clone(), pos)?;
            let next = self.int_next();
            let prev = next.transpose();
            return Some(Val::E(match bare {
                "max" => es.difference(&es.join(&prev.closure())),
                "min" => es.difference(&es.join(&next.closure())),
                "prevs" => es.join(&prev.closure()),
                _ => es.join(&next.closure()),
            }));
        }
        // util/integer.als at 59ba203: `int2elem` is {e: s | #^next.e = int i}
        // and `elem2int` is Int[#^next.e], the place of an element in an order.
        if bare == "int2elem" {
            let i = self.as_int(args[0].clone(), pos)?;
            let next = self.as_expr(args[1].clone(), pos)?;
            let set = self.as_expr(args[2].clone(), pos)?;
            let e = Variable::new("int2elem_e");
            let before = next.closure().join(&Expr::variable(&e));
            return Some(Val::E(Expr::comprehension(
                vec![Decl::new(&e, &set)],
                &before.count().equals(&i),
            )));
        }
        if bare == "elem2int" {
            let e = self.as_expr(args[0].clone(), pos)?;
            let next = self.as_expr(args[1].clone(), pos)?;
            return Some(Val::I(next.closure().join(&e).count()));
        }
        let mut ns = Vec::new();
        for a in args {
            ns.push(self.as_int(a.clone(), pos)?);
        }
        let zero = IntExpr::constant(0);
        let op = |o| Val::I(ns[0].apply(o, &ns[1]));
        let cmp = |c| Val::F(ns[0].compare_with(c, &ns[1]));
        let cmp0 = |c| Val::F(ns[0].compare_with(c, &zero));
        Some(match bare {
            "add" | "plus" => op(IntOp::Plus),
            "sub" | "minus" => op(IntOp::Minus),
            "mul" => op(IntOp::Times),
            "div" => op(IntOp::Divide),
            "rem" => op(IntOp::Remainder),
            "negate" => Val::I(ns[0].negate()),
            "eq" => cmp(IntComparison::Equal),
            "gt" => cmp(IntComparison::Greater),
            "lt" => cmp(IntComparison::Less),
            "gte" => cmp(IntComparison::GreaterOrEqual),
            "lte" => cmp(IntComparison::LessOrEqual),
            "zero" => cmp0(IntComparison::Equal),
            "pos" => cmp0(IntComparison::Greater),
            "neg" => cmp0(IntComparison::Less),
            "nonpos" => cmp0(IntComparison::LessOrEqual),
            "nonneg" => cmp0(IntComparison::GreaterOrEqual),
            "signum" => {
                let negative = ns[0].lt(&zero);
                let positive = ns[0].gt(&zero);
                let inner = IntExpr::if_then_else(&positive, &IntExpr::constant(1), &zero);
                Val::I(IntExpr::if_then_else(
                    &negative,
                    &IntExpr::constant(-1),
                    &inner,
                ))
            }
            "larger" | "smaller" => {
                let less = ns[0].lt(&ns[1]);
                let (a, b) = if bare == "larger" {
                    (&ns[1], &ns[0])
                } else {
                    (&ns[0], &ns[1])
                };
                Val::I(IntExpr::if_then_else(&less, a, b))
            }
            _ => unreachable!("only names of INT_BUILTINS are given"),
        })
    }

    /// A sequence function or predicate (`util/sequniv.als` at `59ba203`,
    /// LOGIC.md 15.1).
    fn seq_builtin(&mut self, name: &str, args: &[Val], pos: Pos) -> Option<Val> {
        let bare = name.strip_prefix("seq/").unwrap_or(name);
        let si = self.seq_int();
        let next = self.int_next();
        let prev = next.transpose();
        let univ = self.m.univ();
        let s = self.as_expr(args[0].clone(), pos)?;
        let inds = s.join(&univ);
        let last_idx = inds.difference(&inds.join(&prev.closure()));
        let after_last = {
            let rem = si.difference(&inds);
            rem.difference(&rem.join(&next.closure()))
        };
        Some(match bare {
            "isSeq" => Val::F(self.is_seq_formula(&s, &univ)),
            "elems" => Val::E(si.join(&s)),
            "first" => Val::E(IntExpr::constant(0).to_set().join(&s)),
            "last" => Val::E(last_idx.join(&s)),
            "rest" => Val::E(si.domain_restriction(&next.join(&s))),
            "butlast" => Val::E(si.difference(&last_idx).domain_restriction(&s)),
            "isEmpty" => Val::F(s.no()),
            "hasDups" => Val::F(si.join(&s).count().lt(&inds.count())),
            "inds" => Val::E(inds),
            "lastIdx" => Val::E(last_idx),
            "afterLastIdx" => Val::E(after_last),
            "indsOf" => {
                let e = self.as_expr(args[1].clone(), pos)?;
                Val::E(s.join(&e))
            }
            "idxOf" => {
                let e = self.as_expr(args[1].clone(), pos)?;
                let of = s.join(&e);
                Val::E(of.difference(&of.join(&next.closure())))
            }
            "lastIdxOf" => {
                let e = self.as_expr(args[1].clone(), pos)?;
                let of = s.join(&e);
                Val::E(of.difference(&of.join(&prev.closure())))
            }
            "add" => {
                let e = self.as_expr(args[1].clone(), pos)?;
                Val::E(s.override_with(&after_last.product(&e)))
            }
            "setAt" => {
                let i = self.as_expr(args[1].clone(), pos)?;
                let e = self.as_expr(args[2].clone(), pos)?;
                Val::E(s.override_with(&i.product(&e)))
            }
            "insert" => {
                let i = self.as_expr(args[1].clone(), pos)?;
                let e = self.as_expr(args[2].clone(), pos)?;
                let before = i.join(&prev.closure()).domain_restriction(&s);
                let after = prev.join(&i.join(&next.closure()).union(&i).domain_restriction(&s));
                Val::E(si.domain_restriction(&before.union(&i.product(&e)).union(&after)))
            }
            "delete" => {
                let i = self.as_expr(args[1].clone(), pos)?;
                let before = i.join(&prev.closure()).domain_restriction(&s);
                let after = next.join(&i.join(&next.closure()).domain_restriction(&s));
                Val::E(before.union(&after))
            }
            "append" => {
                let s2 = self.as_expr(args[1].clone(), pos)?;
                let i2 = Variable::new("ap_i2");
                let i1 = Variable::new("ap_i1");
                let v2 = Expr::variable(&i2).sum();
                let v1 = Expr::variable(&i1).sum();
                let off = last_idx.sum().plus(&IntExpr::constant(1));
                let body = v2.equals(&v1.plus(&off)).and(&v2.gt(&v1));
                let shift =
                    Expr::comprehension(vec![Decl::new(&i2, &si), Decl::new(&i1, &si)], &body);
                Val::E(Expr::if_then_else(&s.no(), &s2, &s.union(&shift.join(&s2))))
            }
            "subseq" => {
                let from = self.as_expr(args[1].clone(), pos)?;
                let to = self.as_expr(args[2].clone(), pos)?;
                let i2 = Variable::new("sb_i2");
                let i1 = Variable::new("sb_i1");
                let v2 = Expr::variable(&i2).sum();
                let v1 = Expr::variable(&i1).sum();
                let fv = from.sum();
                let body = v2.equals(&v1.minus(&fv)).and(&v1.gte(&fv));
                let shift =
                    Expr::comprehension(vec![Decl::new(&i2, &si), Decl::new(&i1, &si)], &body);
                let capped = si
                    .difference(&to.join(&next.closure()))
                    .domain_restriction(&s);
                Val::E(shift.join(&capped))
            }
            _ => unreachable!("only names of SEQ_BUILTINS are given"),
        })
    }

    fn formula(&mut self, n: &Node, env: &Env) -> Option<Formula> {
        match self.val(n, env)? {
            Val::F(f) => Some(f),
            Val::I(_) => {
                self.err(
                    "als.sort",
                    "an integer where a formula belongs".to_string(),
                    n.pos,
                );
                None
            }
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
            Val::I(i) => Val::I(i.placed(place)),
        })
    }

    /// The most parameters a predicate, function, or ordering function of
    /// this name takes; `None` if there is none.
    fn param_count(&self, name: &str) -> Option<usize> {
        let name = self.resolve(name);
        let name = name.as_str();
        self.preds
            .iter()
            .chain(&self.funs)
            .filter(|p| p.name == name)
            .map(|p| p.params.iter().map(|d| d.names.len()).sum())
            .max()
            .or_else(|| self.ordering_fn(name).map(|(_, f)| ORDERING_FNS[f].1))
    }

    fn callable(&self, name: &str) -> bool {
        let name = self.resolve(name);
        let name = name.as_str();
        self.preds.iter().any(|p| p.name == name)
            || self.funs.iter().any(|p| p.name == name)
            || self.ordering_fn(name).is_some()
    }

    /// Alloy's `*e` is `^e + iden` restricted to declared signatures' `univ`
    /// (`TranslateAlloyToKodkod.java`, `case RCLOSURE`), so an empty-scope
    /// placeholder atom (`unused`) never leaks into `*e` (B26).
    fn rclosure(&self, e: Expr) -> Expr {
        e.closure().union(&self.m.iden())
    }

    fn formula_mentions_changing(f: &Formula) -> bool {
        use elinvar::logic::{ExprKind, FormulaKind, IntExprKind};
        fn expr_ch(e: &Expr) -> bool {
            match e.kind() {
                ExprKind::Relation(r) => r.is_changing(),
                ExprKind::Variable(_) | ExprKind::None | ExprKind::Univ | ExprKind::Iden => false,
                ExprKind::Unary(_, a) | ExprKind::Prime(a) => expr_ch(a),
                ExprKind::Binary(_, a, b) => expr_ch(a) || expr_ch(b),
                ExprKind::Comprehension(decls, body) => {
                    decls.iter().any(|d| expr_ch(&d.expr))
                        || Reader::formula_mentions_changing(body)
                }
                ExprKind::IfThenElse(c, a, b) => {
                    Reader::formula_mentions_changing(c) || expr_ch(a) || expr_ch(b)
                }
                ExprKind::IntToSet(i) => int_ch(i),
            }
        }
        fn int_ch(i: &IntExpr) -> bool {
            match i.kind() {
                IntExprKind::Constant(_) => false,
                IntExprKind::Count(e) | IntExprKind::Sum(e) => expr_ch(e),
                IntExprKind::Binary(_, a, b) => int_ch(a) || int_ch(b),
                IntExprKind::Negate(a) => int_ch(a),
                IntExprKind::IfThenElse(c, a, b) => {
                    Reader::formula_mentions_changing(c) || int_ch(a) || int_ch(b)
                }
                IntExprKind::SumOver(decls, body) => {
                    decls.iter().any(|d| expr_ch(&d.expr)) || int_ch(body)
                }
            }
        }
        match f.kind() {
            FormulaKind::Constant(_) => false,
            FormulaKind::Subset(a, b) | FormulaKind::Equal(a, b) => expr_ch(a) || expr_ch(b),
            FormulaKind::Multiplicity(_, e) => expr_ch(e),
            FormulaKind::Not(a) | FormulaKind::Temporal(_, a) => Self::formula_mentions_changing(a),
            FormulaKind::And(fs) | FormulaKind::Or(fs) => {
                fs.iter().any(Self::formula_mentions_changing)
            }
            FormulaKind::Implies(a, b)
            | FormulaKind::Iff(a, b)
            | FormulaKind::TemporalBinary(_, a, b) => {
                Self::formula_mentions_changing(a) || Self::formula_mentions_changing(b)
            }
            FormulaKind::Quantified(_, decls, body) => {
                decls.iter().any(|d| expr_ch(&d.expr)) || Self::formula_mentions_changing(body)
            }
            FormulaKind::IntCompare(_, a, b) => int_ch(a) || int_ch(b),
        }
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
            Some(a) => self.orderings.iter().position(|(x, _, _)| x == a)?,
            None if self.orderings.len() == 1 => 0,
            None => match self.prefer {
                Some(p) => p,
                None => {
                    let explicit: Vec<usize> = self
                        .orderings
                        .iter()
                        .enumerate()
                        .filter(|(_, (_, _, is_enum))| !*is_enum)
                        .map(|(i, _)| i)
                        .collect();
                    match explicit.as_slice() {
                        [one] => *one,
                        _ => return None,
                    }
                }
            },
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

    /// Whether each argument's type fits its parameter's: the same arity,
    /// and each column sharing a top-level set, as Alloy picks among
    /// overloads. A parameter type that names an earlier parameter fits.
    fn arguments_fit(&mut self, p: &ParamsT, args: &[Val]) -> bool {
        let (errors, warnings) = (self.errors.len(), self.warnings.len());
        let env = Env::default();
        let mut fits = true;
        let mut args = args.iter();
        for d in &p.params {
            let ty = self.expr(&d.expr, &env);
            for _ in &d.names {
                let arg = match args.next() {
                    Some(Val::E(e)) => e.clone(),
                    Some(Val::I(i)) => i.to_set(),
                    Some(Val::F(_)) | None => {
                        fits = false;
                        continue;
                    }
                };
                let Some(ty) = &ty else { continue };
                if ty.arity() != arg.arity() {
                    fits = false;
                } else if let (Some(tc), Some(ac)) = (self.col_types(ty), self.col_types(&arg)) {
                    let share = |x: &Vec<String>, y: &Vec<String>| {
                        x.is_empty() || y.is_empty() || x.iter().any(|t| y.contains(t))
                    };
                    fits &= tc.iter().zip(&ac).all(|(x, y)| share(x, y));
                }
            }
        }
        // Reading a type here is a trial: what it reports is not the model's.
        self.errors.truncate(errors);
        self.warnings.truncate(warnings);
        fits
    }

    /// Inlines a call (LOGIC.md 15.1).
    fn call(&mut self, name: &str, args: Vec<Val>, pos: Pos) -> Option<Val> {
        let resolved = self.resolve(name);
        let name = resolved.as_str();
        let count = |p: &ParamsT| p.params.iter().map(|d| d.names.len()).sum::<usize>();
        // LOGIC.md 15.1: an ordering's function unless a declaration of the
        // name takes as many arguments (util/sequence's `first[s]` beside
        // an ordering's `first`).
        let declared = self
            .preds
            .iter()
            .chain(&self.funs)
            .any(|p| p.name == name && count(p) == args.len());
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
                    Val::I(i) => exprs.push(i.to_set()),
                    Val::F(_) => {
                        self.err("als.sort", format!("a formula given to `{name}`"), pos);
                        return None;
                    }
                }
            }
            return Some(self.ordering_call(o, k, &exprs));
        }
        // LOGIC.md 15.1: among the declarations with as many parameters as
        // arguments, the one whose parameter types the arguments fit, as
        // Alloy resolves overloads.
        let candidates: Vec<(&'t ParamsT, bool)> = self
            .preds
            .iter()
            .map(|p| (*p, false))
            .chain(self.funs.iter().map(|f| (*f, true)))
            .filter(|(p, _)| p.name == name && count(p) == args.len())
            .collect();
        let (p, is_fun) = match candidates.as_slice() {
            [] => match self.preds.iter().find(|p| p.name == name) {
                Some(p) => (*p, false),
                None => (*self.funs.iter().find(|p| p.name == name)?, true),
            },
            [one] => *one,
            several => {
                let fit: Vec<(&'t ParamsT, bool)> = several
                    .iter()
                    .copied()
                    .filter(|(p, _)| self.arguments_fit(p, &args))
                    .collect();
                let [one] = fit.as_slice() else {
                    self.err(
                        "als.arguments",
                        format!(
                            "`{name}` has {} declarations with {} parameters, and the arguments' types fit {} of them",
                            several.len(),
                            args.len(),
                            fit.len()
                        ),
                        pos,
                    );
                    return None;
                };
                *one
            }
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
            let body = match &p.body.term {
                Term::Block(items) if items.len() == 1 => &items[0],
                _ => &p.body,
            };
            // A function's value is a set or an integer.
            match self.val(body, &env) {
                Some(Val::F(_)) => {
                    self.err(
                        "als.sort",
                        format!("the function `{name}` has a formula for its value"),
                        pos,
                    );
                    None
                }
                v => v,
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
        if let Some((_, f)) = env.this_fields.iter().rev().find(|(n, _)| n == name)
            && let Some((_, Val::E(this))) = env.vars.iter().find(|(n, _)| n == "this")
        {
            return Some(Val::E(this.join(f)));
        }
        if let Some(e) = self.sig(name) {
            return Some(Val::E(e));
        }
        let field_name = self.resolve(name);
        let named: Vec<Expr> = self
            .fields
            .iter()
            .filter(|(n, _, _)| *n == field_name)
            .map(|(_, e, _)| e.clone())
            .collect();
        match named.as_slice() {
            [] => {}
            [f] => return Some(Val::E(f.clone())),
            _ => {
                self.err(
                    "als.unsupported",
                    format!("which of the fields named `{name}` is meant cannot be told here"),
                    pos,
                );
                return None;
            }
        }
        if self.callable(name) {
            return self.call(name, Vec::new(), pos);
        }
        if name == "Int" {
            return Some(Val::E(self.ints()));
        }
        if name == "seq/Int" {
            return Some(Val::E(self.seq_int()));
        }
        match name {
            "int/next" | "integer/next" => return Some(Val::E(self.int_next())),
            "int/prev" | "integer/prev" => return Some(Val::E(self.int_prev())),
            "int/max" | "integer/max" => return Some(Val::E(self.int_max_const())),
            "int/min" | "integer/min" => return Some(Val::E(self.int_min_const())),
            "next" | "prev" | "max" | "min" if self.orderings.is_empty() => {
                return Some(Val::E(match name {
                    "next" => self.int_next(),
                    "prev" => self.int_prev(),
                    "max" => self.int_max_const(),
                    _ => self.int_min_const(),
                }));
            }
            _ => {}
        }
        if matches!(name, "int" | "seq") {
            self.err("als.unsupported", format!("`{name}` (LOGIC.md 15.2)"), pos);
            return None;
        }
        self.err("als.unknown_name", format!("`{name}` is not declared"), pos);
        None
    }

    fn is_int_builtin(name: &str, arity: usize) -> bool {
        let bare = name
            .strip_prefix("int/")
            .or_else(|| name.strip_prefix("integer/"))
            .unwrap_or(name);
        INT_BUILTINS.iter().any(|(n, k)| *n == bare && *k == arity)
    }

    fn is_seq_builtin(name: &str, arity: usize) -> bool {
        let bare = name.strip_prefix("seq/").unwrap_or(name);
        SEQ_BUILTINS.iter().any(|(n, k)| *n == bare && *k == arity)
    }

    fn is_seq_val(&self, val: &Val) -> bool {
        let Val::E(e) = val else { return false };
        e.arity() == Some(2)
            && self
                .col_types(e)
                .and_then(|c| c.first().cloned())
                .is_some_and(|c| c.iter().any(|t| t == "Int"))
    }

    fn is_int_val(&self, val: &Val) -> bool {
        match val {
            Val::I(_) => true,
            Val::E(e) => {
                e.arity() == Some(1)
                    && self
                        .col_types(e)
                        .and_then(|c| c.first().cloned())
                        .is_some_and(|c| c.iter().any(|t| t == "Int"))
            }
            Val::F(_) => false,
        }
    }

    /// The range and multiplicity of a declaration (LOGIC.md 5): `x: e` is
    /// one atom when `e` has arity 1 and `set` otherwise, as in Alloy.
    fn declared(&mut self, d: &DeclT, env: &Env) -> Option<(Expr, DeclMult)> {
        let range = self.expr(&d.expr, env)?;
        if d.mult == Some("seq") {
            let si = self.seq_int();
            return Some((si.product(&range), DeclMult::Set));
        }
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

    fn decls(&mut self, decls: &[DeclT], env: &mut Env) -> Option<(Vec<Decl>, Vec<Formula>)> {
        let mut out = Vec::new();
        let mut distinct = Vec::new();
        for d in decls {
            let (range, mult) = self.declared(d, env)?;
            let seq_elem = if d.mult == Some("seq") {
                Some(self.expr(&d.expr, env)?)
            } else {
                None
            };
            let mut these = Vec::new();
            for (n, _) in &d.names {
                let v = Self::variable(n, &range, mult);
                self.note_type(&v, &range);
                let ve = Expr::variable(&v);
                if let Some(elem) = &seq_elem {
                    distinct.push(self.is_seq_formula(&ve, elem));
                } else {
                    distinct.extend(self.constrain(&ve, &d.expr, env)?);
                }
                out.push(Decl::with(&v, mult, &range));
                these.push(ve.clone());
                env.vars.push((n.clone(), Val::E(ve)));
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

    fn push_warning_once(&mut self, code: &'static str, msg: String, pos: Pos) {
        let place = self.place(pos);
        if !self
            .warnings
            .iter()
            .any(|w| w.code == code && w.place.as_ref() == Some(&place))
        {
            self.warnings.push(als_error(code, msg, place));
        }
    }

    /// B11: warns when `x.y` joins expressions whose connecting column types
    /// share no top-level signature, so the join is always empty.
    fn warn_disjoint_join(&mut self, x: &Expr, y: &Expr, pos: Pos) {
        let (Some(tx), Some(ty)) = (self.col_types(x), self.col_types(y)) else {
            return;
        };
        let (Some(last_x), Some(first_y)) = (tx.last(), ty.first()) else {
            return;
        };
        if !last_x.is_empty() && !first_y.is_empty() && !last_x.iter().any(|t| first_y.contains(t))
        {
            self.push_warning_once(
                "als.empty_by_type",
                format!(
                    "join `.` is always empty by type: left ends in {} and right starts with {}",
                    last_x.join(" + "),
                    first_y.join(" + ")
                ),
                pos,
            );
        }
    }

    /// B11: warns when `x op y` (`=`, `!=`, `in`, `!in`, `&`) compares or
    /// intersects expressions whose column types never overlap.
    fn warn_disjoint_pair(&mut self, op: &str, x: &Expr, y: &Expr, pos: Pos) {
        let (Some(tx), Some(ty)) = (self.col_types(x), self.col_types(y)) else {
            return;
        };
        if tx.len() != ty.len() || tx.is_empty() {
            return;
        }
        for (cx, cy) in tx.iter().zip(&ty) {
            if !cx.is_empty() && !cy.is_empty() && !cx.iter().any(|t| cy.contains(t)) {
                self.push_warning_once(
                    "als.empty_by_type",
                    format!(
                        "`{op}` combines disjoint types ({} vs {})",
                        cx.join(" + "),
                        cy.join(" + ")
                    ),
                    pos,
                );
                return;
            }
        }
    }

    fn val_unplaced(&mut self, n: &Node, env: &Env) -> Option<Val> {
        Some(match &n.term {
            Term::Name(name) => return self.name(name, n.pos, env),
            Term::Number(k) => {
                self.ints();
                self.int_literals.push((*k, self.place(n.pos)));
                Val::I(IntExpr::constant(*k))
            }
            Term::Str(s) => {
                let Some((_, e)) = self.strings.iter().find(|(t, _)| t == s) else {
                    self.err(
                        "als.unsupported",
                        format!("the string literal {s:?} outside the model's own text"),
                        n.pos,
                    );
                    return None;
                };
                let e = e.clone();
                self.strings_read.push(s.clone());
                Val::E(e)
            }
            Term::None => Val::E(Expr::none()),
            Term::Univ => Val::E(self.m.univ()),
            Term::Iden => Val::E(self.m.iden()),
            Term::Prime(a) => match self.val(a, env)? {
                Val::E(e) => Val::E(e.prime()),
                Val::I(i) => Val::E(i.to_set().prime()),
                Val::F(_) => {
                    self.err("als.sort", "a prime on a formula".to_string(), n.pos);
                    return None;
                }
            },
            Term::Prefix(op, a) => match *op {
                "!" => Val::F(self.formula(a, env)?.not()),
                "#" => {
                    self.ints();
                    Val::I(self.expr(a, env)?.count())
                }
                "int" => {
                    self.ints();
                    Val::I(self.int(a, env)?)
                }
                "~" => Val::E(self.expr(a, env)?.apply_unary(UnaryOp::Transpose)),
                "^" => Val::E(self.expr(a, env)?.apply_unary(UnaryOp::Closure)),
                "*" => {
                    let e = self.expr(a, env)?;
                    Val::E(self.rclosure(e))
                }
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
            Term::Chain(op, items) => {
                let mut fs = Vec::with_capacity(items.len());
                for it in items {
                    fs.push(self.formula(it, env)?);
                }
                Val::F(if *op == "&&" {
                    Formula::and_all(fs)
                } else {
                    Formula::or_all(fs)
                })
            }
            Term::Infix(op, a, b) => {
                if let Some(o) = self.infix_ordering(op, a, b, env) {
                    let old = self.prefer.replace(o);
                    let out = self.val_unplaced(n, env);
                    self.prefer = old;
                    return out;
                }
                match *op {
                    // An overloaded field after a join, a restriction, or under
                    // a closure or a transpose: the one the other side's type
                    // picks out.
                    "." | "<:" if self.overloaded_term(b, env).is_some() => {
                        let (f, tr) = self.overloaded_term(b, env).expect("checked in the guard");
                        let x = self.expr(a, env)?;
                        // The left side's last column, which for `<:` is its only
                        // one, meets the field's first, or under `~` its last.
                        let sigs: Vec<String> = self
                            .col_types(&x)
                            .and_then(|t| t.last().cloned())
                            .unwrap_or_default();
                        let field = self.pick_field(f, &sigs, tr != Some("~"), b.pos)?;
                        let field = match tr {
                            Some("^") => field.closure(),
                            Some("*") => self.rclosure(field),
                            Some("~") => field.transpose(),
                            _ => field,
                        };
                        Val::E(if *op == "." {
                            x.join(&field)
                        } else {
                            x.domain_restriction(&field)
                        })
                    }
                    ":>" | "." if self.overloaded_term(a, env).is_some() => {
                        let (f, tr) = self.overloaded_term(a, env).expect("checked in the guard");
                        let y = self.expr(b, env)?;
                        // The right side's first column, which for `:>` is its
                        // only one, meets the field's last, or under `~` its first.
                        let sigs: Vec<String> = self
                            .col_types(&y)
                            .and_then(|t| t.first().cloned())
                            .unwrap_or_default();
                        let field = self.pick_field(f, &sigs, tr == Some("~"), a.pos)?;
                        let field = match tr {
                            Some("^") => field.closure(),
                            Some("*") => self.rclosure(field),
                            Some("~") => field.transpose(),
                            _ => field,
                        };
                        Val::E(if *op == "." {
                            field.join(&y)
                        } else {
                            field.range_restriction(&y)
                        })
                    }
                    "." => {
                        // `a.p` calls `p` with `a` when `p` has parameters; a
                        // function without parameters is joined, as a relation.
                        if let Term::Name(f) = &b.term
                            && !env.vars.iter().any(|(n, _)| n == f)
                        {
                            // Qualified `seq/...` or `int/...` / `integer/...`.
                            if f.starts_with("seq/") && Self::is_seq_builtin(f, 1) {
                                let recv = self.val(a, env)?;
                                return self.seq_builtin(f, &[recv], b.pos);
                            }
                            if (f.starts_with("int/") || f.starts_with("integer/"))
                                && Self::is_int_builtin(f, 1)
                            {
                                let recv = self.val(a, env)?;
                                return self.int_builtin(f, &[recv], b.pos);
                            }
                            // Unqualified 1-arg seq/int helpers when the
                            // receiver type matches and no field shadows them.
                            let shadowed = self.fields.iter().any(|(n, _, _)| n == f);
                            if !shadowed && Self::is_seq_builtin(f, 1) {
                                let recv = self.val(a, env)?;
                                if self.is_seq_val(&recv) {
                                    return self.seq_builtin(f, &[recv], b.pos);
                                }
                            }
                            if !shadowed
                                && Self::is_int_builtin(f, 1)
                                && self.param_count(f).is_none()
                            {
                                let recv = self.val(a, env)?;
                                if self.is_int_val(&recv) {
                                    return self.int_builtin(f, &[recv], b.pos);
                                }
                            }
                            if self.param_count(f).is_some_and(|k| k > 0) {
                                let recv = self.val(a, env)?;
                                return self.call(f, vec![recv], b.pos);
                            }
                            if !shadowed
                                && self.param_count(f).is_none()
                                && Self::is_seq_builtin(f, 1)
                            {
                                let recv = self.val(a, env)?;
                                if matches!(&recv, Val::E(e) if e.arity() == Some(2)) {
                                    return self.seq_builtin(f, &[recv], b.pos);
                                }
                            }
                        }
                        let x = self.expr(a, env)?;
                        let y = self.expr(b, env)?;
                        self.warn_disjoint_join(&x, &y, n.pos);
                        Val::E(x.join(&y))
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
                        if *op == "&"
                            && !matches!(a.term, Term::None)
                            && !matches!(b.term, Term::None)
                        {
                            self.warn_disjoint_pair("&", &x, &y, n.pos);
                        }
                        Val::E(x.apply_binary(bop, &y))
                    }
                    // LOGIC.md 15.1: integers compare as integers; `=` and `!=`
                    // only when both sides are integers, as in Alloy.
                    // LOGIC.md 16.2: shifts of integers.
                    "<<" | ">>" | ">>>" => {
                        let x = self.int(a, env)?;
                        let y = self.int(b, env)?;
                        let o = match *op {
                            "<<" => IntOp::ShiftLeft,
                            ">>" => IntOp::ShiftRight,
                            _ => IntOp::UnsignedShiftRight,
                        };
                        Val::I(x.apply(o, &y))
                    }
                    "<" | ">" | "=<" | ">=" => {
                        let x = self.int(a, env)?;
                        let y = self.int(b, env)?;
                        let cmp = match *op {
                            "<" => IntComparison::Less,
                            ">" => IntComparison::Greater,
                            "=<" => IntComparison::LessOrEqual,
                            _ => IntComparison::GreaterOrEqual,
                        };
                        Val::F(x.compare_with(cmp, &y))
                    }
                    "in" | "=" | "!=" | "!in" => {
                        let va = self.val(a, env)?;
                        let vb = self.val(b, env)?;
                        if let (Val::I(x), Val::I(y), "=" | "!=") = (&va, &vb, *op) {
                            let eq = x.equals(y);
                            return Some(Val::F(if *op == "=" { eq } else { eq.not() }));
                        }
                        let x = self.as_expr(va, a.pos)?;
                        let y = self.as_expr(vb, b.pos)?;
                        if !matches!(a.term, Term::None) && !matches!(b.term, Term::None) {
                            self.warn_disjoint_pair(op, &x, &y, n.pos);
                        }
                        // `r in A -> lone B` also says what the arrow's
                        // multiplicity says of `r`.
                        let typed = if matches!(*op, "in" | "!in") && Self::has_mult(b) {
                            Some(Formula::and_all(self.constrain(&x, b, env)?))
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
                }
            }
            Term::IfElse(c, a, b) => {
                let cond = self.formula(c, env)?;
                match (self.val(a, env)?, self.val(b, env)?) {
                    (Val::E(x), Val::E(y)) => Val::E(Expr::if_then_else(&cond, &x, &y)),
                    (Val::I(x), Val::I(y)) => Val::I(IntExpr::if_then_else(&cond, &x, &y)),
                    (Val::I(x), Val::E(y)) => Val::E(Expr::if_then_else(&cond, &x.to_set(), &y)),
                    (Val::E(x), Val::I(y)) => Val::E(Expr::if_then_else(&cond, &x, &y.to_set())),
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
                if self.prefer.is_none()
                    && self.ambiguous_ordering(e, env)
                    && let Some(o) = args
                        .first()
                        .and_then(|a| self.ordering_by_type(a, false, env))
                {
                    // LOGIC.md 15.1: `min [ks]` with several orderings open is
                    // the ordering of its argument's type.
                    let old = self.prefer.replace(o);
                    let out = self.val_unplaced(n, env);
                    self.prefer = old;
                    return out;
                }
                // `int[e]` is the sum of `e`'s integer atoms and `Int[n]` the
                // atom of `n` (LOGIC.md 15.1).
                if let Term::Name(f) = &e.term
                    && matches!(f.as_str(), "int" | "Int")
                    && !env.vars.iter().any(|(n, _)| n == f)
                    && let [a] = args.as_slice()
                {
                    self.ints();
                    return Some(if f == "int" {
                        Val::I(self.int(a, env)?)
                    } else {
                        Val::E(self.int(a, env)?.to_set())
                    });
                }
                // A call: `f[args]`, or `recv.f[args]` with `recv` as its
                // first argument.
                let call = match &e.term {
                    Term::Name(f) => Some((f, None, e.pos)),
                    Term::Infix(".", recv, name) => match &name.term {
                        Term::Name(f) => Some((f, Some(&**recv), name.pos)),
                        _ => None,
                    },
                    _ => None,
                };
                if let Some((f, recv, pos)) = call
                    && !env.vars.iter().any(|(n, _)| n == f)
                {
                    let arity = args.len() + usize::from(recv.is_some());
                    // Qualified `seq/...` or `int/...` / `integer/...` builtins.
                    if f.starts_with("seq/") && Self::is_seq_builtin(f, arity) {
                        let vals = self.call_vals(recv, args, env)?;
                        return self.seq_builtin(f, &vals, pos);
                    }
                    if (f.starts_with("int/") || f.starts_with("integer/"))
                        && Self::is_int_builtin(f, arity)
                    {
                        let vals = self.call_vals(recv, args, env)?;
                        return self.int_builtin(f, &vals, pos);
                    }
                    // Sequence builtins when the first argument is a sequence
                    // (or no user pred/fun/ordering declares the name).
                    if Self::is_seq_builtin(f, arity) {
                        let vals = self.call_vals(recv, args, env)?;
                        if (self.param_count(f).is_none()
                            || vals.first().is_some_and(|v| self.is_seq_val(v)))
                            && !vals.first().is_some_and(|v| self.is_int_val(v))
                        {
                            return self.seq_builtin(f, &vals, pos);
                        }
                    }
                    // The functions of util/integer, which Alloy opens in every
                    // module, where the model declares none of the name (or
                    // when the argument is an Int set for max/min/prevs/nexts).
                    if Self::is_int_builtin(f, arity) {
                        let vals = self.call_vals(recv, args, env)?;
                        if self.param_count(f).is_none()
                            || vals.first().is_some_and(|v| self.is_int_val(v))
                        {
                            return self.int_builtin(f, &vals, pos);
                        }
                    }
                    // `f[x]` calls `f` when it has parameters; a function with
                    // none is a relation, and `f[x]` joins it: `x.f`. Only the
                    // bracket form's arguments go through `argument`, which
                    // picks the ordering of `first` or `last` by the parameter
                    // (LOGIC.md 15.1); a receiver is read as it stands.
                    if self.param_count(f).is_some_and(|k| k > 0) {
                        let vals = match recv {
                            None => args
                                .iter()
                                .enumerate()
                                .map(|(i, a)| self.argument(f, i, args.len(), a, env))
                                .collect::<Option<Vec<_>>>()?,
                            Some(_) => self.call_vals(recv, args, env)?,
                        };
                        return self.call(f, vals, pos);
                    }
                }
                // e[a, b] is b.(a.e).
                let mut out = self.expr(e, env)?;
                for a in args {
                    out = self.expr(a, env)?.join(&out);
                }
                Val::E(out)
            }
            Term::Quant("sum", decls, body) => {
                self.ints();
                let mut inner = env.clone();
                let (ds, distinct) = self.decls(decls, &mut inner)?;
                let v = self.int(body, &inner)?;
                // `ExprQt.desugar` at 59ba203: `sum disj x, y: e | n` adds
                // `n` where the variables differ, and 0 where they do not.
                let v = if distinct.is_empty() {
                    v
                } else {
                    IntExpr::if_then_else(&Formula::and_all(distinct), &v, &IntExpr::constant(0))
                };
                Val::I(IntExpr::sum_over(ds, &v))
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
