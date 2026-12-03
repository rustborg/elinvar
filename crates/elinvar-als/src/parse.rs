//! Tokens and the syntax tree of the Alloy subset (LOGIC.md section 15.1).
//! The tree is untyped: whether a term is a formula or an expression is
//! decided when it is read into a model (`read.rs`).

use elinvar_engine::logic::{Error, Place};

/// Where a token or a term starts in the text.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Pos {
    pub line: u32,
    pub column: u32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Tok {
    Name(String),
    Number(u64),
    /// A string literal, read only as the name of a fact or an assertion.
    Str(String),
    Sym(&'static str),
    End,
}

const SYMBOLS: [&str; 36] = [
    ">>>", "<=>", "<<", ">>", "=>", "->", "++", "<:", ":>", "!=", "!in", "&&", "||", "..", "<=",
    ">=", "=<", "{", "}", "[", "]", "(", ")", ",", ":", "|", ".", "+", "-", "&", "~", "^", "*",
    "=", "!", "'",
];

const MORE_SYMBOLS: [&str; 6] = ["#", ";", "<", ">", "@", "/"];

/// Arrows with the multiplicities on each side, `set` written as nothing.
pub const ARROWS: [&str; 16] = [
    "->",
    "->one",
    "->lone",
    "->some",
    "one->",
    "one->one",
    "one->lone",
    "one->some",
    "lone->",
    "lone->one",
    "lone->lone",
    "lone->some",
    "some->",
    "some->one",
    "some->lone",
    "some->some",
];

pub struct Lexer<'a> {
    text: &'a [u8],
    at: usize,
    line: u32,
    column: u32,
}

pub fn syntax(file: &str, pos: Pos, message: String) -> Error {
    crate::read::als_error(
        "als.syntax",
        message,
        Place::new(file, pos.line, pos.column),
    )
}

impl<'a> Lexer<'a> {
    fn new(text: &'a str) -> Lexer<'a> {
        Lexer {
            text: text.as_bytes(),
            at: 0,
            line: 1,
            column: 1,
        }
    }

    fn bump(&mut self) {
        if self.text[self.at] == b'\n' {
            self.line += 1;
            self.column = 1;
        } else {
            self.column += 1;
        }
        self.at += 1;
    }

    fn starts(&self, s: &str) -> bool {
        self.text[self.at..].starts_with(s.as_bytes())
    }

    /// A number, as Alloy.lex at 59ba203 reads one: decimal digits, `0x`
    /// and hex digits in pairs, or `0b` and binary digits, `_` passed over
    /// in the last two, and the value at most `2^31 - 1` (`Integer.parseInt`).
    /// Digits followed by a letter, `_`, `$`, or `"` are an error: JFlex
    /// takes the longest match, and its rule "Name cannot start with a
    /// number" comes before the decimal one, so `1_000` is that error.
    fn number(&mut self, file: &str) -> Result<Tok, Error> {
        let pos = self.pos();
        let start = self.at;
        let radix = if self.starts("0x") {
            16
        } else if self.starts("0b") {
            2
        } else {
            10
        };
        if radix != 10 {
            self.bump();
            self.bump();
        }
        let body = self.at;
        while self.at < self.text.len()
            && ((radix != 10 && self.text[self.at] == b'_')
                || (self.text[self.at] as char).is_digit(radix))
        {
            self.bump();
        }
        let written = String::from_utf8_lossy(&self.text[start..self.at]).into_owned();
        let digits: String = String::from_utf8_lossy(&self.text[body..self.at])
            .chars()
            .filter(|c| *c != '_')
            .collect();
        let followed_by_name = self.at < self.text.len()
            && (self.text[self.at].is_ascii_alphanumeric()
                || matches!(self.text[self.at], b'_' | b'$' | b'"'));
        if followed_by_name {
            while self.at < self.text.len()
                && (self.text[self.at].is_ascii_alphanumeric()
                    || matches!(self.text[self.at], b'_' | b'$' | b'"'))
            {
                self.bump();
            }
            let all = String::from_utf8_lossy(&self.text[start..self.at]).into_owned();
            return Err(syntax(
                file,
                pos,
                format!("`{all}`: a name cannot start with a number"),
            ));
        }
        if digits.is_empty() || (radix == 16 && digits.len() % 2 == 1) {
            return Err(syntax(file, pos, format!("`{written}` is not a number")));
        }
        match u64::from_str_radix(&digits, radix) {
            Ok(n) if n <= i32::MAX as u64 => Ok(Tok::Number(n)),
            _ => Err(syntax(
                file,
                pos,
                format!("the number {written} is larger than 2147483647"),
            )),
        }
    }

    /// A string literal, with the escapes Alloy.lex at 59ba203 reads:
    /// `\\`, `\n`, and `\"`.
    fn string(&mut self, file: &str) -> Result<Tok, Error> {
        let pos = self.pos();
        self.bump();
        let mut out = Vec::new();
        loop {
            let Some(&c) = self.text.get(self.at).filter(|c| **c != b'\n') else {
                return Err(syntax(
                    file,
                    pos,
                    "a string literal without its closing `\"`".to_string(),
                ));
            };
            self.bump();
            match c {
                b'"' => break,
                b'\\' => {
                    let escaped = match self.text.get(self.at) {
                        Some(b'n') => b'\n',
                        Some(b'"') => b'"',
                        Some(b'\\') => b'\\',
                        _ => {
                            return Err(syntax(
                                file,
                                pos,
                                "a string escape other than `\\\\`, `\\n`, or `\\\"`".to_string(),
                            ));
                        }
                    };
                    self.bump();
                    out.push(escaped);
                }
                _ => out.push(c),
            }
        }
        Ok(Tok::Str(String::from_utf8_lossy(&out).into_owned()))
    }

    fn skip_space(&mut self) -> Result<(), Pos> {
        loop {
            while self.at < self.text.len() && self.text[self.at].is_ascii_whitespace() {
                self.bump();
            }
            if self.starts("//") || self.starts("--") {
                while self.at < self.text.len() && self.text[self.at] != b'\n' {
                    self.bump();
                }
            } else if self.starts("/*") {
                let start = self.pos();
                while self.at < self.text.len() && !self.starts("*/") {
                    self.bump();
                }
                if self.at >= self.text.len() {
                    return Err(start);
                }
                self.bump();
                self.bump();
            } else {
                return Ok(());
            }
        }
    }

    fn pos(&self) -> Pos {
        Pos {
            line: self.line,
            column: self.column,
        }
    }

    /// All tokens, with their places.
    pub fn tokens(file: &str, text: &'a str) -> Result<Vec<(Tok, Pos)>, Error> {
        let mut lx = Lexer::new(text);
        let mut out = Vec::new();
        loop {
            lx.skip_space()
                .map_err(|p| syntax(file, p, "a comment that does not end".to_string()))?;
            let pos = lx.pos();
            if lx.at >= lx.text.len() {
                out.push((Tok::End, pos));
                return Ok(out);
            }
            let c = lx.text[lx.at];
            if c.is_ascii_alphabetic() || c == b'_' || c == b'$' {
                let start = lx.at;
                while lx.at < lx.text.len()
                    && (lx.text[lx.at].is_ascii_alphanumeric()
                        || lx.text[lx.at] == b'_'
                        || lx.text[lx.at] == b'"'
                        || lx.text[lx.at] == b'$')
                {
                    lx.bump();
                }
                let name = String::from_utf8_lossy(&lx.text[start..lx.at]).into_owned();
                out.push((Tok::Name(name), pos));
            } else if c.is_ascii_digit() {
                out.push((lx.number(file)?, pos));
            } else if let Some(s) = SYMBOLS.iter().chain(&MORE_SYMBOLS).find(|s| lx.starts(s)) {
                for _ in 0..s.len() {
                    lx.bump();
                }
                out.push((Tok::Sym(s), pos));
            } else if c == b'"' {
                out.push((lx.string(file)?, pos));
            } else {
                return Err(syntax(
                    file,
                    pos,
                    format!("the character `{}` is not Alloy", c as char),
                ));
            }
        }
    }
}

/// A term: an expression or a formula, decided later.
#[derive(Clone, Debug)]
pub enum Term {
    Name(String),
    /// A number; negative only where Alloy merges `- k` into one.
    Number(i64),
    /// A string literal, `"abc"`, without its quotes (LOGIC.md 15.1).
    Str(String),
    None,
    Univ,
    Iden,
    /// `~ ^ * ' ! #`, the temporal prefixes, and `no some one lone` on an
    /// expression.
    Prefix(&'static str, Box<Node>),
    Prime(Box<Node>),
    /// `. -> + - & ++ <: :> in = != !in && || => <=> until releases since
    /// triggered`
    Infix(&'static str, Box<Node>, Box<Node>),
    /// Flat chain of associative `&&` or `||` operands so long conjunctions
    /// and disjunctions do not overflow the call stack (B34).
    Chain(&'static str, Vec<Node>),
    /// `F => G else H`
    IfElse(Box<Node>, Box<Node>, Box<Node>),
    /// `e[a, b]`
    Box(Box<Node>, Vec<Node>),
    /// `all some no one lone sum`, with declarations and a body.
    Quant(&'static str, Vec<DeclT>, Box<Node>),
    /// `{x: e | F}`
    Comprehension(Vec<DeclT>, Box<Node>),
    /// `{ F G ... }`
    Block(Vec<Node>),
    /// `let x = e, y = f | F`
    Let(Vec<(String, Node)>, Box<Node>),
}

#[derive(Clone, Debug)]
pub struct Node {
    pub term: Term,
    pub pos: Pos,
}

#[derive(Clone, Debug)]
pub struct DeclT {
    pub disj: bool,
    pub names: Vec<(String, Pos)>,
    /// `one`, `lone`, `some`, `set`, `seq`, `=` for a defined field, or
    /// `None` for the default.
    pub mult: Option<&'static str>,
    pub expr: Node,
    pub var: bool,
}

#[derive(Clone, Debug)]
pub struct SigT {
    pub names: Vec<(String, Pos)>,
    pub is_abstract: bool,
    pub mult: Option<&'static str>,
    pub var: bool,
    pub extends: Option<(String, Pos)>,
    pub inside: Option<(String, Pos)>,
    /// The parents after the first of `sig C in A + B`.
    pub also_in: Vec<(String, Pos)>,
    pub fields: Vec<DeclT>,
    pub fact: Option<Node>,
}

#[derive(Clone, Debug)]
pub struct ParamsT {
    pub name: String,
    pub pos: Pos,
    pub params: Vec<DeclT>,
    pub body: Node,
}

#[derive(Clone, Debug)]
pub struct ScopeT {
    /// Where a `1..` without a limit on steps is written.
    pub unbounded: Option<Pos>,
    /// Where a growing scope on a signature, `for 1..3 A`, is written, and
    /// the signature. Alloy grows it greedily from solve to solve, carrying
    /// each instance into the next (`TranslateAlloyToKodkod.java`,
    /// `execute_greedyCommand`, at `59ba203`); Elinvar does not read it.
    pub growing: Option<(Pos, String)>,
    pub default: Option<u64>,
    pub sets: Vec<(String, u64, bool, Pos)>,
    pub steps: Option<u64>,
}

#[derive(Clone, Debug)]
pub struct CommandT {
    pub label: Option<String>,
    pub check: bool,
    pub target: Result<(String, Pos), Node>,
    pub scope: ScopeT,
    pub expect: Option<u64>,
    /// Optional k-induction depth (`by induction [k]`, N9).
    pub inductive: Option<usize>,
    /// Helper invariants named after `using Q1, Q2` (N9).
    pub using: Vec<(String, Pos)>,
    pub pos: Pos,
}

#[derive(Clone, Debug, Default)]
pub struct FileT {
    /// The file's macros, as declared: `open util/time` gives the opening
    /// file the module's.
    pub macros: Vec<Macro>,
    pub sigs: Vec<SigT>,
    pub facts: Vec<(Option<String>, Node)>,
    pub preds: Vec<ParamsT>,
    pub funs: Vec<ParamsT>,
    pub asserts: Vec<(String, Pos, Node)>,
    pub commands: Vec<CommandT>,
    pub unsupported: Vec<(String, Pos)>,
    /// `open util/ordering[S] as alias`: (alias, S).
    pub orderings: Vec<(String, (String, Pos))>,
    /// `enum E { ... }` implicit `util/ordering[E]` declarations (B27).
    pub enum_orderings: Vec<(String, Pos)>,
    /// `open util/relation`, `util/graph[S]`, `util/boolean`: the module,
    /// its arguments, and its alias.
    pub opens: Vec<(String, Vec<String>, String)>,
    /// `open` of the model's own modules: the module, its arguments, its
    /// alias, and where it is written.
    pub local_opens: Vec<(String, Vec<String>, String, Pos)>,
    /// `module name [params]`.
    pub module_name: Option<String>,
    pub module_params: Vec<String>,
}

/// Maximum nesting depth for parenthesized/recursive expressions so deeply
/// nested input produces a syntax error instead of overflowing the stack (B34).
const MAX_DEPTH: usize = 128;

/// Maximum height of an expression tree: its nesting plus every link of a
/// left-nested chain such as `a + b + c` or `a.b.c` on one path. Chains are
/// parsed by loops, so `MAX_DEPTH` never sees them, but every later pass
/// over the tree recurses once per link; past this height the reader would
/// overflow the stack instead of reporting an error.
pub(crate) const MAX_HEIGHT: usize = 20_000;

pub struct Parser<'f> {
    file: &'f str,
    toks: Vec<(Tok, Pos)>,
    at: usize,
    depth: usize,
    /// Chain links on the path being parsed (see `MAX_HEIGHT`).
    links: usize,
}

type P<T> = Result<T, Error>;

/// The quantifiers, and `sum`, which binds as they do (LOGIC.md 16.2).
const QUANTS: [&str; 6] = ["all", "some", "no", "one", "lone", "sum"];

/// The comparisons of level 7: sets with `in`, `=`, and `!=`, integers with
/// the others (LOGIC.md 16.3). `<=` and `=<` are the same, as in Alloy.
const COMPARISONS: [&str; 8] = ["=", "!=", "<", ">", "=<", "<=", ">=", "!in"];
const TEMPORAL_PREFIX: [&str; 6] = [
    "always",
    "eventually",
    "after",
    "before",
    "historically",
    "once",
];

impl<'f> Parser<'f> {
    /// Tokens with one name renamed: a module's parameter to its argument.
    pub fn rename(toks: &mut [(Tok, Pos)], from: &str, to: &str) {
        for (t, _) in toks {
            if matches!(t, Tok::Name(n) if n == from) {
                *t = Tok::Name(to.to_string());
            }
        }
    }

    pub fn new(file: &'f str, toks: Vec<(Tok, Pos)>) -> Parser<'f> {
        Parser {
            file,
            toks,
            at: 0,
            depth: 0,
            links: 0,
        }
    }

    fn nested<T>(&mut self, pos: Pos, f: impl FnOnce(&mut Self) -> P<T>) -> P<T> {
        if self.depth >= MAX_DEPTH {
            return Err(syntax(
                self.file,
                pos,
                format!("expression nesting exceeds the maximum depth of {MAX_DEPTH}"),
            ));
        }
        self.depth += 1;
        let res = f(self);
        self.depth -= 1;
        res
    }

    /// One more link of a left-nested chain under the expression being
    /// parsed; an error once the tree would be taller than `MAX_HEIGHT`.
    fn link(&mut self, pos: Pos) -> P<()> {
        self.links += 1;
        if self.depth + self.links > MAX_HEIGHT {
            return Err(syntax(
                self.file,
                pos,
                format!(
                    "expression is taller than the maximum height of {MAX_HEIGHT} \
                     (nesting plus chained operators)"
                ),
            ));
        }
        Ok(())
    }

    fn peek(&self) -> &Tok {
        &self.toks[self.at].0
    }

    fn peek_at(&self, k: usize) -> &Tok {
        &self.toks[(self.at + k).min(self.toks.len() - 1)].0
    }

    fn pos(&self) -> Pos {
        self.toks[self.at].1
    }

    fn next(&mut self) -> Tok {
        let t = self.toks[self.at].0.clone();
        if self.at + 1 < self.toks.len() {
            self.at += 1;
        }
        t
    }

    /// Whether the token before the current one can end an operand, so a
    /// `-` here is a difference (CompFilter.java's list at 59ba203).
    fn after_operand(&self) -> bool {
        let Some((before, _)) = self.at.checked_sub(1).and_then(|i| self.toks.get(i)) else {
            return false;
        };
        match before {
            Tok::Sym(s) => matches!(*s, ")" | "]" | "}"),
            Tok::Number(_) => true,
            Tok::Name(n) => {
                !is_keyword(n)
                    || matches!(
                        n.as_str(),
                        "disj" | "int" | "sum" | "iden" | "this" | "univ" | "Int" | "none"
                    )
            }
            _ => false,
        }
    }

    fn is_sym(&self, s: &str) -> bool {
        matches!(self.peek(), Tok::Sym(x) if *x == s)
    }

    fn is_word(&self, w: &str) -> bool {
        matches!(self.peek(), Tok::Name(x) if x == w)
    }

    fn eat_sym(&mut self, s: &str) -> bool {
        if self.is_sym(s) {
            self.next();
            true
        } else {
            false
        }
    }

    fn eat_word(&mut self, w: &str) -> bool {
        if self.is_word(w) {
            self.next();
            true
        } else {
            false
        }
    }

    fn found(&self) -> String {
        match self.peek() {
            Tok::Name(n) => format!("`{n}`"),
            Tok::Number(n) => format!("`{n}`"),
            Tok::Str(t) => format!("the string `{t:?}`"),
            Tok::Sym(s) => format!("`{s}`"),
            Tok::End => "the end of the file".to_string(),
        }
    }

    fn error<T>(&self, expected: &str) -> P<T> {
        Err(syntax(
            self.file,
            self.pos(),
            format!("expected {expected}, found {}", self.found()),
        ))
    }

    fn expect_sym(&mut self, s: &str) -> P<()> {
        if self.eat_sym(s) {
            Ok(())
        } else {
            self.error(&format!("`{s}`"))
        }
    }

    fn name(&mut self) -> P<(String, Pos)> {
        let pos = self.pos();
        match self.peek().clone() {
            Tok::Name(n) if !is_keyword(&n) => {
                self.next();
                // A qualified name: `this/A` reads as `A`, and `o/next` is
                // kept whole, for the reader to resolve.
                if self.is_sym("/") {
                    self.next();
                    let (rest, _) = self.name()?;
                    return Ok(if n == "this" {
                        (rest, pos)
                    } else {
                        (format!("{n}/{rest}"), pos)
                    });
                }
                Ok((n, pos))
            }
            _ => self.error("a name"),
        }
    }

    /// Fails unless every token was read.
    pub fn at_end(&self) -> P<()> {
        if matches!(self.peek(), Tok::End) {
            Ok(())
        } else {
            self.error("the end of the expression")
        }
    }

    /// The whole file.
    pub fn file(&mut self) -> P<FileT> {
        let mut f = FileT::default();
        let mut macros = Vec::new();
        loop {
            let pos = self.pos();
            match self.peek().clone() {
                Tok::End => {
                    expand_macros(&mut f, &macros, self.file)?;
                    f.macros = macros;
                    return Ok(f);
                }
                Tok::Name(w) => match w.as_str() {
                    "module" => {
                        self.next();
                        f.module_name = Some(self.name()?.0);
                        if self.eat_sym("[") {
                            while !self.eat_sym("]") {
                                if matches!(self.peek(), Tok::End) {
                                    return self.error("`]`");
                                }
                                match self.next() {
                                    Tok::Name(n) if n != "exactly" => f.module_params.push(n),
                                    _ => {}
                                }
                            }
                        }
                    }
                    "open" => {
                        self.next();
                        let name = self.name()?.0;
                        let mut args = Vec::new();
                        if self.eat_sym("[") {
                            while !self.eat_sym("]") {
                                if matches!(self.peek(), Tok::End) {
                                    return self.error("`]`");
                                }
                                match self.next() {
                                    Tok::Name(n) if n != "exactly" => {
                                        let at = self.toks[self.at - 1].1;
                                        // A module's signature, `msg/Node`.
                                        let mut n = n;
                                        while self.is_sym("/")
                                            && matches!(self.peek_at(1), Tok::Name(_))
                                        {
                                            self.next();
                                            if let Tok::Name(rest) = self.next() {
                                                n = format!("{n}/{rest}");
                                            }
                                        }
                                        args.push((n, at));
                                    }
                                    _ => {}
                                }
                            }
                        }
                        let alias = if self.eat_word("as") {
                            self.name()?.0
                        } else {
                            name.rsplit('/').next().unwrap_or(&name).to_string()
                        };
                        // Alloy opens util/integer in every module, so an open
                        // of it adds nothing (LOGIC.md 15.1).
                        if name == "util/integer" {
                        } else if name == "util/sequniv" && args.is_empty() {
                            // LOGIC.md 15.1: the sequence functions, which a
                            // model that uses `seq` has as `seq/...` anyway;
                            // `alias/f` from here on is `seq/f`.
                            for k in self.at..self.toks.len().saturating_sub(1) {
                                if matches!(&self.toks[k].0, Tok::Name(n) if *n == alias)
                                    && matches!(self.toks[k + 1].0, Tok::Sym("/"))
                                {
                                    self.toks[k].0 = Tok::Name("seq".to_string());
                                }
                            }
                        } else if name == "util/ordering" && args.len() == 1 {
                            f.orderings.push((alias, args.remove(0)));
                        } else if matches!(
                            name.as_str(),
                            "util/relation" | "util/boolean" | "util/ternary" | "util/natural"
                        ) || (matches!(
                            name.as_str(),
                            "util/graph" | "util/history" | "util/sequence" | "util/seqrel"
                        ) && args.len() == 1)
                            || (name == "util/time" && args.is_empty())
                        {
                            if name == "util/time" {
                                // LOGIC.md 15.1: its macros are expanded in
                                // the file that opens it.
                                let (text, _) = crate::read::module_text(&name)
                                    .expect("util/time is a module Elinvar has");
                                let toks = Lexer::tokens(&name, text)?;
                                macros.extend(Parser::new(&name, toks).file()?.macros);
                            }
                            // LOGIC.md 15.2: one sequence module, opened
                            // with one argument, as both declare `SeqIdx`
                            // and Elinvar keeps no copy of a module apart
                            // with its facts and ordering.
                            if matches!(name.as_str(), "util/sequence" | "util/seqrel")
                                && let Some((other, other_args, _)) =
                                    f.opens.iter().find(|(n, a, _)| {
                                        matches!(n.as_str(), "util/sequence" | "util/seqrel")
                                            && (*n != name || a[0] != args[0].0)
                                    })
                            {
                                f.unsupported.push((
                                    format!(
                                        "`open {name}[{}]` beside `open {other}[{}]`",
                                        args[0].0, other_args[0]
                                    ),
                                    pos,
                                ));
                                continue;
                            }
                            if name == "util/history" {
                                // W15: util/history[Tick] automatically orders `Tick`.
                                f.orderings.push((format!("{alias}_ord"), args[0].clone()));
                            }
                            f.opens
                                .push((name, args.into_iter().map(|(a, _)| a).collect(), alias));
                        } else if name.starts_with("util/") {
                            f.unsupported.push((format!("`open {name}`"), pos));
                        } else {
                            f.local_opens.push((
                                name,
                                args.into_iter().map(|(a, _)| a).collect(),
                                alias,
                                pos,
                            ));
                        }
                    }
                    "fact" => {
                        self.next();
                        let name = if let Tok::Str(t) = self.peek().clone() {
                            // Alloy.cup at 59ba203: `fact "name" { ... }`.
                            self.next();
                            Some(t)
                        } else if !self.is_sym("{") {
                            Some(self.name()?.0)
                        } else {
                            None
                        };
                        f.facts.push((name, self.block()?));
                    }
                    "assert" => {
                        self.next();
                        let (name, npos) = if let Tok::Str(t) = self.peek().clone() {
                            let npos = self.pos();
                            self.next();
                            (t, npos)
                        } else {
                            self.name()?
                        };
                        f.asserts.push((name, npos, self.block()?));
                    }
                    "pred" | "fun" => {
                        self.next();
                        let p = self.params(w == "fun")?;
                        if w == "fun" {
                            f.funs.push(p);
                        } else {
                            f.preds.push(p);
                        }
                    }
                    "run" | "check" => f.commands.push(self.command(None)?),
                    "let" => {
                        self.next();
                        macros.push(self.macro_decl()?);
                    }
                    "enum" => {
                        self.next();
                        let (name, npos) = self.name()?;
                        self.expect_sym("{")?;
                        let mut names = Vec::new();
                        loop {
                            names.push(self.name()?);
                            if !self.eat_sym(",") {
                                break;
                            }
                        }
                        self.expect_sym("}")?;
                        f.sigs.push(SigT {
                            names: vec![(name.clone(), npos)],
                            is_abstract: true,
                            mult: None,
                            var: false,
                            extends: None,
                            inside: None,
                            also_in: Vec::new(),
                            fields: Vec::new(),
                            fact: None,
                        });
                        for n in names {
                            f.sigs.push(SigT {
                                names: vec![n],
                                is_abstract: false,
                                mult: Some("one"),
                                var: false,
                                extends: Some((name.clone(), npos)),
                                inside: None,
                                also_in: Vec::new(),
                                fields: Vec::new(),
                                fact: None,
                            });
                        }
                        // CompModule.java (`addEnum`): every `enum` opens
                        // `util/ordering` on itself in declaration order (B27).
                        f.enum_orderings.push((name, npos));
                    }
                    // Alloy.cup at 59ba203 (`Vis`): `private` limits what a
                    // module that opens this one sees. A model is read as
                    // one module, so it changes nothing here (LOGIC.md 15.1).
                    "private"
                        if matches!(self.peek_at(1), Tok::Name(x)
                            if matches!(x.as_str(), "open" | "pred" | "fun" | "let")) =>
                    {
                        self.next();
                    }
                    "sig" | "abstract" | "one" | "lone" | "some" | "var" | "private" => {
                        f.sigs.push(self.sig()?);
                    }
                    _ => {
                        // A labelled command: `name: run ...`.
                        if matches!(self.peek_at(1), Tok::Sym(":"))
                            && matches!(self.peek_at(2), Tok::Name(x) if x == "run" || x == "check")
                        {
                            let (label, _) = self.name()?;
                            self.next();
                            f.commands.push(self.command(Some(label))?);
                        } else {
                            return self
                                .error("a paragraph: sig, fact, pred, fun, assert, run, or check");
                        }
                    }
                },
                _ => return self.error("a paragraph: sig, fact, pred, fun, assert, run, or check"),
            }
        }
    }

    fn sig(&mut self) -> P<SigT> {
        let mut s = SigT {
            names: Vec::new(),
            is_abstract: false,
            mult: None,
            var: false,
            extends: None,
            inside: None,
            also_in: Vec::new(),
            fields: Vec::new(),
            fact: None,
        };
        loop {
            if self.eat_word("abstract") {
                s.is_abstract = true;
            } else if self.eat_word("var") {
                s.var = true;
            } else if self.eat_word("private") {
            } else if let Some(m) = ["one", "lone", "some"]
                .into_iter()
                .find(|m| self.is_word(m))
            {
                self.next();
                s.mult = Some(m);
            } else {
                break;
            }
        }
        if !self.eat_word("sig") {
            return self.error("`sig`");
        }
        loop {
            s.names.push(self.name()?);
            if !self.eat_sym(",") {
                break;
            }
        }
        if self.eat_word("extends") {
            s.extends = Some(self.name()?);
        } else if self.eat_word("in") {
            s.inside = Some(self.name()?);
            // `sig C in A + B`: a subset of a union (LOGIC.md 15.1).
            while self.eat_sym("+") {
                s.also_in.push(self.name()?);
            }
        }
        self.expect_sym("{")?;
        while !self.eat_sym("}") {
            s.fields.push(self.decl(true)?);
            if !self.eat_sym(",") {
                self.expect_sym("}")?;
                break;
            }
        }
        if self.is_sym("{") {
            s.fact = Some(self.block()?);
        }
        Ok(s)
    }

    /// `[var] [disj] x, y: [m] e`
    fn decl(&mut self, field: bool) -> P<DeclT> {
        let var = field && self.eat_word("var");
        // A private field is read as any other (LOGIC.md 15.1).
        let _ = field && self.eat_word("private");
        let disj = self.eat_word("disj");
        let mut names = Vec::new();
        loop {
            names.push(self.name()?);
            if !self.eat_sym(",") {
                break;
            }
        }
        // A defined field, `g = e` (`Declb` in Alloy.cup at 59ba203): `=`
        // stands for its multiplicity.
        if field && self.is_sym("=") {
            let pos = self.pos();
            if disj || var {
                return Err(syntax(
                    self.file,
                    pos,
                    format!(
                        "a defined field cannot be {}",
                        if disj { "disjoint" } else { "`var`" }
                    ),
                ));
            }
            self.next();
            let expr = self.expr(0)?;
            return Ok(DeclT {
                disj,
                names,
                mult: Some("="),
                expr,
                var,
            });
        }
        self.expect_sym(":")?;
        if self.is_word("disj") {
            let pos = self.pos();
            return Err(Error::with_fix(
                "als.unsupported",
                "`disj` after the colon of a declaration",
                "write `disj` before the names, as in `all disj x, y: e`",
            )
            .at(Place::new(self.file, pos.line, pos.column)));
        }
        let mult = ["one", "lone", "some", "set", "seq"]
            .into_iter()
            .find(|m| self.is_word(m));
        if mult.is_some() {
            self.next();
        }
        let expr = self.expr(0)?;
        Ok(DeclT {
            disj,
            names,
            mult,
            expr,
            var,
        })
    }

    /// `let m[a, b] { F }`, `let m[a, b] = e`, `let m { F }`, or
    /// `let m = e` (`Macro` in Alloy.cup at 59ba203).
    fn macro_decl(&mut self) -> P<Macro> {
        let (name, pos) = self.name()?;
        let mut params = Vec::new();
        if self.eat_sym("[") || self.eat_sym("(") {
            while !(self.eat_sym("]") || self.eat_sym(")")) {
                params.push(self.name()?.0);
                if !self.eat_sym(",") {
                    if self.eat_sym("]") || self.eat_sym(")") {
                        break;
                    }
                    return self.error("`,` or `]`");
                }
            }
        }
        let body = if self.eat_sym("=") {
            self.expr(0)?
        } else {
            self.block()?
        };
        Ok(Macro {
            name,
            pos,
            params,
            body,
        })
    }

    fn params(&mut self, fun: bool) -> P<ParamsT> {
        let (mut name, mut pos) = self.name()?;
        // `pred A.p[...]`: a receiver of type A is the first parameter.
        let mut params = Vec::new();
        if self.eat_sym(".") {
            let receiver = Node {
                term: Term::Name(name),
                pos,
            };
            let (n, p) = self.name()?;
            params.push(DeclT {
                disj: false,
                names: vec![("this".to_string(), pos)],
                mult: None,
                expr: receiver,
                var: false,
            });
            name = n;
            pos = p;
        }
        if self.eat_sym("[") || self.eat_sym("(") {
            while !(self.eat_sym("]") || self.eat_sym(")")) {
                params.push(self.decl(false)?);
                if !self.eat_sym(",") {
                    if self.eat_sym("]") || self.eat_sym(")") {
                        break;
                    }
                    return self.error("`,` or `]`");
                }
            }
        }
        if fun {
            self.expect_sym(":")?;
            for m in ["one", "lone", "some", "set", "seq"] {
                if self.eat_word(m) {
                    break;
                }
            }
            self.expr(0)?;
        }
        let body = self.block()?;
        Ok(ParamsT {
            name,
            pos,
            params,
            body,
        })
    }

    fn command(&mut self, label: Option<String>) -> P<CommandT> {
        let pos = self.pos();
        let check = self.is_word("check");
        self.next();
        let mut label = label;
        let target = if self.is_sym("{") {
            Err(self.block()?)
        } else {
            let named = self.name()?;
            // `run name { ... }`: a named block.
            if self.is_sym("{") {
                label = Some(named.0);
                Err(self.block()?)
            } else {
                Ok(named)
            }
        };
        let mut scope = ScopeT {
            unbounded: None,
            growing: None,
            default: None,
            sets: Vec::new(),
            steps: None,
        };
        if self.eat_word("for") {
            let first_pos = self.pos();
            if let Tok::Number(n) = self.peek().clone() {
                // `for 3 A` and `for 1..5 steps` start with an item; `for 3`,
                // `for 3 but ...`, and `for 3 expect 1` with a default. A name
                // followed by `:` labels the next command.
                let is_by_induction = matches!(self.peek_at(1), Tok::Name(x) if x == "by")
                    && matches!(self.peek_at(2), Tok::Name(y) if y == "induction");
                let item = matches!(self.peek_at(1), Tok::Sym(".."))
                    || (!is_by_induction
                        && matches!(self.peek_at(1), Tok::Name(x) if !is_keyword(x))
                        && !matches!(self.peek_at(2), Tok::Sym(":")));
                if !item {
                    self.next();
                    scope.default = Some(n);
                    if self.eat_word("but") {
                        self.scope_items(&mut scope)?;
                    }
                } else {
                    self.scope_items(&mut scope)?;
                }
            } else if self.is_word("exactly") {
                self.scope_items(&mut scope)?;
            } else {
                return Err(syntax(
                    self.file,
                    first_pos,
                    "expected a scope after `for`".to_string(),
                ));
            }
        }
        // Optional `by induction [k] [using Q1, Q2]` and `expect N` in either order (N9, W16).
        let mut expect = None;
        let mut inductive = None;
        let mut using = Vec::new();
        loop {
            if expect.is_none() && self.eat_word("expect") {
                match self.next() {
                    Tok::Number(n) => expect = Some(n),
                    _ => return self.error("a number after `expect`"),
                }
                continue;
            }
            if check
                && inductive.is_none()
                && self.is_word("by")
                && matches!(self.peek_at(1), Tok::Name(w) if w == "induction")
            {
                self.next();
                self.next();
                let k = match self.peek().clone() {
                    Tok::Number(n) if n >= 1 => {
                        self.next();
                        n as usize
                    }
                    _ => 1,
                };
                inductive = Some(k);
                if self.eat_word("using") {
                    loop {
                        using.push(self.name()?);
                        if !self.eat_sym(",") {
                            break;
                        }
                    }
                }
                continue;
            }
            break;
        }
        Ok(CommandT {
            label,
            check,
            target,
            scope,
            expect,
            inductive,
            using,
            pos,
        })
    }

    fn scope_items(&mut self, scope: &mut ScopeT) -> P<()> {
        loop {
            let pos = self.pos();
            let exact = self.eat_word("exactly");
            let n = match self.next() {
                Tok::Number(n) => n,
                _ => {
                    return Err(syntax(
                        self.file,
                        pos,
                        "expected a number in a scope".to_string(),
                    ));
                }
            };
            let mut max = n;
            let mut stepped = false;
            if self.eat_sym("..") {
                match self.next() {
                    Tok::Number(m) => {
                        max = m;
                        // `for 1..9:2 A`: Alloy's increment, read and dropped
                        // with the growing scope it belongs to, which is
                        // reported.
                        if self.eat_sym(":") {
                            self.next();
                            stepped = true;
                        }
                    }
                    _ => {
                        // `1.. steps`: unbounded; this command alone is
                        // reported, when it runs.
                        self.at -= 1;
                        scope.unbounded = Some(pos);
                    }
                }
            }
            let (what, wpos) = self.name_or_keyword()?;
            if what == "steps" {
                scope.steps = Some(max);
            } else {
                if stepped || max != n {
                    scope.growing.get_or_insert((pos, what.clone()));
                }
                scope.sets.push((what, n, exact, wpos));
            }
            if !self.eat_sym(",") {
                return Ok(());
            }
        }
    }

    /// A name, a keyword such as `Int`, or a module's name as `m/Sig`.
    fn name_or_keyword(&mut self) -> P<(String, Pos)> {
        let pos = self.pos();
        match self.next() {
            Tok::Name(n) if self.is_sym("/") => {
                self.next();
                let (rest, _) = self.name_or_keyword()?;
                Ok((format!("{n}/{rest}"), pos))
            }
            Tok::Name(n) => Ok((n, pos)),
            _ => Err(syntax(self.file, pos, "expected a name".to_string())),
        }
    }

    /// `{ F G ... }`
    fn block(&mut self) -> P<Node> {
        let pos = self.pos();
        self.nested(pos, |p| {
            p.expect_sym("{")?;
            let mut items = Vec::new();
            while !p.eat_sym("}") {
                if matches!(p.peek(), Tok::End) {
                    return p.error("`}`");
                }
                // `{ F ; G H }` is `(F ; G) and H`, as Alloy 6.2.0 reads it
                // (`corpus/language/sequence.als`, `Block` and `Block2`).
                items.push(p.expr(0)?);
            }
            Ok(Node {
                term: Term::Block(items),
                pos,
            })
        })
    }

    /// Whether `name (, name)* :` comes next: declarations.
    fn decls_ahead(&self) -> bool {
        let mut k = 0;
        if matches!(self.peek_at(k), Tok::Name(x) if x == "disj") {
            k += 1;
        }
        loop {
            if !matches!(self.peek_at(k), Tok::Name(n) if !is_keyword(n)) {
                return false;
            }
            k += 1;
            match self.peek_at(k) {
                Tok::Sym(":") => return true,
                Tok::Sym(",") => k += 1,
                _ => return false,
            }
        }
    }

    /// The body of a quantifier or `let`: `| F` or a block.
    fn body(&mut self) -> P<Node> {
        if self.eat_sym("|") {
            // A `|` body stops at `;`: Alloy 6.2.0 reads `all x: e | F ; G`
            // as `(all x: e | F) ; G` (`corpus/language/sequence.als`).
            self.expr_no_seq(0)
        } else if self.is_sym("{") {
            self.block()
        } else {
            self.error("`|` or `{`")
        }
    }

    /// An expression or a formula, by Alloy's precedence, from loosest
    /// (`level` 0) to tightest, using iterative precedence climbing so nested
    /// expressions use minimal stack depth (B34).
    pub fn expr(&mut self, level: u8) -> P<Node> {
        let first = self.expr_no_seq(level)?;
        if level > 0 || !self.is_sym(";") {
            return Ok(first);
        }
        // Alloy.cup at 59ba203: `a ; b` is `a and after b`, the loosest of
        // all, and `a ; b ; c` is `a ; (b ; c)` (LOGIC.md 15.1).
        let at = self.pos();
        self.next();
        let later = self.nested(at, |p| p.expr(0))?;
        Ok(then_after(first, later, at))
    }

    /// An expression with no `;` at its top.
    fn expr_no_seq(&mut self, level: u8) -> P<Node> {
        // The links of this expression's chains end with it.
        let links = self.links;
        let out = self.expr_chained(level);
        self.links = links;
        out
    }

    fn expr_chained(&mut self, level: u8) -> P<Node> {
        let pos = self.pos();
        // Quantifiers and let reach as far right as they can.
        if level <= 1 {
            if let Some(q) = QUANTS.iter().find(|q| self.is_word(q)) {
                let save = self.at;
                self.next();
                if self.decls_ahead() {
                    return self.nested(pos, |p| {
                        let mut decls = vec![p.decl(false)?];
                        while p.eat_sym(",") {
                            decls.push(p.decl(false)?);
                        }
                        let body = p.body()?;
                        Ok(Node {
                            term: Term::Quant(q, decls, Box::new(body)),
                            pos,
                        })
                    });
                }
                self.at = save;
            }
            if self.eat_word("let") {
                return self.nested(pos, |p| {
                    let mut binds = Vec::new();
                    loop {
                        let (n, _) = p.name()?;
                        p.expect_sym("=")?;
                        binds.push((n, p.expr(2)?));
                        if !p.eat_sym(",") {
                            break;
                        }
                    }
                    let body = p.body()?;
                    Ok(Node {
                        term: Term::Let(binds, Box::new(body)),
                        pos,
                    })
                });
            }
        }

        // Prefix operators from loosest (6) to tightest (10), then postfix/unary/atom.
        let mut a = if level <= 6 && (self.eat_sym("!") || self.eat_word("not")) {
            let inner = self.nested(pos, Self::prefix_operand)?;
            Node {
                term: Term::Prefix("!", Box::new(inner)),
                pos,
            }
        } else if level <= 6
            && let Some(t) = TEMPORAL_PREFIX.iter().find(|t| self.is_word(t))
        {
            self.next();
            let inner = self.nested(pos, Self::prefix_operand)?;
            Node {
                term: Term::Prefix(t, Box::new(inner)),
                pos,
            }
        } else if level <= 8
            && let Some(m) = ["no", "some", "one", "lone"]
                .into_iter()
                .find(|m| self.is_word(m))
        {
            self.next();
            let inner = self.nested(pos, |p| p.expr(9))?;
            Node {
                term: Term::Prefix(m, Box::new(inner)),
                pos,
            }
        } else if level <= 10 && self.eat_sym("#") {
            let inner = self.nested(pos, |p| p.expr(10))?;
            Node {
                term: Term::Prefix("#", Box::new(inner)),
                pos,
            }
        } else if level <= 10
            && self.is_word("int")
            && !matches!(self.peek_at(1), Tok::Sym("[" | "/"))
        {
            // `int e`, the cast without brackets (LOGIC.md 15.1).
            self.next();
            let inner = self.nested(pos, |p| p.expr(10))?;
            Node {
                term: Term::Prefix("int", Box::new(inner)),
                pos,
            }
        } else {
            self.postfix()?
        };

        // Iterative infix precedence climbing (levels 1..=15).
        let mut had_cmp = false;
        loop {
            self.link(pos)?;
            // Level 15: `:>`
            if level <= 15 && self.eat_sym(":>") {
                let b = self.operand(16)?;
                a = Node {
                    term: Term::Infix(":>", Box::new(a), Box::new(b)),
                    pos,
                };
                continue;
            }
            // Level 14: `<:`
            if level <= 14 && self.eat_sym("<:") {
                let b = self.operand(15)?;
                a = Node {
                    term: Term::Infix("<:", Box::new(a), Box::new(b)),
                    pos,
                };
                continue;
            }
            // Level 13: arrow `[m] -> [n]`
            if level <= 13
                && let Some(op) = self.eat_arrow()
            {
                let b = self.expr(14)?;
                a = Node {
                    term: Term::Infix(op, Box::new(a), Box::new(b)),
                    pos,
                };
                continue;
            }
            // Level 12: `&`
            if level <= 12 && self.eat_sym("&") {
                let b = self.operand(13)?;
                a = Node {
                    term: Term::Infix("&", Box::new(a), Box::new(b)),
                    pos,
                };
                continue;
            }
            // Level 11: `++`
            if level <= 11 && self.eat_sym("++") {
                let b = self.operand(12)?;
                a = Node {
                    term: Term::Infix("++", Box::new(a), Box::new(b)),
                    pos,
                };
                continue;
            }
            // Level 8: the shifts, looser than `+` and `-` and tighter than
            // the comparisons, left to right (`ShiftExprB` in Alloy.cup).
            if level <= 8
                && let Some(op) = ["<<", ">>>", ">>"].into_iter().find(|s| self.eat_sym(s))
            {
                let b = self.operand(9)?;
                a = Node {
                    term: Term::Infix(op, Box::new(a), Box::new(b)),
                    pos,
                };
                continue;
            }
            // Level 9: `+`, `-`
            if level <= 9
                && let Some(op) = if self.eat_sym("+") {
                    Some("+")
                } else if self.eat_sym("-") {
                    Some("-")
                } else {
                    None
                }
            {
                let b = self.operand(10)?;
                a = Node {
                    term: Term::Infix(op, Box::new(a), Box::new(b)),
                    pos,
                };
                continue;
            }
            // Level 7: comparison (non-associative)
            if level <= 7 && !had_cmp {
                let negated = (self.is_word("not") || self.is_sym("!"))
                    && match self.peek_at(1) {
                        Tok::Name(x) => x == "in",
                        Tok::Sym(s) => COMPARISONS[..7].contains(s),
                        _ => false,
                    };
                let save = self.at;
                if negated {
                    self.next();
                }
                let cmp_op = if let Some(&s) = COMPARISONS.iter().find(|s| self.is_sym(s)) {
                    self.next();
                    Some(if s == "<=" { "=<" } else { s })
                } else if self.eat_word("in") {
                    Some("in")
                } else {
                    self.at = save;
                    None
                };
                if let Some(op) = cmp_op {
                    let b = self.operand(8)?;
                    let cmp = Node {
                        term: Term::Infix(op, Box::new(a), Box::new(b)),
                        pos,
                    };
                    a = if negated {
                        Node {
                            term: Term::Prefix("!", Box::new(cmp)),
                            pos,
                        }
                    } else {
                        cmp
                    };
                    had_cmp = true;
                    continue;
                }
            }
            // Level 5: binary temporal
            if level <= 5
                && let Some(op) = ["until", "releases", "since", "triggered"]
                    .into_iter()
                    .find(|t| self.eat_word(t))
            {
                let b = self.operand(6)?;
                a = Node {
                    term: Term::Infix(op, Box::new(a), Box::new(b)),
                    pos,
                };
                had_cmp = false;
                continue;
            }
            // Level 4: flat `&&` / `and` chain (B34)
            if level <= 4 && (self.eat_sym("&&") || self.eat_word("and")) {
                let mut items = vec![a, self.operand(5)?];
                while self.eat_sym("&&") || self.eat_word("and") {
                    items.push(self.operand(5)?);
                }
                a = Node {
                    term: Term::Chain("&&", items),
                    pos,
                };
                had_cmp = false;
                continue;
            }
            // Level 3: `=>` / `implies` (right-to-left, with optional `else`)
            if level <= 3 && (self.eat_sym("=>") || self.eat_word("implies")) {
                a = self.nested(pos, |p| {
                    let b = p.operand(3)?;
                    if p.eat_word("else") {
                        let c = p.operand(3)?;
                        return Ok(Node {
                            term: Term::IfElse(Box::new(a), Box::new(b), Box::new(c)),
                            pos,
                        });
                    }
                    Ok(Node {
                        term: Term::Infix("=>", Box::new(a), Box::new(b)),
                        pos,
                    })
                })?;
                had_cmp = false;
                continue;
            }
            // Level 2: `<=>` / `iff`
            if level <= 2 && (self.eat_sym("<=>") || self.eat_word("iff")) {
                let b = self.operand(3)?;
                a = Node {
                    term: Term::Infix("<=>", Box::new(a), Box::new(b)),
                    pos,
                };
                had_cmp = false;
                continue;
            }
            // Level 0/1: flat `||` / `or` chain (B34)
            if level <= 1 && (self.eat_sym("||") || self.eat_word("or")) {
                let mut items = vec![a, self.operand(2)?];
                while self.eat_sym("||") || self.eat_word("or") {
                    items.push(self.operand(2)?);
                }
                a = Node {
                    term: Term::Chain("||", items),
                    pos,
                };
                had_cmp = false;
                continue;
            }
            break;
        }
        Ok(a)
    }

    /// Consumes `[one|lone|some|set] -> [one|lone|some|set]` if present.
    fn eat_arrow(&mut self) -> Option<&'static str> {
        let save = self.at;
        let left = ["one", "lone", "some", "set"]
            .into_iter()
            .find(|m| self.is_word(m));
        if left.is_some() {
            self.next();
        }
        if !self.eat_sym("->") {
            self.at = save;
            return None;
        }
        let right = ["one", "lone", "some", "set"]
            .into_iter()
            .find(|m| self.is_word(m));
        if right.is_some() {
            self.next();
        }
        let side = |m: Option<&'static str>| -> &'static str {
            match m {
                None | Some("set") => "",
                Some(x) => x,
            }
        };
        let text = format!("{}->{}", side(left), side(right));
        Some(
            ARROWS
                .iter()
                .copied()
                .find(|a| *a == text)
                .expect("every pair of multiplicities has an arrow"),
        )
    }

    /// The operand of `!` or a temporal prefix: a quantifier or `let`
    /// there reaches as far right as it can, as in `always all x: A | F`.
    fn prefix_operand(&mut self) -> P<Node> {
        self.operand(6)
    }

    /// An operand parsed at `level`, unless a quantifier or `let` starts
    /// it: that reaches as far right as it can, as in `F or some x: A | G`.
    fn operand(&mut self, level: u8) -> P<Node> {
        let save = self.at;
        if self.is_word("let") {
            return self.expr(0);
        }
        if QUANTS.iter().any(|q| self.is_word(q)) {
            self.next();
            let decls = self.decls_ahead();
            self.at = save;
            if decls {
                return self.expr(0);
            }
        }
        self.expr(level)
    }

    /// Joins, boxes, primes, and the unary operators.
    fn postfix(&mut self) -> P<Node> {
        let pos = self.pos();
        let mut a = self.unary()?;
        loop {
            self.link(pos)?;
            if self.eat_sym(".") {
                let b = self.unary()?;
                a = Node {
                    term: Term::Infix(".", Box::new(a), Box::new(b)),
                    pos,
                };
            } else if self.eat_sym("[") {
                let args = self.nested(pos, |p| {
                    let mut args = Vec::new();
                    if !p.eat_sym("]") {
                        loop {
                            args.push(p.expr(0)?);
                            if p.eat_sym("]") {
                                break;
                            }
                            p.expect_sym(",")?;
                        }
                    }
                    Ok(args)
                })?;
                a = Node {
                    term: Term::Box(Box::new(a), args),
                    pos,
                };
            } else if self.eat_sym("'") {
                a = Node {
                    term: Term::Prime(Box::new(a)),
                    pos,
                };
            } else {
                return Ok(a);
            }
        }
    }

    fn unary(&mut self) -> P<Node> {
        let pos = self.pos();
        for op in ["~", "^", "*"] {
            if self.eat_sym(op) {
                let a = self.nested(pos, Self::unary)?;
                let a = self.primes(a)?;
                return Ok(Node {
                    term: Term::Prefix(op, Box::new(a)),
                    pos,
                });
            }
        }
        let a = self.atom()?;
        self.primes(a)
    }

    fn primes(&mut self, mut a: Node) -> P<Node> {
        while self.is_sym("'") {
            let pos = a.pos;
            self.next();
            self.link(pos)?;
            a = Node {
                term: Term::Prime(Box::new(a)),
                pos,
            };
        }
        Ok(a)
    }

    fn atom(&mut self) -> P<Node> {
        let pos = self.pos();
        let term = match self.peek().clone() {
            Tok::Sym("(") => {
                self.next();
                return self.nested(pos, |p| {
                    let e = p.expr(0)?;
                    p.expect_sym(")")?;
                    Ok(e)
                });
            }
            Tok::Sym("{") => {
                self.next();
                if self.decls_ahead() {
                    return self.nested(pos, |p| {
                        let mut decls = vec![p.decl(false)?];
                        while p.eat_sym(",") {
                            decls.push(p.decl(false)?);
                        }
                        let body = p.body()?;
                        p.expect_sym("}")?;
                        Ok(Node {
                            term: Term::Comprehension(decls, Box::new(body)),
                            pos,
                        })
                    });
                } else {
                    self.at -= 1;
                    return self.block();
                }
            }
            Tok::Sym("@") => {
                // `@f`: the field itself, not `this.f`, in a signature fact.
                self.next();
                let (n, _) = self.name()?;
                Term::Name(format!("@{n}"))
            }
            Tok::Number(n) => {
                self.next();
                Term::Number(n as i64)
            }
            // `-k` as one number, as Alloy reads it (CompFilter.java at
            // 59ba203): where `-` cannot be a difference, since what comes
            // before it cannot end an operand.
            Tok::Sym("-") if matches!(self.peek_at(1), Tok::Number(_)) && !self.after_operand() => {
                self.next();
                let Tok::Number(n) = self.next() else {
                    unreachable!("a number was seen next")
                };
                Term::Number(-(n as i64))
            }
            Tok::Name(n) => match n.as_str() {
                "none" => {
                    self.next();
                    Term::None
                }
                "univ" => {
                    self.next();
                    Term::Univ
                }
                "iden" => {
                    self.next();
                    Term::Iden
                }
                // Alloy.cup at 59ba203 (`BracketExprB`) and
                // TranslateAlloyToKodkod.java (`visit(ExprList)`):
                // `disj[a, b, c]` is `no (a & b) and no ((a + b) & c)`.
                // `disjoint` is a name like any other in Alloy 6.2.0.
                "disj" if matches!(self.peek_at(1), Tok::Sym("[")) => {
                    self.next();
                    self.next();
                    let mut args = Vec::new();
                    while !self.eat_sym("]") {
                        args.push(self.expr(0)?);
                        if !self.eat_sym(",") {
                            self.expect_sym("]")?;
                            break;
                        }
                    }
                    if args.len() < 2 {
                        return Err(Error::with_fix(
                            "als.arguments",
                            format!(
                                "`disj` given {} argument(s); it needs at least 2",
                                args.len()
                            ),
                            "give `disj[...]` two or more expressions of one arity",
                        )
                        .at(Place::new(self.file, pos.line, pos.column)));
                    }
                    let node = |term| Node { term, pos };
                    let mut args = args.into_iter();
                    let mut seen = args.next().expect("two or more arguments");
                    let mut parts = Vec::new();
                    for b in args {
                        let meet = node(Term::Infix(
                            "&",
                            Box::new(seen.clone()),
                            Box::new(b.clone()),
                        ));
                        parts.push(node(Term::Prefix("no", Box::new(meet))));
                        seen = node(Term::Infix("+", Box::new(seen), Box::new(b)));
                    }
                    Term::Chain("&&", parts)
                }
                // `this/next`: the model's own declaration of the name.
                "this" if matches!(self.peek_at(1), Tok::Sym("/")) => Term::Name(self.name()?.0),
                "this" => {
                    self.next();
                    Term::Name("this".to_string())
                }
                _ => Term::Name(self.name()?.0),
            },
            Tok::Str(t) => {
                self.next();
                Term::Str(t)
            }
            _ => return self.error("an expression or a formula"),
        };
        Ok(Node { term, pos })
    }
}

/// A macro: `let name[params] { body }` at the top of a file.
#[derive(Clone, Debug)]
pub struct Macro {
    name: String,
    pos: Pos,
    params: Vec<String>,
    body: Node,
}

/// How deep macros may call macros before the expansion is taken for one
/// that calls itself.
const MAX_MACRO_DEPTH: usize = 32;

/// Replaces every call of a macro by its body (LOGIC.md 15.1). A call
/// `m[a, b]`, `a.m[b]`, `a.m`, or `m` becomes `let $0 = a, $1 = b, p = $0,
/// q = $1 | body`: the arguments are read where the call is, so the body's
/// own variables cannot capture theirs, and a name bound around the call
/// hides a macro of that name.
fn expand_macros(f: &mut FileT, macros: &[Macro], file: &str) -> P<()> {
    if macros.is_empty() {
        return Ok(());
    }
    let mut seen: Vec<&str> = Vec::new();
    for m in macros {
        if seen.contains(&m.name.as_str()) {
            return Err(crate::read::als_error(
                "als.duplicate",
                format!("`{}` is declared twice", m.name),
                Place::new(file, m.pos.line, m.pos.column),
            ));
        }
        seen.push(&m.name);
    }
    let mut x = Expander {
        macros,
        file,
        bound: Vec::new(),
        depth: 0,
        fresh: 0,
    };
    for s in &mut f.sigs {
        for d in &mut s.fields {
            x.node(&mut d.expr)?;
        }
        if let Some(fact) = &mut s.fact {
            x.node(fact)?;
        }
    }
    for (_, n) in &mut f.facts {
        x.node(n)?;
    }
    for p in f.preds.iter_mut().chain(f.funs.iter_mut()) {
        let names: Vec<String> = p
            .params
            .iter()
            .flat_map(|d| d.names.iter().map(|(n, _)| n.clone()))
            .collect();
        for d in &mut p.params {
            x.node(&mut d.expr)?;
        }
        let mark = x.bound.len();
        x.bound.extend(names);
        x.node(&mut p.body)?;
        x.bound.truncate(mark);
    }
    for (_, _, n) in &mut f.asserts {
        x.node(n)?;
    }
    for c in &mut f.commands {
        if let Err(n) = &mut c.target {
            x.node(n)?;
        }
    }
    Ok(())
}

struct Expander<'m> {
    macros: &'m [Macro],
    file: &'m str,
    /// Names bound around the node being expanded.
    bound: Vec<String>,
    depth: usize,
    fresh: usize,
}

impl<'m> Expander<'m> {
    fn find(&self, name: &str) -> Option<&'m Macro> {
        if self.bound.iter().any(|b| b == name) {
            return None;
        }
        self.macros.iter().find(|m| m.name == name)
    }

    fn node(&mut self, n: &mut Node) -> P<()> {
        // The call this node makes, if any: the macro and its arguments.
        let call = match &mut n.term {
            Term::Name(m) => self
                .find(m)
                .filter(|d| d.params.is_empty())
                .map(|_| (m.clone(), Vec::new())),
            Term::Infix(".", a, b) => match &b.term {
                Term::Name(m) if self.find(m).is_some_and(|d| d.params.len() == 1) => {
                    Some((m.clone(), vec![(**a).clone()]))
                }
                _ => None,
            },
            Term::Box(callee, args) => match &callee.term {
                Term::Name(m) if self.find(m).is_some() => Some((m.clone(), args.clone())),
                Term::Infix(".", a, b) => match &b.term {
                    Term::Name(m) if self.find(m).is_some() => {
                        let mut all = vec![(**a).clone()];
                        all.extend(args.iter().cloned());
                        Some((m.clone(), all))
                    }
                    _ => None,
                },
                _ => None,
            },
            _ => None,
        };
        if let Some((name, args)) = call {
            return self.call(n, &name, args);
        }
        let mark = self.bound.len();
        match &mut n.term {
            Term::Name(_)
            | Term::Number(_)
            | Term::Str(_)
            | Term::None
            | Term::Univ
            | Term::Iden => {}
            Term::Prefix(_, a) | Term::Prime(a) => self.node(a)?,
            Term::Infix(_, a, b) => {
                self.node(a)?;
                self.node(b)?;
            }
            Term::Chain(_, items) | Term::Block(items) => {
                for i in items {
                    self.node(i)?;
                }
            }
            Term::IfElse(a, b, c) => {
                self.node(a)?;
                self.node(b)?;
                self.node(c)?;
            }
            Term::Box(a, args) => {
                self.node(a)?;
                for i in args {
                    self.node(i)?;
                }
            }
            Term::Quant(_, decls, body) | Term::Comprehension(decls, body) => {
                for d in decls.iter_mut() {
                    self.node(&mut d.expr)?;
                    self.bound.extend(d.names.iter().map(|(n, _)| n.clone()));
                }
                self.node(body)?;
            }
            Term::Let(binds, body) => {
                for (name, e) in binds.iter_mut() {
                    self.node(e)?;
                    self.bound.push(name.clone());
                }
                self.node(body)?;
            }
        }
        self.bound.truncate(mark);
        Ok(())
    }

    fn call(&mut self, n: &mut Node, name: &str, mut args: Vec<Node>) -> P<()> {
        let m = self.find(name).expect("the call names a macro");
        let place = Place::new(self.file, n.pos.line, n.pos.column);
        if args.len() != m.params.len() {
            return Err(crate::read::als_error(
                "als.arguments",
                format!(
                    "`{name}` takes {} argument(s), and is given {}",
                    m.params.len(),
                    args.len()
                ),
                place,
            ));
        }
        if self.depth >= MAX_MACRO_DEPTH {
            return Err(crate::read::als_error(
                "als.unsupported",
                format!("the macro `{name}` calls itself, directly or through others"),
                place,
            ));
        }
        for a in &mut args {
            self.node(a)?;
        }
        let (params, mut body) = (m.params.clone(), m.body.clone());
        // The body sees the parameters and the file's declarations, not the
        // names bound where it is called.
        let outer = std::mem::take(&mut self.bound);
        self.bound.extend(params.iter().cloned());
        self.depth += 1;
        let out = self.node(&mut body);
        self.depth -= 1;
        self.bound = outer;
        out?;
        // LOGIC.md 15.1: a name passed to a macro stands for itself, so a
        // predicate or function passed by name can be applied in the body
        // (util/time's `then`). It is put in place of its parameter where
        // the body binds no name like it; any other argument is bound to a
        // fresh name, so the body's own names cannot capture it.
        let mut direct: Vec<(String, Node)> = Vec::new();
        let mut binds = Vec::new();
        let mut fresh = Vec::new();
        for (p, a) in params.iter().zip(args) {
            if let Term::Name(arg) = &a.term
                && !binds_name(&body, arg)
            {
                direct.push((p.clone(), a));
                continue;
            }
            let v = format!("$macro{}", self.fresh);
            self.fresh += 1;
            fresh.push((p.clone(), v.clone()));
            binds.push((v, a));
        }
        substitute(&mut body, &direct);
        for (p, v) in fresh {
            binds.push((
                p,
                Node {
                    term: Term::Name(v),
                    pos: n.pos,
                },
            ));
        }
        n.term = if binds.is_empty() {
            body.term
        } else {
            Term::Let(binds, Box::new(body))
        };
        Ok(())
    }
}

/// Whether `n` binds `name` anywhere: a quantifier's, a comprehension's,
/// or a `let`'s.
fn binds_name(n: &Node, name: &str) -> bool {
    match &n.term {
        Term::Name(_) | Term::Number(_) | Term::Str(_) | Term::None | Term::Univ | Term::Iden => {
            false
        }
        Term::Prefix(_, a) | Term::Prime(a) => binds_name(a, name),
        Term::Infix(_, a, b) => binds_name(a, name) || binds_name(b, name),
        Term::Chain(_, items) | Term::Block(items) => items.iter().any(|i| binds_name(i, name)),
        Term::IfElse(a, b, c) => [a, b, c].iter().any(|x| binds_name(x, name)),
        Term::Box(a, args) => binds_name(a, name) || args.iter().any(|i| binds_name(i, name)),
        Term::Quant(_, decls, body) | Term::Comprehension(decls, body) => {
            decls
                .iter()
                .any(|d| d.names.iter().any(|(x, _)| x == name) || binds_name(&d.expr, name))
                || binds_name(body, name)
        }
        Term::Let(binds, body) => {
            binds.iter().any(|(x, e)| x == name || binds_name(e, name)) || binds_name(body, name)
        }
    }
}

/// Puts each argument in place of its parameter in `n`, at once, except
/// where a binding of the body hides the parameter.
fn substitute(n: &mut Node, by: &[(String, Node)]) {
    if by.is_empty() {
        return;
    }
    if let Term::Name(x) = &n.term {
        if let Some((_, a)) = by.iter().find(|(p, _)| p == x) {
            n.term = a.term.clone();
        }
        return;
    }
    let hiding = |names: &mut dyn Iterator<Item = &String>| -> Vec<(String, Node)> {
        let names: Vec<&String> = names.collect();
        by.iter()
            .filter(|(p, _)| !names.contains(&p))
            .cloned()
            .collect()
    };
    match &mut n.term {
        Term::Name(_) | Term::Number(_) | Term::Str(_) | Term::None | Term::Univ | Term::Iden => {}
        Term::Prefix(_, a) | Term::Prime(a) => substitute(a, by),
        Term::Infix(_, a, b) => {
            substitute(a, by);
            substitute(b, by);
        }
        Term::Chain(_, items) | Term::Block(items) => {
            for i in items {
                substitute(i, by);
            }
        }
        Term::IfElse(a, b, c) => {
            substitute(a, by);
            substitute(b, by);
            substitute(c, by);
        }
        Term::Box(a, args) => {
            substitute(a, by);
            for i in args {
                substitute(i, by);
            }
        }
        Term::Quant(_, decls, body) | Term::Comprehension(decls, body) => {
            // A declaration sees the names declared before it.
            let mut seen: Vec<String> = Vec::new();
            for d in decls.iter_mut() {
                substitute(&mut d.expr, &hiding(&mut seen.iter()));
                seen.extend(d.names.iter().map(|(x, _)| x.clone()));
            }
            substitute(body, &hiding(&mut seen.iter()));
        }
        Term::Let(binds, body) => {
            let mut seen: Vec<String> = Vec::new();
            for (x, e) in binds.iter_mut() {
                substitute(e, &hiding(&mut seen.iter()));
                seen.push(x.clone());
            }
            substitute(body, &hiding(&mut seen.iter()));
        }
    }
}

/// `a and after b`, which `a ; b` means.
fn then_after(first: Node, later: Node, pos: Pos) -> Node {
    let after = Node {
        term: Term::Prefix("after", Box::new(later)),
        pos,
    };
    Node {
        term: Term::Infix("&&", Box::new(first), Box::new(after)),
        pos,
    }
}

fn is_keyword(n: &str) -> bool {
    matches!(
        n,
        "all"
            | "some"
            | "no"
            | "one"
            | "lone"
            | "sum"
            | "set"
            | "sig"
            | "abstract"
            | "extends"
            | "in"
            | "and"
            | "or"
            | "not"
            | "implies"
            | "iff"
            | "else"
            | "let"
            | "fact"
            | "pred"
            | "fun"
            | "assert"
            | "run"
            | "check"
            | "for"
            | "but"
            | "exactly"
            | "expect"
            | "none"
            | "univ"
            | "iden"
            | "disj"
            | "var"
            | "always"
            | "eventually"
            | "after"
            | "before"
            | "historically"
            | "once"
            | "until"
            | "releases"
            | "since"
            | "triggered"
            | "module"
            | "open"
            | "enum"
    )
}
