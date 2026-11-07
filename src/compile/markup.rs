//! Markup: tags, attributes, children, `#!python:` / `#!raw:` directives.

use super::region::Block;
use super::{
    advance, anchored, check_special_name, dedent, extend_parts, is_js_name, is_plain_ident, push_part, py_str,
    pybool, verbatim, CResult, Call, Part, Src, SrcPos, VOID_TAGS,
};

/// Whether an expression is a string literal (f-, t-, r-, b-strings included).
fn is_string_literal(code: &str) -> bool {
    let t = code.trim_start();
    let n = t.chars().take_while(|c| c.is_ascii_alphabetic()).count();
    n <= 2
        && t[..n].chars().all(|c| matches!(c.to_ascii_lowercase(), 'f' | 't' | 'r' | 'b' | 'u'))
        && t[n..].starts_with(['"', '\''])
}

/// Whether markup parts are more than whitespace (component `children`).
fn has_content(parts: &[Part]) -> bool {
    parts.iter().any(|p| match p {
        Part::Lit(s) => !s.trim().is_empty(),
        _ => true,
    })
}

impl<'a> Src<'a> {
    /// Parse a tag literal starting at `<`.
    /// `flat`: the tag is output-only markup (nested in markup, or the direct
    /// operand of a region-level `yield`/`return`) and is spliced as parts;
    /// otherwise a single `Part::Expr` holding a real `Tag` is returned.
    pub(super) fn parse_tag(&mut self, flat: bool) -> CResult<Vec<Part>> {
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
            let code = format!("__rt.tag(None, None, ({c},), False, False)");
            return Ok(vec![self.tag_part(start_line, start_col, &code)]);
        }

        // fragment <>...</>
        if self.peek() == Some('>') {
            self.bump();
            let body = self.parse_children(None, start_line, start_col)?;
            if flat {
                return Ok(body);
            }
            let children = self.parts_tuple(&body);
            let code = format!("__rt.tag(None, None, {children}, False, False)");
            return Ok(vec![self.tag_part(start_line, start_col, &code)]);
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
        // argument names for the component call check
        let mut call = Call {
            name: name.clone(),
            args: Vec::new(),
            spread: false,
            children: false,
            line: start_line,
            col: start_col,
        };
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
                    let clean = e.clean();
                    let t = clean.trim();
                    let p = e.pos();
                    if let Some(m) = t.strip_prefix("**") {
                        let m = m.trim_start();
                        let (l, c) = advance(p.line, p.col, &t[..t.len() - m.len()]);
                        items.push_str("(\"m\",),");
                        vals.push(format!("({})", verbatim(l, c, m.trim_end())));
                        call.spread = true;
                    } else if is_plain_ident(t) {
                        if !seen_names.insert(t.to_string()) {
                            return Err(self.err(format!("duplicate attribute `{t}`")));
                        }
                        items.push_str(&format!("(\"d\",{}),", py_str(t)));
                        vals.push(verbatim(p.line, p.col, t));
                        call.args.push(t.to_string());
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
                                call.args.push(aname.clone());
                            }
                            Some('#') if self.peek_n(1) == Some('(') => {
                                static_pre = None;
                                let e = self.parse_hash_expr()?;
                                if let Some(rest) = aname.strip_prefix("class:") {
                                    check_special_name(rest, &aname, &self)?;
                                    items.push_str(&format!("(\"c\",{}),", py_str(rest)));
                                    vals.push(format!("({})", e.code));
                                    call.args.push("class".to_string());
                                } else if let Some(rest) = aname.strip_prefix("style:") {
                                    check_special_name(rest, &aname, &self)?;
                                    items.push_str(&format!("(\"t\",{}),", py_str(rest)));
                                    vals.push(format!("({})", e.code));
                                    call.args.push("style".to_string());
                                } else {
                                    if is_js_name(&aname) && is_string_literal(&e.clean()) {
                                        return Err(self.err(format!(
                                            "string literal in JS attribute `{aname}` is not allowed"
                                        )));
                                    }
                                    if !seen_names.insert(aname.clone()) {
                                        return Err(self.err(format!(
                                            "duplicate attribute `{aname}`"
                                        )));
                                    }
                                    items.push_str(&format!("(\"d\",{}),", py_str(&aname)));
                                    vals.push(format!("({})", e.code));
                                    call.args.push(aname.clone());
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
                        call.args.push(aname.clone());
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
                call.children = has_content(&body);
                self.parts_tuple(&body)
            };
            call.args.dedup();
            self.calls.push(call);
            let k = self.intern_tmpl("k", format!("__rt.cattrs({items})"));
            let code = format!("__rt.mkcomp({name}, {k}, {vals_tuple}, {children})");
            return Ok(vec![self.tag_part(start_line, start_col, &code)]);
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
            let code = format!(
                "__rt.tag({}, {pre}, {children}, {}, {})",
                py_str(&name),
                pybool(void),
                pybool(sc)
            );
            return Ok(vec![self.tag_part(start_line, start_col, &code)]);
        }

        let open = |this: &mut Self, close: bool| -> Part {
            match &static_pre {
                Some(p) => Part::Lit(if close { format!("{p}>") } else { p.clone() }),
                None => {
                    let code = this.attrs_call(&name, &items, &vals, close);
                    this.tag_part(start_line, start_col, &code)
                }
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
                push_part(&mut parts, Part::Expr(sname, SrcPos::default()));
            }
        } else {
            push_part(&mut parts, open(self, true));
            extend_parts(&mut parts, body);
            push_part(&mut parts, Part::Lit(format!("</{name}>")));
        }
        Ok(parts)
    }

    /// Generated code standing for the tag at `line:col`.
    fn tag_part(&self, line: usize, col: usize, code: &str) -> Part {
        Part::Expr(anchored(line, col, code), SrcPos::at(line, col))
    }

    pub(super) fn attrs_call(&mut self, name: &str, items: &str, vals: &[String], close: bool) -> String {
        let t = self.intern_tmpl(
            "a",
            format!("__rt.attrs({}, {items}, {})", py_str(name), pybool(close)),
        );
        format!("{t}({})", vals.join(", "))
    }

    /// Parse a tag in Python-expression context: a real `Tag`.
    pub(super) fn parse_tag_expr(&mut self) -> CResult<String> {
        let mut parts = self.parse_tag(false)?;
        match parts.pop() {
            Some(Part::Expr(e, _)) if parts.is_empty() => Ok(e),
            _ => unreachable!("expr-context tag yields a single expression"),
        }
    }

    /// Parse element children until matching close tag.
    /// Returns physical lines for the child generator body.
    pub(super) fn parse_children(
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
                let pos = e.pos();
                lines.push(Part::Expr(e.code, pos));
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
    pub(super) fn handle_directive(&mut self, lines: &mut Vec<Part>) -> CResult<()> {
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
    pub(super) fn collect_indented_block(&mut self, marker_indent: usize) -> Block {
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
    pub(super) fn parse_rawtext_children(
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
}
