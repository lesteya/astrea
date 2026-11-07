//! Python regions (component body, `#!python:` blocks): statements and the
//! `return`/`yield` rewriting.

use super::fastloop::LoopInfo;
use super::{mk_verbatim, scan_keywords, verbatim, CResult, Part, Src, MK_END};

impl<'a> Src<'a> {
    // ---------- python region ----------

    /// Compile a Python region (component body or `#!python:` block content).
    /// Returns physical code lines + whether region contains return/yield.
    pub(super) fn compile_region(&mut self, text: &str, first_line: usize, lazy: bool) -> CResult<Region> {
        let mut sub = self.sub(text, first_line);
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

            let (stmt_line, stmt_col) = (sub.line, sub.col);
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
                        // `stmt[..rp]` is indentation: byte offsets are columns
                        let expr = verbatim(stmt_line, stmt_col + rp + 6, stmt[rp + 6..].trim_end());
                        out.push(RLine::Ret { pad: pad.clone(), expr });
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
            let text = stmt.trim_end_matches('\n');
            if text.trim().is_empty() {
                out.push(RLine::Plain(String::new()));
            } else {
                out.push(RLine::Plain(verbatim(stmt_line, stmt_col, text)));
            }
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
        self.absorb(sub);
        Ok(Region { lines, has_ret, is_gen: has_yield })
    }

    /// Scan one Python statement (up to its terminating newline / `;`),
    /// converting tags into generated code.
    pub(super) fn scan_statement(&mut self, flat_ok: bool) -> CResult<Scanned> {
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
                    // generated tag code is not a copy of the source: close the
                    // statement's verbatim span around it, reopen after the tag
                    stmt.push_str(MK_END);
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
                    stmt.push_str(&mk_verbatim(self.line, self.col));
                }
                Some(_) => {
                    stmt.push(self.bump().unwrap());
                }
            }
        }
        Ok(Scanned { stmt, defs: stmt_defs, flat: flat_info })
    }

    pub(super) fn at_blank_line(&self) -> bool {
        let r = self.rest();
        let eol = r.find('\n').unwrap_or(r.len());
        r[..eol].trim().is_empty()
    }
}

pub(super) struct Scanned {
    pub(super) stmt: String,
    pub(super) defs: Vec<Vec<String>>,
    /// (statement prefix length, flat expression text, parts) of the last flat tag
    pub(super) flat: Option<(usize, String, Vec<Part>)>,
}

pub(super) struct Block {
    pub(super) text: String,
    pub(super) first_line: usize,
}

pub(super) struct Region {
    pub(super) lines: Vec<String>,
    pub(super) has_ret: bool,
    pub(super) is_gen: bool,
}

pub(super) enum RLine {
    Plain(String),
    Ret { pad: String, expr: String },
    LoopStart(usize),
    LoopEnd(usize),
}

pub(super) fn is_for_start(rest: &str) -> bool {
    let t = rest.trim_start_matches([' ', '\t']);
    t.starts_with("for ") || t.starts_with("for\t") || t.starts_with("for(")
}

/// None of the names bound by the loop may be used by other generated lines
/// (after the loop; before it too when the loop is nested in a compound statement).
pub(super) fn loop_is_free(info: &LoopInfo, out: &[RLine], start: usize, end: usize) -> bool {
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
