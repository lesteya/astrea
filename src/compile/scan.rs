//! Low-level scanning: strings, `#(...)` expressions, interning of constants.

use super::{mk_verbatim, strip_markers, CErr, CResult, Part, SrcPos, Src, EXPR_KEYWORDS, MK_END};

/// A `#(...)` expression: its code (with position markers), its source text
/// and where that text starts (right after `#(`).
pub(super) struct PyExpr {
    pub(super) code: String,
    pub(super) source: String,
    pub(super) line: usize,
    pub(super) col: usize,
}

impl PyExpr {
    /// The code without position markers.
    pub(super) fn clean(&self) -> String {
        strip_markers(&self.code).into_owned()
    }

    /// Source span of the expression (surrounding whitespace excluded).
    pub(super) fn pos(&self) -> SrcPos {
        SrcPos::of(self.line, self.col, &self.source)
    }
}

impl<'a> Src<'a> {
    pub(super) fn err(&self, msg: impl Into<String>) -> CErr {
        CErr::new(self.line, self.col, msg)
    }
    pub(super) fn err_at(&self, line: usize, col: usize, msg: impl Into<String>) -> CErr {
        CErr::new(line, col, msg)
    }
    pub(super) fn rest(&self) -> &'a str {
        &self.text[self.pos..]
    }
    pub(super) fn starts(&self, s: &str) -> bool {
        self.rest().starts_with(s)
    }
    pub(super) fn peek(&self) -> Option<char> {
        self.rest().chars().next()
    }
    pub(super) fn peek_n(&self, n: usize) -> Option<char> {
        self.rest().chars().nth(n)
    }
    pub(super) fn bump(&mut self) -> Option<char> {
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
    pub(super) fn bump_n(&mut self, n: usize) {
        for _ in 0..n {
            self.bump();
        }
    }
    pub(super) fn skip_ws_inline(&mut self) {
        while matches!(self.peek(), Some(' ') | Some('\t')) {
            self.bump();
        }
    }
    pub(super) fn skip_ws(&mut self) {
        while matches!(self.peek(), Some(' ') | Some('\t') | Some('\n')) {
            self.bump();
        }
    }
    pub(super) fn at_line_start(&self) -> bool {
        let before = &self.text[..self.pos];
        match before.rfind('\n') {
            None => before.chars().all(|c| c == ' ' || c == '\t'),
            Some(i) => before[i + 1..].chars().all(|c| c == ' ' || c == '\t'),
        }
    }
    /// Indent (in columns) of the line containing `pos`, measured forward
    /// from the line start.
    pub(super) fn cur_line_indent(&self) -> usize {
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
    pub(super) fn next_name(&mut self, prefix: &str) -> String {
        self.gen_counter += 1;
        format!("__astrea_{prefix}{}", self.gen_counter)
    }
    pub(super) fn take_defs(&mut self) -> Vec<Vec<String>> {
        std::mem::take(&mut self.defs)
    }
    /// Intern an HTML literal: returns `_astrea_cN` name for a module-level Safe const.
    pub(super) fn intern(&mut self, html: &str) -> String {
        if let Some(i) = self.consts.iter().position(|c| c == html) {
            return format!("_astrea_c{i}");
        }
        let i = self.consts.len();
        self.consts.push(html.to_string());
        format!("_astrea_c{i}")
    }
    /// Intern a module-level template object (`kind` is a one-letter name tag).
    pub(super) fn intern_tmpl(&mut self, kind: &str, rhs: String) -> String {
        if let Some((n, _)) = self.tmpls.iter().find(|(_, r)| *r == rhs) {
            return n.clone();
        }
        let name = format!("_astrea_{kind}{}", self.tmpls.len());
        self.tmpls.push((name.clone(), rhs));
        name
    }
    pub(super) fn intern_loop(&mut self, rhs: String) -> String {
        if let Some((n, _)) = self.loops.iter().find(|(_, r)| *r == rhs) {
            return n.clone();
        }
        let name = format!("_astrea_l{}", self.loops.len());
        self.loops.push((name.clone(), rhs));
        name
    }
    pub(super) fn part_src(&mut self, p: &Part) -> String {
        match p {
            Part::Lit(h) => self.intern(h),
            Part::Expr(e, _) => format!("({e})"),
            Part::Block { call, .. } => call.clone(),
        }
    }
    /// Parts as an always-tuple Python expression (`()` when empty).
    pub(super) fn parts_tuple(&mut self, parts: &[Part]) -> String {
        if parts.is_empty() {
            return "()".to_string();
        }
        let items: Vec<String> = parts.iter().map(|p| self.part_src(p)).collect();
        format!("({},)", items.join(", "))
    }
    /// Parts as a yieldable expression: a lone literal is its constant.
    pub(super) fn parts_expr(&mut self, parts: &[Part]) -> String {
        if let [Part::Lit(h)] = parts {
            return self.intern(h);
        }
        self.parts_tuple(parts)
    }

    /// Length of a string-literal prefix at pos: 1 or 2 (e.g. `f`, `rb`, `rt`).
    /// Returns (prefix_len, has_replacement_fields) — true for f- and t-strings.
    pub(super) fn str_prefix(&self) -> Option<(usize, bool)> {
        let c = self.peek()?;
        if !matches!(c, 'f' | 'F' | 't' | 'T' | 'r' | 'R' | 'b' | 'B' | 'u' | 'U') {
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
            return Some((1, matches!(c, 'f' | 'F' | 't' | 'T')));
        }
        if matches!(c1, Some('f' | 'F' | 't' | 'T' | 'r' | 'R' | 'b' | 'B'))
            && matches!(self.peek_n(2), Some('"') | Some('\''))
        {
            let s: String = self.rest().chars().take(2).collect::<String>().to_lowercase();
            if matches!(s.as_str(), "rf" | "fr" | "rt" | "tr" | "rb" | "br") {
                return Some((2, s.contains(['f', 't'])));
            }
        }
        None
    }

    /// Skip a string literal; pos must be at the opening quote.
    pub(super) fn skip_string(&mut self, is_f: bool) -> CResult<()> {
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
    pub(super) fn skip_brace_section(&mut self) -> CResult<()> {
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
    pub(super) fn lt_starts_tag_py(&self) -> bool {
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
    /// Returns the expression source with position markers (tags inside are
    /// replaced by generated code); defs for nested tags are pushed to self.defs.
    pub(super) fn parse_paren_expr(&mut self) -> CResult<String> {
        let mut out = mk_verbatim(self.line, self.col);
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
                        out.push_str(MK_END);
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
                    // the generated tag code is not a copy of the source: close
                    // the verbatim span around it and reopen it after the tag
                    out.push_str(MK_END);
                    let expr = self.parse_tag_expr()?;
                    out.push_str(&expr);
                    out.push_str(&mk_verbatim(self.line, self.col));
                }
                _ => {
                    out.push(c);
                    self.bump();
                }
            }
        }
    }

    /// Parse `#( ... )`.
    pub(super) fn parse_hash_expr(&mut self) -> CResult<PyExpr> {
        debug_assert!(self.starts("#("));
        self.bump_n(2);
        let (start, line, col) = (self.pos, self.line, self.col);
        let code = self.parse_paren_expr()?;
        // the closing `)` is not part of the expression
        let source = self.text[start..self.pos - 1].to_string();
        Ok(PyExpr { code, source, line, col })
    }

    pub(super) fn is_component_name(name: &str) -> bool {
        name.split('.')
            .next()
            .and_then(|s| s.chars().next())
            .map(|c| c.is_uppercase())
            .unwrap_or(false)
    }
}
