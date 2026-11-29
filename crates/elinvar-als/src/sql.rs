//! Imports SQL DDL (`CREATE TABLE` statements with `PRIMARY KEY`, `NOT NULL`,
//! `UNIQUE`, `REFERENCES` / `FOREIGN KEY`, and `CHECK` constraints) into an
//! Alloy 6 model in Elinvar's subset (REQUIREMENTS.md section 8).

use elinvar::logic::{Error, Place};
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;

/// Result of importing SQL DDL into an Alloy 6 model.
#[derive(Clone, Debug)]
#[non_exhaustive]
#[must_use]
pub struct SqlImport {
    /// Generated Alloy 6 model text.
    pub model: String,
    /// Table names imported, in declaration order.
    pub tables: Vec<String>,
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
        let (sl, sc) = (line, col);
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
            });
            continue;
        }
        if b == b'"' || b == b'`' {
            let quote = b;
            i += 1;
            col += 1;
            let mut s = String::new();
            while i < bytes.len() && bytes[i] != quote {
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
            });
            continue;
        }
        if b.is_ascii_digit() || (b == b'-' && bytes.get(i + 1).is_some_and(u8::is_ascii_digit)) {
            let start = i;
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
            });
            continue;
        }
        if b.is_ascii_alphabetic() || b == b'_' {
            let start = i;
            while i < bytes.len() && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
                i += 1;
                col += 1;
            }
            out.push(Spanned {
                tok: Tok::Word(src[start..i].to_string()),
                line: sl,
                col: sc,
            });
            continue;
        }
        let two = src.get(i..i + 2);
        if let Some(op) = two.filter(|s| matches!(*s, "<=" | ">=" | "<>" | "!=")) {
            out.push(Spanned {
                tok: Tok::Sym(op.to_string()),
                line: sl,
                col: sc,
            });
            i += 2;
            col += 2;
            continue;
        }
        out.push(Spanned {
            tok: Tok::Sym((b as char).to_string()),
            line: sl,
            col: sc,
        });
        i += 1;
        col += 1;
    }
    Ok(out)
}

#[derive(Clone, Debug)]
enum ColKind {
    Int,
    Bool,
    Ref(String),
    Enum(Vec<String>),
    Domain,
}

#[derive(Clone, Debug)]
struct Column {
    name: String,
    kind: ColKind,
    not_null: bool,
    unique: bool,
}

#[derive(Clone, Debug)]
enum CheckExpr {
    And(Box<CheckExpr>, Box<CheckExpr>),
    Or(Box<CheckExpr>, Box<CheckExpr>),
    Not(Box<CheckExpr>),
    IsNull(String, bool),
    InStrings(String, Vec<String>),
    Cmp(CheckAtom, String, CheckAtom),
}

#[derive(Clone, Debug)]
enum CheckAtom {
    Col(String),
    Num(i64),
    Str(String),
}

#[derive(Clone, Debug)]
struct Table {
    name: String,
    columns: Vec<Column>,
    uniques: Vec<Vec<String>>,
    checks: Vec<CheckExpr>,
}

struct Parser<'a> {
    file: &'a str,
    toks: Vec<Spanned>,
    pos: usize,
}

impl<'a> Parser<'a> {
    fn peek(&self) -> Option<&Spanned> {
        self.toks.get(self.pos)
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

    fn place(&self) -> Place {
        match self.peek().or_else(|| self.toks.last()) {
            Some(t) => Place::new(self.file, t.line, t.col),
            None => Place::new(self.file, 1, 1),
        }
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

    fn parse_check_expr(&mut self) -> Option<CheckExpr> {
        let mut lhs = self.parse_check_and()?;
        while self.eat_kw("OR") {
            let rhs = self.parse_check_and()?;
            lhs = CheckExpr::Or(Box::new(lhs), Box::new(rhs));
        }
        Some(lhs)
    }

    fn parse_check_and(&mut self) -> Option<CheckExpr> {
        let mut lhs = self.parse_check_unary()?;
        while self.eat_kw("AND") {
            let rhs = self.parse_check_unary()?;
            lhs = CheckExpr::And(Box::new(lhs), Box::new(rhs));
        }
        Some(lhs)
    }

    fn parse_check_unary(&mut self) -> Option<CheckExpr> {
        if self.eat_kw("NOT") {
            return Some(CheckExpr::Not(Box::new(self.parse_check_unary()?)));
        }
        if self.eat_sym("(") {
            let inner = self.parse_check_expr()?;
            if !self.eat_sym(")") {
                return None;
            }
            return Some(inner);
        }
        let lhs = self.parse_check_atom()?;
        if let CheckAtom::Col(col) = &lhs {
            if self.eat_kw("IS") {
                let not = self.eat_kw("NOT");
                if self.eat_kw("NULL") {
                    return Some(CheckExpr::IsNull(col.clone(), !not));
                }
                return None;
            }
            if self.eat_kw("IN") && self.eat_sym("(") {
                let mut vals = Vec::new();
                while !self.is_sym(")") && self.pos < self.toks.len() {
                    if let Some(Spanned {
                        tok: Tok::Str(s), ..
                    }) = self.peek().cloned()
                    {
                        self.pos += 1;
                        vals.push(s);
                    } else {
                        return None;
                    }
                    if !self.eat_sym(",") {
                        break;
                    }
                }
                if !self.eat_sym(")") || vals.is_empty() {
                    return None;
                }
                return Some(CheckExpr::InStrings(col.clone(), vals));
            }
        }
        let op = match self.peek().cloned() {
            Some(Spanned {
                tok: Tok::Sym(s), ..
            }) if matches!(s.as_str(), "=" | "!=" | "<>" | "<" | "<=" | ">" | ">=") => {
                self.pos += 1;
                s
            }
            _ => return None,
        };
        let rhs = self.parse_check_atom()?;
        Some(CheckExpr::Cmp(lhs, op, rhs))
    }

    fn parse_check_atom(&mut self) -> Option<CheckAtom> {
        match self.peek().cloned()? {
            Spanned {
                tok: Tok::Word(w), ..
            } => {
                self.pos += 1;
                Some(CheckAtom::Col(w))
            }
            Spanned {
                tok: Tok::Num(n), ..
            } => {
                self.pos += 1;
                Some(CheckAtom::Num(n))
            }
            Spanned {
                tok: Tok::Str(s), ..
            } => {
                self.pos += 1;
                Some(CheckAtom::Str(s))
            }
            _ => None,
        }
    }

    fn parse_check_paren(&mut self) -> Option<CheckExpr> {
        if !self.is_sym("(") {
            return None;
        }
        let saved = self.pos;
        self.pos += 1;
        if let Some(e) = self.parse_check_expr()
            && self.eat_sym(")")
        {
            return Some(e);
        }
        self.pos = saved;
        self.skip_parens();
        None
    }

    fn parse_table(&mut self) -> Result<Table, Error> {
        if self.eat_kw("IF") {
            let _ = self.eat_kw("NOT");
            let _ = self.eat_kw("EXISTS");
        }
        let name = self.table_name()?;
        if !self.eat_sym("(") {
            return Err(self.err(format!("expected `(` after table `{name}`")));
        }
        let mut columns: Vec<Column> = Vec::new();
        let mut uniques: Vec<Vec<String>> = Vec::new();
        let mut fks: Vec<(String, String)> = Vec::new();
        let mut pks: Vec<String> = Vec::new();
        let mut checks: Vec<CheckExpr> = Vec::new();

        while !self.is_sym(")") && self.pos < self.toks.len() {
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
            } else if self.eat_kw("UNIQUE") {
                let cols = self.col_list()?;
                if !cols.is_empty() {
                    uniques.push(cols);
                }
            } else if self.eat_kw("FOREIGN") {
                let _ = self.eat_kw("KEY");
                let cols = self.col_list()?;
                if self.eat_kw("REFERENCES") {
                    let target = self.table_name()?;
                    if self.is_sym("(") {
                        self.skip_parens();
                    }
                    if let [c] = cols.as_slice() {
                        fks.push((c.clone(), target));
                    }
                }
                // Skip optional ON DELETE / ON UPDATE clauses.
                while !self.is_sym(",") && !self.is_sym(")") && self.pos < self.toks.len() {
                    self.pos += 1;
                }
            } else if self.eat_kw("CHECK") {
                if let Some(c) = self.parse_check_paren() {
                    checks.push(c);
                }
            } else {
                let col_name = self.word()?;
                let ty = self.word().unwrap_or_default().to_ascii_uppercase();
                // Handle multi-word types like DOUBLE PRECISION or CHARACTER VARYING.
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
                let mut kind = match ty.as_str() {
                    "INT" | "INTEGER" | "BIGINT" | "SMALLINT" | "TINYINT" | "SERIAL"
                    | "BIGSERIAL" | "NUMERIC" | "DECIMAL" => ColKind::Int,
                    "BOOL" | "BOOLEAN" => ColKind::Bool,
                    _ => ColKind::Domain,
                };
                let mut not_null = false;
                let mut unique = false;
                while !self.is_sym(",") && !self.is_sym(")") && self.pos < self.toks.len() {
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
                    } else if self.eat_kw("UNIQUE") {
                        unique = true;
                    } else if self.eat_kw("REFERENCES") {
                        let target = self.table_name()?;
                        if self.is_sym("(") {
                            self.skip_parens();
                        }
                        kind = ColKind::Ref(target);
                    } else if self.eat_kw("CHECK") {
                        if let Some(c) = self.parse_check_paren() {
                            checks.push(c);
                        }
                    } else if self.eat_kw("DEFAULT") {
                        if self.is_sym("(") {
                            self.skip_parens();
                        } else {
                            self.pos += 1;
                            if self.is_sym("(") {
                                self.skip_parens();
                            }
                        }
                    } else if self.is_sym("(") {
                        self.skip_parens();
                    } else {
                        self.pos += 1;
                    }
                }
                columns.push(Column {
                    name: col_name,
                    kind,
                    not_null,
                    unique,
                });
            }
            if !self.eat_sym(",") {
                break;
            }
        }
        let _ = self.eat_sym(")");
        let _ = self.eat_sym(";");

        for pk in &pks {
            if let Some(col) = columns.iter_mut().find(|c| c.name.eq_ignore_ascii_case(pk)) {
                col.not_null = true;
                if pks.len() == 1 {
                    col.unique = true;
                }
            }
        }
        for (c_name, target) in fks {
            if let Some(col) = columns
                .iter_mut()
                .find(|c| c.name.eq_ignore_ascii_case(&c_name))
            {
                col.kind = ColKind::Ref(target);
            }
        }
        // Promote `CHECK (col IN ('a', 'b', ...))` to an enum column.
        for chk in &checks {
            if let CheckExpr::InStrings(c_name, vals) = chk
                && let Some(col) = columns
                    .iter_mut()
                    .find(|c| c.name.eq_ignore_ascii_case(c_name))
                && matches!(col.kind, ColKind::Domain)
            {
                col.kind = ColKind::Enum(vals.clone());
            }
        }
        Ok(Table {
            name,
            columns,
            uniques,
            checks,
        })
    }

    fn parse_all(&mut self) -> Result<Vec<Table>, Error> {
        let mut tables = Vec::new();
        while self.pos < self.toks.len() {
            if self.eat_kw("CREATE") {
                let _ = self.eat_kw("TEMP") || self.eat_kw("TEMPORARY");
                if self.eat_kw("TABLE") {
                    tables.push(self.parse_table()?);
                    continue;
                }
            }
            // Skip any non-CREATE-TABLE statement up to `;`.
            while self.pos < self.toks.len() && !self.eat_sym(";") {
                self.pos += 1;
            }
        }
        Ok(tables)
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

fn ident(raw: &str) -> String {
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

fn emit_check(
    expr: &CheckExpr,
    table_id: &str,
    cols: &BTreeMap<String, (String, ColKind)>,
) -> Option<String> {
    match expr {
        CheckExpr::And(a, b) => Some(format!(
            "({} and {})",
            emit_check(a, table_id, cols)?,
            emit_check(b, table_id, cols)?
        )),
        CheckExpr::Or(a, b) => Some(format!(
            "({} or {})",
            emit_check(a, table_id, cols)?,
            emit_check(b, table_id, cols)?
        )),
        CheckExpr::Not(a) => Some(format!("(not {})", emit_check(a, table_id, cols)?)),
        CheckExpr::IsNull(c, is_null) => {
            let (cid, _) = cols.get(&c.to_ascii_lowercase())?;
            Some(if *is_null {
                format!("no {cid}")
            } else {
                format!("some {cid}")
            })
        }
        CheckExpr::InStrings(c, vals) => {
            let (cid, _) = cols.get(&c.to_ascii_lowercase())?;
            let names: Vec<String> = vals
                .iter()
                .map(|v| format!("{table_id}_{cid}_{}", ident(v)))
                .collect();
            Some(format!("{cid} in ({})", names.join(" + ")))
        }
        CheckExpr::Cmp(a, op, b) => {
            let alloy_op = match op.as_str() {
                "<>" => "!=",
                "<=" => "=<",
                other => other,
            };
            let (la, ra) = (emit_atom(a, table_id, cols)?, emit_atom(b, table_id, cols)?);
            Some(format!("({la} {alloy_op} {ra})"))
        }
    }
}

fn emit_atom(
    atom: &CheckAtom,
    table_id: &str,
    cols: &BTreeMap<String, (String, ColKind)>,
) -> Option<String> {
    match atom {
        CheckAtom::Col(c) => {
            let (cid, kind) = cols.get(&c.to_ascii_lowercase())?;
            if matches!(kind, ColKind::Int) {
                Some(format!("int[{cid}]"))
            } else {
                Some(cid.clone())
            }
        }
        CheckAtom::Num(n) => Some(n.to_string()),
        CheckAtom::Str(s) => {
            // Find any enum column containing this value.
            for (cid, kind) in cols.values() {
                if let ColKind::Enum(vals) = kind
                    && vals.iter().any(|v| v == s)
                {
                    return Some(format!("{table_id}_{cid}_{}", ident(s)));
                }
            }
            None
        }
    }
}

/// Imports SQL DDL (`CREATE TABLE` statements) into an Alloy 6 model.
pub fn import_sql(file: &str, sql: &str) -> Result<SqlImport, Vec<Error>> {
    let toks = lex(file, sql).map_err(|e| vec![e])?;
    let mut parser = Parser { file, toks, pos: 0 };
    let tables = parser.parse_all().map_err(|e| vec![e])?;
    if tables.is_empty() {
        return Err(vec![
            Error::with_fix(
                "als.syntax",
                "no CREATE TABLE statements found in SQL input",
                "provide at least one SQL CREATE TABLE statement",
            )
            .at(Place::new(file, 1, 1)),
        ]);
    }

    let mut out = String::from("-- Generated by Elinvar from SQL DDL\n\n");
    let mut uses_bool = false;
    let mut domain_sigs: BTreeSet<String> = BTreeSet::new();
    let mut enums: Vec<(String, Vec<String>)> = Vec::new();
    let table_names: BTreeMap<String, String> = tables
        .iter()
        .map(|t| (t.name.to_ascii_lowercase(), ident(&t.name)))
        .collect();

    for t in &tables {
        let tid = ident(&t.name);
        for c in &t.columns {
            let cid = ident(&c.name);
            match &c.kind {
                ColKind::Bool => uses_bool = true,
                ColKind::Domain => {
                    domain_sigs.insert(format!("{tid}_{cid}_val"));
                }
                ColKind::Enum(vals) => {
                    let ename = format!("{tid}_{cid}_enum");
                    let evs: Vec<String> = vals
                        .iter()
                        .map(|v| format!("{tid}_{cid}_{}", ident(v)))
                        .collect();
                    enums.push((ename, evs));
                }
                ColKind::Int | ColKind::Ref(_) => {}
            }
        }
    }

    if uses_bool {
        out.push_str("enum SqlBool { SqlTrue, SqlFalse }\n\n");
    }
    for (ename, evs) in &enums {
        let _ = writeln!(out, "enum {ename} {{ {} }}", evs.join(", "));
    }
    if !enums.is_empty() {
        out.push('\n');
    }
    for d in &domain_sigs {
        let _ = writeln!(out, "sig {d} {{}}");
    }
    if !domain_sigs.is_empty() {
        out.push('\n');
    }

    let mut facts = Vec::new();
    for t in &tables {
        let tid = ident(&t.name);
        let mut col_map: BTreeMap<String, (String, ColKind)> = BTreeMap::new();
        let mut fields = Vec::new();
        for c in &t.columns {
            let cid = ident(&c.name);
            let mult = if c.not_null { "one" } else { "lone" };
            let target = match &c.kind {
                ColKind::Int => "Int".to_string(),
                ColKind::Bool => "SqlBool".to_string(),
                ColKind::Ref(r) => table_names
                    .get(&r.to_ascii_lowercase())
                    .cloned()
                    .unwrap_or_else(|| ident(r)),
                ColKind::Enum(_) => format!("{tid}_{cid}_enum"),
                ColKind::Domain => format!("{tid}_{cid}_val"),
            };
            fields.push(format!("  {cid}: {mult} {target}"));
            if c.unique {
                facts.push(format!(
                    "fact {tid}_unique_{cid} {{\n  all disj a, b: {tid} | some a.{cid} implies a.{cid} != b.{cid}\n}}"
                ));
            }
            col_map.insert(c.name.to_ascii_lowercase(), (cid, c.kind.clone()));
        }
        let mut check_strs = Vec::new();
        for chk in &t.checks {
            if let Some(s) = emit_check(chk, &tid, &col_map) {
                check_strs.push(s);
            }
        }
        if fields.is_empty() {
            let _ = write!(out, "sig {tid} {{}}");
        } else {
            let _ = write!(out, "sig {tid} {{\n{}\n}}", fields.join(",\n"));
        }
        if check_strs.is_empty() {
            out.push_str("\n\n");
        } else {
            let _ = writeln!(out, " {{\n  {}\n}}\n", check_strs.join("\n  "));
        }
        for (idx, ucols) in t.uniques.iter().enumerate() {
            let mut eqs = Vec::new();
            for u in ucols {
                if let Some((cid, _)) = col_map.get(&u.to_ascii_lowercase()) {
                    eqs.push(format!("some a.{cid} and a.{cid} = b.{cid}"));
                }
            }
            if !eqs.is_empty() {
                facts.push(format!(
                    "fact {tid}_unique_{} {{\n  no disj a, b: {tid} | {}\n}}",
                    idx + 1,
                    eqs.join(" and ")
                ));
            }
        }
    }

    for f in &facts {
        let _ = writeln!(out, "{f}\n");
    }
    out.push_str("run Show {} for 3\n");

    Ok(SqlImport {
        model: out,
        tables: tables.into_iter().map(|t| t.name).collect(),
    })
}
