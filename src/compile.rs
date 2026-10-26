use pyo3::prelude::*;
use pyo3::types::PyDict;

use crate::fastexpr::{self, Head, FS};
use crate::CompileError;

// ---------- error ----------

#[derive(Debug)]
pub struct CErr {
    line: usize,
    col: usize,
    msg: String,
}

impl CErr {
    fn new(line: usize, col: usize, msg: impl Into<String>) -> Self {
        CErr { line, col, msg: msg.into() }
    }
}

type CResult<T> = Result<T, CErr>;

const VOID_TAGS: &[&str] = &[
    "area", "base", "br", "col", "embed", "hr", "img", "input", "link", "meta",
    "source", "track", "wbr",
];

const EXPR_KEYWORDS: &[&str] = &[
    "return", "yield", "in", "is", "not", "and", "or", "if", "elif", "else",
    "while", "for", "case", "from", "import", "as", "with", "assert", "del",
    "raise", "except", "finally", "match", "try",
];

/// One piece of markup content: static HTML, a Python expression, or a
/// call of a hoisted `#!python:` block (`*__astrea_blkN()` or `__astrea_blkN()`).
#[derive(Debug, Clone)]
enum Part {
    Lit(String),
    Expr(String),
    Block { call: String, src: String, first_line: usize },
}

fn push_part(parts: &mut Vec<Part>, p: Part) {
    if let (Part::Lit(add), Some(Part::Lit(last))) = (&p, parts.last_mut()) {
        last.push_str(add);
        return;
    }
    parts.push(p);
}

fn extend_parts(parts: &mut Vec<Part>, more: Vec<Part>) {
    for p in more {
        push_part(parts, p);
    }
}

/// Valid Python double-quoted string literal.
pub fn py_str(s: &str) -> String {
    let mut o = String::with_capacity(s.len() + 2);
    o.push('"');
    for c in s.chars() {
        match c {
            '\\' => o.push_str("\\\\"),
            '"' => o.push_str("\\\""),
            '\n' => o.push_str("\\n"),
            '\r' => o.push_str("\\r"),
            '\t' => o.push_str("\\t"),
            c if (c as u32) < 0x20 || (c as u32) == 0x7f || (0x80..=0x9f).contains(&(c as u32)) => {
                o.push_str(&format!("\\x{:02x}", c as u32))
            }
            '\u{2028}' | '\u{2029}' => o.push_str(&format!("\\u{:04x}", c as u32)),
            c => o.push(c),
        }
    }
    o.push('"');
    o
}

fn pybool(b: bool) -> &'static str {
    if b {
        "True"
    } else {
        "False"
    }
}

fn is_js_name(aname: &str) -> bool {
    aname.starts_with("on")
        || aname.starts_with("hx-on")
        || aname.starts_with("x-")
        || aname.starts_with(':')
        || aname.starts_with('@')
}

fn dedent(text: &str) -> String {
    let mut min_indent = usize::MAX;
    for line in text.lines() {
        if line.trim().is_empty() {
            continue;
        }
        let n: usize = line.chars().take_while(|c| *c == ' ').count();
        min_indent = min_indent.min(n);
    }
    if min_indent == usize::MAX || min_indent == 0 {
        return text.to_string();
    }
    let mut out = text
        .lines()
        .map(|l| if l.trim().is_empty() { String::new() } else { l.get(min_indent..).unwrap_or(l).to_string() })
        .collect::<Vec<_>>()
        .join("\n");
    if text.ends_with('\n') {
        out.push('\n');
    }
    out
}

/// Scanner over one piece of source text (whole file body, or a `#!python:`
/// block). Positions are byte offsets + line/col for diagnostics.
struct Src<'a> {
    text: &'a str,
    pos: usize,
    line: usize,
    col: usize,
    gen_counter: usize,
    /// pending `def` blocks (physical lines, indent-relative) to be hoisted
    /// before the current statement / current child-generator line
    defs: Vec<Vec<String>>,
    /// interned `__rt.safe("...")` literals → module-level `_astrea_cN` constants
    consts: Vec<String>,
    /// interned templates: (module-level name, right-hand side source)
    tmpls: Vec<(String, String)>,
    /// interned fast-loop templates: (module-level name, `__rt.loop(...)` source)
    loops: Vec<(String, String)>,
    fast: bool,
    imported: std::collections::HashSet<String>,
    import_all: bool,
    self_name: String,
}

impl<'a> Src<'a> {
    fn err(&self, msg: impl Into<String>) -> CErr {
        CErr::new(self.line, self.col, msg)
    }
    fn err_at(&self, line: usize, col: usize, msg: impl Into<String>) -> CErr {
        CErr::new(line, col, msg)
    }
    fn rest(&self) -> &'a str {
        &self.text[self.pos..]
    }
    fn starts(&self, s: &str) -> bool {
        self.rest().starts_with(s)
    }
    fn peek(&self) -> Option<char> {
        self.rest().chars().next()
    }
    fn peek_n(&self, n: usize) -> Option<char> {
        self.rest().chars().nth(n)
    }
    fn bump(&mut self) -> Option<char> {
        let c = self.peek()?;
        self.pos += c.len_utf8();
        if c == '\n' {
            self.line += 1;
            self.col = 1;
        } else {
            self.col += 1;
        }
        Some(c)
    }
    fn bump_n(&mut self, n: usize) {
        for _ in 0..n {
            self.bump();
        }
    }
    fn skip_ws_inline(&mut self) {
        while matches!(self.peek(), Some(' ') | Some('\t')) {
            self.bump();
        }
    }
    fn skip_ws(&mut self) {
        while matches!(self.peek(), Some(' ') | Some('\t') | Some('\n')) {
            self.bump();
        }
    }
    fn at_line_start(&self) -> bool {
        let before = &self.text[..self.pos];
        match before.rfind('\n') {
            None => before.chars().all(|c| c == ' ' || c == '\t'),
            Some(i) => before[i + 1..].chars().all(|c| c == ' ' || c == '\t'),
        }
    }
    /// Indent (in columns) of the line containing `pos`, measured forward
    /// from the line start.
    fn cur_line_indent(&self) -> usize {
        let before = &self.text[..self.pos];
        let start = before.rfind('\n').map(|i| i + 1).unwrap_or(0);
        let mut n = 0;
        for c in self.text[start..].chars() {
            match c {
                ' ' => n += 1,
                '\t' => n += 8,
                _ => break,
            }
        }
        n
    }
    fn next_name(&mut self, prefix: &str) -> String {
        self.gen_counter += 1;
        format!("__astrea_{prefix}{}", self.gen_counter)
    }
    fn take_defs(&mut self) -> Vec<Vec<String>> {
        std::mem::take(&mut self.defs)
    }
    /// Intern an HTML literal: returns `_astrea_cN` name for a module-level Safe const.
    fn intern(&mut self, html: &str) -> String {
        if let Some(i) = self.consts.iter().position(|c| c == html) {
            return format!("_astrea_c{i}");
        }
        let i = self.consts.len();
        self.consts.push(html.to_string());
        format!("_astrea_c{i}")
    }
    /// Intern a module-level template object (`kind` is a one-letter name tag).
    fn intern_tmpl(&mut self, kind: &str, rhs: String) -> String {
        if let Some((n, _)) = self.tmpls.iter().find(|(_, r)| *r == rhs) {
            return n.clone();
        }
        let name = format!("_astrea_{kind}{}", self.tmpls.len());
        self.tmpls.push((name.clone(), rhs));
        name
    }
    fn intern_loop(&mut self, rhs: String) -> String {
        if let Some((n, _)) = self.loops.iter().find(|(_, r)| *r == rhs) {
            return n.clone();
        }
        let name = format!("_astrea_l{}", self.loops.len());
        self.loops.push((name.clone(), rhs));
        name
    }
    fn part_src(&mut self, p: &Part) -> String {
        match p {
            Part::Lit(h) => self.intern(h),
            Part::Expr(e) => format!("({e})"),
            Part::Block { call, .. } => call.clone(),
        }
    }
    /// Parts as an always-tuple Python expression (`()` when empty).
    fn parts_tuple(&mut self, parts: &[Part]) -> String {
        if parts.is_empty() {
            return "()".to_string();
        }
        let items: Vec<String> = parts.iter().map(|p| self.part_src(p)).collect();
        format!("({},)", items.join(", "))
    }
    /// Parts as a yieldable expression: a lone literal is its constant.
    fn parts_expr(&mut self, parts: &[Part]) -> String {
        if let [Part::Lit(h)] = parts {
            return self.intern(h);
        }
        self.parts_tuple(parts)
    }

    /// Length of a string-literal prefix at pos: 0, 1 or 2 (e.g. `f`, `rb`, `rf`).
    /// Returns (prefix_len, is_fstring).
    fn str_prefix(&self) -> Option<(usize, bool)> {
        let c = self.peek()?;
        if !matches!(c, 'f' | 'F' | 'r' | 'R' | 'b' | 'B' | 'u' | 'U') {
            return None;
        }
        // must not be part of a longer identifier
        if self.pos > 0 {
            let prev = self.text[..self.pos].chars().last().unwrap();
            if prev.is_alphanumeric() || prev == '_' {
                return None;
            }
        }
        let c1 = self.peek_n(1);
        if matches!(c1, Some('"') | Some('\'')) {
            return Some((1, matches!(c, 'f' | 'F')));
        }
        if matches!(c1, Some('f' | 'F' | 'r' | 'R' | 'b' | 'B'))
            && matches!(self.peek_n(2), Some('"') | Some('\''))
        {
            let s: String = self.rest().chars().take(2).collect::<String>().to_lowercase();
            if matches!(s.as_str(), "rf" | "fr" | "rb" | "br" | "ur") {
                return Some((2, s.contains('f')));
            }
        }
        None
    }

    /// Skip a string literal; pos must be at the opening quote.
    fn skip_string(&mut self, is_f: bool) -> CResult<()> {
        let q = self.peek().unwrap();
        let triple = self.starts("'''") || self.starts("\"\"\"");
        if triple {
            self.bump_n(3);
        } else {
            self.bump();
        }
        loop {
            match self.peek() {
                None => return Err(self.err("unterminated string literal")),
                Some('\\') => {
                    self.bump();
                    self.bump();
                }
                Some('{') if is_f => {
                    if self.peek_n(1) == Some('{') {
                        self.bump_n(2);
                    } else {
                        self.skip_brace_section()?;
                    }
                }
                Some('}') if is_f => {
                    if self.peek_n(1) == Some('}') {
                        self.bump_n(2);
                    } else {
                        self.bump();
                    }
                }
                Some(c) if !triple && c == q => {
                    self.bump();
                    return Ok(());
                }
                Some(_) if triple && self.rest().starts_with(&q.to_string().repeat(3)) => {
                    self.bump_n(3);
                    return Ok(());
                }
                Some('\n') if !triple => {
                    return Err(self.err("unterminated string literal"));
                }
                _ => {
                    self.bump();
                }
            }
        }
    }

    /// Skip `{ ... }` inside an f-string (balanced braces, nested strings).
    fn skip_brace_section(&mut self) -> CResult<()> {
        debug_assert!(self.peek() == Some('{'));
        let mut depth = 0usize;
        loop {
            match self.peek() {
                None => return Err(self.err("unterminated f-string expression")),
                Some('{') => {
                    depth += 1;
                    self.bump();
                }
                Some('}') => {
                    depth -= 1;
                    self.bump();
                    if depth == 0 {
                        return Ok(());
                    }
                }
                Some('"') | Some('\'') => self.skip_string(false)?,
                Some(c) if self.str_prefix().is_some() => {
                    let (n, f) = self.str_prefix().unwrap();
                    let _ = c;
                    self.bump_n(n);
                    self.skip_string(f)?;
                }
                _ => {
                    self.bump();
                }
            }
        }
    }

    /// Whether `<` at pos starts a tag in *python* context.
    fn lt_starts_tag_py(&self) -> bool {
        let next = match self.peek_n(1) {
            Some(c) => c,
            None => return false,
        };
        if !(next.is_ascii_alphabetic() || next == '>') {
            return false;
        }
        let before = &self.text[..self.pos];
        let mut i = before.len();
        let bytes = before.as_bytes();
        while i > 0 && (bytes[i - 1] == b' ' || bytes[i - 1] == b'\t') {
            i -= 1;
        }
        if i == 0 {
            return true;
        }
        let pc = before[..i].chars().last().unwrap();
        if matches!(
            pc,
            '(' | '[' | '{' | '=' | ':' | ';' | ',' | '+' | '-' | '*' | '/' | '%'
                | '@' | '<' | '>' | '!' | '&' | '|' | '^' | '~' | '\n'
        ) {
            return true;
        }
        if pc.is_alphanumeric() || pc == '_' {
            let wstart = before[..i]
                .char_indices()
                .rev()
                .find(|(_, c)| !(c.is_alphanumeric() || *c == '_'))
                .map(|(j, _)| j + 1)
                .unwrap_or(0);
            let word = &before[wstart..i];
            return EXPR_KEYWORDS.contains(&word);
        }
        false
    }

    /// Parse a python expression until the `)` matching the one already consumed.
    /// Returns inner expr source; defs for nested tags are pushed to self.defs.
    fn parse_paren_expr(&mut self) -> CResult<String> {
        let mut out = String::new();
        let mut depth = 1usize;
        loop {
            let c = match self.peek() {
                None => return Err(self.err("unclosed `#(` expression")),
                Some(c) => c,
            };
            match c {
                '(' | '[' | '{' => {
                    depth += 1;
                    out.push(c);
                    self.bump();
                }
                ')' | ']' | '}' => {
                    if c == ')' && depth == 1 {
                        self.bump();
                        return Ok(out);
                    }
                    depth -= 1;
                    out.push(c);
                    self.bump();
                }
                '"' | '\'' => {
                    let s = self.pos;
                    self.skip_string(false)?;
                    out.push_str(&self.text[s..self.pos]);
                }
                c if self.str_prefix().is_some() => {
                    let (n, f) = self.str_prefix().unwrap();
                    let s = self.pos;
                    self.bump_n(n);
                    self.skip_string(f)?;
                    let _ = c;
                    out.push_str(&self.text[s..self.pos]);
                }
                '#' => {
                    // comment inside expression: skip to end of line
                    while let Some(c) = self.peek() {
                        if c == '\n' {
                            break;
                        }
                        out.push(c);
                        self.bump();
                    }
                }
                '<' if self.lt_starts_tag_py() => {
                    let expr = self.parse_tag_expr()?;
                    out.push_str(&expr);
                }
                _ => {
                    out.push(c);
                    self.bump();
                }
            }
        }
    }

    /// Parse `#( ... )` — returns inner expr source.
    fn parse_hash_expr(&mut self) -> CResult<String> {
        debug_assert!(self.starts("#("));
        self.bump_n(2);
        self.parse_paren_expr()
    }

    fn is_component_name(name: &str) -> bool {
        name.split('.')
            .next()
            .and_then(|s| s.chars().next())
            .map(|c| c.is_uppercase())
            .unwrap_or(false)
    }

    /// Parse a tag literal starting at `<`.
    /// `flat`: the tag is output-only markup (nested in markup, or the direct
    /// operand of a region-level `yield`/`return`) and is spliced as parts;
    /// otherwise a single `Part::Expr` holding a real `Tag` is returned.
    fn parse_tag(&mut self, flat: bool) -> CResult<Vec<Part>> {
        let start_line = self.line;
        let start_col = self.col;
        debug_assert!(self.peek() == Some('<'));
        self.bump();

        // <!DOCTYPE ...> or <!-- ... -->
        if self.peek() == Some('!') {
            self.bump();
            let html = if self.starts("--") {
                self.bump_n(2);
                let s = self.pos;
                while !self.starts("-->") {
                    if self.peek().is_none() {
                        return Err(self.err("unclosed HTML comment"));
                    }
                    self.bump();
                }
                let inner = &self.text[s..self.pos];
                self.bump_n(3);
                format!("<!--{inner}-->")
            } else {
                let s = self.pos;
                while let Some(c) = self.peek() {
                    if c == '>' {
                        break;
                    }
                    self.bump();
                }
                let inner = &self.text[s..self.pos];
                if self.peek() == Some('>') {
                    self.bump();
                }
                format!("<!{inner}>")
            };
            if flat {
                return Ok(vec![Part::Lit(html)]);
            }
            let c = self.intern(&html);
            return Ok(vec![Part::Expr(format!("__rt.tag(None, None, ({c},), False, False)"))]);
        }

        // fragment <>...</>
        if self.peek() == Some('>') {
            self.bump();
            let body = self.parse_children(None, start_line, start_col)?;
            if flat {
                return Ok(body);
            }
            let children = self.parts_tuple(&body);
            return Ok(vec![Part::Expr(format!("__rt.tag(None, None, {children}, False, False)"))]);
        }

        // tag name
        let ns = self.pos;
        while let Some(c) = self.peek() {
            if c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.' | ':') {
                self.bump();
            } else {
                break;
            }
        }
        let name = self.text[ns..self.pos].to_string();
        if name.is_empty() {
            return Err(self.err_at(start_line, start_col, "expected tag name after `<`"));
        }
        let is_component = Self::is_component_name(&name);
        if is_component {
            let root = name.split('.').next().unwrap();
            if !self.import_all && !self.imported.contains(root) && root != self.self_name {
                return Err(self.err_at(
                    start_line,
                    start_col,
                    format!("unknown component `{name}` (missing import in `---` header?)"),
                ));
            }
        }

        // attributes
        let mut items = String::from("(");
        let mut vals: Vec<String> = Vec::new();
        let mut seen_names = std::collections::HashSet::new();
        let mut self_close = false;
        // `<name attrs` prefix when every attribute is static (kinds s/f only)
        let mut static_pre: Option<String> = Some(format!("<{name}"));
        loop {
            self.skip_ws();
            match self.peek() {
                None => return Err(self.err_at(start_line, start_col, "unclosed tag")),
                Some('>') => {
                    self.bump();
                    break;
                }
                Some('/') if self.peek_n(1) == Some('>') => {
                    self.bump_n(2);
                    self_close = true;
                    break;
                }
                Some('#') if self.peek_n(1) == Some('(') => {
                    static_pre = None;
                    let e = self.parse_hash_expr()?;
                    let t = e.trim();
                    if let Some(m) = t.strip_prefix("**") {
                        items.push_str("(\"m\",),");
                        vals.push(format!("({})", m.trim()));
                    } else if is_plain_ident(t) {
                        if !seen_names.insert(t.to_string()) {
                            return Err(self.err(format!("duplicate attribute `{t}`")));
                        }
                        items.push_str(&format!("(\"d\",{}),", py_str(t)));
                        vals.push(t.to_string());
                    } else {
                        return Err(self.err(
                            "`#(expr)` in attribute position requires a simple name or `#(**mapping)`",
                        ));
                    }
                }
                _ => {
                    let as_ = self.pos;
                    loop {
                        match self.peek() {
                            None => break,
                            Some('/') if self.peek_n(1) == Some('>') => break,
                            Some('#') if self.peek_n(1) == Some('(') => break,
                            Some(c)
                                if c.is_whitespace()
                                    || matches!(c, '=' | '>' | '"' | '\'') =>
                            {
                                break
                            }
                            _ => {
                                self.bump();
                            }
                        }
                    }
                    let aname = self.text[as_..self.pos].to_string();
                    if aname.is_empty() {
                        return Err(self.err("could not parse attribute"));
                    }
                    self.skip_ws_inline();
                    if self.peek() == Some('=') {
                        self.bump();
                        self.skip_ws_inline();
                        match self.peek() {
                            Some('"') | Some('\'') => {
                                let vs = self.pos;
                                self.skip_string(false)?;
                                let rawv = &self.text[vs..self.pos];
                                let inner = &rawv[1..rawv.len() - 1];
                                if aname.starts_with("class:") || aname.starts_with("style:") {
                                    return Err(
                                        self.err(format!("`{aname}` requires a `#(...)` value"))
                                    );
                                }
                                if !seen_names.insert(aname.clone()) {
                                    return Err(
                                        self.err(format!("duplicate attribute `{aname}`"))
                                    );
                                }
                                items.push_str(&format!(
                                    "(\"s\",{},{},{}),",
                                    py_str(&aname),
                                    py_str(inner),
                                    py_str(&rawv[..1])
                                ));
                                if let Some(p) = &mut static_pre {
                                    p.push(' ');
                                    p.push_str(&aname);
                                    p.push('=');
                                    p.push_str(rawv);
                                }
                            }
                            Some('#') if self.peek_n(1) == Some('(') => {
                                static_pre = None;
                                let e = self.parse_hash_expr()?;
                                if let Some(rest) = aname.strip_prefix("class:") {
                                    check_special_name(rest, &aname, &self)?;
                                    items.push_str(&format!("(\"c\",{}),", py_str(rest)));
                                    vals.push(format!("({})", e.trim()));
                                } else if let Some(rest) = aname.strip_prefix("style:") {
                                    check_special_name(rest, &aname, &self)?;
                                    items.push_str(&format!("(\"t\",{}),", py_str(rest)));
                                    vals.push(format!("({})", e.trim()));
                                } else {
                                    if is_js_name(&aname) {
                                        let t = e.trim_start();
                                        if t.starts_with('"')
                                            || t.starts_with('\'')
                                            || t.starts_with("f\"")
                                            || t.starts_with("f'")
                                            || t.starts_with("F\"")
                                            || t.starts_with("F'")
                                        {
                                            return Err(self.err(format!(
                                                "string literal in JS attribute `{aname}` is not allowed"
                                            )));
                                        }
                                    }
                                    if !seen_names.insert(aname.clone()) {
                                        return Err(self.err(format!(
                                            "duplicate attribute `{aname}`"
                                        )));
                                    }
                                    items.push_str(&format!("(\"d\",{}),", py_str(&aname)));
                                    vals.push(format!("({})", e.trim()));
                                }
                            }
                            _ => {
                                return Err(self.err(format!(
                                    "attribute `{aname}`: value must be quoted or `#(expr)`"
                                )))
                            }
                        }
                    } else {
                        if aname.starts_with("class:") || aname.starts_with("style:") {
                            return Err(
                                self.err(format!("`{aname}` requires a `#(...)` value"))
                            );
                        }
                        if !seen_names.insert(aname.clone()) {
                            return Err(self.err(format!("duplicate attribute `{aname}`")));
                        }
                        items.push_str(&format!("(\"f\",{}),", py_str(&aname)));
                        if let Some(p) = &mut static_pre {
                            p.push(' ');
                            p.push_str(&aname);
                        }
                    }
                }
            }
        }
        items.push(')');
        let vals_tuple = if vals.is_empty() {
            "()".to_string()
        } else {
            format!("({},)", vals.join(", "))
        };

        let void = VOID_TAGS.contains(&name.as_str());

        if is_component {
            let children = if self_close {
                "()".to_string()
            } else {
                let body = self.parse_children(Some(&name), start_line, start_col)?;
                self.parts_tuple(&body)
            };
            let k = self.intern_tmpl("k", format!("__rt.cattrs({items})"));
            return Ok(vec![Part::Expr(format!(
                "__rt.mkcomp({name}, {k}, {vals_tuple}, {children})"
            ))]);
        }

        let body = if void || self_close {
            Vec::new()
        } else if name == "script" || name == "style" {
            self.parse_rawtext_children(&name, start_line, start_col)?
        } else {
            self.parse_children(Some(&name), start_line, start_col)?
        };

        let foreign_name = name == "svg" || name == "math";
        let mut parts: Vec<Part> = Vec::new();
        if !flat || (foreign_name && !void && !self_close && body.iter().any(|p| !matches!(p, Part::Lit(_)))) {
            let pre = match &static_pre {
                Some(p) => self.intern(p),
                None => self.attrs_call(&name, &items, &vals, false),
            };
            let children = self.parts_tuple(&body);
            let sc = self_close && !void;
            return Ok(vec![Part::Expr(format!(
                "__rt.tag({}, {pre}, {children}, {}, {})",
                py_str(&name),
                pybool(void),
                pybool(sc)
            ))]);
        }

        let open = |this: &mut Self, close: bool| -> Part {
            match &static_pre {
                Some(p) => Part::Lit(if close { format!("{p}>") } else { p.clone() }),
                None => Part::Expr(this.attrs_call(&name, &items, &vals, close)),
            }
        };
        if void {
            parts.push(open(self, true));
        } else if self_close {
            push_part(&mut parts, open(self, false));
            if foreign_name {
                push_part(&mut parts, Part::Lit("/>".to_string()));
            } else {
                let sname = self.intern_tmpl("s", format!("__rt.selfclose({})", py_str(&name)));
                push_part(&mut parts, Part::Expr(sname));
            }
        } else {
            push_part(&mut parts, open(self, true));
            extend_parts(&mut parts, body);
            push_part(&mut parts, Part::Lit(format!("</{name}>")));
        }
        Ok(parts)
    }

    fn attrs_call(&mut self, name: &str, items: &str, vals: &[String], close: bool) -> String {
        let t = self.intern_tmpl(
            "a",
            format!("__rt.attrs({}, {items}, {})", py_str(name), pybool(close)),
        );
        format!("{t}({})", vals.join(", "))
    }

    /// Parse a tag in Python-expression context: a real `Tag`.
    fn parse_tag_expr(&mut self) -> CResult<String> {
        let mut parts = self.parse_tag(false)?;
        match parts.pop() {
            Some(Part::Expr(e)) if parts.is_empty() => Ok(e),
            _ => unreachable!("expr-context tag yields a single expression"),
        }
    }

    /// Parse element children until matching close tag.
    /// Returns physical lines for the child generator body.
    fn parse_children(
        &mut self,
        close: Option<&str>,
        tag_line: usize,
        tag_col: usize,
    ) -> CResult<Vec<Part>> {
        let mut lines: Vec<Part> = Vec::new();
        let mut text = String::new();
        macro_rules! flush_text {
            () => {
                if !text.is_empty() {
                    push_part(&mut lines, Part::Lit(std::mem::take(&mut text)));
                }
            };
        }
        loop {
            let c = match self.peek() {
                None => {
                    return Err(self.err_at(
                        tag_line,
                        tag_col,
                        match close {
                            Some(n) => format!("unclosed tag `<{n}>`"),
                            None => "unclosed fragment `<>`".to_string(),
                        },
                    ))
                }
                Some(c) => c,
            };
            if c == '<' && self.peek_n(1) == Some('/') {
                self.bump_n(2);
                let ns = self.pos;
                while let Some(c) = self.peek() {
                    if c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.' | ':') {
                        self.bump();
                    } else {
                        break;
                    }
                }
                let cname = self.text[ns..self.pos].to_string();
                self.skip_ws_inline();
                if self.peek() == Some('>') {
                    self.bump();
                } else {
                    return Err(self.err("expected `>` in closing tag"));
                }
                match close {
                    None => {
                        if !cname.is_empty() {
                            return Err(
                                self.err(format!("expected `</>`, got `</{cname}>`"))
                            );
                        }
                    }
                    Some(n) => {
                        if cname != n {
                            return Err(self.err(format!(
                                "mismatched closing tag: expected `</{n}>`, got `</{cname}>`"
                            )));
                        }
                    }
                }
                flush_text!();
                return Ok(lines);
            }
            if c == '<' {
                let n = self.peek_n(1).unwrap_or('\0');
                if n.is_ascii_alphabetic() || n == '!' || n == '>' {
                    flush_text!();
                    let parts = self.parse_tag(true)?;
                    extend_parts(&mut lines, parts);
                    continue;
                }
            }
            if c == '#' && self.peek_n(1) == Some('(') {
                flush_text!();
                let e = self.parse_hash_expr()?;
                lines.push(Part::Expr(e.trim().to_string()));
                continue;
            }
            if c == '#' && self.peek_n(1) == Some('!') && self.at_line_start() {
                // strip the directive line's own indentation from the text run
                while text.ends_with(' ') || text.ends_with('\t') {
                    text.pop();
                }
                flush_text!();
                self.handle_directive(&mut lines)?;
                continue;
            }
            text.push(c);
            self.bump();
        }
    }

    /// `#!python:` / `#!raw:` / `#! comment` at line start inside markup.
    fn handle_directive(&mut self, lines: &mut Vec<Part>) -> CResult<()> {
        debug_assert!(self.starts("#!"));
        let marker_line = self.line;
        let marker_indent = self.cur_line_indent();
        self.bump_n(2);
        if self.starts("python:") {
            self.bump_n(7);
            while let Some(c) = self.peek() {
                if c == '\n' {
                    break;
                }
                self.bump();
            }
            if self.peek() == Some('\n') {
                self.bump();
            }
            let block = self.collect_indented_block(marker_indent);
            let code = self.compile_region(&block.text, block.first_line, false)?;
            if !code.has_ret {
                return Err(self.err_at(
                    marker_line,
                    1,
                    "`#!python:` block must contain `return` or `yield`",
                ));
            }
            let name = self.next_name("blk");
            let mut def = vec![format!("def {name}():")];
            for l in code.lines {
                if l.is_empty() {
                    def.push(String::new());
                } else {
                    def.push(format!("    {l}"));
                }
            }
            self.defs.push(def);
            let call = if code.is_gen { format!("*{name}()") } else { format!("{name}()") };
            lines.push(Part::Block { call, src: block.text.clone(), first_line: block.first_line });
            Ok(())
        } else if self.starts("raw:") {
            self.bump_n(4);
            while let Some(c) = self.peek() {
                if c == '\n' {
                    break;
                }
                self.bump();
            }
            if self.peek() == Some('\n') {
                self.bump();
            }
            let block = self.collect_indented_block(marker_indent);
            let content = dedent(&block.text);
            let content = content.strip_prefix('\n').unwrap_or(&content).to_string();
            if !content.is_empty() {
                push_part(lines, Part::Lit(content));
            }
            Ok(())
        } else {
            // `#! ...` template comment: drop the line incl. its newline
            while let Some(c) = self.peek() {
                if c == '\n' {
                    break;
                }
                self.bump();
            }
            if self.peek() == Some('\n') {
                self.bump();
            }
            Ok(())
        }
    }

    /// Collect lines with indent > marker_indent (plus blank lines).
    /// Consumes through the last belonging line's newline.
    fn collect_indented_block(&mut self, marker_indent: usize) -> Block {
        let start = self.pos;
        let first_line = self.line;
        let mut end = self.pos;
        loop {
            let ls = self.pos;
            let lno = self.line;
            while let Some(c) = self.peek() {
                if c == '\n' {
                    break;
                }
                self.bump();
            }
            let line_text = &self.text[ls..self.pos];
            let indent: usize = line_text
                .chars()
                .take_while(|c| *c == ' ' || *c == '\t')
                .map(|c| if c == '\t' { 8 } else { 1 })
                .sum();
            if line_text.trim().is_empty() || indent > marker_indent {
                end = self.pos;
                if self.peek() == Some('\n') {
                    self.bump();
                    if !line_text.trim().is_empty() {
                        end = self.pos;
                    }
                }
                if self.peek().is_none() {
                    break;
                }
            } else {
                // outdent: rewind to start of this line
                self.pos = ls;
                self.line = lno;
                self.col = 1;
                break;
            }
        }
        Block {
            text: self.text[start..end].to_string(),
            first_line,
        }
    }

    /// Children of <script>/<style>: raw text + only `#!raw:`/comments allowed.
    fn parse_rawtext_children(
        &mut self,
        name: &str,
        tag_line: usize,
        tag_col: usize,
    ) -> CResult<Vec<Part>> {
        let mut lines: Vec<Part> = Vec::new();
        let mut text = String::new();
        macro_rules! flush_text {
            () => {
                if !text.is_empty() {
                    push_part(&mut lines, Part::Lit(std::mem::take(&mut text)));
                }
            };
        }
        loop {
            match self.peek() {
                None => {
                    return Err(
                        self.err_at(tag_line, tag_col, format!("unclosed tag `<{name}>`"))
                    )
                }
                Some('<') if self.peek_n(1) == Some('/') => {
                    self.bump_n(2);
                    let ns = self.pos;
                    while let Some(c) = self.peek() {
                        if c.is_ascii_alphanumeric() || c == '-' {
                            self.bump();
                        } else {
                            break;
                        }
                    }
                    let cname = &self.text[ns..self.pos];
                    self.skip_ws_inline();
                    if self.peek() == Some('>') {
                        self.bump();
                    }
                    if cname != name {
                        return Err(self.err(format!("expected `</{name}>`")));
                    }
                    flush_text!();
                    return Ok(lines);
                }
                Some('#') if self.peek_n(1) == Some('(') => {
                    return Err(self.err(format!(
                        "`#(...)` inside <{name}> is not allowed; wrap the code in `#!raw:`"
                    )));
                }
                Some('#') if self.peek_n(1) == Some('!') && self.at_line_start() => {
                    if self.starts("#!python:") {
                        return Err(self.err(format!(
                            "`#!python:` inside <{name}> is not allowed; use `#!raw:`"
                        )));
                    }
                    while text.ends_with(' ') || text.ends_with('\t') {
                        text.pop();
                    }
                    flush_text!();
                    self.handle_directive(&mut lines)?;
                }
                Some('<')
                    if self
                        .peek_n(1)
                        .map(|c| c.is_ascii_alphabetic() || c == '>')
                        .unwrap_or(false) =>
                {
                    return Err(self.err(format!(
                        "tags inside <{name}> are not allowed; wrap the code in `#!raw:`"
                    )));
                }
                Some(c) => {
                    text.push(c);
                    self.bump();
                }
            }
        }
    }

    // ---------- python region ----------

    /// Compile a Python region (component body or `#!python:` block content).
    /// Returns physical code lines + whether region contains return/yield.
    fn compile_region(&mut self, text: &str, first_line: usize, lazy: bool) -> CResult<Region> {
        let mut sub = Src {
            text,
            pos: 0,
            line: first_line,
            col: 1,
            gen_counter: self.gen_counter,
            defs: Vec::new(),
            consts: self.consts.clone(),
            tmpls: self.tmpls.clone(),
            loops: self.loops.clone(),
            fast: self.fast,
            imported: self.imported.clone(),
            import_all: self.import_all,
            self_name: self.self_name.clone(),
        };
        let mut out: Vec<RLine> = Vec::new();
        let mut has_ret = false;
        let mut has_yield = false;
        let mut infos: Vec<LoopInfo> = Vec::new();
        let mut pending: Option<(usize, usize)> = None;
        let mut base_indent: Option<usize> = None;
        let mut fn_ctx: Vec<usize> = Vec::new();

        while sub.peek().is_some() {
            // blank line: pass through
            let stmt_indent = sub.cur_line_indent();
            while let Some(&i) = fn_ctx.last() {
                if stmt_indent <= i && !sub.at_blank_line() {
                    fn_ctx.pop();
                } else {
                    break;
                }
            }
            if let Some((idx, end_pos)) = pending {
                if sub.pos >= end_pos {
                    out.push(RLine::LoopEnd(idx));
                    pending = None;
                }
            }
            if base_indent.is_none()
                && !sub.at_blank_line()
                && !sub.rest().trim_start().starts_with('#')
            {
                base_indent = Some(stmt_indent);
            }
            if sub.fast && pending.is_none() && fn_ctx.is_empty() && is_for_start(sub.rest()) {
                if let Some(mut info) = sub.fl_analyze_loop(stmt_indent) {
                    info.nested = base_indent.map_or(false, |b| stmt_indent > b);
                    let idx = infos.len();
                    pending = Some((idx, info.end_pos));
                    infos.push(info);
                    out.push(RLine::LoopStart(idx));
                }
            }
            let is_def_start = {
                let r = sub.rest().trim_start();
                r.starts_with("def ") || r.starts_with("class ") || r.starts_with("async def ")
            };
            if is_def_start {
                fn_ctx.push(stmt_indent);
            }

            let stmt_line = sub.line;
            let Scanned { stmt, defs: stmt_defs, .. } = sub.scan_statement(fn_ctx.is_empty())?;

            let kw = scan_keywords(&stmt);
            let region_level = fn_ctx.is_empty();
            if region_level && (kw.has_return || kw.has_yield) {
                has_ret = true;
            }
            if region_level && kw.has_yield {
                has_yield = true;
            }

            let pad = " ".repeat(stmt_indent);
            for d in &stmt_defs {
                for l in d {
                    if l.is_empty() {
                        out.push(RLine::Plain(String::new()));
                    } else {
                        out.push(RLine::Plain(format!("{pad}{l}")));
                    }
                }
            }

            // rewrite leading `return expr` -> `yield expr` + `return`
            if region_level && kw.return_pos.is_some() {
                let rp = kw.return_pos.unwrap();
                if stmt[..rp].trim().is_empty() {
                    let after = stmt[rp + 6..].trim_end_matches(['\n', ';']);
                    if !after.trim().is_empty() {
                        out.push(RLine::Ret {
                            pad: pad.clone(),
                            expr: stmt[rp + 6..].trim_end().to_string(),
                        });
                        continue;
                    }
                } else {
                    return Err(sub.err_at(
                        stmt_line,
                        1,
                        "`return` must be a standalone statement in a component body or `#!python:` block",
                    ));
                }
            }
            out.push(RLine::Plain(stmt.trim_end_matches('\n').to_string()));
        }

        if let Some((idx, _)) = pending {
            out.push(RLine::LoopEnd(idx));
        }
        let mut lines = Vec::with_capacity(out.len());
        let mut i = 0;
        while i < out.len() {
            match &out[i] {
                RLine::Plain(t) => lines.push(t.clone()),
                RLine::Ret { pad, expr } if has_yield => {
                    lines.push(format!("{pad}yield{expr}"));
                    lines.push(format!("{pad}return"));
                }
                RLine::Ret { pad, expr } => lines.push(format!("{pad}return{expr}")),
                RLine::LoopEnd(_) => {}
                RLine::LoopStart(k) => {
                    let k = *k;
                    let end = out[i..]
                        .iter()
                        .position(|l| matches!(l, RLine::LoopEnd(e) if *e == k))
                        .map_or(out.len() - 1, |p| p + i);
                    if has_yield && loop_is_free(&infos[k], &out, i, end) {
                        lines.push(sub.each_line(&infos[k], lazy));
                        i = end + 1;
                        continue;
                    }
                }
            }
            i += 1;
        }
        self.gen_counter = sub.gen_counter;
        self.consts = sub.consts;
        self.tmpls = sub.tmpls;
        self.loops = sub.loops;
        Ok(Region { lines, has_ret, is_gen: has_yield })
    }

    // ---------- fast loops ----------

    fn mark(&self) -> (usize, usize, usize) {
        (self.pos, self.line, self.col)
    }
    fn reset(&mut self, m: (usize, usize, usize)) {
        self.pos = m.0;
        self.line = m.1;
        self.col = m.2;
    }

    /// Skip blank/comment-only lines; indent of the next statement, None at EOF.
    fn fl_next_indent(&mut self) -> Option<usize> {
        loop {
            let r = self.rest();
            if r.is_empty() {
                return None;
            }
            let eol = r.find('\n').unwrap_or(r.len());
            let t = r[..eol].trim();
            if t.is_empty() || t.starts_with('#') {
                self.bump_n(r[..eol].chars().count());
                if self.peek() == Some('\n') {
                    self.bump();
                }
                continue;
            }
            return Some(self.cur_line_indent());
        }
    }

    /// Analyze the `for` statement at pos; position is restored afterwards.
    fn fl_analyze_loop(&mut self, indent: usize) -> Option<LoopInfo> {
        let m = self.mark();
        let ndefs = self.defs.len();
        let r = self.fl_loop(indent);
        self.reset(m);
        self.defs.truncate(ndefs);
        r
    }

    fn fl_loop(&mut self, indent: usize) -> Option<LoopInfo> {
        let sc = self.scan_statement(false).ok()?;
        if !sc.defs.is_empty() {
            return None;
        }
        let (targets, iter) = match fastexpr::classify(&sc.stmt)? {
            Head::For { targets, iter } => (targets, iter),
            _ => return None,
        };
        let body = self.fl_list(Some(indent), false)?;
        let m = self.mark();
        if let Some(i) = self.fl_next_indent() {
            if i > indent {
                return None;
            }
            if i == indent && fastexpr::word_prefix(self.rest().trim_start(), "else").is_some() {
                return None;
            }
        }
        self.reset(m);
        let em = fastexpr::emit_loop(&targets, &body)?;
        Some(LoopInfo { indent, iter_code: iter, em, end_pos: m.0, nested: false })
    }

    fn fl_list(&mut self, parent: Option<usize>, in_blk: bool) -> Option<Vec<FS>> {
        let ind = self.fl_next_indent()?;
        if let Some(p) = parent {
            if ind <= p {
                return None;
            }
        }
        let mut out: Vec<FS> = Vec::new();
        loop {
            let m = self.mark();
            let i = match self.fl_next_indent() {
                Some(i) => i,
                None => {
                    self.reset(m);
                    break;
                }
            };
            if i < ind {
                self.reset(m);
                break;
            }
            if i > ind {
                return None;
            }
            let sc = self.scan_statement(true).ok()?;
            self.fl_stmt(sc, ind, in_blk, &mut out)?;
        }
        let mut seen = false;
        for s in &out {
            match s {
                FS::Let(..) if seen => return None,
                FS::Let(..) => {}
                _ => seen = true,
            }
        }
        Some(out)
    }

    fn fl_stmt(&mut self, sc: Scanned, ind: usize, in_blk: bool, out: &mut Vec<FS>) -> Option<()> {
        let text = sc.stmt.trim();
        let y = fastexpr::word_prefix(text, "yield");
        let r = fastexpr::word_prefix(text, "return");
        if let Some(rest) = y.or(r) {
            let is_ret = r.is_some();
            if is_ret && !in_blk {
                return None;
            }
            let flat = match &sc.flat {
                Some((plen, expr, parts)) if sc.stmt[*plen..].trim_end() == expr => Some(parts.clone()),
                _ => None,
            };
            let stmts = match flat {
                Some(parts) => self.fl_parts(&parts)?,
                None => match fastexpr::parse_operand(rest)? {
                    Some(e) => vec![FS::Val(e)],
                    None => Vec::new(),
                },
            };
            if is_ret {
                out.push(FS::Ret(stmts));
            } else if !stmts.is_empty() {
                out.push(FS::Y(stmts));
            }
            return Some(());
        }
        match fastexpr::classify(&sc.stmt)? {
            Head::For { targets, iter } => {
                let iter = fastexpr::parse_expr(&iter)?;
                let body = self.fl_list(Some(ind), in_blk)?;
                out.push(FS::For(targets, iter, body));
            }
            Head::If(c) => {
                let body = self.fl_list(Some(ind), in_blk)?;
                out.push(FS::If(vec![(c, body)], None));
            }
            Head::Elif(c) => {
                let body = self.fl_list(Some(ind), in_blk)?;
                match out.last_mut() {
                    Some(FS::If(branches, None)) => branches.push((c, body)),
                    _ => return None,
                }
            }
            Head::Else => {
                let body = self.fl_list(Some(ind), in_blk)?;
                match out.last_mut() {
                    Some(FS::If(_, els @ None)) => *els = Some(body),
                    _ => return None,
                }
            }
            Head::Let(n, e) => out.push(FS::Let(n, e)),
        }
        Some(())
    }

    fn fl_parts(&mut self, parts: &[Part]) -> Option<Vec<FS>> {
        let mut v = Vec::new();
        for p in parts {
            match p {
                Part::Lit(h) => v.push(FS::Lit(h.clone())),
                Part::Expr(e) => v.push(FS::Val(fastexpr::parse_expr(e)?)),
                Part::Block { src, first_line, .. } => {
                    v.push(FS::Blk(self.fl_block(src, *first_line)?))
                }
            }
        }
        Some(v)
    }

    fn fl_block(&mut self, src: &str, first_line: usize) -> Option<Vec<FS>> {
        let mut sub = Src {
            text: src,
            pos: 0,
            line: first_line,
            col: 1,
            gen_counter: self.gen_counter,
            defs: Vec::new(),
            consts: self.consts.clone(),
            tmpls: self.tmpls.clone(),
            loops: self.loops.clone(),
            fast: self.fast,
            imported: self.imported.clone(),
            import_all: self.import_all,
            self_name: self.self_name.clone(),
        };
        let list = sub.fl_list(None, true)?;
        if sub.fl_next_indent().is_some() {
            return None;
        }
        self.gen_counter = sub.gen_counter;
        self.consts = sub.consts;
        self.tmpls = sub.tmpls;
        self.loops = sub.loops;
        Some(list)
    }

    /// `yield __rt.each(...)` line replacing a fast loop; interns its template.
    fn each_line(&mut self, info: &LoopInfo, lazy: bool) -> String {
        let em = &info.em;
        let ints: Vec<String> = em.targets.iter().map(|t| t.to_string()).collect();
        let targets = format!("({},)", ints.join(","));
        let rhs = format!(
            "__rt.loop({}, {}, {}, {})",
            py_str_tuple(&em.slot_names),
            py_str_tuple(&em.outer_names),
            targets,
            em.body
        );
        let name = self.intern_loop(rhs);
        let caps = if em.outer_names.is_empty() {
            "()".to_string()
        } else {
            let v: Vec<String> = em.outer_names.iter().map(|n| format!("lambda: {n}")).collect();
            format!("({},)", v.join(", "))
        };
        format!(
            "{}yield __rt.each({name}, ({}), {caps}, {})",
            " ".repeat(info.indent),
            info.iter_code,
            pybool(lazy)
        )
    }

    /// Scan one Python statement (up to its terminating newline / `;`),
    /// converting tags into generated code.
    fn scan_statement(&mut self, flat_ok: bool) -> CResult<Scanned> {
        let text = self.text;
        let mut stmt = String::new();
        let mut depth = 0usize;
        let mut stmt_defs: Vec<Vec<String>> = Vec::new();
        let mut flat_info: Option<(usize, String, Vec<Part>)> = None;
        'stmt: loop {
            match self.peek() {
                None => break 'stmt,
                Some('\n') if depth == 0 => {
                    stmt.push('\n');
                    self.bump();
                    break 'stmt;
                }
                Some(';') if depth == 0 => {
                    stmt.push(';');
                    self.bump();
                    break 'stmt;
                }
                Some('\\') if self.peek_n(1) == Some('\n') => {
                    stmt.push('\\');
                    stmt.push('\n');
                    self.bump_n(2);
                }
                Some('(') | Some('[') | Some('{') => {
                    depth += 1;
                    stmt.push(self.bump().unwrap());
                }
                Some(')') | Some(']') | Some('}') => {
                    depth = depth.saturating_sub(1);
                    stmt.push(self.bump().unwrap());
                }
                Some('"') | Some('\'') => {
                    let s = self.pos;
                    self.skip_string(false)?;
                    stmt.push_str(&text[s..self.pos]);
                }
                Some(_) if self.str_prefix().is_some() => {
                    let (n, f) = self.str_prefix().unwrap();
                    let s = self.pos;
                    self.bump_n(n);
                    self.skip_string(f)?;
                    stmt.push_str(&text[s..self.pos]);
                }
                Some('#') => {
                    while let Some(c) = self.peek() {
                        if c == '\n' {
                            break;
                        }
                        stmt.push(self.bump().unwrap());
                    }
                }
                Some('<') if self.lt_starts_tag_py() => {
                    // a tag that is the direct operand of a region-level
                    // `yield`/`return` is output-only markup — flatten;
                    // everything else keeps Tag semantics.
                    let t = stmt.trim();
                    let flat = flat_ok && (t == "yield" || t == "return");
                    let expr = if flat {
                        let parts = self.parse_tag(true)?;
                        let e = self.parts_expr(&parts);
                        flat_info = Some((stmt.len(), e.clone(), parts));
                        e
                    } else {
                        self.parse_tag_expr()?
                    };
                    stmt_defs.extend(self.take_defs());
                    stmt.push_str(&expr);
                }
                Some(_) => {
                    stmt.push(self.bump().unwrap());
                }
            }
        }
        Ok(Scanned { stmt, defs: stmt_defs, flat: flat_info })
    }

    fn at_blank_line(&self) -> bool {
        let r = self.rest();
        let eol = r.find('\n').unwrap_or(r.len());
        r[..eol].trim().is_empty()
    }
}

struct Scanned {
    stmt: String,
    defs: Vec<Vec<String>>,
    /// (statement prefix length, flat expression text, parts) of the last flat tag
    flat: Option<(usize, String, Vec<Part>)>,
}

struct Block {
    text: String,
    first_line: usize,
}

pub struct Region {
    lines: Vec<String>,
    has_ret: bool,
    is_gen: bool,
}

enum RLine {
    Plain(String),
    Ret { pad: String, expr: String },
    LoopStart(usize),
    LoopEnd(usize),
}

struct LoopInfo {
    indent: usize,
    iter_code: String,
    em: fastexpr::Emitted,
    end_pos: usize,
    nested: bool,
}

fn is_for_start(rest: &str) -> bool {
    let t = rest.trim_start_matches([' ', '\t']);
    t.starts_with("for ") || t.starts_with("for\t") || t.starts_with("for(")
}

/// None of the names bound by the loop may be used by other generated lines
/// (after the loop; before it too when the loop is nested in a compound statement).
fn loop_is_free(info: &LoopInfo, out: &[RLine], start: usize, end: usize) -> bool {
    let hit = |lines: &[RLine]| -> bool {
        for l in lines {
            let t = match l {
                RLine::Plain(t) => t.as_str(),
                RLine::Ret { expr, .. } => expr.as_str(),
                _ => continue,
            };
            for w in t.split(|c: char| !(c.is_alphanumeric() || c == '_')) {
                if info.em.bound.contains(w) {
                    return true;
                }
            }
        }
        false
    };
    if hit(&out[end + 1..]) {
        return false;
    }
    !(info.nested && hit(&out[..start]))
}

/// Rust-evaluated version of the whole component body, when it is in the fast subset.
fn analyze_body(src: &mut Src, header: &Header, body_text: &str, first_line: usize) -> Option<String> {
    let list = src.fl_block(body_text, first_line)?;
    let mut params = Vec::new();
    for p in &header.params {
        let default = match &p.default {
            Some(d) => Some(fastexpr::parse_expr(d)?),
            None => None,
        };
        params.push(fastexpr::BodyParam { name: p.name.clone(), default });
    }
    let em = fastexpr::emit_body(&params, header.attrs.as_deref(), &list)?;
    let attrs_slot = em.attrs_slot.map_or("None".to_string(), |s| s.to_string());
    Some(format!(
        "__rt.body({}, {}, {}, {}, globals())",
        py_str_tuple(&em.slot_names),
        em.params,
        attrs_slot,
        em.body
    ))
}

/// Whole identifiers starting with `_astrea_` in `text`.
fn astrea_idents(text: &str) -> std::collections::HashSet<String> {
    let mut out = std::collections::HashSet::new();
    for w in text.split(|c: char| !(c.is_alphanumeric() || c == '_')) {
        if w.starts_with("_astrea_") {
            out.insert(w.to_string());
        }
    }
    out
}

fn py_str_tuple(items: &[String]) -> String {
    let v: Vec<String> = items.iter().map(|s| py_str(s)).collect();
    match v.len() {
        0 => "()".to_string(),
        _ => format!("({},)", v.join(",")),
    }
}

fn is_plain_ident(t: &str) -> bool {
    !t.is_empty()
        && t.chars().all(|c| c.is_alphanumeric() || c == '_')
        && t.chars().next().map(|c| c.is_alphabetic() || c == '_').unwrap_or(false)
}

fn check_special_name(rest: &str, aname: &str, src: &Src) -> CResult<()> {
    if rest.is_empty()
        || rest
            .chars()
            .any(|c| c.is_whitespace() || matches!(c, '"' | '\'' | '<' | '>'))
    {
        return Err(src.err(format!("invalid name in `{aname}`")));
    }
    Ok(())
}

struct KwScan {
    has_return: bool,
    has_yield: bool,
    return_pos: Option<usize>,
}

fn scan_keywords(stmt: &str) -> KwScan {
    let mut r = KwScan { has_return: false, has_yield: false, return_pos: None };
    let b = stmt.as_bytes();
    let mut i = 0;
    while i < b.len() {
        let c = b[i];
        if c == b'\'' || c == b'"' {
            let q = c;
            let triple = stmt[i..].starts_with(&q.to_string().repeat(3));
            i += if triple { 3 } else { 1 };
            while i < b.len() {
                if b[i] == b'\\' {
                    i += 2;
                    continue;
                }
                if triple && stmt[i..].starts_with(&q.to_string().repeat(3)) {
                    i += 3;
                    break;
                }
                if !triple && b[i] == q {
                    i += 1;
                    break;
                }
                if !triple && b[i] == b'\n' {
                    break;
                }
                i += 1;
            }
            continue;
        }
        if c == b'#' {
            while i < b.len() && b[i] != b'\n' {
                i += 1;
            }
            continue;
        }
        if (i == 0 || !is_word(b[i - 1])) && stmt[i..].starts_with("return") {
            let end = i + 6;
            if end >= b.len() || !is_word(b[end]) {
                r.has_return = true;
                if r.return_pos.is_none() {
                    r.return_pos = Some(i);
                }
                i = end;
                continue;
            }
        }
        if (i == 0 || !is_word(b[i - 1])) && stmt[i..].starts_with("yield") {
            let end = i + 5;
            if end >= b.len() || !is_word(b[end]) {
                r.has_yield = true;
                i = end;
                continue;
            }
        }
        i += 1;
    }
    r
}

fn is_word(c: u8) -> bool {
    c.is_ascii_alphanumeric() || c == b'_'
}

// ---------- header ----------

struct Header {
    imports_code: String,
    bound_names: Vec<String>,
    import_all: bool,
    params: Vec<Param>,
    attrs: Option<String>,
    docstring: String,
}

struct Param {
    name: String,
    default: Option<String>,
}

fn parse_header(lines: &[&str], path: &str, start_line: usize) -> PyResult<Header> {
    let mut h = Header {
        imports_code: String::new(),
        bound_names: Vec::new(),
        import_all: false,
        params: Vec::new(),
        attrs: None,
        docstring: String::new(),
    };
    let mut i = 0;
    let mut first = true;
    while i < lines.len() {
        let raw = lines[i];
        let t = raw.trim();
        let lno = start_line + i + 1;
        if t.is_empty() || t.starts_with('#') {
            i += 1;
            continue;
        }
        if first && (t.starts_with("\"\"\"") || t.starts_with("'''")) {
            let q = &t[..3];
            h.docstring = t.to_string();
            i += 1;
            if !(t.len() > 3 && t[3..].contains(q)) {
                while i < lines.len() {
                    let l = lines[i];
                    h.docstring.push('\n');
                    h.docstring.push_str(l);
                    i += 1;
                    if l.contains(q) {
                        break;
                    }
                }
            }
            first = false;
            continue;
        }
        first = false;
        if t.starts_with("import ") || t.starts_with("from ") {
            h.imports_code.push_str(raw);
            h.imports_code.push('\n');
            collect_import_names(t, &mut h);
            i += 1;
            continue;
        }
        if t.starts_with("if TYPE_CHECKING") {
            h.imports_code.push_str(raw);
            h.imports_code.push('\n');
            let base: usize = raw.chars().take_while(|c| *c == ' ').count();
            i += 1;
            while i < lines.len() {
                let l = lines[i];
                let ind: usize = l.chars().take_while(|c| *c == ' ').count();
                if !l.trim().is_empty() && ind <= base {
                    break;
                }
                let lt = l.trim();
                if lt.starts_with("import ") || lt.starts_with("from ") {
                    collect_import_names(lt, &mut h);
                } else if !lt.is_empty() && !lt.starts_with('#') {
                    return Err(CompileError::new_err(format!(
                        "{path}:{lno}: only imports are allowed inside `if TYPE_CHECKING:`"
                    )));
                }
                h.imports_code.push_str(l);
                h.imports_code.push('\n');
                i += 1;
            }
            continue;
        }
        if let Some(rest) = t.strip_prefix("**") {
            let name = rest.trim();
            if !name.chars().all(|c| c.is_alphanumeric() || c == '_') || name.is_empty() {
                return Err(CompileError::new_err(format!("{path}:{lno}: bad `**` parameter")));
            }
            if name == "ctx" {
                return Err(CompileError::new_err(format!("{path}:{lno}: `ctx` is reserved")));
            }
            if h.attrs.is_some() {
                return Err(CompileError::new_err(format!(
                    "{path}:{lno}: only one `**` parameter allowed"
                )));
            }
            h.attrs = Some(name.to_string());
            i += 1;
            continue;
        }
        match parse_param_line(raw, path, lno)? {
            Some(p) => {
                if p.name == "ctx" {
                    return Err(CompileError::new_err(format!("{path}:{lno}: `ctx` is reserved")));
                }
                h.params.push(p);
                i += 1;
            }
            None => {
                return Err(CompileError::new_err(format!(
                    "{path}:{lno}: not allowed in signature section: `{t}`"
                )));
            }
        }
    }
    Ok(h)
}

fn collect_import_names(t: &str, h: &mut Header) {
    if let Some(rest) = t.strip_prefix("import ") {
        for part in rest.split(',') {
            let p = part.trim();
            if p.is_empty() {
                continue;
            }
            if let Some((_, alias)) = p.split_once(" as ") {
                h.bound_names.push(alias.trim().to_string());
            } else {
                h.bound_names
                    .push(p.split('.').next().unwrap_or(p).trim().to_string());
            }
        }
    } else if let Some(rest) = t.strip_prefix("from ") {
        if let Some((_, names)) = rest.split_once(" import ") {
            for part in names
                .trim()
                .trim_start_matches('(')
                .trim_end_matches(')')
                .split(',')
            {
                let p = part.trim().trim_end_matches(')');
                if p.is_empty() {
                    continue;
                }
                if p == "*" {
                    h.import_all = true;
                } else if let Some((_, alias)) = p.split_once(" as ") {
                    h.bound_names.push(alias.trim().to_string());
                } else {
                    h.bound_names.push(p.to_string());
                }
            }
        }
    }
}

fn parse_param_line(raw: &str, path: &str, lno: usize) -> PyResult<Option<Param>> {
    let t = raw.trim();
    let name_end = t.find(|c: char| !(c.is_alphanumeric() || c == '_'));
    let name = match name_end {
        Some(e) => &t[..e],
        None => t,
    };
    if name.is_empty()
        || !(name.chars().next().unwrap().is_alphabetic() || name.starts_with('_'))
    {
        return Ok(None);
    }
    let mut rest = t[name.len()..].trim_start();
    rest = if let Some(r) = rest.strip_prefix(':') { r.trim() } else { rest };
    let mut depth = 0i32;
    let mut eq = None;
    for (i, c) in rest.char_indices() {
        match c {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth -= 1,
            '=' if depth == 0 && !rest[i + 1..].starts_with('=') => {
                eq = Some(i);
                break;
            }
            _ => {}
        }
    }
    let default = eq.map(|i| rest[i + 1..].trim().to_string());
    if let Some(d) = &default {
        if d.is_empty() {
            return Err(CompileError::new_err(format!("{path}:{lno}: missing default value")));
        }
    }
    Ok(Some(Param { name: name.to_string(), default }))
}

// ---------- entry ----------

#[pyfunction]
#[pyo3(signature = (source, filename, fast_loops=None, fast_bodies=None))]
pub fn compile_source(
    source: &str,
    filename: &str,
    fast_loops: Option<bool>,
    fast_bodies: Option<bool>,
) -> PyResult<(String, Py<PyAny>)> {
    let fast = fast_loops
        .unwrap_or_else(|| std::env::var("ASTREA_NO_FASTLOOP").map(|v| v != "1").unwrap_or(true));
    let bodies = fast_bodies.unwrap_or_else(|| {
        fast && std::env::var("ASTREA_NO_FASTBODY").map(|v| v != "1").unwrap_or(true)
    });
    compile_inner(source, filename, fast, bodies)
}

fn compile_inner(source: &str, filename: &str, fast: bool, bodies: bool) -> PyResult<(String, Py<PyAny>)> {
    let lines: Vec<&str> = source.lines().collect();
    let mut header = Header {
        imports_code: String::new(),
        bound_names: Vec::new(),
        import_all: false,
        params: Vec::new(),
        attrs: None,
        docstring: String::new(),
    };
    let mut body_start = 0usize;
    if !lines.is_empty() && lines[0].trim() == "---" {
        let mut close = None;
        for (i, l) in lines.iter().enumerate().skip(1) {
            if l.trim() == "---" {
                close = Some(i);
                break;
            }
        }
        match close {
            None => {
                return Err(CompileError::new_err(format!(
                    "{filename}:1: unclosed `---` signature section"
                )))
            }
            Some(c) => {
                header = parse_header(&lines[1..c], filename, 1)?;
                body_start = c + 1;
            }
        }
    }

    let stem = std::path::Path::new(filename)
        .file_stem()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_default();

    let body_text: String = lines[body_start..].join("\n");
    let body_first_line = body_start + 1;

    let mut src = Src {
        text: "",
        pos: 0,
        line: 1,
        col: 1,
        gen_counter: 0,
        defs: Vec::new(),
        consts: Vec::new(),
        tmpls: Vec::new(),
        loops: Vec::new(),
        fast,
        imported: header.bound_names.iter().cloned().collect(),
        import_all: header.import_all,
        self_name: stem.clone(),
    };
    let region = src.compile_region(&body_text, body_first_line, true).map_err(|e| {
        CompileError::new_err(format!("{filename}:{}:{}: {}", e.line, e.col, e.msg))
    })?;
    if !region.has_ret {
        return Err(CompileError::new_err(format!(
            "{filename}: component body must contain `return` or `yield`"
        )));
    }

    // function signature: (ctx, *, p1, p2=MISSING, **attrs)
    let mut sig = String::from("ctx");
    if !header.params.is_empty() {
        sig.push_str(", *");
        for p in &header.params {
            sig.push_str(&format!(", {}", p.name));
            if p.default.is_some() {
                sig.push_str("=__rt.MISSING");
            }
        }
    }
    if let Some(a) = &header.attrs {
        sig.push_str(&format!(", **{a}"));
    }

    let mut code = String::new();
    code.push_str("import astrea._core as __rt\n");
    code.push_str("from typing import TYPE_CHECKING as TYPE_CHECKING\n");
    code.push_str(&header.imports_code);
    let body_tmpl = if bodies {
        analyze_body(&mut src, &header, &body_text, body_first_line)
    } else {
        None
    };
    let mut fn_text = String::new();
    fn_text.push_str(&format!("def __astrea_render__({sig}):\n"));
    for p in &header.params {
        if let Some(d) = &p.default {
            fn_text.push_str(&format!("    if {0} is __rt.MISSING: {0} = {1}\n", p.name, d));
        }
    }
    for l in &region.lines {
        if l.is_empty() {
            fn_text.push('\n');
        } else {
            fn_text.push_str("    ");
            fn_text.push_str(l);
            fn_text.push('\n');
        }
    }
    let body_item: Vec<(String, String)> = body_tmpl
        .iter()
        .map(|rhs| ("_astrea_b0".to_string(), rhs.clone()))
        .collect();
    if body_tmpl.is_some() {
        fn_text.push_str("__astrea_render__.__astrea_body__ = _astrea_b0\n");
    }
    let mut reach: std::collections::HashSet<String> = astrea_idents(&fn_text);
    let mut changed = true;
    while changed {
        changed = false;
        for (name, rhs) in src.tmpls.iter().chain(src.loops.iter()).chain(body_item.iter()) {
            if reach.contains(name) {
                for id in astrea_idents(rhs) {
                    if reach.insert(id) {
                        changed = true;
                    }
                }
            }
        }
    }
    for (i, lit) in src.consts.iter().enumerate() {
        let name = format!("_astrea_c{i}");
        if reach.contains(&name) {
            code.push_str(&format!("{name} = __rt.safe({})\n", py_str(lit)));
        }
    }
    for (name, rhs) in src.tmpls.iter().chain(src.loops.iter()).chain(body_item.iter()) {
        if reach.contains(name) {
            code.push_str(&format!("{name} = {rhs}\n"));
        }
    }
    code.push('\n');
    code.push_str(&fn_text);

    let meta = Python::attach(|py| -> PyResult<Py<PyAny>> {
        let d = PyDict::new(py);
        d.set_item("name", &stem)?;
        d.set_item(
            "params",
            header.params.iter().map(|p| p.name.clone()).collect::<Vec<_>>(),
        )?;
        d.set_item(
            "required",
            header
                .params
                .iter()
                .filter(|p| p.default.is_none())
                .map(|p| p.name.clone())
                .collect::<Vec<_>>(),
        )?;
        d.set_item("attrs", header.attrs.clone())?;
        d.set_item("docstring", header.docstring.clone())?;
        Ok(d.unbind().into())
    })?;
    Ok((code, meta))
}
