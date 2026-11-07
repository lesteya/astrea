//! Analysis of loops/bodies that the Rust runtime can execute (fast paths).

use super::fastexpr::{self, Head, FS};
use super::header::Header;
use super::region::Scanned;
use super::{advance, anchored, py_str, py_str_tuple, pybool, strip_markers, verbatim, Part, Src, SrcPos};

impl<'a> Src<'a> {
    // ---------- fast loops ----------

    pub(super) fn mark(&self) -> (usize, usize, usize) {
        (self.pos, self.line, self.col)
    }
    pub(super) fn reset(&mut self, m: (usize, usize, usize)) {
        self.pos = m.0;
        self.line = m.1;
        self.col = m.2;
    }

    /// Skip blank/comment-only lines; indent of the next statement, None at EOF.
    pub(super) fn fl_next_indent(&mut self) -> Option<usize> {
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
    pub(super) fn fl_analyze_loop(&mut self, indent: usize) -> Option<LoopInfo> {
        let m = self.mark();
        let ndefs = self.defs.len();
        let r = self.fl_loop(indent);
        self.reset(m);
        self.defs.truncate(ndefs);
        r
    }

    pub(super) fn fl_loop(&mut self, indent: usize) -> Option<LoopInfo> {
        let (line, col) = (self.line, self.col);
        let sc = self.scan_statement(false).ok()?;
        if !sc.defs.is_empty() {
            return None;
        }
        let (targets, iter, iter_off) = match fastexpr::classify(&sc.stmt)? {
            Head::For { targets, iter, iter_off } => (targets, iter, iter_off),
            _ => return None,
        };
        let (iter_line, iter_col) = advance(line, col, &strip_markers(&sc.stmt[..iter_off]));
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
        Some(LoopInfo {
            indent,
            line,
            iter_code: verbatim(iter_line, iter_col, &strip_markers(&iter)),
            em,
            end_pos: m.0,
            nested: false,
        })
    }

    pub(super) fn fl_list(&mut self, parent: Option<usize>, in_blk: bool) -> Option<Vec<FS>> {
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
            let at = SrcPos::at(self.line, i + 1);
            let sc = self.scan_statement(true).ok()?;
            self.fl_stmt(sc, at, ind, in_blk, &mut out)?;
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

    /// One statement at `at` (its first character) of a fast list.
    pub(super) fn fl_stmt(&mut self, sc: Scanned, at: SrcPos, ind: usize, in_blk: bool, out: &mut Vec<FS>) -> Option<()> {
        let text = sc.stmt.trim();
        let y = fastexpr::word_prefix(text, "yield");
        let r = fastexpr::word_prefix(text, "return");
        if let Some(rest) = y.or(r) {
            let is_ret = r.is_some();
            if is_ret && !in_blk {
                return None;
            }
            let flat = match &sc.flat {
                Some((plen, expr, parts))
                    if strip_markers(&sc.stmt[*plen..]).trim_end() == strip_markers(expr) =>
                {
                    Some(parts.clone())
                }
                _ => None,
            };
            let stmts = match flat {
                Some(parts) => self.fl_parts(&parts)?,
                None => match fastexpr::parse_operand(rest)? {
                    Some(e) => vec![FS::Val(e, at)],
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
            Head::For { targets, iter, .. } => {
                let iter = fastexpr::parse_expr(&iter)?;
                let body = self.fl_list(Some(ind), in_blk)?;
                out.push(FS::For(targets, iter, at, body));
            }
            Head::If(c) => {
                let body = self.fl_list(Some(ind), in_blk)?;
                out.push(FS::If(vec![(c, at, body)], None));
            }
            Head::Elif(c) => {
                let body = self.fl_list(Some(ind), in_blk)?;
                match out.last_mut() {
                    Some(FS::If(branches, None)) => branches.push((c, at, body)),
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
            Head::Let(n, e) => out.push(FS::Let(n, e, at)),
        }
        Some(())
    }

    pub(super) fn fl_parts(&mut self, parts: &[Part]) -> Option<Vec<FS>> {
        let mut v = Vec::new();
        for p in parts {
            match p {
                Part::Lit(h) => v.push(FS::Lit(h.clone())),
                Part::Expr(e, pos) => v.push(FS::Val(fastexpr::parse_expr(e)?, *pos)),
                Part::Block { src, first_line, .. } => {
                    v.push(FS::Blk(self.fl_block(src, *first_line)?))
                }
            }
        }
        Some(v)
    }

    pub(super) fn fl_block(&mut self, src: &str, first_line: usize) -> Option<Vec<FS>> {
        let mut sub = self.sub(src, first_line);
        let list = sub.fl_list(None, true)?;
        if sub.fl_next_indent().is_some() {
            return None;
        }
        self.absorb(sub);
        Some(list)
    }

    /// `(file, component name)` arguments of `__rt.loop` / `__rt.body`.
    fn origin_args(&self) -> String {
        format!("{}, {}", py_str(&self.filename), py_str(&self.self_name))
    }

    /// `yield __rt.each(...)` line replacing a fast loop; interns its template.
    pub(super) fn each_line(&mut self, info: &LoopInfo, lazy: bool) -> String {
        let em = &info.em;
        let ints: Vec<String> = em.targets.iter().map(|t| t.to_string()).collect();
        let targets = format!("({},)", ints.join(","));
        let rhs = format!(
            "__rt.loop({}, {}, {}, {}, {})",
            py_str_tuple(&em.slot_names),
            py_str_tuple(&em.outer_names),
            targets,
            em.body,
            self.origin_args()
        );
        let name = self.intern_loop(rhs);
        let caps = if em.outer_names.is_empty() {
            "()".to_string()
        } else {
            let v: Vec<String> = em.outer_names.iter().map(|n| format!("lambda: {n}")).collect();
            format!("({},)", v.join(", "))
        };
        let call = format!("yield __rt.each({name}, ({}), {caps}, {})", info.iter_code, pybool(lazy));
        format!("{}{}", " ".repeat(info.indent), anchored(info.line, info.indent + 1, &call))
    }
}

pub(super) struct LoopInfo {
    pub(super) indent: usize,
    /// line of the `for` statement
    pub(super) line: usize,
    /// the iterable expression (with position markers)
    pub(super) iter_code: String,
    pub(super) em: fastexpr::Emitted,
    pub(super) end_pos: usize,
    pub(super) nested: bool,
}

/// Rust-evaluated version of the whole component body, when it is in the fast subset.
pub(super) fn analyze_body(src: &mut Src, header: &Header, body_text: &str, first_line: usize) -> Option<String> {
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
        "__rt.body({}, {}, {}, {}, globals(), {})",
        py_str_tuple(&em.slot_names),
        em.params,
        attrs_slot,
        em.body,
        src.origin_args()
    ))
}
