//! Imports SQL DDL (`CREATE TABLE`, `CREATE UNIQUE INDEX`, and with
//! `--temporal`, `CREATE TRIGGER` statements) into an Alloy 6 model in
//! Elinvar's subset (REQUIREMENTS.md section 8).

use elinvar::logic::{Error, Place};
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;

/// One SQL statement, constraint, or clause that the importer did not carry
/// into the generated model.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct SqlSkipped {
    /// Where the skipped SQL started in the input file.
    pub place: Place,
    /// Single-line snippet of the original SQL that was not read.
    pub sql: String,
    /// Why it was not read.
    pub reason: String,
}

/// Options controlling SQL DDL import.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct SqlImportOptions {
    /// Emit stateful `var` tables, insert/update/delete steps, and triggers.
    pub temporal: bool,
    /// When non-empty, import only these tables and the tables they
    /// transitively reference via foreign keys.
    pub tables: Vec<String>,
    /// When true, omit columns not referenced by any key, unique constraint
    /// or index, CHECK constraint, or trigger.
    pub only_ruled: bool,
}

impl SqlImportOptions {
    /// Default static import options.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Enable or disable stateful temporal import.
    #[must_use]
    pub fn temporal(mut self, yes: bool) -> Self {
        self.temporal = yes;
        self
    }

    /// Restrict import to these tables and their transitive foreign-key targets.
    #[must_use]
    pub fn tables(mut self, tables: Vec<String>) -> Self {
        self.tables = tables;
        self
    }

    /// Omit columns not mentioned in any key, constraint, index, or trigger.
    #[must_use]
    pub fn only_ruled(mut self, yes: bool) -> Self {
        self.only_ruled = yes;
        self
    }
}

/// Result of importing SQL DDL into an Alloy 6 model.
#[derive(Clone, Debug)]
#[non_exhaustive]
#[must_use]
pub struct SqlImport {
    /// Generated Alloy 6 model text.
    pub model: String,
    /// Table names imported, in declaration order.
    pub tables: Vec<String>,
    /// Statements or constraints that were not carried into the model.
    pub skipped: Vec<SqlSkipped>,
}

impl std::fmt::Display for SqlImport {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.model)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Tok {
    Word(String),
    Str(String),
    Num(i64),
    Sym(String),
}

#[derive(Clone, Debug)]
struct Spanned {
    tok: Tok,
    line: u32,
    col: u32,
    start: usize,
    end: usize,
}

fn lex(file: &str, src: &str) -> Result<Vec<Spanned>, Error> {
    let bytes = src.as_bytes();
    let mut i = 0;
    let mut line = 1u32;
    let mut col = 1u32;
    let mut out = Vec::new();
    while i < bytes.len() {
        let b = bytes[i];
        if b == b'\n' {
            i += 1;
            line += 1;
            col = 1;
            continue;
        }
        if b.is_ascii_whitespace() {
            i += 1;
            col += 1;
            continue;
        }
        if b == b'-' && bytes.get(i + 1) == Some(&b'-') {
            while i < bytes.len() && bytes[i] != b'\n' {
                i += 1;
                col += 1;
            }
            continue;
        }
        if b == b'/' && bytes.get(i + 1) == Some(&b'*') {
            i += 2;
            col += 2;
            while i + 1 < bytes.len() && !(bytes[i] == b'*' && bytes[i + 1] == b'/') {
                if bytes[i] == b'\n' {
                    line += 1;
                    col = 1;
                } else {
                    col += 1;
                }
                i += 1;
            }
            i = (i + 2).min(bytes.len());
            col += 2;
            continue;
        }
        let (sl, sc, start) = (line, col, i);
        if b == b'\'' {
            i += 1;
            col += 1;
            let mut s = String::new();
            let mut closed = false;
            while i < bytes.len() {
                if bytes[i] == b'\'' {
                    if bytes.get(i + 1) == Some(&b'\'') {
                        s.push('\'');
                        i += 2;
                        col += 2;
                        continue;
                    }
                    i += 1;
                    col += 1;
                    closed = true;
                    break;
                }
                if bytes[i] == b'\n' {
                    line += 1;
                    col = 1;
                } else {
                    col += 1;
                }
                s.push(bytes[i] as char);
                i += 1;
            }
            if !closed {
                return Err(Error::with_fix(
                    "als.syntax",
                    "unterminated SQL string literal",
                    "close the single-quoted string literal",
                )
                .at(Place::new(file, sl, sc)));
            }
            out.push(Spanned {
                tok: Tok::Str(s),
                line: sl,
                col: sc,
                start,
                end: i,
            });
            continue;
        }
        if b == b'"' || b == b'`' || b == b'[' {
            let close = if b == b'[' { b']' } else { b };
            i += 1;
            col += 1;
            let mut s = String::new();
            while i < bytes.len() && bytes[i] != close {
                s.push(bytes[i] as char);
                i += 1;
                col += 1;
            }
            if i >= bytes.len() {
                return Err(Error::with_fix(
                    "als.syntax",
                    "unterminated quoted SQL identifier",
                    "close the quoted identifier",
                )
                .at(Place::new(file, sl, sc)));
            }
            i += 1;
            col += 1;
            out.push(Spanned {
                tok: Tok::Word(s),
                line: sl,
                col: sc,
                start,
                end: i,
            });
            continue;
        }
        if b.is_ascii_digit() || (b == b'-' && bytes.get(i + 1).is_some_and(u8::is_ascii_digit)) {
            if b == b'-' {
                i += 1;
                col += 1;
            }
            while i < bytes.len() && bytes[i].is_ascii_digit() {
                i += 1;
                col += 1;
            }
            let text = &src[start..i];
            let n: i64 = text.parse().map_err(|_| {
                Error::with_fix(
                    "als.syntax",
                    format!("invalid integer literal `{text}` in SQL"),
                    "use a signed 64-bit integer in SQL CHECK expressions",
                )
                .at(Place::new(file, sl, sc))
            })?;
            out.push(Spanned {
                tok: Tok::Num(n),
                line: sl,
                col: sc,
                start,
                end: i,
            });
            continue;
        }
        if b.is_ascii_alphabetic() || b == b'_' {
            while i < bytes.len() && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
                i += 1;
                col += 1;
            }
            out.push(Spanned {
                tok: Tok::Word(src[start..i].to_string()),
                line: sl,
                col: sc,
                start,
                end: i,
            });
            continue;
        }
        let two = src.get(i..i + 2);
        if let Some(op) = two.filter(|s| matches!(*s, "<=" | ">=" | "<>" | "!=" | "||")) {
            i += 2;
            col += 2;
            out.push(Spanned {
                tok: Tok::Sym(op.to_string()),
                line: sl,
                col: sc,
                start,
                end: i,
            });
            continue;
        }
        i += 1;
        col += 1;
        out.push(Spanned {
            tok: Tok::Sym((b as char).to_string()),
            line: sl,
            col: sc,
            start,
            end: i,
        });
    }
    Ok(out)
}

fn compact_sql(raw: &str) -> String {
    let mut out = String::new();
    let mut prev_ws = false;
    for ch in raw.trim().chars() {
        if ch.is_whitespace() {
            if !prev_ws {
                out.push(' ');
                prev_ws = true;
            }
        } else {
            out.push(ch);
            prev_ws = false;
        }
    }
    if out.len() > 160 {
        let mut end = 157;
        while !out.is_char_boundary(end) {
            end -= 1;
        }
        out.truncate(end);
        out.push_str("...");
    }
    out
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum FkDeleteAction {
    Restrict,
    Cascade,
    SetNull,
}

#[derive(Clone, Debug)]
enum BaseColKind {
    Int,
    Timestamp,
    Bool,
    Domain,
}

#[derive(Clone, Debug)]
struct ParsedCol {
    name: String,
    base: BaseColKind,
    not_null: bool,
    unique: bool,
    primary_key: bool,
    inline_fk: Option<ParsedFk>,
}

#[derive(Clone, Debug)]
struct ParsedFk {
    cols: Vec<String>,
    target_table: String,
    target_cols: Vec<String>,
    on_delete: FkDeleteAction,
    place: Place,
    sql: String,
}

#[derive(Clone, Debug)]
struct ParsedCheck {
    expr: SqlExpr,
    place: Place,
    sql: String,
}

#[derive(Clone, Debug)]
struct ParsedUniqueIndex {
    name: String,
    table: String,
    cols: Vec<String>,
    filter: Option<SqlExpr>,
    place: Place,
    sql: String,
}

#[derive(Clone, Debug)]
struct ParsedTable {
    name: String,
    columns: Vec<ParsedCol>,
    pks: Vec<String>,
    uniques: Vec<Vec<String>>,
    fks: Vec<ParsedFk>,
    checks: Vec<ParsedCheck>,
    skipped: Vec<SqlSkipped>,
}

#[derive(Clone, Debug)]
enum SqlLit {
    Num(i64),
    Str(String),
    Bool(bool),
    Null,
}

#[derive(Clone, Debug)]
enum SqlExpr {
    And(Box<SqlExpr>, Box<SqlExpr>),
    Or(Box<SqlExpr>, Box<SqlExpr>),
    Not(Box<SqlExpr>),
    IsNull(Box<SqlExpr>, bool),
    Is(Box<SqlExpr>, Box<SqlExpr>, bool),
    InList {
        expr: Box<SqlExpr>,
        list: Vec<SqlLit>,
        negated: bool,
    },
    Between {
        expr: Box<SqlExpr>,
        lo: Box<SqlExpr>,
        hi: Box<SqlExpr>,
        negated: bool,
    },
    Cmp(Box<SqlExpr>, String, Box<SqlExpr>),
    Col {
        qual: Option<String>,
        name: String,
    },
    Lit(SqlLit),
}

impl SqlExpr {
    fn is_boolean_expr(&self) -> bool {
        matches!(
            self,
            SqlExpr::And(_, _)
                | SqlExpr::Or(_, _)
                | SqlExpr::Not(_)
                | SqlExpr::IsNull(_, _)
                | SqlExpr::Is(_, _, _)
                | SqlExpr::InList { .. }
                | SqlExpr::Between { .. }
                | SqlExpr::Cmp(_, _, _)
                | SqlExpr::Lit(SqlLit::Bool(_))
        )
    }

    fn collect_cols(&self, out: &mut BTreeSet<String>) {
        match self {
            SqlExpr::And(a, b)
            | SqlExpr::Or(a, b)
            | SqlExpr::Is(a, b, _)
            | SqlExpr::Cmp(a, _, b) => {
                a.collect_cols(out);
                b.collect_cols(out);
            }
            SqlExpr::Not(a) | SqlExpr::IsNull(a, _) | SqlExpr::InList { expr: a, .. } => {
                a.collect_cols(out);
            }
            SqlExpr::Between { expr, lo, hi, .. } => {
                expr.collect_cols(out);
                lo.collect_cols(out);
                hi.collect_cols(out);
            }
            SqlExpr::Col { qual: None, name } => {
                out.insert(name.to_ascii_lowercase());
            }
            SqlExpr::Col { .. } | SqlExpr::Lit(_) => {}
        }
    }
}

struct Parser<'a> {
    file: &'a str,
    src: &'a str,
    toks: Vec<Spanned>,
    pos: usize,
    top_skipped: Vec<SqlSkipped>,
}

impl<'a> Parser<'a> {
    fn peek(&self) -> Option<&Spanned> {
        self.toks.get(self.pos)
    }

    fn peek_at(&self, offset: usize) -> Option<&Spanned> {
        self.toks.get(self.pos + offset)
    }

    fn is_kw(&self, kw: &str) -> bool {
        matches!(self.peek(), Some(Spanned { tok: Tok::Word(w), .. }) if w.eq_ignore_ascii_case(kw))
    }

    fn is_sym(&self, s: &str) -> bool {
        matches!(self.peek(), Some(Spanned { tok: Tok::Sym(x), .. }) if x == s)
    }

    fn eat_kw(&mut self, kw: &str) -> bool {
        if self.is_kw(kw) {
            self.pos += 1;
            true
        } else {
            false
        }
    }

    fn eat_sym(&mut self, s: &str) -> bool {
        if self.is_sym(s) {
            self.pos += 1;
            true
        } else {
            false
        }
    }

    fn place_at(&self, idx: usize) -> Place {
        match self.toks.get(idx).or_else(|| self.toks.last()) {
            Some(t) => Place::new(self.file, t.line, t.col),
            None => Place::new(self.file, 1, 1),
        }
    }

    fn place(&self) -> Place {
        self.place_at(self.pos)
    }

    fn slice_sql(&self, start_tok: usize, end_tok: usize) -> String {
        if start_tok >= end_tok || start_tok >= self.toks.len() {
            return String::new();
        }
        let end_idx = (end_tok - 1).min(self.toks.len() - 1);
        let a = self.toks[start_tok].start;
        let b = self.toks[end_idx].end;
        compact_sql(&self.src[a..b])
    }

    fn err(&self, msg: impl Into<String>) -> Error {
        Error::with_fix(
            "als.syntax",
            msg,
            "provide standard SQL CREATE TABLE statements",
        )
        .at(self.place())
    }

    fn word(&mut self) -> Result<String, Error> {
        match self.peek().cloned() {
            Some(Spanned {
                tok: Tok::Word(w), ..
            }) => {
                self.pos += 1;
                Ok(w)
            }
            _ => Err(self.err("expected an identifier in SQL")),
        }
    }

    fn table_name(&mut self) -> Result<String, Error> {
        let mut name = self.word()?;
        while self.eat_sym(".") {
            name = self.word()?;
        }
        Ok(name)
    }

    fn skip_parens(&mut self) {
        if !self.eat_sym("(") {
            return;
        }
        let mut depth = 1usize;
        while self.pos < self.toks.len() && depth > 0 {
            if self.is_sym("(") {
                depth += 1;
            } else if self.is_sym(")") {
                depth -= 1;
            }
            self.pos += 1;
        }
    }

    fn col_list(&mut self) -> Result<Vec<String>, Error> {
        if !self.eat_sym("(") {
            return Err(self.err("expected `(` before column list"));
        }
        let mut cols = Vec::new();
        while !self.is_sym(")") && self.pos < self.toks.len() {
            cols.push(self.word()?);
            if !self.eat_sym(",") {
                break;
            }
        }
        if !self.eat_sym(")") {
            return Err(self.err("expected `)` after column list"));
        }
        Ok(cols)
    }

    fn parse_expr(&mut self) -> Option<SqlExpr> {
        self.parse_or()
    }

    fn parse_or(&mut self) -> Option<SqlExpr> {
        let mut lhs = self.parse_and()?;
        while self.eat_kw("OR") {
            let rhs = self.parse_and()?;
            lhs = SqlExpr::Or(Box::new(lhs), Box::new(rhs));
        }
        Some(lhs)
    }

    fn parse_and(&mut self) -> Option<SqlExpr> {
        let mut lhs = self.parse_not()?;
        while self.eat_kw("AND") {
            let rhs = self.parse_not()?;
            lhs = SqlExpr::And(Box::new(lhs), Box::new(rhs));
        }
        Some(lhs)
    }

    fn parse_not(&mut self) -> Option<SqlExpr> {
        if self.eat_kw("NOT") {
            return Some(SqlExpr::Not(Box::new(self.parse_not()?)));
        }
        self.parse_cmp()
    }

    fn parse_cmp(&mut self) -> Option<SqlExpr> {
        let lhs = self.parse_primary()?;
        if self.eat_kw("IS") {
            let negated = self.eat_kw("NOT");
            if self.eat_kw("NULL") {
                return Some(SqlExpr::IsNull(Box::new(lhs), !negated));
            }
            let rhs = self.parse_primary()?;
            return Some(SqlExpr::Is(Box::new(lhs), Box::new(rhs), !negated));
        }
        let not_prefix = if self.is_kw("NOT")
            && matches!(
                self.peek_at(1),
                Some(Spanned { tok: Tok::Word(w), .. })
                    if w.eq_ignore_ascii_case("IN") || w.eq_ignore_ascii_case("BETWEEN")
            ) {
            self.pos += 1;
            true
        } else {
            false
        };
        if self.eat_kw("IN") {
            if !self.eat_sym("(") {
                return None;
            }
            let mut list = Vec::new();
            while !self.is_sym(")") && self.pos < self.toks.len() {
                list.push(self.parse_lit()?);
                if !self.eat_sym(",") {
                    break;
                }
            }
            if !self.eat_sym(")") || list.is_empty() {
                return None;
            }
            return Some(SqlExpr::InList {
                expr: Box::new(lhs),
                list,
                negated: not_prefix,
            });
        }
        if self.eat_kw("BETWEEN") {
            let lo = self.parse_primary()?;
            if !self.eat_kw("AND") {
                return None;
            }
            let hi = self.parse_primary()?;
            return Some(SqlExpr::Between {
                expr: Box::new(lhs),
                lo: Box::new(lo),
                hi: Box::new(hi),
                negated: not_prefix,
            });
        }
        if not_prefix {
            return None;
        }
        let op = match self.peek().cloned() {
            Some(Spanned {
                tok: Tok::Sym(s), ..
            }) if matches!(s.as_str(), "=" | "!=" | "<>" | "<" | "<=" | ">" | ">=") => {
                self.pos += 1;
                s
            }
            _ => return Some(lhs),
        };
        let rhs = self.parse_primary()?;
        Some(SqlExpr::Cmp(Box::new(lhs), op, Box::new(rhs)))
    }

    fn parse_lit(&mut self) -> Option<SqlLit> {
        match self.peek().cloned()? {
            Spanned {
                tok: Tok::Num(n), ..
            } => {
                self.pos += 1;
                Some(SqlLit::Num(n))
            }
            Spanned {
                tok: Tok::Str(s), ..
            } => {
                self.pos += 1;
                Some(SqlLit::Str(s))
            }
            Spanned {
                tok: Tok::Word(w), ..
            } if w.eq_ignore_ascii_case("TRUE") => {
                self.pos += 1;
                Some(SqlLit::Bool(true))
            }
            Spanned {
                tok: Tok::Word(w), ..
            } if w.eq_ignore_ascii_case("FALSE") => {
                self.pos += 1;
                Some(SqlLit::Bool(false))
            }
            Spanned {
                tok: Tok::Word(w), ..
            } if w.eq_ignore_ascii_case("NULL") => {
                self.pos += 1;
                Some(SqlLit::Null)
            }
            _ => None,
        }
    }

    fn parse_primary(&mut self) -> Option<SqlExpr> {
        if self.eat_sym("(") {
            let inner = self.parse_expr()?;
            if !self.eat_sym(")") {
                return None;
            }
            return Some(inner);
        }
        if let Some(lit) = self.parse_lit() {
            return Some(SqlExpr::Lit(lit));
        }
        match self.peek().cloned()? {
            Spanned {
                tok: Tok::Word(w), ..
            } => {
                // Reject SQL keywords that should not be mistaken for column names.
                if matches!(
                    w.to_ascii_uppercase().as_str(),
                    "AND"
                        | "OR"
                        | "NOT"
                        | "IS"
                        | "IN"
                        | "BETWEEN"
                        | "CASE"
                        | "WHEN"
                        | "SELECT"
                        | "EXISTS"
                        | "GLOB"
                        | "LIKE"
                        | "REGEXP"
                        | "MATCH"
                ) {
                    return None;
                }
                self.pos += 1;
                // Function calls like `length(code)` are outside the subset.
                if self.is_sym("(") {
                    return None;
                }
                if self.eat_sym(".") {
                    let col = match self.peek().cloned()? {
                        Spanned {
                            tok: Tok::Word(c), ..
                        } => {
                            self.pos += 1;
                            c
                        }
                        _ => return None,
                    };
                    return Some(SqlExpr::Col {
                        qual: Some(w),
                        name: col,
                    });
                }
                Some(SqlExpr::Col {
                    qual: None,
                    name: w,
                })
            }
            _ => None,
        }
    }

    fn parse_check_paren(&mut self, check_start: usize) -> Result<ParsedCheck, SqlSkipped> {
        let place = self.place_at(check_start);
        if !self.is_sym("(") {
            let sql = self.slice_sql(check_start, self.pos.max(check_start + 1));
            return Err(SqlSkipped {
                place,
                sql,
                reason: "CHECK constraint is missing `(...)`".to_string(),
            });
        }
        let saved = self.pos;
        self.pos += 1;
        if let Some(expr) = self.parse_expr()
            && self.eat_sym(")")
        {
            let sql = self.slice_sql(check_start, self.pos);
            return Ok(ParsedCheck { expr, place, sql });
        }
        self.pos = saved;
        self.skip_parens();
        let sql = self.slice_sql(check_start, self.pos);
        Err(SqlSkipped {
            place,
            sql,
            reason: "unsupported CHECK expression (function, operator, or syntax outside subset)"
                .to_string(),
        })
    }

    fn parse_fk_actions(&mut self) -> (FkDeleteAction, Option<String>) {
        let mut on_delete = FkDeleteAction::Restrict;
        let mut unsupported: Option<String> = None;
        while self.eat_kw("ON") {
            let is_delete = self.eat_kw("DELETE");
            let is_update = !is_delete && self.eat_kw("UPDATE");
            if !is_delete && !is_update {
                break;
            }
            let action = if self.eat_kw("CASCADE") {
                Some(FkDeleteAction::Cascade)
            } else if self.eat_kw("RESTRICT") {
                Some(FkDeleteAction::Restrict)
            } else if self.eat_kw("NO") {
                let _ = self.eat_kw("ACTION");
                Some(FkDeleteAction::Restrict)
            } else if self.eat_kw("SET") {
                if self.eat_kw("NULL") {
                    Some(FkDeleteAction::SetNull)
                } else {
                    let _ = self.eat_kw("DEFAULT");
                    None
                }
            } else {
                None
            };
            if is_delete {
                match action {
                    Some(a) => on_delete = a,
                    None => unsupported = Some("unsupported ON DELETE action".to_string()),
                }
            }
        }
        (on_delete, unsupported)
    }

    fn parse_table(&mut self) -> Result<ParsedTable, Error> {
        if self.eat_kw("IF") {
            let _ = self.eat_kw("NOT");
            let _ = self.eat_kw("EXISTS");
        }
        let name = self.table_name()?;
        if !self.eat_sym("(") {
            return Err(self.err(format!("expected `(` after table `{name}`")));
        }
        let mut columns: Vec<ParsedCol> = Vec::new();
        let mut uniques: Vec<Vec<String>> = Vec::new();
        let mut fks: Vec<ParsedFk> = Vec::new();
        let mut pks: Vec<String> = Vec::new();
        let mut checks: Vec<ParsedCheck> = Vec::new();
        let mut skipped: Vec<SqlSkipped> = Vec::new();

        while !self.is_sym(")") && self.pos < self.toks.len() {
            let item_start = self.pos;
            if self.eat_kw("CONSTRAINT") {
                let _ = self.word();
            }
            if self.eat_kw("PRIMARY") {
                let _ = self.eat_kw("KEY");
                let cols = self.col_list()?;
                if cols.len() > 1 {
                    uniques.push(cols.clone());
                }
                pks.extend(cols);
                self.skip_item_tail();
            } else if self.eat_kw("UNIQUE") {
                let cols = self.col_list()?;
                if !cols.is_empty() {
                    uniques.push(cols);
                }
                self.skip_item_tail();
            } else if self.eat_kw("FOREIGN") {
                let _ = self.eat_kw("KEY");
                let cols = self.col_list()?;
                if self.eat_kw("REFERENCES") {
                    let target_table = self.table_name()?;
                    let target_cols = if self.is_sym("(") {
                        self.col_list()?
                    } else {
                        Vec::new()
                    };
                    let (on_delete, _unsup) = self.parse_fk_actions();
                    self.skip_item_tail();
                    let sql = self.slice_sql(item_start, self.pos);
                    fks.push(ParsedFk {
                        cols,
                        target_table,
                        target_cols,
                        on_delete,
                        place: self.place_at(item_start),
                        sql,
                    });
                } else {
                    self.skip_item_tail();
                    skipped.push(SqlSkipped {
                        place: self.place_at(item_start),
                        sql: self.slice_sql(item_start, self.pos),
                        reason: "FOREIGN KEY is missing REFERENCES clause".to_string(),
                    });
                }
            } else if self.eat_kw("CHECK") {
                match self.parse_check_paren(item_start) {
                    Ok(c) => checks.push(c),
                    Err(s) => skipped.push(s),
                }
                self.skip_item_tail();
            } else {
                let col_name = self.word()?;
                let ty = self.word().unwrap_or_default().to_ascii_uppercase();
                // Handle multi-word types like DOUBLE PRECISION or TIMESTAMP WITH TIME ZONE.
                if matches!(ty.as_str(), "DOUBLE" | "CHARACTER" | "TIMESTAMP" | "TIME")
                    && (self.is_kw("PRECISION")
                        || self.is_kw("VARYING")
                        || self.is_kw("WITH")
                        || self.is_kw("WITHOUT"))
                {
                    while self.eat_kw("PRECISION")
                        || self.eat_kw("VARYING")
                        || self.eat_kw("WITH")
                        || self.eat_kw("WITHOUT")
                        || self.eat_kw("TIME")
                        || self.eat_kw("ZONE")
                    {}
                }
                if self.is_sym("(") {
                    self.skip_parens();
                }
                let base = match ty.as_str() {
                    "INT" | "INTEGER" | "BIGINT" | "SMALLINT" | "TINYINT" | "SERIAL"
                    | "BIGSERIAL" | "NUMERIC" | "DECIMAL" => BaseColKind::Int,
                    "TIMESTAMP" | "DATETIME" | "DATE" | "TIME" => BaseColKind::Timestamp,
                    "BOOL" | "BOOLEAN" => BaseColKind::Bool,
                    _ => BaseColKind::Domain,
                };
                let mut not_null = false;
                let mut unique = false;
                let mut primary_key = false;
                let mut inline_fk = None;
                while !self.is_sym(",") && !self.is_sym(")") && self.pos < self.toks.len() {
                    let clause_start = self.pos;
                    if self.eat_kw("CONSTRAINT") {
                        let _ = self.word();
                        continue;
                    }
                    if self.eat_kw("NOT") {
                        if self.eat_kw("NULL") {
                            not_null = true;
                        }
                    } else if self.eat_kw("NULL") {
                        not_null = false;
                    } else if self.eat_kw("PRIMARY") {
                        let _ = self.eat_kw("KEY");
                        not_null = true;
                        unique = true;
                        primary_key = true;
                        let _ = self.eat_kw("AUTOINCREMENT");
                    } else if self.eat_kw("UNIQUE") {
                        unique = true;
                    } else if self.eat_kw("REFERENCES") {
                        let target_table = self.table_name()?;
                        let target_cols = if self.is_sym("(") {
                            self.col_list()?
                        } else {
                            Vec::new()
                        };
                        let (on_delete, _unsup) = self.parse_fk_actions();
                        let sql = self.slice_sql(clause_start, self.pos);
                        inline_fk = Some(ParsedFk {
                            cols: vec![col_name.clone()],
                            target_table,
                            target_cols,
                            on_delete,
                            place: self.place_at(clause_start),
                            sql,
                        });
                    } else if self.eat_kw("CHECK") {
                        match self.parse_check_paren(clause_start) {
                            Ok(c) => checks.push(c),
                            Err(s) => skipped.push(s),
                        }
                    } else if self.eat_kw("DEFAULT") {
                        if self.is_sym("(") {
                            self.skip_parens();
                        } else if self.pos < self.toks.len() {
                            self.pos += 1;
                            if self.is_sym("(") {
                                self.skip_parens();
                            }
                        }
                    } else if self.eat_kw("GENERATED") {
                        while !self.is_sym(",") && !self.is_sym(")") && self.pos < self.toks.len() {
                            if self.is_sym("(") {
                                self.skip_parens();
                            } else {
                                self.pos += 1;
                            }
                        }
                        skipped.push(SqlSkipped {
                            place: self.place_at(clause_start),
                            sql: self.slice_sql(clause_start, self.pos),
                            reason: "GENERATED column expression is not read".to_string(),
                        });
                    } else if self.eat_kw("COLLATE") {
                        let _ = self.word();
                    } else if self.is_sym("(") {
                        self.skip_parens();
                    } else {
                        self.pos += 1;
                    }
                }
                columns.push(ParsedCol {
                    name: col_name,
                    base,
                    not_null,
                    unique,
                    primary_key,
                    inline_fk,
                });
            }
            if !self.eat_sym(",") {
                break;
            }
        }
        let _ = self.eat_sym(")");
        // Skip optional SQLite table options like WITHOUT ROWID, STRICT.
        while !self.is_sym(";") && self.pos < self.toks.len() {
            if self.is_kw("CREATE") || self.is_kw("DROP") || self.is_kw("ALTER") {
                break;
            }
            self.pos += 1;
        }
        let _ = self.eat_sym(";");

        Ok(ParsedTable {
            name,
            columns,
            pks,
            uniques,
            fks,
            checks,
            skipped,
        })
    }

    fn skip_item_tail(&mut self) {
        while !self.is_sym(",") && !self.is_sym(")") && self.pos < self.toks.len() {
            if self.is_sym("(") {
                self.skip_parens();
            } else {
                self.pos += 1;
            }
        }
    }

    fn parse_unique_index(&mut self, stmt_start: usize) -> Result<ParsedUniqueIndex, SqlSkipped> {
        let place = self.place_at(stmt_start);
        if self.eat_kw("IF") {
            let _ = self.eat_kw("NOT");
            let _ = self.eat_kw("EXISTS");
        }
        let Ok(name) = self.table_name() else {
            return Err(self.skip_stmt_rest(stmt_start, place, "malformed CREATE UNIQUE INDEX"));
        };
        if !self.eat_kw("ON") {
            return Err(self.skip_stmt_rest(
                stmt_start,
                place,
                "CREATE UNIQUE INDEX is missing ON clause",
            ));
        }
        let Ok(table) = self.table_name() else {
            return Err(self.skip_stmt_rest(
                stmt_start,
                place,
                "CREATE UNIQUE INDEX is missing table name",
            ));
        };
        if !self.eat_sym("(") {
            return Err(self.skip_stmt_rest(
                stmt_start,
                place,
                "CREATE UNIQUE INDEX is missing column list",
            ));
        }
        let mut cols = Vec::new();
        let mut expr_index = false;
        while !self.is_sym(")") && self.pos < self.toks.len() {
            if let Ok(col) = self.word() {
                if self.is_sym("(") {
                    // Functional index like `lower(email)`.
                    expr_index = true;
                    self.skip_parens();
                } else {
                    cols.push(col);
                }
                let _ = self.eat_kw("ASC") || self.eat_kw("DESC");
                if self.eat_kw("COLLATE") {
                    let _ = self.word();
                    expr_index = true;
                }
            } else {
                expr_index = true;
                self.pos += 1;
            }
            if !self.eat_sym(",") {
                break;
            }
        }
        let _ = self.eat_sym(")");
        if expr_index || cols.is_empty() {
            return Err(self.skip_stmt_rest(
                stmt_start,
                place,
                "unique index over expressions or collations is not read",
            ));
        }
        let filter = if self.eat_kw("WHERE") {
            let saved = self.pos;
            if let Some(expr) = self.parse_expr()
                && (self.is_sym(";") || self.pos >= self.toks.len())
            {
                Some(expr)
            } else {
                self.pos = saved;
                return Err(self.skip_stmt_rest(
                    stmt_start,
                    place,
                    "unsupported WHERE expression in CREATE UNIQUE INDEX",
                ));
            }
        } else {
            None
        };
        let end_before_semi = self.pos;
        let _ = self.eat_sym(";");
        let sql = self.slice_sql(stmt_start, end_before_semi);
        Ok(ParsedUniqueIndex {
            name,
            table,
            cols,
            filter,
            place,
            sql,
        })
    }

    fn skip_stmt_rest(&mut self, stmt_start: usize, place: Place, reason: &str) -> SqlSkipped {
        self.advance_past_stmt();
        let sql = self.slice_sql(stmt_start, self.pos);
        SqlSkipped {
            place,
            sql,
            reason: reason.to_string(),
        }
    }

    /// Advances past the current SQL statement, respecting `BEGIN ... END;`
    /// blocks inside `CREATE TRIGGER`.
    fn advance_past_stmt(&mut self) {
        let mut begin_depth = 0usize;
        while self.pos < self.toks.len() {
            if self.is_kw("BEGIN") {
                begin_depth += 1;
                self.pos += 1;
                continue;
            }
            if self.is_kw("END") && begin_depth > 0 {
                begin_depth -= 1;
                self.pos += 1;
                if begin_depth == 0 {
                    let _ = self.eat_sym(";");
                    break;
                }
                continue;
            }
            if begin_depth == 0 && self.eat_sym(";") {
                break;
            }
            self.pos += 1;
        }
    }

    fn parse_all(&mut self) -> Result<(Vec<ParsedTable>, Vec<ParsedUniqueIndex>), Error> {
        let mut tables = Vec::new();
        let mut unique_indexes = Vec::new();
        while self.pos < self.toks.len() {
            if self.eat_sym(";") {
                continue;
            }
            let stmt_start = self.pos;
            let place = self.place_at(stmt_start);
            if self.eat_kw("CREATE") {
                let _ = self.eat_kw("TEMP") || self.eat_kw("TEMPORARY");
                if self.eat_kw("TABLE") {
                    tables.push(self.parse_table()?);
                    continue;
                }
                if self.eat_kw("UNIQUE") && self.eat_kw("INDEX") {
                    match self.parse_unique_index(stmt_start) {
                        Ok(idx) => unique_indexes.push(idx),
                        Err(s) => self.top_skipped.push(s),
                    }
                    continue;
                }
                if self.is_kw("TRIGGER") {
                    self.advance_past_stmt();
                    let sql = self.slice_sql(stmt_start, self.pos);
                    self.top_skipped.push(SqlSkipped {
                        place,
                        sql,
                        reason: "triggers are not read in static mode (use --temporal)".to_string(),
                    });
                    continue;
                }
            }
            self.advance_past_stmt();
            let sql = self.slice_sql(stmt_start, self.pos);
            if !sql.is_empty() {
                self.top_skipped.push(SqlSkipped {
                    place,
                    sql,
                    reason: "statement is not read by SQL import".to_string(),
                });
            }
        }
        Ok((tables, unique_indexes))
    }
}

const RESERVED: &[&str] = &[
    "abstract",
    "after",
    "all",
    "always",
    "and",
    "as",
    "assert",
    "before",
    "but",
    "check",
    "disj",
    "else",
    "enum",
    "eventually",
    "exactly",
    "expect",
    "extends",
    "fact",
    "for",
    "fun",
    "historically",
    "iden",
    "iff",
    "implies",
    "in",
    "int",
    "Int",
    "let",
    "lone",
    "module",
    "no",
    "none",
    "not",
    "once",
    "one",
    "open",
    "or",
    "pred",
    "releases",
    "run",
    "seq",
    "set",
    "sig",
    "since",
    "some",
    "steps",
    "String",
    "sum",
    "this",
    "triggered",
    "univ",
    "until",
    "var",
];

fn sanitize_ident(raw: &str) -> String {
    let mut s = String::new();
    for (i, c) in raw.chars().enumerate() {
        if c.is_ascii_alphanumeric() || c == '_' {
            if i == 0 && c.is_ascii_digit() {
                s.push('_');
            }
            s.push(c);
        } else {
            s.push('_');
        }
    }
    if s.is_empty() || RESERVED.contains(&s.as_str()) {
        format!("{s}_sql")
    } else {
        s
    }
}

fn alloc_unique(base: &str, used: &mut BTreeSet<String>) -> String {
    let clean = sanitize_ident(base);
    if used.insert(clean.clone()) {
        return clean;
    }
    let mut n = 2usize;
    loop {
        let candidate = format!("{clean}_{n}");
        if !RESERVED.contains(&candidate.as_str()) && used.insert(candidate.clone()) {
            return candidate;
        }
        n += 1;
    }
}

/// Alloy formula AST with lightweight algebraic simplification so 3-valued SQL
/// translations emit clean, readable Alloy.
#[derive(Clone, Debug, PartialEq, Eq)]
enum AlloyF {
    True,
    False,
    Atom { text: String, neg: Option<String> },
    Not(Box<AlloyF>),
    And(Vec<AlloyF>),
    Or(Vec<AlloyF>),
}

impl AlloyF {
    fn atom(text: impl Into<String>, neg: Option<String>) -> Self {
        AlloyF::Atom {
            text: text.into(),
            neg,
        }
    }

    fn not(self) -> Self {
        match self {
            AlloyF::True => AlloyF::False,
            AlloyF::False => AlloyF::True,
            AlloyF::Not(inner) => *inner,
            AlloyF::Atom {
                text,
                neg: Some(neg),
            } => AlloyF::Atom {
                text: neg,
                neg: Some(text),
            },
            other => AlloyF::Not(Box::new(other)),
        }
    }

    fn and(self, other: Self) -> Self {
        let mut items = Vec::new();
        for side in [self, other] {
            match side {
                AlloyF::False => return AlloyF::False,
                AlloyF::True => {}
                AlloyF::And(sub) => {
                    for x in sub {
                        if !items.contains(&x) {
                            items.push(x);
                        }
                    }
                }
                x => {
                    if !items.contains(&x) {
                        items.push(x);
                    }
                }
            }
        }
        match items.len() {
            0 => AlloyF::True,
            1 => items.pop().expect("len is 1"),
            _ => AlloyF::And(items),
        }
    }

    fn or(self, other: Self) -> Self {
        let mut items = Vec::new();
        for side in [self, other] {
            match side {
                AlloyF::True => return AlloyF::True,
                AlloyF::False => {}
                AlloyF::Or(sub) => {
                    for x in sub {
                        if !items.contains(&x) {
                            items.push(x);
                        }
                    }
                }
                x => {
                    if !items.contains(&x) {
                        items.push(x);
                    }
                }
            }
        }
        match items.len() {
            0 => AlloyF::False,
            1 => items.pop().expect("len is 1"),
            _ => AlloyF::Or(items),
        }
    }

    fn render(&self) -> String {
        match self {
            AlloyF::True => "univ = univ".to_string(),
            AlloyF::False => "some none".to_string(),
            AlloyF::Atom { text, .. } => text.clone(),
            AlloyF::Not(inner) => format!("not ({})", inner.render()),
            AlloyF::And(items) => {
                let parts: Vec<String> = items
                    .iter()
                    .map(|x| match x {
                        AlloyF::Or(_) => format!("({})", x.render()),
                        _ => x.render(),
                    })
                    .collect();
                parts.join(" and ")
            }
            AlloyF::Or(items) => {
                let parts: Vec<String> = items
                    .iter()
                    .map(|x| match x {
                        AlloyF::And(_) => format!("({})", x.render()),
                        _ => x.render(),
                    })
                    .collect();
                parts.join(" or ")
            }
        }
    }
}

/// 3-valued SQL result: `(is_true, is_false)`, mutually exclusive; neither
/// holds when the SQL expression evaluates to UNKNOWN (NULL).
#[derive(Clone, Debug)]
struct Tv {
    t: AlloyF,
    f: AlloyF,
}

#[derive(Clone, Debug)]
enum ResolvedKind {
    Int,
    Bool,
    Ordered(usize),
    Ref {
        target_table: usize,
        target_col: usize,
    },
    Enum {
        sig_name: String,
        /// Map from original SQL string value -> allocated Alloy constant name.
        values: BTreeMap<String, String>,
    },
    Domain {
        sig_name: String,
        /// Named string literals referenced in rules on this domain column.
        literals: BTreeMap<String, String>,
    },
}

#[derive(Clone, Debug)]
struct ResolvedCol {
    sql_name: String,
    alloy_name: String,
    not_null: bool,
    unique: bool,
    kind: ResolvedKind,
}

#[derive(Clone, Debug)]
struct ResolvedTable {
    sql_name: String,
    alloy_name: String,
    columns: Vec<ResolvedCol>,
    col_by_lower: BTreeMap<String, usize>,
    #[allow(dead_code)]
    pks: Vec<usize>,
    uniques: Vec<Vec<usize>>,
    composite_fks: Vec<ResolvedCompositeFk>,
}

#[derive(Clone, Debug)]
struct ResolvedCompositeFk {
    cols: Vec<usize>,
    target_table: usize,
    target_cols: Vec<usize>,
    #[allow(dead_code)]
    on_delete: FkDeleteAction,
    place: Place,
    sql: String,
}

#[derive(Clone, Debug)]
struct OrderedGroup {
    sig_name: String,
    alias: String,
}

/// Disjoint-set union over `(table_idx, col_idx)` keys for unifying shared
/// domain signatures and comparison-only ordered columns.
struct UnionFind {
    parent: BTreeMap<(usize, usize), (usize, usize)>,
}

impl UnionFind {
    fn new() -> Self {
        Self {
            parent: BTreeMap::new(),
        }
    }

    fn find(&mut self, x: (usize, usize)) -> (usize, usize) {
        let p = *self.parent.entry(x).or_insert(x);
        if p == x {
            return x;
        }
        let root = self.find(p);
        self.parent.insert(x, root);
        root
    }

    fn union(&mut self, a: (usize, usize), b: (usize, usize)) {
        let ra = self.find(a);
        let rb = self.find(b);
        if ra != rb {
            if ra < rb {
                self.parent.insert(rb, ra);
            } else {
                self.parent.insert(ra, rb);
            }
        }
    }
}

struct EmitCtx<'a> {
    tables: &'a [ResolvedTable],
    ordered: &'a [OrderedGroup],
    table_idx: usize,
    /// Prefix for column access: `None` inside a sig fact (`col`), or
    /// `Some("a")` inside a quantified fact (`a.col`).
    row_var: Option<&'a str>,
    /// Collected integer literals for bitwidth calculation.
    int_lits: Vec<i64>,
}

impl<'a> EmitCtx<'a> {
    fn self_expr(&self) -> String {
        self.row_var.unwrap_or("this").to_string()
    }

    fn col_access(&self, col_idx: usize) -> String {
        let cname = &self.tables[self.table_idx].columns[col_idx].alloy_name;
        match self.row_var {
            Some(v) => format!("{v}.{cname}"),
            None => cname.clone(),
        }
    }

    fn col_nonnull(&self, col_idx: usize) -> AlloyF {
        let col = &self.tables[self.table_idx].columns[col_idx];
        if col.not_null {
            AlloyF::True
        } else {
            let acc = self.col_access(col_idx);
            AlloyF::atom(format!("some {acc}"), Some(format!("no {acc}")))
        }
    }

    fn resolve_col(&self, qual: &Option<String>, name: &str) -> Result<usize, String> {
        let t = &self.tables[self.table_idx];
        if let Some(q) = qual
            && !q.eq_ignore_ascii_case(&t.sql_name)
        {
            return Err(format!("unknown qualifier `{q}` in `{q}.{name}`"));
        }
        t.col_by_lower
            .get(&name.to_ascii_lowercase())
            .copied()
            .ok_or_else(|| format!("unknown column `{name}` on table `{}`", t.sql_name))
    }

    fn note_int(&mut self, n: i64) -> Result<(), String> {
        // LOGIC.md 16.1 / MODEL_CODES: max bitwidth is 16 (-32768..32767).
        if !(-32768..=32767).contains(&n) {
            return Err(format!(
                "integer literal {n} exceeds Elinvar's 16-bit Int range (-32768..32767)"
            ));
        }
        self.int_lits.push(n);
        Ok(())
    }

    fn emit_tv(&mut self, expr: &SqlExpr) -> Result<Tv, String> {
        match expr {
            SqlExpr::And(a, b) => {
                let ta = self.emit_tv(a)?;
                let tb = self.emit_tv(b)?;
                Ok(Tv {
                    t: ta.t.and(tb.t),
                    f: ta.f.or(tb.f),
                })
            }
            SqlExpr::Or(a, b) => {
                let ta = self.emit_tv(a)?;
                let tb = self.emit_tv(b)?;
                Ok(Tv {
                    t: ta.t.or(tb.t),
                    f: ta.f.and(tb.f),
                })
            }
            SqlExpr::Not(a) => {
                let ta = self.emit_tv(a)?;
                Ok(Tv { t: ta.f, f: ta.t })
            }
            SqlExpr::Lit(SqlLit::Bool(true)) => Ok(Tv {
                t: AlloyF::True,
                f: AlloyF::False,
            }),
            SqlExpr::Lit(SqlLit::Bool(false)) => Ok(Tv {
                t: AlloyF::False,
                f: AlloyF::True,
            }),
            SqlExpr::Lit(SqlLit::Null) => Ok(Tv {
                t: AlloyF::False,
                f: AlloyF::False,
            }),
            SqlExpr::IsNull(inner, is_null) => {
                let null_f = match inner.as_ref() {
                    SqlExpr::Col { qual, name } => {
                        let ci = self.resolve_col(qual, name)?;
                        self.col_nonnull(ci).not()
                    }
                    SqlExpr::Lit(SqlLit::Null) => AlloyF::True,
                    SqlExpr::Lit(_) => AlloyF::False,
                    other if other.is_boolean_expr() => {
                        let tv = self.emit_tv(other)?;
                        tv.t.not().and(tv.f.not())
                    }
                    _ => return Err("unsupported expression in IS NULL".to_string()),
                };
                if *is_null {
                    Ok(Tv {
                        t: null_f.clone(),
                        f: null_f.not(),
                    })
                } else {
                    Ok(Tv {
                        t: null_f.clone().not(),
                        f: null_f,
                    })
                }
            }
            SqlExpr::Between {
                expr,
                lo,
                hi,
                negated,
            } => {
                let ge = SqlExpr::Cmp(expr.clone(), ">=".to_string(), lo.clone());
                let le = SqlExpr::Cmp(expr.clone(), "<=".to_string(), hi.clone());
                let both = SqlExpr::And(Box::new(ge), Box::new(le));
                let full = if *negated {
                    SqlExpr::Not(Box::new(both))
                } else {
                    both
                };
                self.emit_tv(&full)
            }
            SqlExpr::InList {
                expr,
                list,
                negated,
            } => {
                let SqlExpr::Col { qual, name } = expr.as_ref() else {
                    return Err("IN requires a column on the left-hand side".to_string());
                };
                let ci = self.resolve_col(qual, name)?;
                let has_null = list.iter().any(|l| matches!(l, SqlLit::Null));
                if has_null {
                    // Desugar to OR of comparisons so NULL in the IN list keeps SQL semantics.
                    let mut iter = list.iter();
                    let first = iter.next().expect("non-empty IN list");
                    let mut acc = SqlExpr::Cmp(
                        expr.clone(),
                        "=".to_string(),
                        Box::new(SqlExpr::Lit(first.clone())),
                    );
                    for item in iter {
                        let c = SqlExpr::Cmp(
                            expr.clone(),
                            "=".to_string(),
                            Box::new(SqlExpr::Lit(item.clone())),
                        );
                        acc = SqlExpr::Or(Box::new(acc), Box::new(c));
                    }
                    let full = if *negated {
                        SqlExpr::Not(Box::new(acc))
                    } else {
                        acc
                    };
                    return self.emit_tv(&full);
                }
                let nonnull = self.col_nonnull(ci);
                let col = &self.tables[self.table_idx].columns[ci];
                let acc = self.col_access(ci);
                let in_set = match &col.kind {
                    ResolvedKind::Enum { values, .. } => {
                        let mut names = Vec::new();
                        for lit in list {
                            let SqlLit::Str(s) = lit else {
                                return Err(format!(
                                    "non-string literal in IN list for enum column `{}`",
                                    col.sql_name
                                ));
                            };
                            let Some(ev) = values.get(s) else {
                                return Err(format!(
                                    "string `{s}` is not in column `{}`'s declared values",
                                    col.sql_name
                                ));
                            };
                            names.push(ev.clone());
                        }
                        let set = names.join(" + ");
                        AlloyF::atom(
                            format!("{acc} in ({set})"),
                            Some(format!("{acc} not in ({set})")),
                        )
                    }
                    ResolvedKind::Domain { literals, .. } => {
                        let mut names = Vec::new();
                        for lit in list {
                            let SqlLit::Str(s) = lit else {
                                return Err(format!(
                                    "non-string literal in IN list for text column `{}`",
                                    col.sql_name
                                ));
                            };
                            let Some(ev) = literals.get(s) else {
                                return Err(format!(
                                    "string `{s}` was not registered for column `{}`",
                                    col.sql_name
                                ));
                            };
                            names.push(ev.clone());
                        }
                        let set = names.join(" + ");
                        AlloyF::atom(
                            format!("{acc} in ({set})"),
                            Some(format!("{acc} not in ({set})")),
                        )
                    }
                    ResolvedKind::Int => {
                        let mut disj = AlloyF::False;
                        for lit in list {
                            let SqlLit::Num(n) = lit else {
                                return Err(format!(
                                    "non-integer literal in IN list for integer column `{}`",
                                    col.sql_name
                                ));
                            };
                            self.note_int(*n)?;
                            let eq = AlloyF::atom(
                                format!("int[{acc}] = {n}"),
                                Some(format!("int[{acc}] != {n}")),
                            );
                            disj = disj.or(eq);
                        }
                        disj
                    }
                    ResolvedKind::Bool => {
                        let mut disj = AlloyF::False;
                        for lit in list {
                            let b = match lit {
                                SqlLit::Bool(b) => *b,
                                SqlLit::Num(0) => false,
                                SqlLit::Num(1) => true,
                                _ => {
                                    return Err(format!(
                                        "non-boolean literal in IN list for boolean column `{}`",
                                        col.sql_name
                                    ));
                                }
                            };
                            let bname = if b { "SqlTrue" } else { "SqlFalse" };
                            disj = disj.or(AlloyF::atom(
                                format!("{acc} = {bname}"),
                                Some(format!("{acc} != {bname}")),
                            ));
                        }
                        disj
                    }
                    _ => {
                        return Err(format!(
                            "IN list is not supported on column `{}`",
                            col.sql_name
                        ));
                    }
                };
                let t = nonnull.clone().and(in_set.clone());
                let f = nonnull.and(in_set.not());
                if *negated {
                    Ok(Tv { t: f, f: t })
                } else {
                    Ok(Tv { t, f })
                }
            }
            SqlExpr::Is(a, b, positive) => {
                let eq_f = if a.is_boolean_expr() || b.is_boolean_expr() {
                    let ta = self.emit_bool_operand(a)?;
                    let tb = self.emit_bool_operand(b)?;
                    let both_t = ta.t.clone().and(tb.t.clone());
                    let both_f = ta.f.clone().and(tb.f.clone());
                    let both_u = ta.t.not().and(ta.f.not()).and(tb.t.not()).and(tb.f.not());
                    both_t.or(both_f).or(both_u)
                } else {
                    let (nn_a, nn_b, eq_atom, _) = self.emit_value_cmp(a, "=", b)?;
                    let both_null = nn_a.clone().not().and(nn_b.clone().not());
                    let both_eq = nn_a.and(nn_b).and(eq_atom);
                    both_null.or(both_eq)
                };
                if *positive {
                    Ok(Tv {
                        t: eq_f.clone(),
                        f: eq_f.not(),
                    })
                } else {
                    Ok(Tv {
                        t: eq_f.clone().not(),
                        f: eq_f,
                    })
                }
            }
            SqlExpr::Cmp(a, op, b) => {
                if matches!(a.as_ref(), SqlExpr::Lit(SqlLit::Null))
                    || matches!(b.as_ref(), SqlExpr::Lit(SqlLit::Null))
                {
                    return Ok(Tv {
                        t: AlloyF::False,
                        f: AlloyF::False,
                    });
                }
                if a.is_boolean_expr() || b.is_boolean_expr() {
                    let ta = self.emit_bool_operand(a)?;
                    let tb = self.emit_bool_operand(b)?;
                    return self.emit_bool_cmp(&ta, op, &tb);
                }
                let (nn_a, nn_b, cmp_t, cmp_f) = self.emit_value_cmp(a, op, b)?;
                let both = nn_a.and(nn_b);
                Ok(Tv {
                    t: both.clone().and(cmp_t),
                    f: both.and(cmp_f),
                })
            }
            SqlExpr::Col { qual, name } => {
                let ci = self.resolve_col(qual, name)?;
                let col = &self.tables[self.table_idx].columns[ci];
                if matches!(col.kind, ResolvedKind::Bool) {
                    let nn = self.col_nonnull(ci);
                    let acc = self.col_access(ci);
                    return Ok(Tv {
                        t: nn.clone().and(AlloyF::atom(
                            format!("{acc} = SqlTrue"),
                            Some(format!("{acc} != SqlTrue")),
                        )),
                        f: nn.and(AlloyF::atom(
                            format!("{acc} = SqlFalse"),
                            Some(format!("{acc} != SqlFalse")),
                        )),
                    });
                }
                Err(format!(
                    "non-boolean column `{}` used directly as a condition",
                    col.sql_name
                ))
            }
            SqlExpr::Lit(SqlLit::Num(0)) => Ok(Tv {
                t: AlloyF::False,
                f: AlloyF::True,
            }),
            SqlExpr::Lit(SqlLit::Num(_)) => Ok(Tv {
                t: AlloyF::True,
                f: AlloyF::False,
            }),
            SqlExpr::Lit(SqlLit::Str(_)) => {
                Err("string literal cannot be used directly as a condition".to_string())
            }
        }
    }

    fn emit_bool_operand(&mut self, expr: &SqlExpr) -> Result<Tv, String> {
        match expr {
            SqlExpr::Lit(SqlLit::Num(0)) => Ok(Tv {
                t: AlloyF::False,
                f: AlloyF::True,
            }),
            SqlExpr::Lit(SqlLit::Num(1)) => Ok(Tv {
                t: AlloyF::True,
                f: AlloyF::False,
            }),
            other => self.emit_tv(other),
        }
    }

    fn emit_bool_cmp(&self, a: &Tv, op: &str, b: &Tv) -> Result<Tv, String> {
        let eq_t =
            a.t.clone()
                .and(b.t.clone())
                .or(a.f.clone().and(b.f.clone()));
        let eq_f =
            a.t.clone()
                .and(b.f.clone())
                .or(a.f.clone().and(b.t.clone()));
        let known_b = b.t.clone().or(b.f.clone());
        match op {
            "=" => Ok(Tv { t: eq_t, f: eq_f }),
            "!=" | "<>" => Ok(Tv { t: eq_f, f: eq_t }),
            "<" => Ok(Tv {
                t: a.f.clone().and(b.t.clone()),
                f: a.t.clone().and(known_b).or(a.f.clone().and(b.f.clone())),
            }),
            "<=" => Ok(Tv {
                t: a.f.clone().and(known_b).or(a.t.clone().and(b.t.clone())),
                f: a.t.clone().and(b.f.clone()),
            }),
            ">" => Ok(Tv {
                t: a.t.clone().and(b.f.clone()),
                f: a.f.clone().and(known_b).or(a.t.clone().and(b.t.clone())),
            }),
            ">=" => Ok(Tv {
                t: a.t.clone().and(known_b).or(a.f.clone().and(b.f.clone())),
                f: a.f.clone().and(b.t.clone()),
            }),
            _ => Err(format!("unsupported boolean comparison operator `{op}`")),
        }
    }

    /// Emits `(nonnull_a, nonnull_b, cmp_true, cmp_false)` for a comparison of
    /// two value expressions (`Col` or `Lit`).
    fn emit_value_cmp(
        &mut self,
        a: &SqlExpr,
        op: &str,
        b: &SqlExpr,
    ) -> Result<(AlloyF, AlloyF, AlloyF, AlloyF), String> {
        let norm_op = match op {
            "<>" => "!=",
            other => other,
        };
        let is_eq_op = matches!(norm_op, "=" | "!=");

        // Handle Col vs Col (including B3 FK-vs-PK and FK-vs-FK).
        if let (SqlExpr::Col { qual: qa, name: na }, SqlExpr::Col { qual: qb, name: nb }) = (a, b) {
            let ca = self.resolve_col(qa, na)?;
            let cb = self.resolve_col(qb, nb)?;
            let nna = self.col_nonnull(ca);
            let nnb = self.col_nonnull(cb);
            let acc_a = self.col_access(ca);
            let acc_b = self.col_access(cb);
            let ka = &self.tables[self.table_idx].columns[ca].kind;
            let kb = &self.tables[self.table_idx].columns[cb].kind;

            // B3: FK referencing `this` table's key compared with that key column.
            if let ResolvedKind::Ref {
                target_table,
                target_col,
            } = ka
                && *target_table == self.table_idx
                && *target_col == cb
                && is_eq_op
            {
                let (ct, cf) = eq_atoms(&acc_a, &self.self_expr(), norm_op);
                return Ok((nna, nnb, ct, cf));
            }
            if let ResolvedKind::Ref {
                target_table,
                target_col,
            } = kb
                && *target_table == self.table_idx
                && *target_col == ca
                && is_eq_op
            {
                let (ct, cf) = eq_atoms(&self.self_expr(), &acc_b, norm_op);
                return Ok((nna, nnb, ct, cf));
            }

            // Two FKs pointing to the same target table and column.
            if let (
                ResolvedKind::Ref {
                    target_table: ta,
                    target_col: tca,
                },
                ResolvedKind::Ref {
                    target_table: tb,
                    target_col: tcb,
                },
            ) = (ka, kb)
                && ta == tb
                && tca == tcb
                && is_eq_op
            {
                let (ct, cf) = eq_atoms(&acc_a, &acc_b, norm_op);
                return Ok((nna, nnb, ct, cf));
            }

            // General case: dereference any FK to its target column (`fk.target_col`).
            let (expr_a, eff_ka) = self.effective_col_expr(ca, &acc_a);
            let (expr_b, eff_kb) = self.effective_col_expr(cb, &acc_b);
            let (ct, cf) = self.compare_typed(&expr_a, &eff_ka, norm_op, &expr_b, &eff_kb)?;
            return Ok((nna, nnb, ct, cf));
        }

        // Col vs Literal (or Literal vs Col).
        if let (SqlExpr::Col { qual, name }, SqlExpr::Lit(lit)) = (a, b) {
            return self.emit_col_vs_lit(qual, name, norm_op, lit, false);
        }
        if let (SqlExpr::Lit(lit), SqlExpr::Col { qual, name }) = (a, b) {
            return self.emit_col_vs_lit(qual, name, norm_op, lit, true);
        }

        // Literal vs Literal.
        if let (SqlExpr::Lit(SqlLit::Num(x)), SqlExpr::Lit(SqlLit::Num(y))) = (a, b) {
            self.note_int(*x)?;
            self.note_int(*y)?;
            let holds = match norm_op {
                "=" => x == y,
                "!=" => x != y,
                "<" => x < y,
                "<=" => x <= y,
                ">" => x > y,
                ">=" => x >= y,
                _ => return Err(format!("unsupported comparison operator `{norm_op}`")),
            };
            let (ct, cf) = if holds {
                (AlloyF::True, AlloyF::False)
            } else {
                (AlloyF::False, AlloyF::True)
            };
            return Ok((AlloyF::True, AlloyF::True, ct, cf));
        }

        Err("unsupported operands in SQL comparison".to_string())
    }

    fn effective_col_expr(&self, col_idx: usize, acc: &str) -> (String, ResolvedKind) {
        let col = &self.tables[self.table_idx].columns[col_idx];
        match &col.kind {
            ResolvedKind::Ref {
                target_table,
                target_col,
            } => {
                let target = &self.tables[*target_table].columns[*target_col];
                (format!("{acc}.{}", target.alloy_name), target.kind.clone())
            }
            other => (acc.to_string(), other.clone()),
        }
    }

    fn emit_col_vs_lit(
        &mut self,
        qual: &Option<String>,
        name: &str,
        op: &str,
        lit: &SqlLit,
        flipped: bool,
    ) -> Result<(AlloyF, AlloyF, AlloyF, AlloyF), String> {
        let ci = self.resolve_col(qual, name)?;
        let nn = self.col_nonnull(ci);
        let acc = self.col_access(ci);
        let (eff_expr, eff_kind) = self.effective_col_expr(ci, &acc);
        let col_sql_name = self.tables[self.table_idx].columns[ci].sql_name.clone();
        let eff_op = if flipped { flip_op(op) } else { op };

        match (&eff_kind, lit) {
            (ResolvedKind::Int, SqlLit::Num(n)) => {
                self.note_int(*n)?;
                let (ct, cf) = int_cmp_atoms(&format!("int[{eff_expr}]"), eff_op, &n.to_string())?;
                Ok((nn, AlloyF::True, ct, cf))
            }
            (ResolvedKind::Enum { values, .. }, SqlLit::Str(s)) => {
                if !matches!(eff_op, "=" | "!=") {
                    return Err(format!(
                        "ordering comparison `{eff_op}` on string column `{col_sql_name}` is not supported"
                    ));
                }
                let Some(ev) = values.get(s) else {
                    return Err(format!(
                        "string `{s}` is not in column `{col_sql_name}`'s declared values"
                    ));
                };
                let (ct, cf) = eq_atoms(&eff_expr, ev, eff_op);
                Ok((nn, AlloyF::True, ct, cf))
            }
            (ResolvedKind::Domain { literals, .. }, SqlLit::Str(s)) => {
                if !matches!(eff_op, "=" | "!=") {
                    return Err(format!(
                        "ordering comparison `{eff_op}` on text column `{col_sql_name}` is not supported"
                    ));
                }
                let Some(ev) = literals.get(s) else {
                    return Err(format!(
                        "string `{s}` was not registered for column `{col_sql_name}`"
                    ));
                };
                let (ct, cf) = eq_atoms(&eff_expr, ev, eff_op);
                Ok((nn, AlloyF::True, ct, cf))
            }
            (ResolvedKind::Bool, SqlLit::Bool(b)) => {
                if !matches!(eff_op, "=" | "!=") {
                    return Err(format!(
                        "ordering comparison `{eff_op}` on boolean column `{col_sql_name}` is not supported"
                    ));
                }
                let bname = if *b { "SqlTrue" } else { "SqlFalse" };
                let (ct, cf) = eq_atoms(&eff_expr, bname, eff_op);
                Ok((nn, AlloyF::True, ct, cf))
            }
            (ResolvedKind::Bool, SqlLit::Num(n @ (0 | 1))) => {
                if !matches!(eff_op, "=" | "!=") {
                    return Err(format!(
                        "ordering comparison `{eff_op}` on boolean column `{col_sql_name}` is not supported"
                    ));
                }
                let bname = if *n == 1 { "SqlTrue" } else { "SqlFalse" };
                let (ct, cf) = eq_atoms(&eff_expr, bname, eff_op);
                Ok((nn, AlloyF::True, ct, cf))
            }
            _ => Err(format!(
                "incompatible literal compared with column `{col_sql_name}`"
            )),
        }
    }

    fn compare_typed(
        &self,
        a: &str,
        ka: &ResolvedKind,
        op: &str,
        b: &str,
        kb: &ResolvedKind,
    ) -> Result<(AlloyF, AlloyF), String> {
        match (ka, kb) {
            (ResolvedKind::Int, ResolvedKind::Int) => {
                int_cmp_atoms(&format!("int[{a}]"), op, &format!("int[{b}]"))
            }
            (ResolvedKind::Ordered(ga), ResolvedKind::Ordered(gb)) if ga == gb => {
                let alias = &self.ordered[*ga].alias;
                ordered_cmp_atoms(alias, a, op, b)
            }
            (ResolvedKind::Bool, ResolvedKind::Bool) if matches!(op, "=" | "!=") => {
                Ok(eq_atoms(a, b, op))
            }
            (
                ResolvedKind::Domain { sig_name: sa, .. },
                ResolvedKind::Domain { sig_name: sb, .. },
            ) if sa == sb && matches!(op, "=" | "!=") => Ok(eq_atoms(a, b, op)),
            (ResolvedKind::Enum { sig_name: sa, .. }, ResolvedKind::Enum { sig_name: sb, .. })
                if sa == sb && matches!(op, "=" | "!=") =>
            {
                Ok(eq_atoms(a, b, op))
            }
            _ => Err(format!(
                "columns `{a}` and `{b}` have incompatible types for `{op}`"
            )),
        }
    }
}

fn flip_op(op: &str) -> &str {
    match op {
        "<" => ">",
        "<=" => ">=",
        ">" => "<",
        ">=" => "<=",
        other => other,
    }
}

fn eq_atoms(a: &str, b: &str, op: &str) -> (AlloyF, AlloyF) {
    let eq = AlloyF::atom(format!("{a} = {b}"), Some(format!("{a} != {b}")));
    let ne = AlloyF::atom(format!("{a} != {b}"), Some(format!("{a} = {b}")));
    if op == "=" { (eq, ne) } else { (ne, eq) }
}

fn int_cmp_atoms(a: &str, op: &str, b: &str) -> Result<(AlloyF, AlloyF), String> {
    let (pos, neg) = match op {
        "=" => (format!("{a} = {b}"), format!("{a} != {b}")),
        "!=" => (format!("{a} != {b}"), format!("{a} = {b}")),
        "<" => (format!("{a} < {b}"), format!("{a} >= {b}")),
        "<=" => (format!("{a} =< {b}"), format!("{a} > {b}")),
        ">" => (format!("{a} > {b}"), format!("{a} =< {b}")),
        ">=" => (format!("{a} >= {b}"), format!("{a} < {b}")),
        _ => return Err(format!("unsupported integer operator `{op}`")),
    };
    Ok((
        AlloyF::atom(pos.clone(), Some(neg.clone())),
        AlloyF::atom(neg, Some(pos)),
    ))
}

fn ordered_cmp_atoms(alias: &str, a: &str, op: &str, b: &str) -> Result<(AlloyF, AlloyF), String> {
    match op {
        "=" | "!=" => Ok(eq_atoms(a, b, op)),
        "<" => Ok((
            AlloyF::atom(
                format!("{alias}/lt[{a}, {b}]"),
                Some(format!("{alias}/gte[{a}, {b}]")),
            ),
            AlloyF::atom(
                format!("{alias}/gte[{a}, {b}]"),
                Some(format!("{alias}/lt[{a}, {b}]")),
            ),
        )),
        "<=" => Ok((
            AlloyF::atom(
                format!("{alias}/lte[{a}, {b}]"),
                Some(format!("{alias}/gt[{a}, {b}]")),
            ),
            AlloyF::atom(
                format!("{alias}/gt[{a}, {b}]"),
                Some(format!("{alias}/lte[{a}, {b}]")),
            ),
        )),
        ">" => Ok((
            AlloyF::atom(
                format!("{alias}/gt[{a}, {b}]"),
                Some(format!("{alias}/lte[{a}, {b}]")),
            ),
            AlloyF::atom(
                format!("{alias}/lte[{a}, {b}]"),
                Some(format!("{alias}/gt[{a}, {b}]")),
            ),
        )),
        ">=" => Ok((
            AlloyF::atom(
                format!("{alias}/gte[{a}, {b}]"),
                Some(format!("{alias}/lt[{a}, {b}]")),
            ),
            AlloyF::atom(
                format!("{alias}/lt[{a}, {b}]"),
                Some(format!("{alias}/gte[{a}, {b}]")),
            ),
        )),
        _ => Err(format!("unsupported ordered comparison operator `{op}`")),
    }
}

/// Scans an expression to record column-to-column comparisons, integer
/// literals against columns, ordering comparisons, and string literals on
/// domain columns.
fn scan_expr_usage(
    expr: &SqlExpr,
    table_idx: usize,
    col_by_lower: &BTreeMap<String, usize>,
    uf: &mut UnionFind,
    ord_compared: &mut BTreeSet<(usize, usize)>,
    has_int_lit: &mut BTreeSet<(usize, usize)>,
    str_lits: &mut BTreeMap<(usize, usize), BTreeSet<String>>,
) {
    match expr {
        SqlExpr::And(a, b) | SqlExpr::Or(a, b) => {
            scan_expr_usage(
                a,
                table_idx,
                col_by_lower,
                uf,
                ord_compared,
                has_int_lit,
                str_lits,
            );
            scan_expr_usage(
                b,
                table_idx,
                col_by_lower,
                uf,
                ord_compared,
                has_int_lit,
                str_lits,
            );
        }
        SqlExpr::Not(a) | SqlExpr::IsNull(a, _) => {
            scan_expr_usage(
                a,
                table_idx,
                col_by_lower,
                uf,
                ord_compared,
                has_int_lit,
                str_lits,
            );
        }
        SqlExpr::Between {
            expr: e, lo, hi, ..
        } => {
            let ge = SqlExpr::Cmp(e.clone(), ">=".to_string(), lo.clone());
            let le = SqlExpr::Cmp(e.clone(), "<=".to_string(), hi.clone());
            scan_expr_usage(
                &ge,
                table_idx,
                col_by_lower,
                uf,
                ord_compared,
                has_int_lit,
                str_lits,
            );
            scan_expr_usage(
                &le,
                table_idx,
                col_by_lower,
                uf,
                ord_compared,
                has_int_lit,
                str_lits,
            );
        }
        SqlExpr::InList { expr: e, list, .. } => {
            if let SqlExpr::Col { qual: None, name } = e.as_ref()
                && let Some(&ci) = col_by_lower.get(&name.to_ascii_lowercase())
            {
                for lit in list {
                    match lit {
                        SqlLit::Num(_) => {
                            has_int_lit.insert((table_idx, ci));
                        }
                        SqlLit::Str(s) => {
                            str_lits
                                .entry((table_idx, ci))
                                .or_default()
                                .insert(s.clone());
                        }
                        _ => {}
                    }
                }
            }
        }
        SqlExpr::Is(a, b, _) => {
            scan_pair(
                a,
                "=",
                b,
                table_idx,
                col_by_lower,
                uf,
                ord_compared,
                has_int_lit,
                str_lits,
            );
        }
        SqlExpr::Cmp(a, op, b) => {
            scan_pair(
                a,
                op,
                b,
                table_idx,
                col_by_lower,
                uf,
                ord_compared,
                has_int_lit,
                str_lits,
            );
        }
        SqlExpr::Col { .. } | SqlExpr::Lit(_) => {}
    }
}

#[allow(clippy::too_many_arguments)]
fn scan_pair(
    a: &SqlExpr,
    op: &str,
    b: &SqlExpr,
    table_idx: usize,
    col_by_lower: &BTreeMap<String, usize>,
    uf: &mut UnionFind,
    ord_compared: &mut BTreeSet<(usize, usize)>,
    has_int_lit: &mut BTreeSet<(usize, usize)>,
    str_lits: &mut BTreeMap<(usize, usize), BTreeSet<String>>,
) {
    if a.is_boolean_expr() || b.is_boolean_expr() {
        scan_expr_usage(
            a,
            table_idx,
            col_by_lower,
            uf,
            ord_compared,
            has_int_lit,
            str_lits,
        );
        scan_expr_usage(
            b,
            table_idx,
            col_by_lower,
            uf,
            ord_compared,
            has_int_lit,
            str_lits,
        );
        return;
    }
    let is_ord = matches!(op, "<" | "<=" | ">" | ">=");
    match (a, b) {
        (
            SqlExpr::Col {
                qual: None,
                name: na,
            },
            SqlExpr::Col {
                qual: None,
                name: nb,
            },
        ) => {
            if let (Some(&ca), Some(&cb)) = (
                col_by_lower.get(&na.to_ascii_lowercase()),
                col_by_lower.get(&nb.to_ascii_lowercase()),
            ) {
                uf.union((table_idx, ca), (table_idx, cb));
                if is_ord {
                    ord_compared.insert((table_idx, ca));
                    ord_compared.insert((table_idx, cb));
                }
            }
        }
        (SqlExpr::Col { qual: None, name }, SqlExpr::Lit(lit))
        | (SqlExpr::Lit(lit), SqlExpr::Col { qual: None, name }) => {
            if let Some(&ci) = col_by_lower.get(&name.to_ascii_lowercase()) {
                match lit {
                    SqlLit::Num(_) => {
                        has_int_lit.insert((table_idx, ci));
                    }
                    SqlLit::Str(s) => {
                        str_lits
                            .entry((table_idx, ci))
                            .or_default()
                            .insert(s.clone());
                    }
                    _ => {}
                }
            }
        }
        _ => {}
    }
}

fn required_bitwidth(lits: &[i64]) -> u32 {
    let mut bw = 4u32;
    for &n in lits {
        while bw < 16 {
            let min = -(1i64 << (bw - 1));
            let max = (1i64 << (bw - 1)) - 1;
            if (min..=max).contains(&n) {
                break;
            }
            bw += 1;
        }
    }
    bw
}

/// Imports SQL DDL (`CREATE TABLE` and `CREATE UNIQUE INDEX` statements) into
/// an Alloy 6 model using the default options.
pub fn import_sql(file: &str, sql: &str) -> Result<SqlImport, Vec<Error>> {
    import_sql_with(file, sql, &SqlImportOptions::default())
}

/// Imports SQL DDL into an Alloy 6 model with explicit [`SqlImportOptions`].
pub fn import_sql_with(
    file: &str,
    sql: &str,
    opts: &SqlImportOptions,
) -> Result<SqlImport, Vec<Error>> {
    let toks = lex(file, sql).map_err(|e| vec![e])?;
    let mut parser = Parser {
        file,
        src: sql,
        toks,
        pos: 0,
        top_skipped: Vec::new(),
    };
    let (mut raw_tables, mut raw_indexes) = parser.parse_all().map_err(|e| vec![e])?;
    let mut top_skipped = parser.top_skipped;
    if raw_tables.is_empty() {
        return Err(vec![
            Error::with_fix(
                "als.syntax",
                "no CREATE TABLE statements found in SQL input",
                "provide at least one SQL CREATE TABLE statement",
            )
            .at(Place::new(file, 1, 1)),
        ]);
    }

    // W3: filter to requested tables + transitive FK targets when `--tables` is given.
    if !opts.tables.is_empty() {
        let by_lower: BTreeMap<String, usize> = raw_tables
            .iter()
            .enumerate()
            .map(|(i, t)| (t.name.to_ascii_lowercase(), i))
            .collect();
        let mut keep = BTreeSet::new();
        let mut queue = Vec::new();
        for want in &opts.tables {
            let key = want.to_ascii_lowercase();
            match by_lower.get(&key) {
                Some(&idx) => {
                    if keep.insert(idx) {
                        queue.push(idx);
                    }
                }
                None => {
                    return Err(vec![
                        Error::with_fix(
                            "als.unknown_name",
                            format!("table `{want}` not found in SQL input"),
                            "name tables declared by CREATE TABLE in the schema",
                        )
                        .at(Place::new(file, 1, 1)),
                    ]);
                }
            }
        }
        while let Some(ti) = queue.pop() {
            let t = &raw_tables[ti];
            for fk in t
                .fks
                .iter()
                .chain(t.columns.iter().filter_map(|c| c.inline_fk.as_ref()))
            {
                if let Some(&target) = by_lower.get(&fk.target_table.to_ascii_lowercase())
                    && keep.insert(target)
                {
                    queue.push(target);
                }
            }
        }
        let mut filtered = Vec::new();
        for (i, t) in raw_tables.into_iter().enumerate() {
            if keep.contains(&i) {
                filtered.push(t);
            }
        }
        raw_tables = filtered;
        let kept_names: BTreeSet<String> = raw_tables
            .iter()
            .map(|t| t.name.to_ascii_lowercase())
            .collect();
        raw_indexes.retain(|idx| kept_names.contains(&idx.table.to_ascii_lowercase()));
    }

    // W3: when `--only-ruled` is set, drop columns not mentioned in any key,
    // unique constraint/index, FK (source or target), or CHECK constraint.
    if opts.only_ruled {
        let mut used_cols: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
        let pk_map: BTreeMap<String, Vec<String>> = raw_tables
            .iter()
            .map(|t| {
                let mut pks = t.pks.clone();
                for c in &t.columns {
                    if c.primary_key && !pks.iter().any(|p| p.eq_ignore_ascii_case(&c.name)) {
                        pks.push(c.name.clone());
                    }
                }
                (t.name.to_ascii_lowercase(), pks)
            })
            .collect();
        for t in &raw_tables {
            let tkey = t.name.to_ascii_lowercase();
            let entry = used_cols.entry(tkey.clone()).or_default();
            for pk in &t.pks {
                entry.insert(pk.to_ascii_lowercase());
            }
            for u in &t.uniques {
                for c in u {
                    entry.insert(c.to_ascii_lowercase());
                }
            }
            for c in &t.columns {
                if c.primary_key || c.unique || c.inline_fk.is_some() {
                    entry.insert(c.name.to_ascii_lowercase());
                }
            }
            for chk in &t.checks {
                chk.expr.collect_cols(entry);
            }
            for fk in t
                .fks
                .iter()
                .chain(t.columns.iter().filter_map(|c| c.inline_fk.as_ref()))
            {
                for c in &fk.cols {
                    used_cols
                        .entry(tkey.clone())
                        .or_default()
                        .insert(c.to_ascii_lowercase());
                }
                let target_key = fk.target_table.to_ascii_lowercase();
                let target_cols = if fk.target_cols.is_empty() {
                    pk_map.get(&target_key).cloned().unwrap_or_default()
                } else {
                    fk.target_cols.clone()
                };
                for tc in target_cols {
                    used_cols
                        .entry(target_key.clone())
                        .or_default()
                        .insert(tc.to_ascii_lowercase());
                }
            }
        }
        for idx in &raw_indexes {
            let entry = used_cols.entry(idx.table.to_ascii_lowercase()).or_default();
            for c in &idx.cols {
                entry.insert(c.to_ascii_lowercase());
            }
            if let Some(f) = &idx.filter {
                f.collect_cols(entry);
            }
        }
        for t in &mut raw_tables {
            let keep = used_cols
                .get(&t.name.to_ascii_lowercase())
                .cloned()
                .unwrap_or_default();
            t.columns
                .retain(|c| keep.contains(&c.name.to_ascii_lowercase()));
        }
    }

    // Build table lookup maps and normalize PKs/columns.
    let table_by_lower: BTreeMap<String, usize> = raw_tables
        .iter()
        .enumerate()
        .map(|(i, t)| (t.name.to_ascii_lowercase(), i))
        .collect();
    let col_maps: Vec<BTreeMap<String, usize>> = raw_tables
        .iter()
        .map(|t| {
            t.columns
                .iter()
                .enumerate()
                .map(|(ci, c)| (c.name.to_ascii_lowercase(), ci))
                .collect()
        })
        .collect();
    let table_pks: Vec<Vec<usize>> = raw_tables
        .iter()
        .enumerate()
        .map(|(ti, t)| {
            let mut pks = Vec::new();
            for c in &t.columns {
                if c.primary_key
                    && let Some(&ci) = col_maps[ti].get(&c.name.to_ascii_lowercase())
                    && !pks.contains(&ci)
                {
                    pks.push(ci);
                }
            }
            for pk in &t.pks {
                if let Some(&ci) = col_maps[ti].get(&pk.to_ascii_lowercase())
                    && !pks.contains(&ci)
                {
                    pks.push(ci);
                }
            }
            pks
        })
        .collect();

    // Per-table skipped buckets (for inline `-- not read` comments).
    let mut table_skipped: Vec<Vec<SqlSkipped>> =
        raw_tables.iter().map(|t| t.skipped.clone()).collect();

    // Resolve single-column FKs and composite FKs.
    let mut single_fks: BTreeMap<(usize, usize), (usize, usize, FkDeleteAction)> = BTreeMap::new();
    let mut composite_fks: Vec<Vec<ResolvedCompositeFk>> = vec![Vec::new(); raw_tables.len()];
    for (ti, t) in raw_tables.iter().enumerate() {
        let all_fks: Vec<&ParsedFk> = t
            .columns
            .iter()
            .filter_map(|c| c.inline_fk.as_ref())
            .chain(t.fks.iter())
            .collect();
        for fk in all_fks {
            let Some(&target_ti) = table_by_lower.get(&fk.target_table.to_ascii_lowercase()) else {
                table_skipped[ti].push(SqlSkipped {
                    place: fk.place.clone(),
                    sql: fk.sql.clone(),
                    reason: format!(
                        "referenced table `{}` is not in the schema",
                        fk.target_table
                    ),
                });
                continue;
            };
            let src_cols: Option<Vec<usize>> = fk
                .cols
                .iter()
                .map(|c| col_maps[ti].get(&c.to_ascii_lowercase()).copied())
                .collect();
            let Some(src_cols) = src_cols else {
                table_skipped[ti].push(SqlSkipped {
                    place: fk.place.clone(),
                    sql: fk.sql.clone(),
                    reason: "FOREIGN KEY names an unknown column".to_string(),
                });
                continue;
            };
            let target_cols: Option<Vec<usize>> = if fk.target_cols.is_empty() {
                if table_pks[target_ti].len() == src_cols.len() {
                    Some(table_pks[target_ti].clone())
                } else {
                    None
                }
            } else {
                fk.target_cols
                    .iter()
                    .map(|c| col_maps[target_ti].get(&c.to_ascii_lowercase()).copied())
                    .collect()
            };
            let Some(target_cols) = target_cols else {
                table_skipped[ti].push(SqlSkipped {
                    place: fk.place.clone(),
                    sql: fk.sql.clone(),
                    reason: format!(
                        "FOREIGN KEY target columns on `{}` could not be resolved",
                        fk.target_table
                    ),
                });
                continue;
            };
            if src_cols.len() != target_cols.len() || src_cols.is_empty() {
                table_skipped[ti].push(SqlSkipped {
                    place: fk.place.clone(),
                    sql: fk.sql.clone(),
                    reason: "FOREIGN KEY column count does not match referenced columns"
                        .to_string(),
                });
                continue;
            }
            if src_cols.len() == 1 {
                single_fks.insert(
                    (ti, src_cols[0]),
                    (target_ti, target_cols[0], fk.on_delete.clone()),
                );
            } else {
                composite_fks[ti].push(ResolvedCompositeFk {
                    cols: src_cols,
                    target_table: target_ti,
                    target_cols,
                    on_delete: fk.on_delete.clone(),
                    place: fk.place.clone(),
                    sql: fk.sql.clone(),
                });
            }
        }
    }

    // Collect closed enum promotions from top-level positive `col IN ('a', 'b', ...)`.
    let mut enum_vals: BTreeMap<(usize, usize), Vec<String>> = BTreeMap::new();
    for (ti, t) in raw_tables.iter().enumerate() {
        for chk in &t.checks {
            if let SqlExpr::InList {
                expr,
                list,
                negated: false,
            } = &chk.expr
                && let SqlExpr::Col { qual: None, name } = expr.as_ref()
                && let Some(&ci) = col_maps[ti].get(&name.to_ascii_lowercase())
                && matches!(t.columns[ci].base, BaseColKind::Domain)
                && !single_fks.contains_key(&(ti, ci))
                && list.iter().all(|l| matches!(l, SqlLit::Str(_)))
            {
                let entry = enum_vals.entry((ti, ci)).or_default();
                for l in list {
                    if let SqlLit::Str(s) = l
                        && !entry.contains(s)
                    {
                        entry.push(s.clone());
                    }
                }
            }
        }
    }

    // Scan comparisons & composite FKs to unify shared domains and identify
    // comparison-only ordered columns (N7).
    let mut uf = UnionFind::new();
    let mut ord_compared: BTreeSet<(usize, usize)> = BTreeSet::new();
    let mut has_int_lit: BTreeSet<(usize, usize)> = BTreeSet::new();
    let mut str_lits: BTreeMap<(usize, usize), BTreeSet<String>> = BTreeMap::new();

    for (ti, t) in raw_tables.iter().enumerate() {
        for chk in &t.checks {
            scan_expr_usage(
                &chk.expr,
                ti,
                &col_maps[ti],
                &mut uf,
                &mut ord_compared,
                &mut has_int_lit,
                &mut str_lits,
            );
        }
        for cfk in &composite_fks[ti] {
            for (&sc, &tc) in cfk.cols.iter().zip(&cfk.target_cols) {
                uf.union((ti, sc), (cfk.target_table, tc));
            }
        }
    }
    for idx in &raw_indexes {
        if let Some(&ti) = table_by_lower.get(&idx.table.to_ascii_lowercase())
            && let Some(filter) = &idx.filter
        {
            scan_expr_usage(
                filter,
                ti,
                &col_maps[ti],
                &mut uf,
                &mut ord_compared,
                &mut has_int_lit,
                &mut str_lits,
            );
        }
    }

    // Group connected components and decide which become Ordered or shared Domain.
    let mut comps: BTreeMap<(usize, usize), Vec<(usize, usize)>> = BTreeMap::new();
    for (ti, t) in raw_tables.iter().enumerate() {
        for ci in 0..t.columns.len() {
            let root = uf.find((ti, ci));
            comps.entry(root).or_default().push((ti, ci));
        }
    }

    // Allocate collision-free top-level Alloy names (N8).
    let mut used_top: BTreeSet<String> = RESERVED.iter().map(|s| (*s).to_string()).collect();
    let uses_bool = raw_tables.iter().any(|t| {
        t.columns
            .iter()
            .any(|c| matches!(c.base, BaseColKind::Bool))
    });
    if uses_bool {
        used_top.insert("SqlBool".to_string());
        used_top.insert("SqlTrue".to_string());
        used_top.insert("SqlFalse".to_string());
    }

    let table_alloy_names: Vec<String> = raw_tables
        .iter()
        .map(|t| alloc_unique(&t.name, &mut used_top))
        .collect();

    // Determine ordered groups (N7) and shared domain sig names.
    let mut ordered_groups: Vec<OrderedGroup> = Vec::new();
    let mut col_ordered: BTreeMap<(usize, usize), usize> = BTreeMap::new();
    let mut shared_domain_root: BTreeMap<(usize, usize), (String, BTreeSet<String>)> =
        BTreeMap::new();

    for (root, members) in &comps {
        let all_ord_eligible = members.iter().all(|&(ti, ci)| {
            matches!(
                raw_tables[ti].columns[ci].base,
                BaseColKind::Int | BaseColKind::Timestamp
            ) && !single_fks.contains_key(&(ti, ci))
        });
        let any_ord_cmp = members.iter().any(|k| ord_compared.contains(k));
        let any_int_lit = members.iter().any(|k| has_int_lit.contains(k));
        if all_ord_eligible && any_ord_cmp && !any_int_lit {
            let (rti, rci) = *root;
            let sig_name = alloc_unique(
                &format!(
                    "{}_{}_ord",
                    table_alloy_names[rti],
                    sanitize_ident(&raw_tables[rti].columns[rci].name)
                ),
                &mut used_top,
            );
            let alias = alloc_unique(&format!("ord_{sig_name}"), &mut used_top);
            let gid = ordered_groups.len();
            ordered_groups.push(OrderedGroup { sig_name, alias });
            for &m in members {
                col_ordered.insert(m, gid);
            }
            continue;
        }
        let all_domain = members.iter().all(|&(ti, ci)| {
            matches!(
                raw_tables[ti].columns[ci].base,
                BaseColKind::Domain | BaseColKind::Timestamp
            ) && !single_fks.contains_key(&(ti, ci))
                && !enum_vals.contains_key(&(ti, ci))
        });
        if all_domain && members.len() > 1 {
            let (rti, rci) = *root;
            let sig_name = alloc_unique(
                &format!(
                    "{}_{}_val",
                    table_alloy_names[rti],
                    sanitize_ident(&raw_tables[rti].columns[rci].name)
                ),
                &mut used_top,
            );
            let mut lits = BTreeSet::new();
            for m in members {
                if let Some(s) = str_lits.get(m) {
                    lits.extend(s.iter().cloned());
                }
            }
            shared_domain_root.insert(*root, (sig_name, lits));
        }
    }

    // Allocate per-table column names (never colliding with top-level sigs,
    // reserved words, or sibling columns in the same table) and column kinds.
    let mut enums_to_emit: Vec<(String, Vec<String>)> = Vec::new();
    let mut domains_to_emit: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut shared_domain_lit_names: BTreeMap<(usize, usize), BTreeMap<String, String>> =
        BTreeMap::new();

    for (root, (sig_name, lits)) in &shared_domain_root {
        let mut lit_map = BTreeMap::new();
        let mut sub_names = Vec::new();
        for s in lits {
            let lname = alloc_unique(&format!("{sig_name}_{}", sanitize_ident(s)), &mut used_top);
            lit_map.insert(s.clone(), lname.clone());
            sub_names.push(lname);
        }
        domains_to_emit.insert(sig_name.clone(), sub_names);
        shared_domain_lit_names.insert(*root, lit_map);
    }

    let mut resolved_tables: Vec<ResolvedTable> = Vec::with_capacity(raw_tables.len());
    for (ti, t) in raw_tables.iter().enumerate() {
        let tid = table_alloy_names[ti].clone();
        // Reserve top-level table names so columns cannot collide with a table (B5/N8).
        let mut used_cols: BTreeSet<String> = RESERVED.iter().map(|s| (*s).to_string()).collect();
        for tname in &table_alloy_names {
            used_cols.insert(tname.clone());
        }
        let mut cols = Vec::with_capacity(t.columns.len());
        for (ci, c) in t.columns.iter().enumerate() {
            let cid = if used_cols.contains(&sanitize_ident(&c.name)) {
                alloc_unique(&format!("{}_sql", sanitize_ident(&c.name)), &mut used_cols)
            } else {
                alloc_unique(&c.name, &mut used_cols)
            };
            let not_null = c.not_null || table_pks[ti].contains(&ci);
            let unique = c.unique || (table_pks[ti].len() == 1 && table_pks[ti][0] == ci);
            let kind = if let Some(&(target_table, target_col, _)) = single_fks.get(&(ti, ci)) {
                ResolvedKind::Ref {
                    target_table,
                    target_col,
                }
            } else if let Some(&gid) = col_ordered.get(&(ti, ci)) {
                ResolvedKind::Ordered(gid)
            } else if let Some(vals) = enum_vals.get(&(ti, ci)) {
                let sig_name = alloc_unique(&format!("{tid}_{cid}_enum"), &mut used_top);
                let mut map = BTreeMap::new();
                let mut evs = Vec::new();
                for v in vals {
                    let ev =
                        alloc_unique(&format!("{tid}_{cid}_{}", sanitize_ident(v)), &mut used_top);
                    map.insert(v.clone(), ev.clone());
                    evs.push(ev);
                }
                enums_to_emit.push((sig_name.clone(), evs));
                ResolvedKind::Enum {
                    sig_name,
                    values: map,
                }
            } else {
                match c.base {
                    BaseColKind::Int => ResolvedKind::Int,
                    BaseColKind::Bool => ResolvedKind::Bool,
                    BaseColKind::Domain | BaseColKind::Timestamp => {
                        let root = uf.find((ti, ci));
                        if let Some((sig_name, _)) = shared_domain_root.get(&root) {
                            ResolvedKind::Domain {
                                sig_name: sig_name.clone(),
                                literals: shared_domain_lit_names
                                    .get(&root)
                                    .cloned()
                                    .unwrap_or_default(),
                            }
                        } else {
                            let sig_name = alloc_unique(&format!("{tid}_{cid}_val"), &mut used_top);
                            let mut lit_map = BTreeMap::new();
                            let mut sub_names = Vec::new();
                            if let Some(lits) = str_lits.get(&(ti, ci)) {
                                for s in lits {
                                    let lname = alloc_unique(
                                        &format!("{tid}_{cid}_{}", sanitize_ident(s)),
                                        &mut used_top,
                                    );
                                    lit_map.insert(s.clone(), lname.clone());
                                    sub_names.push(lname);
                                }
                            }
                            domains_to_emit.insert(sig_name.clone(), sub_names);
                            ResolvedKind::Domain {
                                sig_name,
                                literals: lit_map,
                            }
                        }
                    }
                }
            };
            cols.push(ResolvedCol {
                sql_name: c.name.clone(),
                alloy_name: cid,
                not_null,
                unique,
                kind,
            });
        }
        let uniques: Vec<Vec<usize>> = t
            .uniques
            .iter()
            .filter_map(|ucols| {
                let idxs: Option<Vec<usize>> = ucols
                    .iter()
                    .map(|u| col_maps[ti].get(&u.to_ascii_lowercase()).copied())
                    .collect();
                idxs.filter(|v| !v.is_empty())
            })
            .collect();
        resolved_tables.push(ResolvedTable {
            sql_name: t.name.clone(),
            alloy_name: tid,
            columns: cols,
            col_by_lower: col_maps[ti].clone(),
            pks: table_pks[ti].clone(),
            uniques,
            composite_fks: composite_fks[ti].clone(),
        });
    }

    // Emit CHECK constraints (3-valued SQL logic: fact is `not F(expr)`),
    // unique indexes, and collect integer literals for N7 bitwidth.
    let mut table_checks_alloy: Vec<Vec<String>> = vec![Vec::new(); resolved_tables.len()];
    let mut all_int_lits: Vec<i64> = Vec::new();

    for (ti, t) in raw_tables.iter().enumerate() {
        for chk in &t.checks {
            let mut ctx = EmitCtx {
                tables: &resolved_tables,
                ordered: &ordered_groups,
                table_idx: ti,
                row_var: None,
                int_lits: Vec::new(),
            };
            match ctx.emit_tv(&chk.expr) {
                Ok(tv) => {
                    let rule = tv.f.not();
                    all_int_lits.extend(ctx.int_lits);
                    if rule != AlloyF::True {
                        table_checks_alloy[ti].push(rule.render());
                    }
                }
                Err(reason) => {
                    table_skipped[ti].push(SqlSkipped {
                        place: chk.place.clone(),
                        sql: chk.sql.clone(),
                        reason,
                    });
                }
            }
        }
    }

    // Emit facts (single-col UNIQUE, multi-col UNIQUE, composite FKs, unique indexes).
    let mut used_facts: BTreeSet<String> = used_top.clone();
    let mut facts: Vec<String> = Vec::new();
    for (ti, t) in resolved_tables.iter().enumerate() {
        let tid = &t.alloy_name;
        for c in &t.columns {
            if c.unique {
                let cid = &c.alloy_name;
                let fname = alloc_unique(&format!("{tid}_unique_{cid}"), &mut used_facts);
                let guard = if c.not_null {
                    format!("a.{cid} != b.{cid}")
                } else {
                    format!("some a.{cid} implies a.{cid} != b.{cid}")
                };
                facts.push(format!(
                    "fact {fname} {{\n  all disj a, b: {tid} | {guard}\n}}"
                ));
            }
        }
        for (idx, ucols) in t.uniques.iter().enumerate() {
            let fname = alloc_unique(&format!("{tid}_unique_{}", idx + 1), &mut used_facts);
            let eqs: Vec<String> = ucols
                .iter()
                .map(|&ci| {
                    let c = &t.columns[ci];
                    if c.not_null {
                        format!("a.{} = b.{}", c.alloy_name, c.alloy_name)
                    } else {
                        format!(
                            "some a.{} and a.{} = b.{}",
                            c.alloy_name, c.alloy_name, c.alloy_name
                        )
                    }
                })
                .collect();
            facts.push(format!(
                "fact {fname} {{\n  no disj a, b: {tid} | {}\n}}",
                eqs.join(" and ")
            ));
        }
        for (idx, cfk) in t.composite_fks.iter().enumerate() {
            let target = &resolved_tables[cfk.target_table];
            let fname = alloc_unique(
                &format!("{tid}_fk_{}_{}", target.alloy_name, idx + 1),
                &mut used_facts,
            );
            let mut nonnulls = Vec::new();
            let mut matches = Vec::new();
            let mut compatible = true;
            for (&sc, &tc) in cfk.cols.iter().zip(&cfk.target_cols) {
                let scol = &t.columns[sc];
                let tcol = &target.columns[tc];
                if !scol.not_null {
                    nonnulls.push(format!("some x.{}", scol.alloy_name));
                }
                let lhs = match &scol.kind {
                    ResolvedKind::Ref {
                        target_table: st,
                        target_col: stc,
                    } if !matches!(tcol.kind, ResolvedKind::Ref { .. }) => {
                        format!(
                            "x.{}.{}",
                            scol.alloy_name, resolved_tables[*st].columns[*stc].alloy_name
                        )
                    }
                    _ => format!("x.{}", scol.alloy_name),
                };
                let rhs = match &tcol.kind {
                    ResolvedKind::Ref {
                        target_table: tt,
                        target_col: ttc,
                    } if !matches!(scol.kind, ResolvedKind::Ref { .. }) => {
                        format!(
                            "r.{}.{}",
                            tcol.alloy_name, resolved_tables[*tt].columns[*ttc].alloy_name
                        )
                    }
                    _ => format!("r.{}", tcol.alloy_name),
                };
                // Verify both sides have compatible Alloy types.
                let sk = effective_kind(&resolved_tables, &scol.kind);
                let tk = effective_kind(&resolved_tables, &tcol.kind);
                if !same_alloy_domain(&sk, &tk) {
                    compatible = false;
                }
                matches.push(format!("{rhs} = {lhs}"));
            }
            if !compatible {
                table_skipped[ti].push(SqlSkipped {
                    place: cfk.place.clone(),
                    sql: cfk.sql.clone(),
                    reason: "composite FOREIGN KEY links columns of incompatible types".to_string(),
                });
                continue;
            }
            let rhs = format!("some r: {} | {}", target.alloy_name, matches.join(" and "));
            let body = if nonnulls.is_empty() {
                rhs
            } else {
                format!("({}) implies ({rhs})", nonnulls.join(" and "))
            };
            facts.push(format!("fact {fname} {{\n  all x: {tid} | {body}\n}}"));
        }
    }

    // N5: Unique indexes (`CREATE UNIQUE INDEX ... [WHERE cond]`).
    for idx in &raw_indexes {
        let Some(&ti) = table_by_lower.get(&idx.table.to_ascii_lowercase()) else {
            top_skipped.push(SqlSkipped {
                place: idx.place.clone(),
                sql: idx.sql.clone(),
                reason: format!("unique index references unknown table `{}`", idx.table),
            });
            continue;
        };
        let t = &resolved_tables[ti];
        let col_idxs: Option<Vec<usize>> = idx
            .cols
            .iter()
            .map(|c| t.col_by_lower.get(&c.to_ascii_lowercase()).copied())
            .collect();
        let Some(col_idxs) = col_idxs else {
            table_skipped[ti].push(SqlSkipped {
                place: idx.place.clone(),
                sql: idx.sql.clone(),
                reason: "unique index references an unknown column".to_string(),
            });
            continue;
        };
        let mut conds = Vec::new();
        if let Some(filter) = &idx.filter {
            let mut ctx_a = EmitCtx {
                tables: &resolved_tables,
                ordered: &ordered_groups,
                table_idx: ti,
                row_var: Some("a"),
                int_lits: Vec::new(),
            };
            let mut ctx_b = EmitCtx {
                tables: &resolved_tables,
                ordered: &ordered_groups,
                table_idx: ti,
                row_var: Some("b"),
                int_lits: Vec::new(),
            };
            match (ctx_a.emit_tv(filter), ctx_b.emit_tv(filter)) {
                (Ok(tva), Ok(tvb)) => {
                    all_int_lits.extend(ctx_a.int_lits);
                    // In SQL, a row enters a partial index iff WHERE evaluates to TRUE.
                    if tva.t != AlloyF::True {
                        conds.push(format!("({})", tva.t.render()));
                    }
                    if tvb.t != AlloyF::True {
                        conds.push(format!("({})", tvb.t.render()));
                    }
                }
                (Err(reason), _) | (_, Err(reason)) => {
                    table_skipped[ti].push(SqlSkipped {
                        place: idx.place.clone(),
                        sql: idx.sql.clone(),
                        reason,
                    });
                    continue;
                }
            }
        }
        for ci in col_idxs {
            let c = &t.columns[ci];
            if c.not_null {
                conds.push(format!("a.{} = b.{}", c.alloy_name, c.alloy_name));
            } else {
                conds.push(format!(
                    "some a.{} and a.{} = b.{}",
                    c.alloy_name, c.alloy_name, c.alloy_name
                ));
            }
        }
        let fname = alloc_unique(
            &format!("{}_uniq_{}", t.alloy_name, idx.name),
            &mut used_facts,
        );
        facts.push(format!(
            "fact {fname} {{\n  no disj a, b: {} | {}\n}}",
            t.alloy_name,
            conds.join(" and ")
        ));
    }

    // Assemble the Alloy 6 output text.
    let mut out = String::from("-- Generated by Elinvar from SQL DDL\n\n");
    for og in &ordered_groups {
        let _ = writeln!(out, "open util/ordering[{}] as {}", og.sig_name, og.alias);
    }
    if !ordered_groups.is_empty() {
        out.push('\n');
    }
    if uses_bool {
        out.push_str("enum SqlBool { SqlTrue, SqlFalse }\n\n");
    }
    for og in &ordered_groups {
        let _ = writeln!(out, "sig {} {{}}", og.sig_name);
    }
    if !ordered_groups.is_empty() {
        out.push('\n');
    }
    for (ename, evs) in &enums_to_emit {
        let _ = writeln!(out, "enum {ename} {{ {} }}", evs.join(", "));
    }
    if !enums_to_emit.is_empty() {
        out.push('\n');
    }
    for (dname, subs) in &domains_to_emit {
        let _ = writeln!(out, "sig {dname} {{}}");
        for sub in subs {
            let _ = writeln!(out, "one sig {sub} extends {dname} {{}}");
        }
    }
    if !domains_to_emit.is_empty() {
        out.push('\n');
    }

    for (ti, t) in resolved_tables.iter().enumerate() {
        let fields: Vec<String> =
            t.columns
                .iter()
                .map(|c| {
                    let mult = if c.not_null { "one" } else { "lone" };
                    let target = match &c.kind {
                        ResolvedKind::Int => "Int".to_string(),
                        ResolvedKind::Bool => "SqlBool".to_string(),
                        ResolvedKind::Ordered(g) => ordered_groups[*g].sig_name.clone(),
                        ResolvedKind::Ref { target_table, .. } => {
                            resolved_tables[*target_table].alloy_name.clone()
                        }
                        ResolvedKind::Enum { sig_name, .. }
                        | ResolvedKind::Domain { sig_name, .. } => sig_name.clone(),
                    };
                    format!("  {}: {mult} {target}", c.alloy_name)
                })
                .collect();
        if fields.is_empty() {
            let _ = write!(out, "sig {} {{}}", t.alloy_name);
        } else {
            let _ = write!(out, "sig {} {{\n{}\n}}", t.alloy_name, fields.join(",\n"));
        }
        if table_checks_alloy[ti].is_empty() {
            out.push('\n');
        } else {
            let _ = writeln!(out, " {{\n  {}\n}}", table_checks_alloy[ti].join("\n  "));
        }
        for sk in &table_skipped[ti] {
            let _ = writeln!(
                out,
                "-- not read (line {}): {} -- {}",
                sk.place.line, sk.sql, sk.reason
            );
        }
        out.push('\n');
    }

    for f in &facts {
        let _ = writeln!(out, "{f}\n");
    }
    for sk in &top_skipped {
        let _ = writeln!(
            out,
            "-- not read (line {}): {} -- {}",
            sk.place.line, sk.sql, sk.reason
        );
    }
    if !top_skipped.is_empty() {
        out.push('\n');
    }

    // N7: Compute scope with a bitwidth that fits every number in the schema,
    // plus room for any domain sigs with 3+ named literal sub-sigs.
    let uses_int = resolved_tables.iter().any(|t| {
        t.columns
            .iter()
            .any(|c| matches!(c.kind, ResolvedKind::Int))
    });
    let mut buts = Vec::new();
    let bw = required_bitwidth(&all_int_lits);
    if uses_int && bw > 4 {
        buts.push(format!("{bw} Int"));
    }
    for (dname, subs) in &domains_to_emit {
        if subs.len() >= 3 {
            buts.push(format!("{} {dname}", subs.len() + 1));
        }
    }
    let min_v = -(1i64 << (bw - 1));
    let max_v = (1i64 << (bw - 1)) - 1;
    if uses_int {
        let _ = writeln!(
            out,
            "-- {bw} Int fits every number in the schema ({min_v}..{max_v})"
        );
    }
    if buts.is_empty() {
        out.push_str("run Show {} for 3\n");
    } else {
        let _ = writeln!(out, "run Show {{}} for 3 but {}", buts.join(", "));
    }

    // Collect every skipped entry in source line order.
    let mut all_skipped: Vec<SqlSkipped> = Vec::new();
    for bucket in table_skipped {
        all_skipped.extend(bucket);
    }
    all_skipped.extend(top_skipped);
    all_skipped.sort_by(|a, b| {
        a.place
            .line
            .cmp(&b.place.line)
            .then_with(|| a.place.column.cmp(&b.place.column))
    });

    Ok(SqlImport {
        model: out,
        tables: resolved_tables.into_iter().map(|t| t.sql_name).collect(),
        skipped: all_skipped,
    })
}

fn effective_kind(tables: &[ResolvedTable], kind: &ResolvedKind) -> ResolvedKind {
    match kind {
        ResolvedKind::Ref {
            target_table,
            target_col,
        } => tables[*target_table].columns[*target_col].kind.clone(),
        other => other.clone(),
    }
}

fn same_alloy_domain(a: &ResolvedKind, b: &ResolvedKind) -> bool {
    match (a, b) {
        (ResolvedKind::Int, ResolvedKind::Int) | (ResolvedKind::Bool, ResolvedKind::Bool) => true,
        (ResolvedKind::Ordered(x), ResolvedKind::Ordered(y)) => x == y,
        (ResolvedKind::Domain { sig_name: x, .. }, ResolvedKind::Domain { sig_name: y, .. }) => {
            x == y
        }
        (ResolvedKind::Enum { sig_name: x, .. }, ResolvedKind::Enum { sig_name: y, .. }) => x == y,
        (
            ResolvedKind::Ref {
                target_table: ta,
                target_col: ca,
            },
            ResolvedKind::Ref {
                target_table: tb,
                target_col: cb,
            },
        ) => ta == tb && ca == cb,
        _ => false,
    }
}
