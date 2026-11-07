//! URL-attribute checks (scheme allow-list, WHATWG-style normalization).

use std::borrow::Cow;

use pyo3::prelude::*;
use pyo3::sync::PyOnceLock;

use crate::config;
use crate::UnsafeURLError;

static TEMPLATE_URL: PyOnceLock<Py<PyAny>> = PyOnceLock::new();

/// URL from a t-string (`astrea.urls.url`): each interpolation is
/// percent-encoded according to its position (path, query, fragment).
pub(crate) fn template_url(v: &Bound<'_, PyAny>) -> PyResult<String> {
    let py = v.py();
    let f = TEMPLATE_URL.get_or_try_init(py, || -> PyResult<Py<PyAny>> {
        Ok(py.import("astrea.urls")?.getattr("url")?.unbind())
    })?;
    f.bind(py).call1((v,))?.extract()
}

pub(crate) const URL_ATTRS: &[&str] = &[
    "href", "src", "srcset", "action", "formaction", "poster", "cite", "data",
    "xlink:href", "hx-get", "hx-post", "hx-put", "hx-patch", "hx-delete",
];
pub(crate) const SRC_ATTRS: &[&str] = &["src", "srcset", "poster"];

pub(crate) fn check_url_scheme<'a>(value: &'a str, attr: &str) -> PyResult<Cow<'a, str>> {
    let plain = {
        let b = value.as_bytes();
        !b.iter().any(|&c| matches!(c, b':' | b'\t' | b'\r' | b'\n'))
            && value
                .chars()
                .next()
                .map_or(true, |c| !(c.is_whitespace() || c.is_control()))
            && value
                .chars()
                .next_back()
                .map_or(true, |c| !(c.is_whitespace() || c.is_control()))
    };
    if plain {
        return Ok(Cow::Borrowed(value));
    }
    // WHATWG-ish normalization: strip control/ws at edges, drop \t \r \n inside
    let mut norm: String = value
        .chars()
        .filter(|c| !matches!(c, '\t' | '\r' | '\n'))
        .collect();
    norm = norm.trim_matches(|c: char| c.is_whitespace() || c.is_control()).to_string();

    let mut scheme = String::new();
    let mut has_scheme = false;
    for (i, c) in norm.char_indices() {
        if c == ':' {
            if i > 0
                && scheme
                    .chars()
                    .enumerate()
                    .all(|(j, ch)| if j == 0 { ch.is_ascii_alphabetic() } else { ch.is_ascii_alphanumeric() || matches!(ch, '+' | '-' | '.') })
            {
                has_scheme = true;
            }
            break;
        }
        if matches!(c, '/' | '?' | '#') {
            break;
        }
        scheme.push(c);
    }

    let ok = if !has_scheme {
        true
    } else {
        let s = scheme.to_ascii_lowercase();
        match s.as_str() {
            "http" | "https" | "mailto" | "tel" => true,
            "data" if SRC_ATTRS.contains(&attr) => {
                let rest = norm[scheme.len() + 1..].to_ascii_lowercase();
                ["image/png", "image/jpeg", "image/gif", "image/webp", "image/avif"]
                    .iter()
                    .any(|p| rest.starts_with(p))
            }
            _ => config::scheme_allowed(&s),
        }
    };
    if ok {
        Ok(Cow::Owned(norm))
    } else if config::debug() {
        Err(UnsafeURLError::new_err(format!(
            "blocked URL scheme in attribute `{attr}`: {value:?}"
        )))
    } else {
        Ok(Cow::Borrowed("about:invalid#astrea-blocked"))
    }
}
