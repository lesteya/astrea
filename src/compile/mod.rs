//! Compiler: `.astrea` source → Python module source + metadata.
//!
//! - `header`: the `--- … ---` signature;
//! - `region`: Python code of the body and of `#!python:` blocks;
//! - `markup`: tags, attributes, children;
//! - `scan`: strings, `#(...)` expressions, interning;
//! - `fastloop` / `fastexpr`: loops and bodies that the Rust runtime executes;
//! - `positions`: the generated-code → source position table.

mod fastexpr;
mod fastloop;
mod header;
mod markup;
mod positions;
mod region;
mod scan;

use std::borrow::Cow;

use pyo3::prelude::*;
use pyo3::types::{PyDict, PyList, PyTuple};

use crate::CompileError;
use fastloop::analyze_body;
use header::{parse_header, Header};

// ---------- source positions ----------
//
// Generated code carries inline markers (Unicode noncharacters, rejected in
// templates) tying its spans to source positions: `S line:col` opens text
// copied verbatim from the source, `A line:col` opens generated code that
// stands for a source construct (a tag), `E` closes the innermost span.
// `positions::extract` strips them from the final code.

const MK_OPEN: char = '\u{FDD0}';
const MK_CLOSE: char = '\u{FDD1}';
const MK_END: &str = "\u{FDD0}E\u{FDD1}";

fn mk_verbatim(line: usize, col: usize) -> String {
    format!("{MK_OPEN}S{line}:{col}{MK_CLOSE}")
}

fn mk_anchor(line: usize, col: usize) -> String {
    format!("{MK_OPEN}A{line}:{col}{MK_CLOSE}")
}

/// `text` copied verbatim from `line:col`, as one span.
fn verbatim(line: usize, col: usize, text: &str) -> String {
    format!("{}{text}{MK_END}", mk_verbatim(line, col))
}

/// Generated `code` standing for the construct at `line:col`.
fn anchored(line: usize, col: usize, code: &str) -> String {
    format!("{}{code}{MK_END}", mk_anchor(line, col))
}

fn strip_markers(s: &str) -> Cow<'_, str> {
    if !s.contains(MK_OPEN) {
        return Cow::Borrowed(s);
    }
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(i) = rest.find(MK_OPEN) {
        out.push_str(&rest[..i]);
        let after = &rest[i..];
        rest = match after.find(MK_CLOSE) {
            Some(j) => &after[j + MK_CLOSE.len_utf8()..],
            None => "",
        };
    }
    out.push_str(rest);
    Cow::Owned(out)
}

/// Position right after `text` that starts at `line:col` (1-based, characters).
fn advance(mut line: usize, mut col: usize, text: &str) -> (usize, usize) {
    for c in text.chars() {
        if c == '\n' {
            line += 1;
            col = 1;
        } else {
            col += 1;
        }
    }
    (line, col)
}

/// Source span of an expression: 1-based line/column; `end` is the exclusive
/// end column when the expression fits on one line, else 0.
#[derive(Debug, Clone, Copy, Default)]
struct SrcPos {
    line: usize,
    col: usize,
    end: usize,
}

impl SrcPos {
    fn at(line: usize, col: usize) -> SrcPos {
        SrcPos { line, col, end: 0 }
    }
    /// Span of source `text` (markers ignored) starting at `line:col`.
    fn of(line: usize, col: usize, text: &str) -> SrcPos {
        let text = strip_markers(text);
        let lead = text.len() - text.trim_start().len();
        let (line, col) = advance(line, col, &text[..lead]);
        let t = text.trim();
        let end = if t.contains('\n') { 0 } else { col + t.chars().count() };
        SrcPos { line, col, end }
    }
}

/// A component invocation `<Name ...>`, checked against the component's signature.
#[derive(Debug, Clone)]
struct Call {
    name: String,
    /// argument names given statically (`class:x` adds `class`, `style:y` adds `style`)
    args: Vec<String>,
    /// `#(**mapping)`: argument names are known only at render time
    spread: bool,
    children: bool,
    line: usize,
    col: usize,
}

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

/// One piece of markup content: static HTML, a Python expression (with
/// position markers) and its source span, or a call of a hoisted `#!python:`
/// block (`*__astrea_blkN()` or `__astrea_blkN()`).
#[derive(Debug, Clone)]
enum Part {
    Lit(String),
    Expr(String, SrcPos),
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
    crate::config::is_js_attr(aname)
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
    /// template path (for error frames of Rust-executed code)
    filename: String,
    /// component invocations, for argument checks
    calls: Vec<Call>,
}

impl<'a> Src<'a> {
    /// A scanner over `text` that shares interning state with `self`.
    fn sub<'b>(&self, text: &'b str, first_line: usize) -> Src<'b> {
        Src {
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
            filename: self.filename.clone(),
            calls: Vec::new(),
        }
    }

    /// Takes back the interning state (and recorded calls) from a `sub` scanner.
    fn absorb(&mut self, sub: Src<'_>) {
        self.gen_counter = sub.gen_counter;
        self.consts = sub.consts;
        self.tmpls = sub.tmpls;
        self.loops = sub.loops;
        self.calls.extend(sub.calls);
    }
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
    // whole keyword at `i` (an ASCII position, so a char boundary)
    let keyword_at = |i: usize, kw: &str| -> bool {
        b[i..].starts_with(kw.as_bytes())
            && !stmt[..i].chars().next_back().is_some_and(is_word_char)
            && !stmt[i + kw.len()..].chars().next().is_some_and(is_word_char)
    };
    let mut i = 0;
    while i < b.len() {
        let c = b[i];
        if c == b'\'' || c == b'"' {
            let q = [c, c, c];
            let triple = b[i..].starts_with(&q);
            i += if triple { 3 } else { 1 };
            while i < b.len() {
                if b[i] == b'\\' {
                    i += 2;
                    continue;
                }
                if triple && b[i..].starts_with(&q) {
                    i += 3;
                    break;
                }
                if !triple && b[i] == c {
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
        if c == b'r' && keyword_at(i, "return") {
            r.has_return = true;
            if r.return_pos.is_none() {
                r.return_pos = Some(i);
            }
            i += 6;
            continue;
        }
        if c == b'y' && keyword_at(i, "yield") {
            r.has_yield = true;
            i += 5;
            continue;
        }
        i += 1;
    }
    r
}

fn is_word_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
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
    if let Some((i, line)) = source.lines().enumerate().find(|(_, l)| l.contains([MK_OPEN, MK_CLOSE])) {
        let col = line.chars().take_while(|c| !matches!(*c, MK_OPEN | MK_CLOSE)).count() + 1;
        return Err(CompileError::new_err(format!(
            "{filename}:{}:{col}: noncharacters U+FDD0/U+FDD1 are not allowed in templates",
            i + 1
        )));
    }
    let lines: Vec<&str> = source.lines().collect();
    let mut header = Header::empty();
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
        filename: filename.to_string(),
        calls: Vec::new(),
    };
    let region = src.compile_region(&body_text, body_first_line, true).map_err(|e| {
        CompileError::new_err(format!("{filename}:{}:{}: {}", e.line, e.col, e.msg))
    })?;
    if !region.has_ret {
        return Err(CompileError::new_err(format!(
            "{filename}: component body must contain `return` or `yield`"
        )));
    }
    let calls = dedup_calls(std::mem::take(&mut src.calls));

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
            let d = verbatim(p.line, p.default_col, d);
            fn_text.push_str(&format!("    if {0} is __rt.MISSING: {0} = {d}\n", p.name));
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
    let (code, spans) = positions::extract(&code);

    let meta = Python::attach(|py| -> PyResult<Py<PyAny>> {
        let d = PyDict::new(py);
        d.set_item("name", &stem)?;
        d.set_item("filename", filename)?;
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
        // (name, annotation | None, default source | None, line) for stubs and docs
        let sig = PyList::empty(py);
        for p in &header.params {
            sig.append((&p.name, &p.annotation, &p.default, p.line))?;
        }
        d.set_item("signature", sig)?;
        d.set_item("imports", header.imports.clone())?;
        let cl = PyList::empty(py);
        for c in &calls {
            let cd = PyDict::new(py);
            cd.set_item("name", &c.name)?;
            cd.set_item("args", PyTuple::new(py, &c.args)?)?;
            cd.set_item("spread", c.spread)?;
            cd.set_item("children", c.children)?;
            cd.set_item("line", c.line)?;
            cd.set_item("col", c.col)?;
            cl.append(cd)?;
        }
        d.set_item("calls", cl)?;
        let sp = PyList::empty(py);
        for s in &spans {
            sp.append((s.gen_line, s.gen_col, s.gen_end_line, s.gen_end_col, s.src_line, s.src_col, s.verbatim))?;
        }
        d.set_item("spans", sp)?;
        Ok(d.unbind().into())
    })?;
    Ok((code, meta))
}

/// Analysis passes re-parse parts of the body: keep one record per tag.
fn dedup_calls(mut calls: Vec<Call>) -> Vec<Call> {
    calls.sort_by_key(|c| (c.line, c.col));
    calls.dedup_by_key(|c| (c.line, c.col));
    calls
}
