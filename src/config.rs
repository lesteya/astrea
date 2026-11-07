//! Process-wide runtime settings (`astrea.configure`).
//!
//! Defaults are read from the environment when the module is imported:
//! `ASTREA_DEBUG=1`, `ASTREA_URL_SCHEMES=sms,tg`, `ASTREA_JS_ATTRS=data-on,v-`.
//! The rule for a static attribute name is chosen when its template is
//! imported, so `configure()` must run before components are imported.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::RwLock;

use pyo3::exceptions::PyValueError;
use pyo3::prelude::*;
use pyo3::types::PyDict;

static DEBUG: AtomicBool = AtomicBool::new(false);
static URL_SCHEMES: RwLock<Vec<String>> = RwLock::new(Vec::new());
static JS_PREFIXES: RwLock<Vec<String>> = RwLock::new(Vec::new());

/// Attribute-name prefixes whose values are JavaScript: DOM event handlers,
/// htmx `hx-on*`, Alpine.js (`x-*`, `:*`, `@*`), Unpoly callbacks (`up-on-*`).
const BUILTIN_JS_PREFIXES: &[&str] = &["on", "hx-on", "x-", ":", "@", "up-on-"];
/// Attributes whose whole value is a JavaScript expression.
const BUILTIN_JS_NAMES: &[&str] = &["hx-vars"];
/// Schemes that can never be allowed in URL attributes.
const FORBIDDEN_SCHEMES: &[&str] = &["javascript", "vbscript", "data"];

fn split_list(v: &str) -> Vec<String> {
    v.split(',').map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect()
}

fn normalize_scheme(s: &str) -> Result<String, String> {
    let s = s.trim().trim_end_matches(':').to_ascii_lowercase();
    let valid = s.chars().next().is_some_and(|c| c.is_ascii_alphabetic())
        && s.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'));
    if !valid {
        return Err(format!("invalid URL scheme {s:?}"));
    }
    if FORBIDDEN_SCHEMES.contains(&s.as_str()) {
        return Err(format!("URL scheme {s:?} cannot be allowed"));
    }
    Ok(s)
}

fn normalize_prefix(p: &str) -> Result<String, String> {
    if p.is_empty() || p.chars().any(|c| c.is_whitespace() || matches!(c, '"' | '\'' | '>' | '/' | '=')) {
        return Err(format!("invalid attribute prefix {p:?}"));
    }
    Ok(p.to_string())
}

/// Applies the environment defaults; called once when `_core` is imported.
pub fn init_from_env() {
    if let Ok(v) = std::env::var("ASTREA_DEBUG") {
        DEBUG.store(v == "1", Ordering::Relaxed);
    }
    if let Ok(v) = std::env::var("ASTREA_URL_SCHEMES") {
        let schemes = split_list(&v).iter().filter_map(|s| normalize_scheme(s).ok()).collect();
        *URL_SCHEMES.write().unwrap() = schemes;
    }
    if let Ok(v) = std::env::var("ASTREA_JS_ATTRS") {
        let prefixes = split_list(&v).iter().filter_map(|p| normalize_prefix(p).ok()).collect();
        *JS_PREFIXES.write().unwrap() = prefixes;
    }
}

/// Development mode: blocked URLs raise `UnsafeURLError` instead of being replaced.
pub fn debug() -> bool {
    DEBUG.load(Ordering::Relaxed)
}

/// Whether an extra (configured) lowercase URL scheme is allowed.
pub fn scheme_allowed(scheme: &str) -> bool {
    URL_SCHEMES.read().unwrap().iter().any(|s| s == scheme)
}

/// Whether the value of attribute `name` is executed as JavaScript.
pub fn is_js_attr(name: &str) -> bool {
    BUILTIN_JS_PREFIXES.iter().any(|p| name.starts_with(p))
        || BUILTIN_JS_NAMES.contains(&name)
        || JS_PREFIXES.read().unwrap().iter().any(|p| name.starts_with(p.as_str()))
}

/// Changes runtime settings; arguments left as `None` keep their value.
///
/// `url_schemes` and `js_attr_prefixes` replace the whole configured list.
#[pyfunction]
#[pyo3(signature = (*, debug=None, url_schemes=None, js_attr_prefixes=None))]
pub fn configure(
    debug: Option<bool>,
    url_schemes: Option<Vec<String>>,
    js_attr_prefixes: Option<Vec<String>>,
) -> PyResult<()> {
    let schemes = url_schemes
        .map(|v| v.iter().map(|s| normalize_scheme(s)).collect::<Result<Vec<_>, _>>())
        .transpose()
        .map_err(PyValueError::new_err)?;
    let prefixes = js_attr_prefixes
        .map(|v| v.iter().map(|p| normalize_prefix(p)).collect::<Result<Vec<_>, _>>())
        .transpose()
        .map_err(PyValueError::new_err)?;
    if let Some(d) = debug {
        DEBUG.store(d, Ordering::Relaxed);
    }
    if let Some(s) = schemes {
        *URL_SCHEMES.write().unwrap() = s;
    }
    if let Some(p) = prefixes {
        *JS_PREFIXES.write().unwrap() = p;
    }
    Ok(())
}

/// Current settings as a dict (`debug`, `url_schemes`, `js_attr_prefixes`).
#[pyfunction]
pub fn get_config(py: Python<'_>) -> PyResult<Bound<'_, PyDict>> {
    let d = PyDict::new(py);
    d.set_item("debug", debug())?;
    d.set_item("url_schemes", URL_SCHEMES.read().unwrap().clone())?;
    d.set_item("js_attr_prefixes", JS_PREFIXES.read().unwrap().clone())?;
    Ok(d)
}
