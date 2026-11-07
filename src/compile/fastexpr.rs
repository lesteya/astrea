//! Expression/statement subset for fast loops: lexer, parser, scope
//! resolution and emission of the `__rt.loop(...)` description.

use std::collections::{HashMap, HashSet};

use super::{py_str, SrcPos, MK_CLOSE, MK_OPEN};

const KEYWORDS: &[&str] = &[
    "False", "None", "True", "and", "as", "assert", "async", "await", "break", "class",
    "continue", "def", "del", "elif", "else", "except", "finally", "for", "from", "global",
    "if", "import", "in", "is", "lambda", "nonlocal", "not", "or", "pass", "raise", "return",
    "try", "while", "with", "yield",
];

fn is_keyword(s: &str) -> bool {
    KEYWORDS.contains(&s)
}

fn is_ident_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

/// Rest of `t` after keyword `kw` when it is followed by a non-identifier char.
pub fn word_prefix<'a>(t: &'a str, kw: &str) -> Option<&'a str> {
    let rest = t.strip_prefix(kw)?;
    match rest.as_bytes().first() {
        Some(&b) if is_ident_byte(b) || b >= 0x80 => None,
        _ => Some(rest),
    }
}

// ---------- AST ----------

#[derive(Debug)]
pub enum FP {
    /// Python source of a string literal (with quotes)
    Lit(String),
    Field(Ex, String, String),
}

#[derive(Debug)]
pub enum Ex {
    Name(String),
    /// Python source of a constant
    Const(String),
    Attr(Box<Ex>, String),
    Item(Box<Ex>, Box<Ex>),
    Call(Box<Ex>, Vec<Ex>, Vec<(String, Ex)>),
    Unary(&'static str, Box<Ex>),
    Bin(&'static str, Box<Ex>, Box<Ex>),
    Cmp(Box<Ex>, Vec<(&'static str, Ex)>),
    And(Vec<Ex>),
    Or(Vec<Ex>),
    If(Box<Ex>, Box<Ex>, Box<Ex>),
    Tuple(Vec<Ex>),
    List(Vec<Ex>),
    Dict(Vec<(Ex, Ex)>),
    F(Vec<FP>),
}

/// Statements; the positions are those of the source expression (`Val`) or
/// statement (`Let`, `For`, `If` branches), for error frames.
#[derive(Debug)]
pub enum FS {
    Lit(String),
    Val(Ex, SrcPos),
    Let(String, Ex, SrcPos),
    For(Vec<String>, Ex, SrcPos, Vec<FS>),
    If(Vec<(Ex, SrcPos, Vec<FS>)>, Option<Vec<FS>>),
    Blk(Vec<FS>),
    Ret(Vec<FS>),
    /// one `yield`
    Y(Vec<FS>),
}

pub enum Head {
    /// `iter_off`: byte offset of the iterable in the statement text
    For { targets: Vec<String>, iter: String, iter_off: usize },
    If(Ex),
    Elif(Ex),
    Else,
    Let(String, Ex),
}

// ---------- lexer ----------

#[derive(Debug, Clone)]
enum FSrc {
    Lit(String),
    Field { expr: String, conv: String, spec: String },
}

#[derive(Debug, Clone)]
enum Tok {
    Name(String),
    Num(String),
    Str(String),
    FStr(char, Vec<FSrc>),
    Op(String),
}

fn digits_us(s: &str, radix: u32) -> bool {
    let b = s.as_bytes();
    if b.is_empty() || b[0] == b'_' || b[b.len() - 1] == b'_' {
        return false;
    }
    let mut prev_us = false;
    for &c in b {
        if c == b'_' {
            if prev_us {
                return false;
            }
            prev_us = true;
        } else {
            if !(c as char).is_digit(radix) {
                return false;
            }
            prev_us = false;
        }
    }
    true
}

fn valid_number(s: &str) -> bool {
    let low = s.to_ascii_lowercase();
    for (p, radix) in [("0x", 16), ("0o", 8), ("0b", 2)] {
        if let Some(rest) = low.strip_prefix(p) {
            let rest = rest.strip_prefix('_').unwrap_or(rest);
            return digits_us(rest, radix);
        }
    }
    let (body, imag) = match low.strip_suffix('j') {
        Some(b) => (b, true),
        None => (low.as_str(), false),
    };
    if body.is_empty() {
        return false;
    }
    let (mant, exp) = match body.split_once('e') {
        Some((m, e)) => (m, Some(e)),
        None => (body, None),
    };
    if let Some(e) = exp {
        let e = e.strip_prefix(['+', '-']).unwrap_or(e);
        if !digits_us(e, 10) {
            return false;
        }
    }
    if let Some((i, f)) = mant.split_once('.') {
        if i.is_empty() && f.is_empty() {
            return false;
        }
        return (i.is_empty() || digits_us(i, 10)) && (f.is_empty() || digits_us(f, 10));
    }
    if !digits_us(mant, 10) {
        return false;
    }
    if exp.is_none() && !imag {
        let digits: String = mant.chars().filter(|c| *c != '_').collect();
        return digits == "0" || digits.chars().all(|c| c == '0') || !digits.starts_with('0');
    }
    true
}

fn lex_fstring(s: &str, start: usize, q: char) -> Option<(usize, Tok)> {
    // `start` is the index of the opening quote
    let mut parts: Vec<FSrc> = Vec::new();
    let mut lit = String::new();
    let mut j = start + 1;
    macro_rules! flush {
        () => {
            if !lit.is_empty() {
                let bs = lit.bytes().rev().take_while(|b| *b == b'\\').count();
                if bs % 2 == 1 {
                    return None;
                }
                parts.push(FSrc::Lit(std::mem::take(&mut lit)));
            }
        };
    }
    loop {
        let c = s[j..].chars().next()?;
        if c == q {
            flush!();
            return Some((j + 1, Tok::FStr(q, parts)));
        }
        match c {
            '\n' | '\r' => return None,
            '\\' => {
                let n = s[j + 1..].chars().next()?;
                if matches!(n, '{' | '}' | 'N' | '\n' | '\r') {
                    return None;
                }
                lit.push('\\');
                lit.push(n);
                j += 1 + n.len_utf8();
            }
            '}' => {
                if s[j + 1..].starts_with('}') {
                    lit.push('}');
                    j += 2;
                } else {
                    return None;
                }
            }
            '{' => {
                if s[j + 1..].starts_with('{') {
                    lit.push('{');
                    j += 2;
                    continue;
                }
                flush!();
                let (nj, expr, conv, spec) = lex_field(s, j + 1, q)?;
                parts.push(FSrc::Field { expr, conv, spec });
                j = nj;
            }
            _ => {
                lit.push(c);
                j += c.len_utf8();
            }
        }
    }
}

/// Parses a replacement field body starting after `{`; returns (index after `}`, expr, conv, spec).
fn lex_field(s: &str, start: usize, q: char) -> Option<(usize, String, String, String)> {
    let mut depth = 0usize;
    let mut j = start;
    let mut prev = '\0';
    let expr_end;
    let mut conv = String::new();
    let mut spec = String::new();
    loop {
        let c = s[j..].chars().next()?;
        match c {
            '\\' | '#' | '\n' | '\r' => return None,
            '"' | '\'' => {
                if c == q {
                    return None;
                }
                if s[j..].starts_with(&c.to_string().repeat(3)) {
                    return None;
                }
                let mut k = j + 1;
                loop {
                    let d = s[k..].chars().next()?;
                    if d == '\\' || d == '\n' {
                        return None;
                    }
                    k += d.len_utf8();
                    if d == c {
                        break;
                    }
                }
                prev = c;
                j = k;
                continue;
            }
            '(' | '[' | '{' => depth += 1,
            ')' | ']' => {
                depth = depth.checked_sub(1)?;
            }
            '}' => {
                if depth == 0 {
                    expr_end = j;
                    break;
                }
                depth -= 1;
            }
            '!' if depth == 0 && !s[j + 1..].starts_with('=') => {
                expr_end = j;
                let rest = &s[j + 1..];
                let mut it = rest.chars();
                let cv = it.next()?;
                if !matches!(cv, 'r' | 's' | 'a') {
                    return None;
                }
                conv.push(cv);
                j += 1 + 1;
                // after conversion: `:` or `}`
                let nc = s[j..].chars().next()?;
                if nc == ':' {
                    let (nj, sp) = lex_spec(s, j + 1, q)?;
                    spec = sp;
                    j = nj;
                    return finish_field(s, start, expr_end, j, conv, spec);
                } else if nc == '}' {
                    return finish_field(s, start, expr_end, j + 1, conv, spec);
                }
                return None;
            }
            ':' if depth == 0 => {
                expr_end = j;
                let (nj, sp) = lex_spec(s, j + 1, q)?;
                return finish_field(s, start, expr_end, nj, conv, sp);
            }
            '=' if depth == 0 => {
                let next_eq = s[j + 1..].starts_with('=');
                if !next_eq && !matches!(prev, '<' | '>' | '!' | '=') {
                    return None;
                }
            }
            _ => {}
        }
        prev = c;
        j += c.len_utf8();
    }
    finish_field(s, start, expr_end, expr_end + 1, conv, spec)
}

fn lex_spec(s: &str, start: usize, q: char) -> Option<(usize, String)> {
    let mut j = start;
    loop {
        let c = s[j..].chars().next()?;
        match c {
            '}' => return Some((j + 1, s[start..j].to_string())),
            '{' | '\\' | '\n' | '\r' => return None,
            _ if c == q => return None,
            _ => j += c.len_utf8(),
        }
    }
}

fn finish_field(
    s: &str,
    start: usize,
    expr_end: usize,
    next: usize,
    conv: String,
    spec: String,
) -> Option<(usize, String, String, String)> {
    let expr = s[start..expr_end].trim().to_string();
    if expr.is_empty() {
        return None;
    }
    Some((next, expr, conv, spec))
}

const OPS3: &[&str] = &["**=", "//=", ">>=", "<<=", "..."];
const OPS2: &[&str] = &[
    "**", "//", "==", "!=", "<=", ">=", "->", ":=", "+=", "-=", "*=", "/=", "%=", "&=", "|=",
    "^=", "@=", "<<", ">>", "<>",
];
const OPS1: &str = "+-*/%@&|^~<>=()[]{},.:;!";

fn lex(s: &str) -> Option<(Vec<Tok>, Vec<(usize, usize)>)> {
    let b = s.as_bytes();
    let mut toks = Vec::new();
    let mut spans = Vec::new();
    let mut i = 0;
    while i < b.len() {
        let c = b[i];
        let start = i;
        if c == 0xEF && s.is_char_boundary(i) && s[i..].starts_with(MK_OPEN) {
            // position marker: not part of the code
            i = s[i..].find(MK_CLOSE).map_or(b.len(), |j| i + j + MK_CLOSE.len_utf8());
            continue;
        }
        match c {
            b' ' | b'\t' | b'\n' | b'\r' | 0x0c => i += 1,
            b'\\' if b.get(i + 1) == Some(&b'\n') => i += 2,
            b'\\' if b.get(i + 1) == Some(&b'\r') && b.get(i + 2) == Some(&b'\n') => i += 3,
            b'#' => {
                while i < b.len() && b[i] != b'\n' {
                    i += 1;
                }
            }
            b'0'..=b'9' | b'.' if c != b'.' || b.get(i + 1).map_or(false, |d| d.is_ascii_digit()) => {
                let hex = b.get(i) == Some(&b'0') && matches!(b.get(i + 1), Some(b'x') | Some(b'X'));
                while i < b.len() {
                    let d = b[i];
                    if d.is_ascii_alphanumeric() || d == b'_' || d == b'.' {
                        i += 1;
                    } else if (d == b'+' || d == b'-')
                        && !hex
                        && matches!(b[i - 1], b'e' | b'E')
                    {
                        i += 1;
                    } else {
                        break;
                    }
                }
                let text = &s[start..i];
                if !valid_number(text) {
                    return None;
                }
                toks.push(Tok::Num(text.to_string()));
                spans.push((start, i));
            }
            b'a'..=b'z' | b'A'..=b'Z' | b'_' => {
                while i < b.len() && is_ident_byte(b[i]) {
                    i += 1;
                }
                // a non-ASCII identifier is not in the subset (a marker may follow)
                if i < b.len() && b[i] >= 0x80 && !s[i..].starts_with(MK_OPEN) {
                    return None;
                }
                let word = &s[start..i];
                if i < b.len() && (b[i] == b'"' || b[i] == b'\'') {
                    let lw = word.to_ascii_lowercase();
                    if matches!(lw.as_str(), "r" | "u" | "b" | "f" | "br" | "rb" | "fr" | "rf") {
                        let (end, tok) = lex_string(s, start, i, &lw)?;
                        toks.push(tok);
                        spans.push((start, end));
                        i = end;
                        continue;
                    }
                }
                toks.push(Tok::Name(word.to_string()));
                spans.push((start, i));
            }
            b'"' | b'\'' => {
                let (end, tok) = lex_string(s, start, i, "")?;
                toks.push(tok);
                spans.push((start, end));
                i = end;
            }
            _ if c >= 0x80 => return None,
            _ => {
                let rest = &s[i..];
                let op = OPS3
                    .iter()
                    .chain(OPS2.iter())
                    .find(|o| rest.starts_with(**o))
                    .map(|o| o.to_string())
                    .or_else(|| {
                        if OPS1.as_bytes().contains(&c) {
                            Some((c as char).to_string())
                        } else {
                            None
                        }
                    })?;
                i += op.len();
                toks.push(Tok::Op(op));
                spans.push((start, i));
            }
        }
    }
    Some((toks, spans))
}

/// `start`: token start (prefix included); `qi`: index of the opening quote.
fn lex_string(s: &str, start: usize, qi: usize, prefix: &str) -> Option<(usize, Tok)> {
    let b = s.as_bytes();
    let q = b[qi];
    let is_f = prefix.contains('f');
    if is_f && prefix != "f" {
        return None;
    }
    let triple = b.get(qi + 1) == Some(&q) && b.get(qi + 2) == Some(&q);
    if is_f {
        if triple {
            return None;
        }
        let (end, tok) = lex_fstring(s, qi, q as char)?;
        return Some((end, tok));
    }
    let mut j = qi + if triple { 3 } else { 1 };
    loop {
        let c = *b.get(j)?;
        if c == b'\\' {
            b.get(j + 1)?;
            j += 2;
            continue;
        }
        if triple {
            if c == q && b.get(j + 1) == Some(&q) && b.get(j + 2) == Some(&q) {
                j += 3;
                break;
            }
        } else {
            if c == q {
                j += 1;
                break;
            }
            if c == b'\n' {
                return None;
            }
        }
        j += 1;
    }
    Some((j, Tok::Str(s[start..j].to_string())))
}

// ---------- parser ----------

struct P {
    toks: Vec<Tok>,
    i: usize,
    depth: usize,
}

fn is_internal_name(n: &str) -> bool {
    n == "__rt" || n.starts_with("_astrea_")
}

pub fn valid_binding_name(n: &str) -> bool {
    n.bytes().all(is_ident_byte)
        && !n.as_bytes()[0].is_ascii_digit()
        && !is_keyword(n)
        && !is_internal_name(n)
        && !n.starts_with("__astrea")
}

impl P {
    fn peek(&self) -> Option<&Tok> {
        self.toks.get(self.i)
    }
    fn peek_at(&self, k: usize) -> Option<&Tok> {
        self.toks.get(self.i + k)
    }
    fn is_op(&self, o: &str) -> bool {
        matches!(self.peek(), Some(Tok::Op(x)) if x == o)
    }
    fn is_name(&self, n: &str) -> bool {
        matches!(self.peek(), Some(Tok::Name(x)) if x == n)
    }
    fn eat_op(&mut self, o: &str) -> bool {
        if self.is_op(o) {
            self.i += 1;
            true
        } else {
            false
        }
    }
    fn eat_name(&mut self, n: &str) -> bool {
        if self.is_name(n) {
            self.i += 1;
            true
        } else {
            false
        }
    }

    fn enter(&mut self) -> Option<()> {
        self.depth += 1;
        if self.depth > 60 {
            None
        } else {
            Some(())
        }
    }

    fn expr(&mut self) -> Option<Ex> {
        self.enter()?;
        let r = self.ternary();
        self.depth -= 1;
        r
    }

    fn ternary(&mut self) -> Option<Ex> {
        let body = self.or_expr()?;
        if self.eat_name("if") {
            let cond = self.or_expr()?;
            if !self.eat_name("else") {
                return None;
            }
            let other = self.expr()?;
            return Some(Ex::If(Box::new(cond), Box::new(body), Box::new(other)));
        }
        Some(body)
    }

    fn or_expr(&mut self) -> Option<Ex> {
        let first = self.and_expr()?;
        if !self.is_name("or") {
            return Some(first);
        }
        let mut v = vec![first];
        while self.eat_name("or") {
            v.push(self.and_expr()?);
        }
        Some(Ex::Or(v))
    }

    fn and_expr(&mut self) -> Option<Ex> {
        let first = self.not_expr()?;
        if !self.is_name("and") {
            return Some(first);
        }
        let mut v = vec![first];
        while self.eat_name("and") {
            v.push(self.not_expr()?);
        }
        Some(Ex::And(v))
    }

    fn not_expr(&mut self) -> Option<Ex> {
        if self.eat_name("not") {
            self.enter()?;
            let e = self.not_expr();
            self.depth -= 1;
            return Some(Ex::Unary("not", Box::new(e?)));
        }
        self.comparison()
    }

    fn cmp_op(&mut self) -> Option<&'static str> {
        let op = match self.peek()? {
            Tok::Op(o) => match o.as_str() {
                "==" => "==",
                "!=" => "!=",
                "<" => "<",
                "<=" => "<=",
                ">" => ">",
                ">=" => ">=",
                _ => return None,
            },
            Tok::Name(n) if n == "in" => "in",
            Tok::Name(n) if n == "not" => {
                if matches!(self.peek_at(1), Some(Tok::Name(x)) if x == "in") {
                    self.i += 1;
                    "not in"
                } else {
                    return None;
                }
            }
            Tok::Name(n) if n == "is" => {
                if matches!(self.peek_at(1), Some(Tok::Name(x)) if x == "not") {
                    self.i += 1;
                    "is not"
                } else {
                    "is"
                }
            }
            _ => return None,
        };
        self.i += 1;
        Some(op)
    }

    fn comparison(&mut self) -> Option<Ex> {
        let first = self.arith()?;
        let mut rest = Vec::new();
        while let Some(op) = self.cmp_op() {
            rest.push((op, self.arith()?));
        }
        if rest.is_empty() {
            Some(first)
        } else {
            Some(Ex::Cmp(Box::new(first), rest))
        }
    }

    fn arith(&mut self) -> Option<Ex> {
        let mut l = self.term()?;
        loop {
            let op = if self.is_op("+") {
                "+"
            } else if self.is_op("-") {
                "-"
            } else {
                return Some(l);
            };
            self.i += 1;
            let r = self.term()?;
            l = Ex::Bin(op, Box::new(l), Box::new(r));
        }
    }

    fn term(&mut self) -> Option<Ex> {
        let mut l = self.factor()?;
        loop {
            let op = match self.peek() {
                Some(Tok::Op(o)) => match o.as_str() {
                    "*" => "*",
                    "/" => "/",
                    "//" => "//",
                    "%" => "%",
                    _ => return Some(l),
                },
                _ => return Some(l),
            };
            self.i += 1;
            let r = self.factor()?;
            l = Ex::Bin(op, Box::new(l), Box::new(r));
        }
    }

    fn factor(&mut self) -> Option<Ex> {
        let op = if self.is_op("-") {
            Some("-")
        } else if self.is_op("+") {
            Some("+")
        } else {
            None
        };
        if let Some(op) = op {
            self.i += 1;
            self.enter()?;
            let e = self.factor();
            self.depth -= 1;
            return Some(Ex::Unary(op, Box::new(e?)));
        }
        self.power()
    }

    fn power(&mut self) -> Option<Ex> {
        let base = self.primary()?;
        if self.eat_op("**") {
            let exp = self.factor()?;
            return Some(Ex::Bin("**", Box::new(base), Box::new(exp)));
        }
        Some(base)
    }

    fn primary(&mut self) -> Option<Ex> {
        let mut e = self.atom()?;
        loop {
            if self.eat_op(".") {
                match self.peek()? {
                    Tok::Name(n) if !is_keyword(n) => {
                        let n = n.clone();
                        self.i += 1;
                        e = Ex::Attr(Box::new(e), n);
                    }
                    _ => return None,
                }
            } else if self.eat_op("[") {
                let k = self.expr()?;
                if !self.eat_op("]") {
                    return None;
                }
                e = Ex::Item(Box::new(e), Box::new(k));
            } else if self.eat_op("(") {
                let (args, kws) = self.call_args()?;
                e = Ex::Call(Box::new(e), args, kws);
            } else {
                return Some(e);
            }
        }
    }

    fn call_args(&mut self) -> Option<(Vec<Ex>, Vec<(String, Ex)>)> {
        let mut args = Vec::new();
        let mut kws: Vec<(String, Ex)> = Vec::new();
        loop {
            if self.eat_op(")") {
                return Some((args, kws));
            }
            let kw = match (self.peek(), self.peek_at(1)) {
                (Some(Tok::Name(n)), Some(Tok::Op(o))) if o == "=" => Some(n.clone()),
                _ => None,
            };
            if let Some(name) = kw {
                if is_keyword(&name) || kws.iter().any(|(k, _)| *k == name) {
                    return None;
                }
                self.i += 2;
                let v = self.expr()?;
                kws.push((name, v));
            } else {
                if !kws.is_empty() {
                    return None;
                }
                args.push(self.expr()?);
            }
            if self.eat_op(",") {
                continue;
            }
            if self.eat_op(")") {
                return Some((args, kws));
            }
            return None;
        }
    }

    fn atom(&mut self) -> Option<Ex> {
        let tok = self.peek()?.clone();
        match tok {
            Tok::Num(n) => {
                self.i += 1;
                Some(Ex::Const(n))
            }
            Tok::Str(first) => {
                self.i += 1;
                let mut text = first;
                while let Some(Tok::Str(more)) = self.peek() {
                    text.push(' ');
                    text.push_str(more);
                    self.i += 1;
                }
                if matches!(self.peek(), Some(Tok::FStr(..))) {
                    return None;
                }
                Some(Ex::Const(text))
            }
            Tok::FStr(q, parts) => {
                self.i += 1;
                if matches!(self.peek(), Some(Tok::Str(_)) | Some(Tok::FStr(..))) {
                    return None;
                }
                let mut out = Vec::new();
                for p in parts {
                    match p {
                        FSrc::Lit(l) => out.push(FP::Lit(format!("{q}{l}{q}"))),
                        FSrc::Field { expr, conv, spec } => {
                            let e = parse_expr_depth(&expr, self.depth + 1)?;
                            out.push(FP::Field(e, conv, spec));
                        }
                    }
                }
                Some(Ex::F(out))
            }
            Tok::Name(n) => {
                self.i += 1;
                match n.as_str() {
                    "None" | "True" | "False" => Some(Ex::Const(n)),
                    _ if is_keyword(&n) => None,
                    _ if is_internal_name(&n) => Some(Ex::Const(n)),
                    _ if n.starts_with("__astrea") => None,
                    _ => Some(Ex::Name(n)),
                }
            }
            Tok::Op(o) => match o.as_str() {
                "(" => {
                    self.i += 1;
                    if self.eat_op(")") {
                        return Some(Ex::Tuple(Vec::new()));
                    }
                    let first = self.expr()?;
                    if self.eat_op(")") {
                        return Some(first);
                    }
                    if !self.is_op(",") {
                        return None;
                    }
                    let mut items = vec![first];
                    while self.eat_op(",") {
                        if self.is_op(")") {
                            break;
                        }
                        items.push(self.expr()?);
                    }
                    if !self.eat_op(")") {
                        return None;
                    }
                    Some(Ex::Tuple(items))
                }
                "[" => {
                    self.i += 1;
                    let mut items = Vec::new();
                    loop {
                        if self.eat_op("]") {
                            return Some(Ex::List(items));
                        }
                        items.push(self.expr()?);
                        if self.eat_op(",") {
                            continue;
                        }
                        if self.eat_op("]") {
                            return Some(Ex::List(items));
                        }
                        return None;
                    }
                }
                "{" => {
                    self.i += 1;
                    let mut items = Vec::new();
                    loop {
                        if self.eat_op("}") {
                            return Some(Ex::Dict(items));
                        }
                        let k = self.expr()?;
                        if !self.eat_op(":") {
                            return None;
                        }
                        let v = self.expr()?;
                        items.push((k, v));
                        if self.eat_op(",") {
                            continue;
                        }
                        if self.eat_op("}") {
                            return Some(Ex::Dict(items));
                        }
                        return None;
                    }
                }
                _ => None,
            },
        }
    }
}

fn parse_expr_depth(src: &str, depth: usize) -> Option<Ex> {
    let (toks, _) = lex(src)?;
    let mut p = P { toks, i: 0, depth };
    let e = p.expr()?;
    if p.i != p.toks.len() {
        return None;
    }
    Some(e)
}

pub fn parse_expr(src: &str) -> Option<Ex> {
    parse_expr_depth(src, 0)
}

/// `Some(None)`: nothing but whitespace/comments; `None`: not in the subset.
pub fn parse_operand(src: &str) -> Option<Option<Ex>> {
    let (toks, _) = lex(src)?;
    if toks.is_empty() {
        return Some(None);
    }
    parse_expr_depth(src, 0).map(Some)
}

fn parse_toks(toks: Vec<Tok>) -> Option<Ex> {
    let mut p = P { toks, i: 0, depth: 0 };
    let e = p.expr()?;
    if p.i != p.toks.len() {
        return None;
    }
    Some(e)
}

/// Classify a compound/assignment statement (header text incl. trailing `:`).
pub fn classify(text: &str) -> Option<Head> {
    let (toks, spans) = lex(text)?;
    let first = match toks.first()? {
        Tok::Name(n) => n.clone(),
        _ => return None,
    };
    let last_is_colon = matches!(toks.last(), Some(Tok::Op(o)) if o == ":");
    match first.as_str() {
        "for" => {
            if !last_is_colon {
                return None;
            }
            let mut p = P { toks: toks.clone(), i: 1, depth: 0 };
            let mut targets: Vec<String> = Vec::new();
            let paren = p.eat_op("(");
            loop {
                match p.peek()? {
                    Tok::Name(n) => {
                        targets.push(n.clone());
                        p.i += 1;
                    }
                    _ => return None,
                }
                if p.eat_op(",") {
                    if paren && p.is_op(")") && targets.len() > 1 {
                        break;
                    }
                    continue;
                }
                break;
            }
            if paren && !p.eat_op(")") {
                return None;
            }
            if targets.len() == 1 && !paren && toks.get(2).map_or(false, |t| matches!(t, Tok::Op(o) if o == ",")) {
                return None;
            }
            if !p.is_name("in") {
                return None;
            }
            let in_idx = p.i;
            let uniq: HashSet<&String> = targets.iter().collect();
            if uniq.len() != targets.len() || !targets.iter().all(|t| valid_binding_name(t)) {
                return None;
            }
            let last = toks.len() - 1;
            if in_idx + 1 >= last {
                return None;
            }
            let raw = &text[spans[in_idx].1..spans[last].0];
            let iter = raw.trim();
            let iter_off = spans[in_idx].1 + (raw.len() - raw.trim_start().len());
            Some(Head::For { targets, iter: iter.to_string(), iter_off })
        }
        "if" | "elif" => {
            if !last_is_colon || toks.len() < 3 {
                return None;
            }
            let e = parse_toks(toks[1..toks.len() - 1].to_vec())?;
            Some(if first == "if" { Head::If(e) } else { Head::Elif(e) })
        }
        "else" => {
            if toks.len() == 2 && last_is_colon {
                Some(Head::Else)
            } else {
                None
            }
        }
        n => {
            if !valid_binding_name(n) {
                return None;
            }
            match toks.get(1) {
                Some(Tok::Op(o)) if o == "=" && toks.len() > 2 => {
                    let e = parse_toks(toks[2..].to_vec())?;
                    Some(Head::Let(n.to_string(), e))
                }
                _ => None,
            }
        }
    }
}

// ---------- scope resolution + emission ----------

pub struct Emitted {
    pub slot_names: Vec<String>,
    pub outer_names: Vec<String>,
    pub targets: Vec<usize>,
    pub body: String,
    pub bound: HashSet<String>,
}

struct Frame {
    fnid: usize,
    names: HashMap<String, usize>,
}

struct R {
    slot_names: Vec<String>,
    outer: Vec<String>,
    frames: Vec<Frame>,
    scopes: Vec<HashSet<String>>,
    fn_stack: Vec<usize>,
    /// unbound names are module globals (component bodies) instead of loop captures
    globals: bool,
}

enum Res {
    Slot(usize),
    Outer(usize),
    Global,
}

fn collect_bound(list: &[FS], into: &mut HashSet<String>) {
    for s in list {
        match s {
            FS::Let(n, _, _) => {
                into.insert(n.clone());
            }
            FS::For(ts, _, _, body) => {
                into.extend(ts.iter().cloned());
                collect_bound(body, into);
            }
            FS::If(branches, els) => {
                for (_, _, b) in branches {
                    collect_bound(b, into);
                }
                if let Some(b) = els {
                    collect_bound(b, into);
                }
            }
            _ => {}
        }
    }
}

/// Trailing `,line,col,end` of a statement description (empty when unknown).
fn pos_src(p: &SrcPos) -> String {
    if p.line == 0 {
        return String::new();
    }
    format!(",{},{},{}", p.line, p.col, p.end)
}

fn tuple_src(items: &[String]) -> String {
    if items.is_empty() {
        "()".to_string()
    } else {
        format!("({},)", items.join(","))
    }
}

impl R {
    fn lookup(&mut self, n: &str) -> Option<Res> {
        for &f in self.fn_stack.iter().rev() {
            for fr in self.frames.iter().rev().filter(|fr| fr.fnid == f) {
                if let Some(&s) = fr.names.get(n) {
                    return Some(Res::Slot(s));
                }
            }
            if self.scopes[f].contains(n) {
                return None;
            }
        }
        if self.globals {
            return Some(Res::Global);
        }
        let idx = match self.outer.iter().position(|o| o == n) {
            Some(i) => i,
            None => {
                self.outer.push(n.to_string());
                self.outer.len() - 1
            }
        };
        Some(Res::Outer(idx))
    }

    /// Slot of `name` when it is already bound and visible in the current function scope.
    fn current_slot(&self, name: &str) -> Option<usize> {
        let f = *self.fn_stack.last()?;
        self.frames
            .iter()
            .rev()
            .filter(|fr| fr.fnid == f)
            .find_map(|fr| fr.names.get(name).copied())
    }

    fn bind_slot(&mut self, name: &str) -> usize {
        match self.current_slot(name) {
            Some(s) => s,
            None => self.new_slot(name),
        }
    }

    fn new_slot(&mut self, name: &str) -> usize {
        self.slot_names.push(name.to_string());
        self.slot_names.len() - 1
    }

    fn exs(&mut self, es: &[Ex]) -> Option<Vec<String>> {
        es.iter().map(|e| self.ex(e)).collect()
    }

    fn ex(&mut self, e: &Ex) -> Option<String> {
        Some(match e {
            Ex::Name(n) => match self.lookup(n)? {
                Res::Slot(i) => format!("(\"v\",{i})"),
                Res::Outer(i) => format!("(\"o\",{i})"),
                Res::Global => format!("(\"g\",{})", py_str(n)),
            },
            Ex::Const(c) => format!("(\"k\",{c})"),
            Ex::Attr(e, n) => format!("(\"a\",{},{})", self.ex(e)?, py_str(n)),
            Ex::Item(e, k) => format!("(\"i\",{},{})", self.ex(e)?, self.ex(k)?),
            Ex::Call(f, args, kws) => {
                let f = self.ex(f)?;
                let args = self.exs(args)?;
                let mut kv = Vec::new();
                for (k, v) in kws {
                    kv.push(format!("({},{})", py_str(k), self.ex(v)?));
                }
                format!("(\"c\",{f},{},{})", tuple_src(&args), tuple_src(&kv))
            }
            Ex::Unary(op, e) => format!("(\"u\",{},{})", py_str(op), self.ex(e)?),
            Ex::Bin(op, l, r) => format!("(\"b\",{},{},{})", py_str(op), self.ex(l)?, self.ex(r)?),
            Ex::Cmp(first, rest) => {
                let f = self.ex(first)?;
                let mut rs = Vec::new();
                for (op, e) in rest {
                    rs.push(format!("({},{})", py_str(op), self.ex(e)?));
                }
                format!("(\"cmp\",{f},{})", tuple_src(&rs))
            }
            Ex::And(es) => format!("(\"and\",{})", tuple_src(&self.exs(es)?)),
            Ex::Or(es) => format!("(\"or\",{})", tuple_src(&self.exs(es)?)),
            Ex::If(c, t, f) => format!("(\"if\",{},{},{})", self.ex(c)?, self.ex(t)?, self.ex(f)?),
            Ex::Tuple(es) => format!("(\"tuple\",{})", tuple_src(&self.exs(es)?)),
            Ex::List(es) => format!("(\"list\",{})", tuple_src(&self.exs(es)?)),
            Ex::Dict(items) => {
                let mut kv = Vec::new();
                for (k, v) in items {
                    kv.push(format!("({},{})", self.ex(k)?, self.ex(v)?));
                }
                format!("(\"dict\",{})", tuple_src(&kv))
            }
            Ex::F(parts) => {
                let mut ps = Vec::new();
                for p in parts {
                    match p {
                        FP::Lit(l) => ps.push(l.clone()),
                        FP::Field(e, conv, spec) => {
                            ps.push(format!("({},{},{})", self.ex(e)?, py_str(conv), py_str(spec)))
                        }
                    }
                }
                format!("(\"f\",{})", tuple_src(&ps))
            }
        })
    }

    /// Emits a statement list inside a fresh frame of the current function scope.
    fn list(&mut self, list: &[FS], preset: Option<HashMap<String, usize>>) -> Option<String> {
        let fnid = *self.fn_stack.last().unwrap();
        self.frames.push(Frame { fnid, names: preset.unwrap_or_default() });
        let mut out = Vec::new();
        let mut seen_non_let = false;
        for s in list {
            if let FS::Let(..) = s {
                if seen_non_let {
                    return None;
                }
            } else {
                seen_non_let = true;
            }
            out.push(self.stmt(s)?);
        }
        self.frames.pop();
        Some(tuple_src(&out))
    }

    fn stmt(&mut self, s: &FS) -> Option<String> {
        Some(match s {
            FS::Lit(h) => format!("(\"lit\",{})", py_str(h)),
            FS::Val(e, p) => format!("(\"val\",{}{})", self.ex(e)?, pos_src(p)),
            FS::Let(n, e, p) => {
                let rhs = self.ex(e)?;
                let slot = self.bind_slot(n);
                self.frames.last_mut().unwrap().names.insert(n.clone(), slot);
                format!("(\"let\",{slot},{rhs}{})", pos_src(p))
            }
            FS::For(targets, iter, p, body) => {
                let it = self.ex(iter)?;
                let slots: Vec<usize> = targets.iter().map(|t| self.bind_slot(t)).collect();
                let names: HashMap<String, usize> =
                    targets.iter().cloned().zip(slots.iter().copied()).collect();
                let b = self.list(body, Some(names))?;
                let sl: Vec<String> = slots.iter().map(|s| s.to_string()).collect();
                format!("(\"for\",{},{it},{b}{})", tuple_src(&sl), pos_src(p))
            }
            FS::If(branches, els) => {
                let mut bs = Vec::new();
                for (c, p, b) in branches {
                    let c = self.ex(c)?;
                    bs.push(format!("({c},{}{})", self.list(b, None)?, pos_src(p)));
                }
                let e = match els {
                    Some(b) => self.list(b, None)?,
                    None => "None".to_string(),
                };
                format!("(\"if\",{},{e})", tuple_src(&bs))
            }
            FS::Blk(body) => {
                let id = self.scopes.len();
                let mut bound = HashSet::new();
                collect_bound(body, &mut bound);
                self.scopes.push(bound);
                self.fn_stack.push(id);
                let b = self.list(body, None);
                self.fn_stack.pop();
                format!("(\"blk\",{})", b?)
            }
            FS::Ret(body) | FS::Y(body) => {
                let kind = if matches!(s, FS::Ret(_)) { "ret" } else { "y" };
                let mut out = Vec::new();
                for s in body {
                    out.push(self.stmt(s)?);
                }
                format!("(\"{kind}\",{})", tuple_src(&out))
            }
        })
    }
}

pub fn emit_loop(targets: &[String], body: &[FS]) -> Option<Emitted> {
    let mut bound: HashSet<String> = targets.iter().cloned().collect();
    collect_bound(body, &mut bound);
    let mut r = R {
        slot_names: Vec::new(),
        outer: Vec::new(),
        frames: Vec::new(),
        scopes: vec![bound.clone()],
        fn_stack: vec![0],
        globals: false,
    };
    let slots: Vec<usize> = targets.iter().map(|t| r.new_slot(t)).collect();
    let names: HashMap<String, usize> = targets.iter().cloned().zip(slots.iter().copied()).collect();
    let body_src = r.list(body, Some(names))?;
    Some(Emitted {
        slot_names: r.slot_names,
        outer_names: r.outer,
        targets: slots,
        body: body_src,
        bound,
    })
}

pub struct BodyParam {
    pub name: String,
    pub default: Option<Ex>,
}

pub struct EmittedBody {
    pub slot_names: Vec<String>,
    /// `((name, slot, default_desc_or_None), ...)`
    pub params: String,
    pub attrs_slot: Option<usize>,
    pub body: String,
}

/// Describe a whole component body: slot 0 is `ctx`, params follow in
/// declaration order, then the `**attrs` slot.
pub fn emit_body(params: &[BodyParam], attrs: Option<&str>, body: &[FS]) -> Option<EmittedBody> {
    let mut names: Vec<&str> = params.iter().map(|p| p.name.as_str()).collect();
    if let Some(a) = attrs {
        names.push(a);
    }
    if !names.iter().all(|n| valid_binding_name(n)) {
        return None;
    }
    let uniq: HashSet<&&str> = names.iter().collect();
    if uniq.len() != names.len() {
        return None;
    }
    let mut bound: HashSet<String> = names.iter().map(|n| n.to_string()).collect();
    bound.insert("ctx".to_string());
    collect_bound(body, &mut bound);
    let mut r = R {
        slot_names: Vec::new(),
        outer: Vec::new(),
        frames: vec![Frame { fnid: 0, names: HashMap::new() }],
        scopes: vec![bound],
        fn_stack: vec![0],
        globals: true,
    };
    let ctx = r.new_slot("ctx");
    r.frames[0].names.insert("ctx".to_string(), ctx);
    let mut pslots = Vec::new();
    for p in params {
        let default = match &p.default {
            Some(d) => r.ex(d)?,
            None => "None".to_string(),
        };
        let slot = r.new_slot(&p.name);
        r.frames[0].names.insert(p.name.clone(), slot);
        pslots.push(format!("({},{slot},{default})", py_str(&p.name)));
    }
    let attrs_slot = match attrs {
        Some(a) => {
            let slot = r.new_slot(a);
            r.frames[0].names.insert(a.to_string(), slot);
            Some(slot)
        }
        None => None,
    };
    let body_src = r.list(body, None)?;
    Some(EmittedBody {
        slot_names: r.slot_names,
        params: tuple_src(&pslots),
        attrs_slot,
        body: body_src,
    })
}
