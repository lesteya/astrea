//! The `--- … ---` signature section.

use pyo3::prelude::*;

use super::verbatim;
use crate::CompileError;

pub(super) struct Header {
    /// module-level import code (with position markers)
    pub(super) imports_code: String,
    /// the import lines as written (for `.pyi` stubs)
    pub(super) imports: Vec<String>,
    pub(super) bound_names: Vec<String>,
    pub(super) import_all: bool,
    pub(super) params: Vec<Param>,
    pub(super) attrs: Option<String>,
    pub(super) docstring: String,
}

impl Header {
    pub(super) fn empty() -> Header {
        Header {
            imports_code: String::new(),
            imports: Vec::new(),
            bound_names: Vec::new(),
            import_all: false,
            params: Vec::new(),
            attrs: None,
            docstring: String::new(),
        }
    }

    fn push_import(&mut self, raw: &str, lno: usize) {
        self.imports_code.push_str(&verbatim(lno, 1, raw));
        self.imports_code.push('\n');
        self.imports.push(raw.to_string());
    }
}

pub(super) struct Param {
    pub(super) name: String,
    pub(super) annotation: Option<String>,
    pub(super) default: Option<String>,
    pub(super) line: usize,
    /// 1-based column of the default value
    pub(super) default_col: usize,
}

/// Byte offset of `inner` (a subslice) within `outer`.
fn offset_in(outer: &str, inner: &str) -> usize {
    inner.as_ptr() as usize - outer.as_ptr() as usize
}

pub(super) fn parse_header(lines: &[&str], path: &str, start_line: usize) -> PyResult<Header> {
    let mut h = Header::empty();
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
            h.push_import(raw, lno);
            collect_import_names(t, &mut h);
            i += 1;
            continue;
        }
        if t.starts_with("if TYPE_CHECKING") {
            h.push_import(raw, lno);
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
                        "{path}:{}: only imports are allowed inside `if TYPE_CHECKING:`",
                        start_line + i + 1
                    )));
                }
                h.push_import(l, start_line + i + 1);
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
                if h.params.iter().any(|q| q.name == p.name) {
                    return Err(CompileError::new_err(format!(
                        "{path}:{lno}: duplicate parameter `{}`",
                        p.name
                    )));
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

pub(super) fn collect_import_names(t: &str, h: &mut Header) {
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

/// `name`, `name: Type` or `name: Type = default`.
pub(super) fn parse_param_line(raw: &str, path: &str, lno: usize) -> PyResult<Option<Param>> {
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
    let after_name = t[name.len()..].trim_start();
    let (has_colon, rest) = match after_name.strip_prefix(':') {
        Some(r) => (true, r.trim_start()),
        None => (false, after_name),
    };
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
    let (ann, default) = match eq {
        Some(i) => (rest[..i].trim(), Some(rest[i + 1..].trim())),
        None => (rest.trim(), None),
    };
    if !has_colon && !ann.is_empty() {
        return Ok(None);
    }
    if default.is_some_and(|d| d.is_empty()) {
        return Err(CompileError::new_err(format!("{path}:{lno}: missing default value")));
    }
    let default_col = default.map_or(0, |d| raw[..offset_in(raw, d)].chars().count() + 1);
    Ok(Some(Param {
        name: name.to_string(),
        annotation: (!ann.is_empty()).then(|| ann.to_string()),
        default: default.map(str::to_string),
        line: lno,
        default_col,
    }))
}
