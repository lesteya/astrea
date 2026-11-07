//! Position table: strips the inline markers from generated code and records
//! which spans of the final code come from which source positions.

use super::{MK_CLOSE, MK_OPEN};

/// A span of the final generated code tied to a source position.
///
/// Generated positions are those of Python code objects: 1-based lines,
/// 0-based columns in UTF-8 bytes; the end is exclusive. The source position
/// is a 1-based line and character column. A `verbatim` span is a copy of the
/// source, so offsets inside it map 1:1; otherwise the span is generated code
/// that stands for the source construct (a tag).
pub(super) struct Span {
    pub(super) gen_line: usize,
    pub(super) gen_col: usize,
    pub(super) gen_end_line: usize,
    pub(super) gen_end_col: usize,
    pub(super) src_line: usize,
    pub(super) src_col: usize,
    pub(super) verbatim: bool,
}

struct Open {
    line: usize,
    col: usize,
    src_line: usize,
    src_col: usize,
    verbatim: bool,
}

/// Cursor over the output being built.
struct Cursor {
    line: usize,
    col: usize,
}

impl Cursor {
    fn advance(&mut self, text: &str) {
        for b in text.bytes() {
            if b == b'\n' {
                self.line += 1;
                self.col = 0;
            } else {
                self.col += 1;
            }
        }
    }
}

fn parse_pos(s: &str) -> Option<(usize, usize)> {
    let (l, c) = s.split_once(':')?;
    Some((l.parse().ok()?, c.parse().ok()?))
}

/// Removes markers from `code`; returns the clean code and its spans sorted by
/// start (an enclosing span before the spans nested in it).
pub(super) fn extract(code: &str) -> (String, Vec<Span>) {
    let mut out = String::with_capacity(code.len());
    let mut spans = Vec::new();
    let mut open: Vec<Open> = Vec::new();
    let mut cur = Cursor { line: 1, col: 0 };
    let close = |o: Open, cur: &Cursor, spans: &mut Vec<Span>| {
        if (o.line, o.col) != (cur.line, cur.col) {
            spans.push(Span {
                gen_line: o.line,
                gen_col: o.col,
                gen_end_line: cur.line,
                gen_end_col: cur.col,
                src_line: o.src_line,
                src_col: o.src_col,
                verbatim: o.verbatim,
            });
        }
    };
    let mut rest = code;
    while let Some(i) = rest.find(MK_OPEN) {
        out.push_str(&rest[..i]);
        cur.advance(&rest[..i]);
        let after = &rest[i + MK_OPEN.len_utf8()..];
        let j = after.find(MK_CLOSE).unwrap_or(after.len());
        let body = &after[..j];
        rest = after.get(j + MK_CLOSE.len_utf8()..).unwrap_or("");
        match body.split_at_checked(1) {
            Some((kind @ ("S" | "A"), pos)) => {
                if let Some((src_line, src_col)) = parse_pos(pos) {
                    open.push(Open { line: cur.line, col: cur.col, src_line, src_col, verbatim: kind == "S" });
                }
            }
            Some(("E", _)) => {
                if let Some(o) = open.pop() {
                    close(o, &cur, &mut spans);
                }
            }
            _ => {}
        }
    }
    out.push_str(rest);
    cur.advance(rest);
    while let Some(o) = open.pop() {
        close(o, &cur, &mut spans);
    }
    spans.sort_by(|a, b| {
        (a.gen_line, a.gen_col)
            .cmp(&(b.gen_line, b.gen_col))
            .then((b.gen_end_line, b.gen_end_col).cmp(&(a.gen_end_line, a.gen_end_col)))
    });
    (out, spans)
}
