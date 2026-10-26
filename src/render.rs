use pyo3::basic::CompareOp;
use pyo3::exceptions::{PyNameError, PyRecursionError, PyTypeError, PyUnboundLocalError, PyValueError};
use pyo3::sync::PyOnceLock;
use pyo3::intern;
use pyo3::prelude::*;
use pyo3::types::{PyBool, PyBytes, PyDict, PyFloat, PyInt, PyIterator, PyList, PyString, PyTuple};
use std::borrow::Cow;
use std::cell::Cell;
use std::collections::{HashMap, HashSet};
use std::fmt::Write as _;
use std::sync::atomic::{AtomicUsize, Ordering};

use crate::UnsafeURLError;

// ---------- helpers ----------

static MISSING_OBJ: PyOnceLock<Py<PyAny>> = PyOnceLock::new();

pub fn missing(py: Python<'_>) -> PyResult<Py<PyAny>> {
    let m = MISSING_OBJ.get_or_try_init(py, || -> PyResult<Py<PyAny>> {
        Ok(py.eval(c"object()", None, None)?.unbind())
    })?;
    Ok(m.clone_ref(py))
}

const MAX_NESTING: usize = 256;

thread_local! {
    static NESTING: Cell<usize> = const { Cell::new(0) };
}

struct NestGuard;

impl NestGuard {
    fn enter() -> PyResult<NestGuard> {
        let depth = NESTING.with(|c| {
            let v = c.get() + 1;
            c.set(v);
            v
        });
        let guard = NestGuard;
        if depth > MAX_NESTING {
            return Err(PyRecursionError::new_err(format!(
                "astrea: component nesting too deep (limit {MAX_NESTING})"
            )));
        }
        Ok(guard)
    }
}

impl Drop for NestGuard {
    fn drop(&mut self) {
        NESTING.with(|c| c.set(c.get() - 1));
    }
}

const fn escape_table() -> [u8; 256] {
    let mut t = [0u8; 256];
    t[b'&' as usize] = 1;
    t[b'<' as usize] = 2;
    t[b'>' as usize] = 3;
    t[b'"' as usize] = 4;
    t[b'\'' as usize] = 5;
    t
}

static ESCAPE: [u8; 256] = escape_table();
const ESCAPES: [&str; 6] = ["", "&amp;", "&lt;", "&gt;", "&quot;", "&#x27;"];

pub fn escape_into(out: &mut String, s: &str) {
    let bytes = s.as_bytes();
    let mut last = 0;
    for (i, &b) in bytes.iter().enumerate() {
        let k = ESCAPE[b as usize];
        if k == 0 {
            continue;
        }
        out.push_str(&s[last..i]);
        out.push_str(ESCAPES[k as usize]);
        last = i + 1;
    }
    out.push_str(&s[last..]);
}

fn decode_entity(name: &str) -> Option<char> {
    if let Some(num) = name.strip_prefix('#') {
        let code = if let Some(hex) = num.strip_prefix(['x', 'X']) {
            if hex.is_empty() || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
                return None;
            }
            u32::from_str_radix(hex, 16).ok()?
        } else {
            if num.is_empty() || !num.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            num.parse::<u32>().ok()?
        };
        if code == 0 {
            return None;
        }
        return char::from_u32(code);
    }
    if name.is_empty() || !name.bytes().all(|b| b.is_ascii_alphanumeric()) {
        return None;
    }
    match name {
        "amp" => Some('&'),
        "lt" => Some('<'),
        "gt" => Some('>'),
        "quot" => Some('"'),
        "apos" => Some('\''),
        "nbsp" => Some('\u{a0}'),
        _ => None,
    }
}

fn decode_entities(s: &str) -> String {
    let mut r = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(i) = rest.find('&') {
        r.push_str(&rest[..i]);
        let after = &rest[i + 1..];
        let semi = after.bytes().take(33).position(|b| b == b';');
        match semi.and_then(|p| decode_entity(&after[..p]).map(|c| (p, c))) {
            Some((p, c)) => {
                r.push(c);
                rest = &after[p + 1..];
            }
            None => {
                r.push('&');
                rest = after;
            }
        }
    }
    r.push_str(rest);
    r
}

fn debug_mode() -> bool {
    std::env::var("ASTREA_DEBUG").map(|v| v == "1").unwrap_or(false)
}

const URL_ATTRS: &[&str] = &[
    "href", "src", "srcset", "action", "formaction", "poster", "cite", "data",
    "xlink:href", "hx-get", "hx-post", "hx-put", "hx-patch", "hx-delete",
];
const SRC_ATTRS: &[&str] = &["src", "srcset", "poster"];

fn is_js_attr(name: &str) -> bool {
    name.starts_with("on")
        || name.starts_with("hx-on")
        || name.starts_with("x-")
        || name.starts_with(':')
        || name.starts_with('@')
}

fn is_attr_name_ok(name: &str) -> bool {
    !name.is_empty()
        && name
            .chars()
            .all(|c| !c.is_whitespace() && !c.is_control() && !matches!(c, '"' | '\'' | '>' | '/' | '='))
}

fn check_url_scheme<'a>(value: &'a str, attr: &str) -> PyResult<Cow<'a, str>> {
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
            _ => extra_schemes().contains(&s),
        }
    };
    if ok {
        Ok(Cow::Owned(norm))
    } else if debug_mode() {
        Err(UnsafeURLError::new_err(format!(
            "blocked URL scheme in attribute `{attr}`: {value:?}"
        )))
    } else {
        Ok(Cow::Borrowed("about:invalid#astrea-blocked"))
    }
}

fn extra_schemes() -> Vec<String> {
    std::env::var("ASTREA_URL_SCHEMES")
        .map(|v| v.split(',').map(|s| s.trim().to_ascii_lowercase()).filter(|s| !s.is_empty()).collect())
        .unwrap_or_default()
}

fn json_dumps(py: Python<'_>, v: &Bound<'_, PyAny>) -> PyResult<String> {
    let json = py.import("json")?;
    let kw = PyDict::new(py);
    kw.set_item("separators", PyTuple::new(py, [",", ":"])?)?;
    kw.set_item("ensure_ascii", false)?;
    json.getattr("dumps")?.call((v,), Some(&kw))?.extract::<String>()
}

/// Exception-free attribute presence check (swallows errors).
fn has_attr(v: &Bound<'_, PyAny>, name: &Bound<'_, PyString>) -> bool {
    unsafe { pyo3::ffi::PyObject_HasAttr(v.as_ptr(), name.as_ptr()) != 0 }
}

fn has_html(v: &Bound<'_, PyAny>) -> bool {
    has_attr(v, intern!(v.py(), "__html__"))
}

fn is_iterable(v: &Bound<'_, PyAny>) -> bool {
    let py = v.py();
    has_attr(v, intern!(py, "__iter__")) || has_attr(v, intern!(py, "__getitem__"))
}

fn is_numpy_bool(v: &Bound<'_, PyAny>) -> bool {
    let ty = v.get_type();
    let module_ok = ty
        .module()
        .ok()
        .and_then(|m| m.to_str().ok().map(|s| s == "numpy"))
        .unwrap_or(false);
    if !module_ok {
        return false;
    }
    matches!(ty.name().ok().and_then(|n| n.to_str().ok().map(|s| s == "bool_" || s == "bool")), Some(true))
}

fn push_int(out: &mut String, v: &Bound<'_, PyAny>) -> PyResult<()> {
    match v.extract::<i64>() {
        Ok(n) => {
            let _ = write!(out, "{n}");
        }
        Err(_) => out.push_str(&v.str()?.to_cow()?),
    }
    Ok(())
}

// ---------- value -> output ----------

static LAST_LEN: AtomicUsize = AtomicUsize::new(0);
const MAX_PREALLOC: usize = 4 << 20;

fn render_value(v: &Bound<'_, PyAny>, out: &mut String, ctx: &Py<PyAny>, py: Python<'_>, foreign: bool, what: &str) -> PyResult<()> {
    if v.is_exact_instance_of::<PyString>() {
        let s = v.downcast_exact::<PyString>()?;
        escape_into(out, s.to_str()?);
        return Ok(());
    }
    if let Ok(s) = v.downcast::<Safe>() {
        out.push_str(&s.get().html);
        return Ok(());
    }
    if let Ok(t) = v.downcast::<PyTuple>() {
        for item in t.iter() {
            render_value(&item, out, ctx, py, foreign, what)?;
        }
        return Ok(());
    }
    if let Ok(l) = v.downcast::<PyList>() {
        for item in l.iter() {
            render_value(&item, out, ctx, py, foreign, what)?;
        }
        return Ok(());
    }
    if let Ok(f) = v.downcast::<Frag>() {
        return render_frag(f.get(), out, ctx, py, foreign, what);
    }
    if let Ok(l) = v.downcast::<LoopRun>() {
        return render_loop_run(l.get(), out, ctx, py, foreign, what);
    }
    if v.is_none() {
        return Ok(());
    }
    if let Ok(b) = v.downcast_exact::<PyBool>() {
        if b.is_true() {
            return Err(PyTypeError::new_err(format!("{what}: True cannot be rendered")));
        }
        return Ok(());
    }
    if v.is_exact_instance_of::<PyInt>() {
        return push_int(out, v);
    }
    if v.is_exact_instance_of::<PyFloat>() {
        out.push_str(&v.str()?.to_cow()?);
        return Ok(());
    }
    if let Ok(t) = v.downcast::<Tag>() {
        return render_tag(t.get(), out, ctx, py, foreign);
    }
    if let Ok(c) = v.downcast::<Component>() {
        return render_component(c.get(), out, ctx, py, foreign, what);
    }
    if let Ok(s) = v.downcast::<SelfClose>() {
        push_selfclose(s.get(), out, foreign);
        return Ok(());
    }
    if let Ok(s) = v.downcast::<PyString>() {
        if has_html(v) {
            let h = v.call_method0(intern!(py, "__html__"))?;
            out.push_str(&h.str()?.to_cow()?);
        } else {
            escape_into(out, s.to_str()?);
        }
        return Ok(());
    }
    if has_html(v) {
        let h = v.call_method0(intern!(py, "__html__"))?;
        out.push_str(&h.extract::<Cow<'_, str>>()?);
        return Ok(());
    }
    if v.is_instance_of::<PyBytes>()
        || v.is_instance_of::<PyDict>()
        || v.is_instance_of::<pyo3::types::PySet>()
        || v.is_instance_of::<pyo3::types::PyFrozenSet>()
        || v.is_callable()
    {
        return Err(PyTypeError::new_err(format!(
            "{what}: value of type {} cannot be rendered",
            v.get_type().name()?
        )));
    }
    if is_iterable(v) {
        for item in PyIterator::from_object(v)? {
            render_value(&item?, out, ctx, py, foreign, what)?;
        }
        return Ok(());
    }
    if is_numpy_bool(v) {
        if v.is_truthy()? {
            return Err(PyTypeError::new_err(format!("{what}: True cannot be rendered")));
        }
        return Ok(());
    }
    escape_into(out, &v.str()?.to_cow()?);
    Ok(())
}

// ---------- pyclasses ----------

#[pyclass(frozen, module = "astrea._core")]
pub struct Safe {
    html: String,
}

#[pymethods]
impl Safe {
    fn __html__(&self) -> &str {
        &self.html
    }
    fn __repr__(&self) -> String {
        format!("raw({:?})", self.html)
    }
    fn __str__(&self) -> &str {
        &self.html
    }
}

#[pyfunction]
pub fn raw(html: &str) -> Safe {
    Safe { html: html.to_string() }
}

#[pyclass(frozen, module = "astrea._core")]
pub struct SelfClose {
    name: String,
}

fn push_selfclose(s: &SelfClose, out: &mut String, foreign: bool) {
    if foreign {
        out.push_str("/>");
    } else {
        out.push_str("></");
        out.push_str(&s.name);
        out.push('>');
    }
}

#[pymethods]
impl SelfClose {
    fn __repr__(&self) -> String {
        format!("SelfClose({:?})", self.name)
    }
}

#[pyfunction]
pub fn selfclose(name: String) -> SelfClose {
    SelfClose { name }
}

#[pyclass(frozen, module = "astrea._core")]
pub struct Tag {
    name: Option<String>,
    pre: String,
    children: Py<PyTuple>,
    void: bool,
    self_close: bool,
}

#[pymethods]
impl Tag {
    fn __html__(&self, py: Python<'_>) -> PyResult<String> {
        let mut out = String::new();
        let none = py.None();
        render_tag(self, &mut out, &none, py, false).map(|_| out)
    }
}

#[pyfunction]
pub fn tag(
    name: Option<String>,
    pre: Option<&Bound<'_, Safe>>,
    children: Bound<'_, PyTuple>,
    void: bool,
    self_close: bool,
) -> Tag {
    Tag {
        name,
        pre: pre.map(|p| p.get().html.clone()).unwrap_or_default(),
        children: children.unbind(),
        void,
        self_close,
    }
}

fn render_tag(t: &Tag, out: &mut String, ctx: &Py<PyAny>, py: Python<'_>, foreign: bool) -> PyResult<()> {
    let name = match &t.name {
        None => {
            for c in t.children.bind(py).iter() {
                render_value(&c, out, ctx, py, foreign, "fragment child")?;
            }
            return Ok(());
        }
        Some(n) => n,
    };
    out.push_str(&t.pre);
    if t.void {
        out.push('>');
        return Ok(());
    }
    let inner_foreign = foreign || name == "svg" || name == "math";
    if t.self_close {
        if inner_foreign {
            out.push_str("/>");
        } else {
            out.push_str("></");
            out.push_str(name);
            out.push('>');
        }
        return Ok(());
    }
    out.push('>');
    for c in t.children.bind(py).iter() {
        render_value(&c, out, ctx, py, inner_foreign, "tag child")?;
    }
    out.push_str("</");
    out.push_str(name);
    out.push('>');
    Ok(())
}

#[pyclass(frozen, module = "astrea._core")]
pub struct Component {
    func: Py<PyAny>,
    kwargs: Py<PyDict>,
    body: Option<Py<BodyTemplate>>,
}

fn body_of(func: &Bound<'_, PyAny>) -> Option<Py<BodyTemplate>> {
    let b = func.getattr(intern!(func.py(), "__astrea_body__")).ok()?;
    b.downcast_into::<BodyTemplate>().ok().map(|b| b.unbind())
}

fn render_component(
    c: &Component,
    out: &mut String,
    ctx: &Py<PyAny>,
    py: Python<'_>,
    foreign: bool,
    what: &str,
) -> PyResult<()> {
    let _guard = NestGuard::enter()?;
    if let Some(b) = &c.body {
        return b.get().render_into(py, ctx, c.kwargs.bind(py), out, foreign, what);
    }
    let res = c.func.bind(py).call((ctx.clone_ref(py),), Some(c.kwargs.bind(py)))?;
    render_value(&res, out, ctx, py, foreign, what)
}

#[pymethods]
impl Component {
    #[new]
    fn new(py: Python<'_>, func: Py<PyAny>, kwargs: Py<PyDict>) -> Self {
        let body = body_of(func.bind(py));
        Component { func, kwargs, body }
    }
    fn __html__(&self, py: Python<'_>) -> PyResult<String> {
        let mut out = String::new();
        render_component(self, &mut out, &py.None(), py, false, "component")?;
        Ok(out)
    }
    fn __repr__(&self, py: Python<'_>) -> PyResult<String> {
        Ok(format!(
            "Component({:?})",
            self.kwargs.bind(py).repr()?.extract::<String>()?
        ))
    }
}

// ---------- attribute values ----------

#[derive(Clone, Copy)]
enum Rule {
    Aria,
    Js,
    Url,
    Srcdoc,
    Plain,
}

fn rule_for(name: &str) -> Rule {
    if name.starts_with("aria-") {
        Rule::Aria
    } else if is_js_attr(name) {
        Rule::Js
    } else if URL_ATTRS.contains(&name) {
        Rule::Url
    } else if name == "srcdoc" {
        Rule::Srcdoc
    } else {
        Rule::Plain
    }
}

enum AttrOut<'a> {
    Str(Cow<'a, str>),
    Flag,
}

fn url_check<'a>(rule: Rule, name: &str, s: Cow<'a, str>) -> PyResult<Cow<'a, str>> {
    if let Rule::Url = rule {
        return match s {
            Cow::Borrowed(b) => check_url_scheme(b, name),
            Cow::Owned(o) => Ok(Cow::Owned(check_url_scheme(&o, name)?.into_owned())),
        };
    }
    Ok(s)
}

fn bool_attr<'a>(name: &str, rule: Rule, b: bool) -> PyResult<Option<AttrOut<'a>>> {
    if let Rule::Aria = rule {
        return Ok(Some(AttrOut::Str(Cow::Borrowed(if b { "true" } else { "false" }))));
    }
    if b {
        if let Rule::Js = rule {
            return Err(PyTypeError::new_err(format!("attribute `{name}`: invalid bool value")));
        }
        return Ok(Some(AttrOut::Flag));
    }
    Ok(None)
}

fn not_allowed(name: &str, v: &Bound<'_, PyAny>) -> PyErr {
    match v.get_type().name() {
        Ok(t) => PyTypeError::new_err(format!("attribute `{name}`: value of type {t} is not allowed")),
        Err(e) => e,
    }
}

fn attr_value<'a>(name: &str, rule: Rule, v: &'a Bound<'_, PyAny>) -> PyResult<Option<AttrOut<'a>>> {
    let py = v.py();
    if v.is_none() {
        return Ok(None);
    }
    if let Ok(b) = v.downcast_exact::<PyBool>() {
        return bool_attr(name, rule, b.is_true());
    }
    match rule {
        Rule::Srcdoc => {
            if let Ok(s) = v.downcast::<Safe>() {
                return Ok(Some(AttrOut::Str(Cow::Borrowed(&s.get().html))));
            }
            if v.downcast::<Tag>().is_ok()
                || v.downcast::<Component>().is_ok()
                || v.downcast::<SelfClose>().is_ok()
                || has_html(v)
            {
                let mut out = String::new();
                render_value(v, &mut out, &py.None(), py, false, "attribute")?;
                return Ok(Some(AttrOut::Str(Cow::Owned(out))));
            }
            return Err(PyTypeError::new_err("attribute `srcdoc` requires trusted HTML (Tag, raw(), __html__)"));
        }
        Rule::Js => {
            if v.is_instance_of::<PyDict>() || v.is_instance_of::<PyList>() || v.is_instance_of::<PyTuple>() {
                return Ok(Some(AttrOut::Str(Cow::Owned(json_dumps(py, v)?))));
            }
            return Err(PyTypeError::new_err(format!(
                "JS attribute `{name}` accepts only dict/list/tuple (JSON), got {}",
                v.get_type().name()?
            )));
        }
        _ => {}
    }
    if let Ok(s) = v.downcast::<PyString>() {
        let s = Cow::Borrowed(s.to_str()?);
        return Ok(Some(AttrOut::Str(url_check(rule, name, s)?)));
    }
    if v.is_exact_instance_of::<PyInt>() {
        let mut out = String::new();
        push_int(&mut out, v)?;
        return Ok(Some(AttrOut::Str(Cow::Owned(out))));
    }
    if v.is_exact_instance_of::<PyFloat>() {
        return Ok(Some(AttrOut::Str(Cow::Owned(v.str()?.to_cow()?.into_owned()))));
    }
    if v.is_instance_of::<PyDict>() || v.is_instance_of::<PyList>() || v.is_instance_of::<PyTuple>() {
        return Ok(Some(AttrOut::Str(Cow::Owned(json_dumps(py, v)?))));
    }
    if v.downcast::<Tag>().is_ok()
        || v.downcast::<Safe>().is_ok()
        || v.downcast::<Component>().is_ok()
        || v.downcast::<SelfClose>().is_ok()
        || v.is_callable()
        || v.is_instance_of::<PyBytes>()
        || has_html(v)
        || is_iterable(v)
    {
        return Err(not_allowed(name, v));
    }
    if is_numpy_bool(v) {
        return bool_attr(name, rule, v.is_truthy()?);
    }
    let s = Cow::Owned(v.str()?.to_cow()?.into_owned());
    Ok(Some(AttrOut::Str(url_check(rule, name, s)?)))
}

fn push_attr_out(out: &mut String, name: &str, val: AttrOut<'_>) {
    out.push(' ');
    out.push_str(name);
    if let AttrOut::Str(s) = val {
        out.push_str("=\"");
        escape_into(out, &s);
        out.push('"');
    }
}

// ---------- attribute templates ----------

#[derive(Clone, Copy, PartialEq)]
enum Special {
    None,
    Class,
    Style,
}

fn special_for(name: &str) -> Special {
    match name {
        "class" => Special::Class,
        "style" => Special::Style,
        _ => Special::None,
    }
}

enum Item {
    Static { name: String, raw: String, text: String, sp: Special },
    Flag { name: String, sp: Special },
    Dyn { name: String, rule: Rule, sp: Special },
    Cls(String),
    Sty(String),
    Map,
}

enum Seg {
    Lit(String),
    Slot { name: String, rule: Rule },
}

enum AttrVal {
    Str(String),
    Flag,
    Raw(String),
}

#[pyclass(frozen, module = "astrea._core")]
pub struct AttrTemplate {
    name: String,
    close: bool,
    items: Vec<Item>,
    nslots: usize,
    simple: Option<Vec<Seg>>,
    merged: Option<Merged>,
    has_map: bool,
    comp_fast: bool,
}

enum MSeg {
    Lit(String),
    Dyn(usize),
}

enum MOp {
    Attr { k: usize, name: String, rule: Rule },
    ClassStatic { text: String, anchor: usize },
    ClassToggle { cls: String, anchor: usize },
    ClassDyn { anchor: usize },
    StyleStatic { text: String, anchor: usize },
    StyleProp { prop: String, anchor: usize },
    StyleDyn { anchor: usize },
}

/// Template without `**mapping`: attribute positions are fixed. A merged
/// `class`/`style` is emitted before `segs[anchor]` of the first item that
/// actually contributed to it.
struct Merged {
    segs: Vec<MSeg>,
    ops: Vec<MOp>,
    n_attrs: usize,
}

fn build_merged(name: &str, items: &[Item]) -> Merged {
    let mut segs = vec![MSeg::Lit(format!("<{name}"))];
    let mut lit = String::new();
    let mut ops = Vec::new();
    let mut k = 0usize;
    macro_rules! flush {
        () => {
            if !lit.is_empty() {
                segs.push(MSeg::Lit(std::mem::take(&mut lit)));
            }
        };
    }
    for item in items {
        match item {
            Item::Static { raw, text, sp, .. } => match sp {
                Special::None => lit.push_str(raw),
                Special::Class => {
                    flush!();
                    ops.push(MOp::ClassStatic { text: text.clone(), anchor: segs.len() });
                }
                Special::Style => {
                    flush!();
                    ops.push(MOp::StyleStatic { text: text.clone(), anchor: segs.len() });
                }
            },
            Item::Flag { name, .. } => {
                lit.push(' ');
                lit.push_str(name);
            }
            Item::Dyn { name, rule, sp } => match sp {
                Special::None => {
                    flush!();
                    segs.push(MSeg::Dyn(k));
                    ops.push(MOp::Attr { k, name: name.clone(), rule: *rule });
                    k += 1;
                }
                Special::Class => {
                    flush!();
                    ops.push(MOp::ClassDyn { anchor: segs.len() });
                }
                Special::Style => {
                    flush!();
                    ops.push(MOp::StyleDyn { anchor: segs.len() });
                }
            },
            Item::Cls(c) => {
                flush!();
                ops.push(MOp::ClassToggle { cls: c.clone(), anchor: segs.len() });
            }
            Item::Sty(p) => {
                flush!();
                ops.push(MOp::StyleProp { prop: p.clone(), anchor: segs.len() });
            }
            Item::Map => {}
        }
    }
    flush!();
    Merged { segs, ops, n_attrs: k }
}

fn add_class_str(acc: &mut String, val: &str) {
    for tok in val.split_whitespace() {
        if !acc.split(' ').any(|t| t == tok) {
            if !acc.is_empty() {
                acc.push(' ');
            }
            acc.push_str(tok);
        }
    }
}

fn add_style_str(acc: &mut String, decl: &str) {
    let d = decl.trim();
    if d.is_empty() {
        return;
    }
    if !acc.is_empty() {
        acc.push_str("; ");
    }
    acc.push_str(d.trim_end_matches(';').trim());
}

fn skip_value(v: &Bound<'_, PyAny>) -> bool {
    v.is_none() || matches!(v.downcast_exact::<PyBool>(), Ok(b) if !b.is_true())
}

fn push_merged(out: &mut String, name: &str, acc: &str) {
    if !acc.is_empty() {
        out.push(' ');
        out.push_str(name);
        out.push_str("=\"");
        escape_into(out, acc);
        out.push('"');
    }
}

fn emit_merged_at(
    out: &mut String,
    b: usize,
    class_t: Option<(usize, usize)>,
    class_acc: &str,
    style_t: Option<(usize, usize)>,
    style_acc: &str,
) {
    let c = class_t.filter(|(a, _)| *a == b).map(|(_, t)| t);
    let s = style_t.filter(|(a, _)| *a == b).map(|(_, t)| t);
    match (c, s) {
        (Some(ct), Some(st)) if st < ct => {
            push_merged(out, "style", style_acc);
            push_merged(out, "class", class_acc);
        }
        _ => {
            if c.is_some() {
                push_merged(out, "class", class_acc);
            }
            if s.is_some() {
                push_merged(out, "style", style_acc);
            }
        }
    }
}

fn append_class(class_acc: &mut Option<String>, seen: &mut HashSet<String>, val: &str) {
    for tok in val.split_whitespace() {
        if !seen.contains(tok) {
            seen.insert(tok.to_string());
            let acc = class_acc.get_or_insert_with(String::new);
            if !acc.is_empty() {
                acc.push(' ');
            }
            acc.push_str(tok);
        }
    }
}

fn append_style(style_acc: &mut Option<String>, decl: &str) {
    let d = decl.trim();
    if d.is_empty() {
        return;
    }
    let acc = style_acc.get_or_insert_with(String::new);
    if !acc.is_empty() {
        acc.push_str("; ");
    }
    acc.push_str(d.trim_end_matches(';').trim());
}

struct Acc {
    attrs: Vec<(String, AttrVal)>,
    index: Option<HashMap<String, usize>>,
    class_acc: Option<String>,
    class_seen: HashSet<String>,
    style_acc: Option<String>,
    class_idx: Option<usize>,
    style_idx: Option<usize>,
}

impl Acc {
    fn new(with_index: bool) -> Self {
        Acc {
            attrs: Vec::new(),
            index: if with_index { Some(HashMap::new()) } else { None },
            class_acc: None,
            class_seen: HashSet::new(),
            style_acc: None,
            class_idx: None,
            style_idx: None,
        }
    }
    fn push(&mut self, name: &str, v: AttrVal) {
        if let Some(index) = &mut self.index {
            if let Some(&i) = index.get(name) {
                self.attrs[i] = (name.to_string(), v);
                return;
            }
            index.insert(name.to_string(), self.attrs.len());
        }
        self.attrs.push((name.to_string(), v));
    }
    fn add_class(&mut self, val: &str) {
        if self.class_idx.is_none() {
            self.class_idx = Some(self.attrs.len());
            self.attrs.push(("class".to_string(), AttrVal::Str(String::new())));
        }
        append_class(&mut self.class_acc, &mut self.class_seen, val);
    }
    fn add_style(&mut self, decl: &str) {
        if self.style_idx.is_none() {
            self.style_idx = Some(self.attrs.len());
            self.attrs.push(("style".to_string(), AttrVal::Str(String::new())));
        }
        append_style(&mut self.style_acc, decl);
    }
    fn merge_dyn(&mut self, sp: Special, v: &Bound<'_, PyAny>) -> PyResult<()> {
        if let Ok(s) = v.downcast::<PyString>() {
            let s = s.to_str()?;
            if sp == Special::Class {
                self.add_class(s);
            } else {
                self.add_style(s);
            }
            return Ok(());
        }
        if v.is_none() || matches!(v.downcast_exact::<PyBool>(), Ok(b) if !b.is_true()) {
            return Ok(());
        }
        Err(PyTypeError::new_err(format!(
            "attribute `{}` accepts only str",
            if sp == Special::Class { "class" } else { "style" }
        )))
    }
    /// Attributes in order with merged class/style substituted at their first position.
    fn finish(self) -> Vec<(String, AttrVal)> {
        let Acc { attrs, mut class_acc, mut style_acc, class_idx, style_idx, .. } = self;
        let mut out = Vec::with_capacity(attrs.len());
        for (i, (n, v)) in attrs.into_iter().enumerate() {
            if Some(i) == class_idx {
                if let Some(c) = class_acc.take().filter(|s| !s.is_empty()) {
                    out.push(("class".to_string(), AttrVal::Str(c)));
                }
            } else if Some(i) == style_idx {
                if let Some(s) = style_acc.take().filter(|s| !s.is_empty()) {
                    out.push(("style".to_string(), AttrVal::Str(s)));
                }
            } else {
                out.push((n, v));
            }
        }
        out
    }
}

fn mapping_entries<'py>(v: &Bound<'py, PyAny>) -> PyResult<Vec<(String, Bound<'py, PyAny>)>> {
    let dict = v
        .downcast::<PyDict>()
        .map_err(|_| PyTypeError::new_err("#(**mapping): expected a dict"))?;
    let mut res = Vec::with_capacity(dict.len());
    for (k, val) in dict.iter() {
        let name = k
            .downcast::<PyString>()
            .map_err(|_| PyTypeError::new_err("#(**mapping): attribute names must be str"))?
            .to_str()?
            .to_string();
        if !is_attr_name_ok(&name) {
            return Err(PyValueError::new_err(format!(
                "#(**mapping): invalid attribute name {name:?}"
            )));
        }
        res.push((name, val));
    }
    Ok(res)
}

fn build_items(items: &Bound<'_, PyTuple>, component: bool) -> PyResult<Vec<Item>> {
    let mut res = Vec::with_capacity(items.len());
    for it in items.iter() {
        let t = it.downcast::<PyTuple>()?;
        let kind: String = t.get_item(0)?.extract()?;
        let item = match kind.as_str() {
            "s" => {
                let name: String = t.get_item(1)?.extract()?;
                let value: String = t.get_item(2)?.extract()?;
                let quote: String = t.get_item(3)?.extract()?;
                let sp = special_for(&name);
                let text = if component || sp != Special::None { decode_entities(&value) } else { String::new() };
                let raw = format!(" {name}={quote}{value}{quote}");
                Item::Static { name, raw, text, sp }
            }
            "f" => {
                let name: String = t.get_item(1)?.extract()?;
                let sp = special_for(&name);
                Item::Flag { name, sp }
            }
            "d" => {
                let name: String = t.get_item(1)?.extract()?;
                let rule = rule_for(&name);
                let sp = special_for(&name);
                Item::Dyn { name, rule, sp }
            }
            "c" => Item::Cls(t.get_item(1)?.extract()?),
            "t" => Item::Sty(t.get_item(1)?.extract()?),
            "m" => Item::Map,
            _ => return Err(PyValueError::new_err(format!("bad attr item kind {kind:?}"))),
        };
        res.push(item);
    }
    Ok(res)
}

fn make_template(name: String, items: &Bound<'_, PyTuple>, close: bool, component: bool) -> PyResult<AttrTemplate> {
    let items = build_items(items, component)?;
    let nslots = items
        .iter()
        .filter(|i| matches!(i, Item::Dyn { .. } | Item::Cls(_) | Item::Sty(_) | Item::Map))
        .count();
    let has_map = items.iter().any(|i| matches!(i, Item::Map));
    let simple_ok = !component
        && items.iter().all(|i| match i {
            Item::Cls(_) | Item::Sty(_) | Item::Map => false,
            Item::Dyn { sp, .. } => *sp == Special::None,
            _ => true,
        });
    let simple = if simple_ok {
        let mut segs = Vec::new();
        let mut lit = format!("<{name}");
        for i in &items {
            match i {
                Item::Static { raw, .. } => lit.push_str(raw),
                Item::Flag { name, .. } => {
                    lit.push(' ');
                    lit.push_str(name);
                }
                Item::Dyn { name, rule, .. } => {
                    segs.push(Seg::Lit(std::mem::take(&mut lit)));
                    segs.push(Seg::Slot { name: name.clone(), rule: *rule });
                }
                _ => {}
            }
        }
        if close {
            lit.push('>');
        }
        if !lit.is_empty() {
            segs.push(Seg::Lit(lit));
        }
        Some(segs)
    } else {
        None
    };
    let comp_fast = component
        && items.iter().all(|i| match i {
            Item::Static { sp, .. } | Item::Flag { sp, .. } | Item::Dyn { sp, .. } => *sp == Special::None,
            _ => false,
        });
    let merged = if !component && !has_map && simple.is_none() {
        Some(build_merged(&name, &items))
    } else {
        None
    };
    Ok(AttrTemplate { name, close, items, nslots, simple, merged, has_map, comp_fast })
}

#[pyfunction]
pub fn attrs(name: String, items: &Bound<'_, PyTuple>, close: bool) -> PyResult<AttrTemplate> {
    make_template(name, items, close, false)
}

#[pyfunction]
pub fn cattrs(items: &Bound<'_, PyTuple>) -> PyResult<AttrTemplate> {
    make_template(String::new(), items, false, true)
}

impl AttrTemplate {
    fn render_merged(&self, m: &Merged, vals: &Bound<'_, PyTuple>) -> PyResult<String> {
        let mut buf = String::new();
        let mut ends_arr = [0usize; 12];
        let mut ends_vec: Vec<usize>;
        let ends: &mut [usize] = if m.n_attrs <= 12 {
            &mut ends_arr[..m.n_attrs]
        } else {
            ends_vec = vec![0; m.n_attrs];
            &mut ends_vec[..]
        };
        let mut class_acc = String::new();
        let mut style_acc = String::new();
        let mut class_t: Option<(usize, usize)> = None;
        let mut style_t: Option<(usize, usize)> = None;
        let mut slot = 0usize;
        for (time, op) in m.ops.iter().enumerate() {
            match op {
                MOp::Attr { k, name, rule } => {
                    let v = vals.get_item(slot)?;
                    slot += 1;
                    if let Some(val) = attr_value(name, *rule, &v)? {
                        push_attr_out(&mut buf, name, val);
                    }
                    ends[*k] = buf.len();
                }
                MOp::ClassStatic { text, anchor } => {
                    class_t.get_or_insert((*anchor, time));
                    add_class_str(&mut class_acc, text);
                }
                MOp::ClassToggle { cls, anchor } => {
                    let v = vals.get_item(slot)?;
                    slot += 1;
                    if v.is_truthy()? {
                        class_t.get_or_insert((*anchor, time));
                        add_class_str(&mut class_acc, cls);
                    }
                }
                MOp::ClassDyn { anchor } => {
                    let v = vals.get_item(slot)?;
                    slot += 1;
                    if let Ok(s) = v.downcast::<PyString>() {
                        class_t.get_or_insert((*anchor, time));
                        add_class_str(&mut class_acc, s.to_str()?);
                    } else if !skip_value(&v) {
                        return Err(PyTypeError::new_err("attribute `class` accepts only str"));
                    }
                }
                MOp::StyleStatic { text, anchor } => {
                    style_t.get_or_insert((*anchor, time));
                    add_style_str(&mut style_acc, text);
                }
                MOp::StyleProp { prop, anchor } => {
                    let v = vals.get_item(slot)?;
                    slot += 1;
                    if !skip_value(&v) {
                        style_t.get_or_insert((*anchor, time));
                        let s = v.str()?;
                        add_style_str(&mut style_acc, &format!("{prop}: {}", s.to_cow()?));
                    }
                }
                MOp::StyleDyn { anchor } => {
                    let v = vals.get_item(slot)?;
                    slot += 1;
                    if let Ok(s) = v.downcast::<PyString>() {
                        style_t.get_or_insert((*anchor, time));
                        add_style_str(&mut style_acc, s.to_str()?);
                    } else if !skip_value(&v) {
                        return Err(PyTypeError::new_err("attribute `style` accepts only str"));
                    }
                }
            }
        }
        let mut out = String::with_capacity(buf.len() + class_acc.len() + style_acc.len() + 64);
        for (i, seg) in m.segs.iter().enumerate() {
            emit_merged_at(&mut out, i, class_t, &class_acc, style_t, &style_acc);
            match seg {
                MSeg::Lit(s) => out.push_str(s),
                MSeg::Dyn(k) => {
                    let start = if *k == 0 { 0 } else { ends[*k - 1] };
                    out.push_str(&buf[start..ends[*k]]);
                }
            }
        }
        emit_merged_at(&mut out, m.segs.len(), class_t, &class_acc, style_t, &style_acc);
        if self.close {
            out.push('>');
        }
        Ok(out)
    }

    fn check_vals(&self, vals: &Bound<'_, PyTuple>) -> PyResult<()> {
        if vals.len() != self.nslots {
            return Err(PyValueError::new_err(format!(
                "attribute template expects {} values, got {}",
                self.nslots,
                vals.len()
            )));
        }
        Ok(())
    }

    fn render_general(&self, vals: &Bound<'_, PyTuple>) -> PyResult<String> {
        let mut acc = Acc::new(self.has_map);
        let mut slot = 0usize;
        for item in &self.items {
            match item {
                Item::Static { name, raw, text, sp } => match sp {
                    Special::Class => acc.add_class(text),
                    Special::Style => acc.add_style(text),
                    Special::None => acc.push(name, AttrVal::Raw(raw.clone())),
                },
                Item::Flag { name, .. } => acc.push(name, AttrVal::Flag),
                Item::Dyn { name, rule, sp } => {
                    let v = vals.get_item(slot)?;
                    slot += 1;
                    if *sp != Special::None {
                        acc.merge_dyn(*sp, &v)?;
                    } else {
                        match attr_value(name, *rule, &v)? {
                            None => {}
                            Some(AttrOut::Flag) => acc.push(name, AttrVal::Flag),
                            Some(AttrOut::Str(s)) => acc.push(name, AttrVal::Str(s.into_owned())),
                        }
                    }
                }
                Item::Cls(cls) => {
                    let v = vals.get_item(slot)?;
                    slot += 1;
                    if v.is_truthy()? {
                        acc.add_class(cls);
                    }
                }
                Item::Sty(prop) => {
                    let v = vals.get_item(slot)?;
                    slot += 1;
                    let skip = v.is_none() || matches!(v.downcast_exact::<PyBool>(), Ok(b) if !b.is_true());
                    if !skip {
                        let s = v.str()?;
                        acc.add_style(&format!("{prop}: {}", s.to_cow()?));
                    }
                }
                Item::Map => {
                    let v = vals.get_item(slot)?;
                    slot += 1;
                    for (name, val) in mapping_entries(&v)? {
                        match special_for(&name) {
                            Special::None => match attr_value(&name, rule_for(&name), &val)? {
                                None => {}
                                Some(AttrOut::Flag) => acc.push(&name, AttrVal::Flag),
                                Some(AttrOut::Str(s)) => acc.push(&name, AttrVal::Str(s.into_owned())),
                            },
                            sp => acc.merge_dyn(sp, &val)?,
                        }
                    }
                }
            }
        }
        let mut out = String::with_capacity(self.name.len() + 32);
        out.push('<');
        out.push_str(&self.name);
        for (n, v) in acc.finish() {
            match v {
                AttrVal::Raw(r) => out.push_str(&r),
                AttrVal::Flag => {
                    out.push(' ');
                    out.push_str(&n);
                }
                AttrVal::Str(s) => push_attr_out(&mut out, &n, AttrOut::Str(Cow::Owned(s))),
            }
        }
        if self.close {
            out.push('>');
        }
        Ok(out)
    }

    fn build_kwargs<'py>(&self, py: Python<'py>, vals: &Bound<'py, PyTuple>) -> PyResult<Bound<'py, PyDict>> {
        self.check_vals(vals)?;
        let kwargs = PyDict::new(py);
        let mut slot = 0usize;
        if self.comp_fast {
            for item in &self.items {
                match item {
                    Item::Static { name, text, .. } => kwargs.set_item(name, text)?,
                    Item::Flag { name, .. } => kwargs.set_item(name, true)?,
                    Item::Dyn { name, .. } => {
                        kwargs.set_item(name, vals.get_item(slot)?)?;
                        slot += 1;
                    }
                    _ => {}
                }
            }
            return Ok(kwargs);
        }
        let mut acc = Acc::new(false);
        for item in &self.items {
            match item {
                Item::Static { name, text, sp, .. } => match sp {
                    Special::Class => acc.add_class(text),
                    Special::Style => acc.add_style(text),
                    Special::None => kwargs.set_item(name, text)?,
                },
                Item::Flag { name, sp } => {
                    if *sp == Special::None {
                        kwargs.set_item(name, true)?;
                    }
                }
                Item::Dyn { name, sp, .. } => {
                    let v = vals.get_item(slot)?;
                    slot += 1;
                    if *sp == Special::None {
                        kwargs.set_item(name, v)?;
                    } else {
                        acc.merge_dyn(*sp, &v)?;
                    }
                }
                Item::Cls(cls) => {
                    let v = vals.get_item(slot)?;
                    slot += 1;
                    if v.is_truthy()? {
                        acc.add_class(cls);
                    }
                }
                Item::Sty(prop) => {
                    let v = vals.get_item(slot)?;
                    slot += 1;
                    let skip = v.is_none() || matches!(v.downcast_exact::<PyBool>(), Ok(b) if !b.is_true());
                    if !skip {
                        let s = v.str()?;
                        acc.add_style(&format!("{prop}: {}", s.to_cow()?));
                    }
                }
                Item::Map => {
                    let v = vals.get_item(slot)?;
                    slot += 1;
                    for (name, val) in mapping_entries(&v)? {
                        match special_for(&name) {
                            Special::None => kwargs.set_item(name, val)?,
                            sp => acc.merge_dyn(sp, &val)?,
                        }
                    }
                }
            }
        }
        for (n, v) in acc.finish() {
            if let AttrVal::Str(s) = v {
                kwargs.set_item(n, s)?;
            }
        }
        Ok(kwargs)
    }
}

#[pymethods]
impl AttrTemplate {
    #[pyo3(signature = (*vals))]
    fn __call__(&self, vals: &Bound<'_, PyTuple>) -> PyResult<Safe> {
        self.check_vals(vals)?;
        let html = match &self.simple {
            Some(segs) => {
                let mut out = String::with_capacity(64);
                let mut slot = 0usize;
                for seg in segs {
                    match seg {
                        Seg::Lit(s) => out.push_str(s),
                        Seg::Slot { name, rule } => {
                            let v = vals.get_item(slot)?;
                            slot += 1;
                            if let Some(val) = attr_value(name, *rule, &v)? {
                                push_attr_out(&mut out, name, val);
                            }
                        }
                    }
                }
                out
            }
            None => match &self.merged {
                Some(m) => self.render_merged(m, vals)?,
                None => self.render_general(vals)?,
            },
        };
        Ok(Safe { html })
    }
}

// ---------- components ----------

#[pyclass(subclass, frozen, module = "astrea._core")]
pub struct ComponentFactory {
    func: Py<PyAny>,
    params: Vec<String>,
    required: Vec<String>,
    attrs: Option<String>,
    name: String,
    body: Option<Py<BodyTemplate>>,
}

impl ComponentFactory {
    fn build(&self, py: Python<'_>, kwargs: Bound<'_, PyDict>) -> PyResult<Component> {
        let mut all_params = true;
        for k in kwargs.keys().iter() {
            let key = k.downcast::<PyString>()?.to_cow()?;
            if !self.params.iter().any(|p| p.as_str() == &*key) {
                all_params = false;
                break;
            }
        }
        if !all_params {
            let extra = PyDict::new(py);
            for k in kwargs.keys().iter() {
                let key = k.downcast::<PyString>()?.to_cow()?.into_owned();
                if self.params.iter().any(|p| *p == key) {
                    continue;
                }
                let base = key.strip_suffix('_').unwrap_or(&key);
                let name = base.replace('_', "-");
                if let Some(v) = kwargs.get_item(&key)? {
                    extra.set_item(name, v)?;
                }
                kwargs.del_item(&key)?;
            }
            if !extra.is_empty() {
                if self.attrs.is_none() {
                    let mut names = Vec::with_capacity(extra.len());
                    for k in extra.keys().iter() {
                        names.push(k.extract::<String>()?);
                    }
                    names.sort();
                    return Err(PyTypeError::new_err(format!(
                        "{}: unexpected arguments: {}",
                        self.name,
                        names.join(", ")
                    )));
                }
                for (k, v) in extra.iter() {
                    kwargs.set_item(k, v)?;
                }
            }
        }
        let mut missing: Vec<&str> = Vec::new();
        for r in &self.required {
            if !kwargs.contains(r)? {
                missing.push(r);
            }
        }
        if !missing.is_empty() {
            return Err(PyTypeError::new_err(format!(
                "{}: missing required arguments: {}",
                self.name,
                missing.join(", ")
            )));
        }
        Ok(Component {
            func: self.func.clone_ref(py),
            kwargs: kwargs.unbind(),
            body: self.body.as_ref().map(|b| b.clone_ref(py)),
        })
    }
}

#[pymethods]
impl ComponentFactory {
    #[new]
    fn new(py: Python<'_>, func: Py<PyAny>, meta: &Bound<'_, PyDict>) -> PyResult<Self> {
        let get = |k: &str| -> PyResult<Bound<'_, PyAny>> {
            meta.get_item(k)?
                .ok_or_else(|| PyValueError::new_err(format!("meta is missing `{k}`")))
        };
        let params: Vec<String> = get("params")?.extract()?;
        let mut required: Vec<String> = get("required")?.extract()?;
        required.sort();
        let body = body_of(func.bind(py));
        Ok(ComponentFactory {
            body,
            func,
            params,
            required,
            attrs: get("attrs")?.extract()?,
            name: get("name")?.extract()?,
        })
    }

    #[pyo3(signature = (**kwargs))]
    fn __call__(&self, py: Python<'_>, kwargs: Option<&Bound<'_, PyDict>>) -> PyResult<Component> {
        let kw = match kwargs {
            Some(k) => k.copy()?,
            None => PyDict::new(py),
        };
        self.build(py, kw)
    }

    fn __repr__(&self) -> String {
        format!("<component {}>", self.name)
    }
}

#[pyfunction]
pub fn mkcomp(
    factory: Bound<'_, PyAny>,
    tmpl: &Bound<'_, AttrTemplate>,
    vals: &Bound<'_, PyTuple>,
    children: &Bound<'_, PyTuple>,
) -> PyResult<Py<PyAny>> {
    let py = factory.py();
    let kwargs = tmpl.get().build_kwargs(py, vals)?;
    // content of whitespace only does not count as `children`
    let only_ws = children.iter().all(|k| {
        k.downcast::<Safe>()
            .map(|s| s.get().html.trim().is_empty())
            .unwrap_or(false)
    });
    if !children.is_empty() && !only_ws {
        if kwargs.contains("children")? {
            return Err(PyTypeError::new_err(
                "component: `children` passed both as attribute and as body",
            ));
        }
        kwargs.set_item("children", PyList::new(py, children.iter())?)?;
    }
    if let Ok(f) = factory.downcast::<ComponentFactory>() {
        let comp = f.get().build(py, kwargs)?;
        return Ok(comp.into_pyobject(py)?.into_any().unbind());
    }
    let res = factory.call((), Some(&kwargs))?;
    Ok(res.unbind())
}

// ---------- fast loops ----------

enum Chunk {
    Html(String),
    Obj(Py<PyAny>),
}

#[pyclass(frozen, module = "astrea._core")]
pub struct Frag {
    chunks: Vec<Chunk>,
}

fn render_frag(
    f: &Frag,
    out: &mut String,
    ctx: &Py<PyAny>,
    py: Python<'_>,
    foreign: bool,
    what: &str,
) -> PyResult<()> {
    for c in &f.chunks {
        match c {
            Chunk::Html(s) => out.push_str(s),
            Chunk::Obj(o) => render_value(o.bind(py), out, ctx, py, foreign, what)?,
        }
    }
    Ok(())
}

#[pymethods]
impl Frag {
    fn __html__(&self, py: Python<'_>) -> PyResult<String> {
        let mut out = String::new();
        render_frag(self, &mut out, &py.None(), py, false, "fragment")?;
        Ok(out)
    }
}

#[derive(Clone, Copy)]
enum UOp {
    Neg,
    Pos,
    Not,
}

#[derive(Clone, Copy)]
enum BOp {
    Add,
    Sub,
    Mul,
    Div,
    FloorDiv,
    Rem,
    Pow,
}

#[derive(Clone, Copy)]
enum COp {
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
    In,
    NotIn,
    Is,
    IsNot,
}

enum FPart {
    Lit(String),
    Field { e: Ex, conv: u8, spec: Option<Py<PyString>> },
}

enum Ex {
    Slot(usize),
    Outer(usize),
    Global(Py<PyString>),
    Const(Py<PyAny>),
    Attr(Box<Ex>, Py<PyString>),
    Item(Box<Ex>, Box<Ex>),
    Call(Box<Ex>, Vec<Ex>, Vec<(Py<PyString>, Ex)>),
    Unary(UOp, Box<Ex>),
    Bin(BOp, Box<Ex>, Box<Ex>),
    Cmp(Box<Ex>, Vec<(COp, Ex)>),
    And(Vec<Ex>),
    Or(Vec<Ex>),
    If(Box<Ex>, Box<Ex>, Box<Ex>),
    Tuple(Vec<Ex>),
    List(Vec<Ex>),
    Dict(Vec<(Ex, Ex)>),
    F(Vec<FPart>),
}

enum St {
    Lit(String),
    ValSlot(usize),
    /// literal, slot value, literal
    Cell(String, usize, String),
    Val(Ex),
    Let(usize, Ex),
    For(Vec<usize>, Ex, Vec<St>),
    If(Vec<(Ex, Vec<St>)>, Option<Vec<St>>),
    Blk(Vec<St>),
    Ret(Vec<St>),
    /// one `yield`: output statements; a sync point in sync mode
    Y(Vec<St>),
}

#[pyclass(frozen, module = "astrea._core")]
pub struct LoopTemplate {
    slot_names: Vec<String>,
    outer_names: Vec<String>,
    targets: Vec<usize>,
    body: Vec<St>,
    body_flat: Vec<St>,
    hint: AtomicUsize,
}

fn bad<T>(msg: impl Into<String>) -> PyResult<T> {
    Err(PyValueError::new_err(format!("loop description: {}", msg.into())))
}

struct DescCx {
    nslots: usize,
    nouter: usize,
    /// splice `("y", ...)` groups into their parent list (eager execution)
    inline_y: bool,
}

fn d_tuple<'py>(v: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyTuple>> {
    match v.downcast::<PyTuple>() {
        Ok(t) => Ok(t.clone()),
        Err(_) => bad("expected a tuple"),
    }
}

fn d_str(v: &Bound<'_, PyAny>) -> PyResult<String> {
    match v.downcast::<PyString>() {
        Ok(s) => Ok(s.to_str()?.to_string()),
        Err(_) => bad("expected a str"),
    }
}

fn d_pystr<'py>(v: &Bound<'py, PyAny>) -> PyResult<Py<PyString>> {
    match v.downcast::<PyString>() {
        Ok(s) => Ok(s.clone().unbind()),
        Err(_) => bad("expected a str"),
    }
}

fn d_idx(v: &Bound<'_, PyAny>, limit: usize) -> PyResult<usize> {
    let n: usize = match v.extract() {
        Ok(n) => n,
        Err(_) => return bad("expected a non-negative int"),
    };
    if n >= limit {
        return bad("index out of range");
    }
    Ok(n)
}

fn d_len(t: &Bound<'_, PyTuple>, n: usize) -> PyResult<()> {
    if t.len() != n {
        return bad(format!("expected a tuple of {n} items"));
    }
    Ok(())
}

fn d_exs(v: &Bound<'_, PyAny>, cx: &DescCx) -> PyResult<Vec<Ex>> {
    d_tuple(v)?.iter().map(|e| d_ex(&e, cx)).collect()
}

fn d_ex(v: &Bound<'_, PyAny>, cx: &DescCx) -> PyResult<Ex> {
    let t = d_tuple(v)?;
    if t.is_empty() {
        return bad("empty expression");
    }
    let kind = d_str(&t.get_item(0)?)?;
    Ok(match kind.as_str() {
        "v" => {
            d_len(&t, 2)?;
            Ex::Slot(d_idx(&t.get_item(1)?, cx.nslots)?)
        }
        "o" => {
            d_len(&t, 2)?;
            Ex::Outer(d_idx(&t.get_item(1)?, cx.nouter)?)
        }
        "k" => {
            d_len(&t, 2)?;
            Ex::Const(t.get_item(1)?.unbind())
        }
        "g" => {
            d_len(&t, 2)?;
            Ex::Global(d_pystr(&t.get_item(1)?)?)
        }
        "a" => {
            d_len(&t, 3)?;
            let inner = d_ex(&t.get_item(1)?, cx)?;
            let name = d_pystr(&t.get_item(2)?)?;
            if let Ex::Const(o) = &inner {
                let py = v.py();
                let o = o.bind(py);
                if o.is_instance_of::<pyo3::types::PyModule>()
                    && o.getattr("__name__")?.extract::<String>()? == "astrea._core"
                {
                    return Ok(Ex::Const(o.getattr(name.bind(py))?.unbind()));
                }
            }
            Ex::Attr(Box::new(inner), name)
        }
        "i" => {
            d_len(&t, 3)?;
            Ex::Item(Box::new(d_ex(&t.get_item(1)?, cx)?), Box::new(d_ex(&t.get_item(2)?, cx)?))
        }
        "c" => {
            d_len(&t, 4)?;
            let f = d_ex(&t.get_item(1)?, cx)?;
            let args = d_exs(&t.get_item(2)?, cx)?;
            let mut kws = Vec::new();
            for kw in d_tuple(&t.get_item(3)?)?.iter() {
                let kt = d_tuple(&kw)?;
                d_len(&kt, 2)?;
                kws.push((d_pystr(&kt.get_item(0)?)?, d_ex(&kt.get_item(1)?, cx)?));
            }
            Ex::Call(Box::new(f), args, kws)
        }
        "u" => {
            d_len(&t, 3)?;
            let op = match d_str(&t.get_item(1)?)?.as_str() {
                "-" => UOp::Neg,
                "+" => UOp::Pos,
                "not" => UOp::Not,
                o => return bad(format!("bad unary operator {o:?}")),
            };
            Ex::Unary(op, Box::new(d_ex(&t.get_item(2)?, cx)?))
        }
        "b" => {
            d_len(&t, 4)?;
            let op = match d_str(&t.get_item(1)?)?.as_str() {
                "+" => BOp::Add,
                "-" => BOp::Sub,
                "*" => BOp::Mul,
                "/" => BOp::Div,
                "//" => BOp::FloorDiv,
                "%" => BOp::Rem,
                "**" => BOp::Pow,
                o => return bad(format!("bad binary operator {o:?}")),
            };
            Ex::Bin(op, Box::new(d_ex(&t.get_item(2)?, cx)?), Box::new(d_ex(&t.get_item(3)?, cx)?))
        }
        "cmp" => {
            d_len(&t, 3)?;
            let first = d_ex(&t.get_item(1)?, cx)?;
            let mut rest = Vec::new();
            for r in d_tuple(&t.get_item(2)?)?.iter() {
                let rt = d_tuple(&r)?;
                d_len(&rt, 2)?;
                let op = match d_str(&rt.get_item(0)?)?.as_str() {
                    "==" => COp::Eq,
                    "!=" => COp::Ne,
                    "<" => COp::Lt,
                    "<=" => COp::Le,
                    ">" => COp::Gt,
                    ">=" => COp::Ge,
                    "in" => COp::In,
                    "not in" => COp::NotIn,
                    "is" => COp::Is,
                    "is not" => COp::IsNot,
                    o => return bad(format!("bad comparison operator {o:?}")),
                };
                rest.push((op, d_ex(&rt.get_item(1)?, cx)?));
            }
            if rest.is_empty() {
                return bad("comparison without operands");
            }
            Ex::Cmp(Box::new(first), rest)
        }
        "and" | "or" => {
            d_len(&t, 2)?;
            let es = d_exs(&t.get_item(1)?, cx)?;
            if es.len() < 2 {
                return bad("boolean operator needs two operands");
            }
            if kind == "and" {
                Ex::And(es)
            } else {
                Ex::Or(es)
            }
        }
        "if" => {
            d_len(&t, 4)?;
            Ex::If(
                Box::new(d_ex(&t.get_item(1)?, cx)?),
                Box::new(d_ex(&t.get_item(2)?, cx)?),
                Box::new(d_ex(&t.get_item(3)?, cx)?),
            )
        }
        "tuple" => {
            d_len(&t, 2)?;
            Ex::Tuple(d_exs(&t.get_item(1)?, cx)?)
        }
        "list" => {
            d_len(&t, 2)?;
            Ex::List(d_exs(&t.get_item(1)?, cx)?)
        }
        "dict" => {
            d_len(&t, 2)?;
            let mut items = Vec::new();
            for kv in d_tuple(&t.get_item(1)?)?.iter() {
                let kt = d_tuple(&kv)?;
                d_len(&kt, 2)?;
                items.push((d_ex(&kt.get_item(0)?, cx)?, d_ex(&kt.get_item(1)?, cx)?));
            }
            Ex::Dict(items)
        }
        "f" => {
            d_len(&t, 2)?;
            let mut parts = Vec::new();
            for p in d_tuple(&t.get_item(1)?)?.iter() {
                if let Ok(s) = p.downcast::<PyString>() {
                    parts.push(FPart::Lit(s.to_str()?.to_string()));
                    continue;
                }
                let pt = d_tuple(&p)?;
                d_len(&pt, 3)?;
                let conv = match d_str(&pt.get_item(1)?)?.as_str() {
                    "" => 0u8,
                    "r" => b'r',
                    "s" => b's',
                    "a" => b'a',
                    o => return bad(format!("bad conversion {o:?}")),
                };
                let spec = d_str(&pt.get_item(2)?)?;
                let spec = if spec.is_empty() {
                    None
                } else {
                    Some(d_pystr(&pt.get_item(2)?)?)
                };
                parts.push(FPart::Field { e: d_ex(&pt.get_item(0)?, cx)?, conv, spec });
            }
            Ex::F(parts)
        }
        o => return bad(format!("unknown expression kind {o:?}")),
    })
}

fn d_sts(v: &Bound<'_, PyAny>, cx: &DescCx) -> PyResult<Vec<St>> {
    let mut raw: Vec<St> = Vec::new();
    for s in d_tuple(v)?.iter() {
        let t = d_tuple(&s)?;
        if cx.inline_y && !t.is_empty() && d_str(&t.get_item(0)?)? == "y" {
            d_len(&t, 2)?;
            raw.extend(d_sts(&t.get_item(1)?, cx)?);
        } else {
            raw.push(d_st(&s, cx)?);
        }
    }
    let mut out: Vec<St> = Vec::with_capacity(raw.len());
    for st in raw {
        match (st, out.last_mut()) {
            (St::Lit(b), Some(St::Lit(a))) => a.push_str(&b),
            (St::Lit(b), Some(St::Cell(_, _, post))) => post.push_str(&b),
            (St::ValSlot(i), Some(St::Lit(_))) => {
                if let Some(St::Lit(a)) = out.pop() {
                    out.push(St::Cell(a, i, String::new()));
                }
            }
            (st, _) => out.push(st),
        }
    }
    Ok(out)
}

fn d_st(v: &Bound<'_, PyAny>, cx: &DescCx) -> PyResult<St> {
    let t = d_tuple(v)?;
    if t.is_empty() {
        return bad("empty statement");
    }
    let kind = d_str(&t.get_item(0)?)?;
    Ok(match kind.as_str() {
        "lit" => {
            d_len(&t, 2)?;
            St::Lit(d_str(&t.get_item(1)?)?)
        }
        "val" => {
            d_len(&t, 2)?;
            match d_ex(&t.get_item(1)?, cx)? {
                Ex::Slot(i) => St::ValSlot(i),
                e => St::Val(e),
            }
        }
        "let" => {
            d_len(&t, 3)?;
            St::Let(d_idx(&t.get_item(1)?, cx.nslots)?, d_ex(&t.get_item(2)?, cx)?)
        }
        "for" => {
            d_len(&t, 4)?;
            let slots = d_slots(&t.get_item(1)?, cx)?;
            St::For(slots, d_ex(&t.get_item(2)?, cx)?, d_sts(&t.get_item(3)?, cx)?)
        }
        "if" => {
            d_len(&t, 3)?;
            let mut branches = Vec::new();
            for b in d_tuple(&t.get_item(1)?)?.iter() {
                let bt = d_tuple(&b)?;
                d_len(&bt, 2)?;
                branches.push((d_ex(&bt.get_item(0)?, cx)?, d_sts(&bt.get_item(1)?, cx)?));
            }
            if branches.is_empty() {
                return bad("`if` without branches");
            }
            let els = t.get_item(2)?;
            let els = if els.is_none() { None } else { Some(d_sts(&els, cx)?) };
            St::If(branches, els)
        }
        "y" => {
            d_len(&t, 2)?;
            St::Y(d_sts(&t.get_item(1)?, cx)?)
        }
        "blk" => {
            d_len(&t, 2)?;
            // sync is always off inside a block: `y` groups are plain statement lists there
            let inner = DescCx { nslots: cx.nslots, nouter: cx.nouter, inline_y: true };
            St::Blk(d_sts(&t.get_item(1)?, &inner)?)
        }
        "ret" => {
            d_len(&t, 2)?;
            St::Ret(d_sts(&t.get_item(1)?, cx)?)
        }
        o => return bad(format!("unknown statement kind {o:?}")),
    })
}

fn d_slots(v: &Bound<'_, PyAny>, cx: &DescCx) -> PyResult<Vec<usize>> {
    let slots: Vec<usize> = d_tuple(v)?
        .iter()
        .map(|s| d_idx(&s, cx.nslots))
        .collect::<PyResult<_>>()?;
    if slots.is_empty() {
        return bad("loop without targets");
    }
    Ok(slots)
}

#[pyfunction]
#[pyo3(name = "loop")]
pub fn make_loop(
    slot_names: &Bound<'_, PyTuple>,
    outer_names: &Bound<'_, PyTuple>,
    targets: &Bound<'_, PyTuple>,
    body: &Bound<'_, PyTuple>,
) -> PyResult<LoopTemplate> {
    let slot_names: Vec<String> = slot_names.iter().map(|s| d_str(&s)).collect::<PyResult<_>>()?;
    let outer_names: Vec<String> = outer_names.iter().map(|s| d_str(&s)).collect::<PyResult<_>>()?;
    let mut cx = DescCx { nslots: slot_names.len(), nouter: outer_names.len(), inline_y: false };
    let targets = d_slots(targets.as_any(), &cx)?;
    let parsed = d_sts(body.as_any(), &cx)?;
    cx.inline_y = true;
    let body_flat = d_sts(body.as_any(), &cx)?;
    let body = parsed;
    Ok(LoopTemplate { slot_names, outer_names, targets, body, body_flat, hint: AtomicUsize::new(0) })
}

const VC_MAX: usize = 6;

enum Flow {
    Next,
    Return,
}

fn flush_cur(cur: &mut String, chunks: &mut Vec<Chunk>) {
    if !cur.is_empty() {
        chunks.push(Chunk::Html(cur.clone()));
        cur.clear();
    }
}

fn emit_val(cur: &mut String, chunks: &mut Vec<Chunk>, v: &Bound<'_, PyAny>) -> PyResult<()> {
    if let Ok(s) = v.downcast_exact::<PyString>() {
        escape_into(cur, s.to_str()?);
        return Ok(());
    }
    if let Ok(s) = v.downcast::<Safe>() {
        cur.push_str(&s.get().html);
        return Ok(());
    }
    if v.is_none() {
        return Ok(());
    }
    if let Ok(b) = v.downcast_exact::<PyBool>() {
        if !b.is_true() {
            return Ok(());
        }
    } else if v.is_exact_instance_of::<PyInt>() {
        return push_int(cur, v);
    } else if v.is_exact_instance_of::<PyFloat>() {
        cur.push_str(&v.str()?.to_cow()?);
        return Ok(());
    }
    flush_cur(cur, chunks);
    chunks.push(Chunk::Obj(v.clone().unbind()));
    Ok(())
}

struct Run<'a, 'py> {
    py: Python<'py>,
    slot_names: &'a [String],
    env: Vec<Option<Bound<'py, PyAny>>>,
    outer: Vec<Option<Bound<'py, PyAny>>>,
    caps: Option<&'a Bound<'py, PyTuple>>,
    globals: Option<&'a Bound<'py, PyDict>>,
    chunks: Vec<Chunk>,
    cur: String,
    scratch: String,
    /// sync mode: pending output is rendered into `out` after each top-scope `y`/`ret`
    out: Option<&'a mut String>,
    ctx: Option<&'a Py<PyAny>>,
    foreign: bool,
    what: &'a str,
    sync_on: bool,
}

fn py_bool<'py>(py: Python<'py>, b: bool) -> Bound<'py, PyAny> {
    PyBool::new(py, b).to_owned().into_any()
}

impl<'a, 'py> Run<'a, 'py> {
    fn eval(&mut self, e: &'a Ex) -> PyResult<Bound<'py, PyAny>> {
        let py = self.py;
        Ok(match e {
            Ex::Slot(i) => match &self.env[*i] {
                Some(v) => v.clone(),
                None => {
                    return Err(PyUnboundLocalError::new_err(format!(
                        "cannot access local variable '{}' where it is not associated with a value",
                        self.slot_names[*i]
                    )))
                }
            },
            Ex::Outer(i) => {
                if self.outer[*i].is_none() {
                    let caps = self.caps.ok_or_else(|| PyNameError::new_err("outer name outside of a loop"))?;
                    let v = caps.get_item(*i)?.call0()?;
                    self.outer[*i] = Some(v);
                }
                self.outer[*i].as_ref().unwrap().clone()
            }
            Ex::Global(n) => self.lookup_global(n.bind(py))?,
            Ex::Const(o) => o.bind(py).clone(),
            Ex::Attr(e, name) => self.eval(e)?.getattr(name.bind(py))?,
            Ex::Item(e, k) => {
                let o = self.eval(e)?;
                let k = self.eval(k)?;
                o.get_item(k)?
            }
            Ex::Call(f, args, kws) => {
                let f = self.eval(f)?;
                if kws.is_empty() && args.len() <= VC_MAX {
                    let mut vals: [Option<Bound<'py, PyAny>>; VC_MAX] = std::array::from_fn(|_| None);
                    let mut ptrs = [std::ptr::null_mut(); VC_MAX];
                    for (i, a) in args.iter().enumerate() {
                        let v = self.eval(a)?;
                        ptrs[i] = v.as_ptr();
                        vals[i] = Some(v);
                    }
                    unsafe {
                        Bound::from_owned_ptr_or_err(
                            py,
                            pyo3::ffi::PyObject_Vectorcall(f.as_ptr(), ptrs.as_ptr(), args.len(), std::ptr::null_mut()),
                        )?
                    }
                } else {
                    let args_t = self.build_tuple(args)?;
                    if kws.is_empty() {
                        f.call1(args_t)?
                    } else {
                        let kw = PyDict::new(py);
                        for (n, ke) in kws {
                            let v = self.eval(ke)?;
                            kw.set_item(n.bind(py), v)?;
                        }
                        f.call(args_t, Some(&kw))?
                    }
                }
            }
            Ex::Unary(op, e) => {
                let v = self.eval(e)?;
                match op {
                    UOp::Neg => v.neg()?,
                    UOp::Pos => v.pos()?,
                    UOp::Not => py_bool(py, !v.is_truthy()?),
                }
            }
            Ex::Bin(op, l, r) => {
                let l = self.eval(l)?;
                let r = self.eval(r)?;
                match op {
                    BOp::Add => l.add(r)?,
                    BOp::Sub => l.sub(r)?,
                    BOp::Mul => l.mul(r)?,
                    BOp::Div => l.div(r)?,
                    BOp::FloorDiv => l.floor_div(r)?,
                    BOp::Rem => l.rem(r)?,
                    BOp::Pow => l.pow(r, py.None())?,
                }
            }
            Ex::Cmp(first, rest) => {
                let mut left = self.eval(first)?;
                let n = rest.len();
                for (k, (op, re)) in rest.iter().enumerate() {
                    let right = self.eval(re)?;
                    let r = match op {
                        COp::Eq => left.rich_compare(&right, CompareOp::Eq)?,
                        COp::Ne => left.rich_compare(&right, CompareOp::Ne)?,
                        COp::Lt => left.rich_compare(&right, CompareOp::Lt)?,
                        COp::Le => left.rich_compare(&right, CompareOp::Le)?,
                        COp::Gt => left.rich_compare(&right, CompareOp::Gt)?,
                        COp::Ge => left.rich_compare(&right, CompareOp::Ge)?,
                        COp::In => py_bool(py, right.contains(&left)?),
                        COp::NotIn => py_bool(py, !right.contains(&left)?),
                        COp::Is => py_bool(py, left.is(&right)),
                        COp::IsNot => py_bool(py, !left.is(&right)),
                    };
                    if k + 1 == n || !r.is_truthy()? {
                        return Ok(r);
                    }
                    left = right;
                }
                unreachable!("comparison chain is never empty")
            }
            Ex::And(es) => {
                let (last, init) = es.split_last().unwrap();
                for x in init {
                    let v = self.eval(x)?;
                    if !v.is_truthy()? {
                        return Ok(v);
                    }
                }
                self.eval(last)?
            }
            Ex::Or(es) => {
                let (last, init) = es.split_last().unwrap();
                for x in init {
                    let v = self.eval(x)?;
                    if v.is_truthy()? {
                        return Ok(v);
                    }
                }
                self.eval(last)?
            }
            Ex::If(c, t, f) => {
                if self.eval(c)?.is_truthy()? {
                    self.eval(t)?
                } else {
                    self.eval(f)?
                }
            }
            Ex::Tuple(es) => self.build_tuple(es)?.into_any(),
            Ex::List(es) => self.build_seq(es, true)?,
            Ex::Dict(items) => {
                let d = PyDict::new(py);
                for (k, v) in items {
                    let k = self.eval(k)?;
                    let v = self.eval(v)?;
                    d.set_item(k, v)?;
                }
                d.into_any()
            }
            Ex::F(parts) => {
                let mut s = std::mem::take(&mut self.scratch);
                s.clear();
                for p in parts {
                    match p {
                        FPart::Lit(t) => s.push_str(t),
                        FPart::Field { e, conv, spec } => {
                            let v = self.eval(e)?;
                            let v = match conv {
                                b'r' => v.repr()?.into_any(),
                                b's' => v.str()?.into_any(),
                                b'a' => unsafe {
                                    Bound::from_owned_ptr_or_err(py, pyo3::ffi::PyObject_ASCII(v.as_ptr()))?
                                },
                                _ => v,
                            };
                            let spec_ptr = spec.as_ref().map_or(std::ptr::null_mut(), |s| s.as_ptr());
                            let f = unsafe {
                                Bound::from_owned_ptr_or_err(py, pyo3::ffi::PyObject_Format(v.as_ptr(), spec_ptr))?
                            };
                            s.push_str(&f.downcast::<PyString>()?.to_cow()?);
                        }
                    }
                }
                let res = PyString::new(py, &s).into_any();
                self.scratch = s;
                res
            }
        })
    }

    /// Evaluates all items first, then builds the container (like BUILD_TUPLE/BUILD_LIST).
    fn build_seq(&mut self, es: &'a [Ex], list: bool) -> PyResult<Bound<'py, PyAny>> {
        let py = self.py;
        let mut arr: [Option<Bound<'py, PyAny>>; VC_MAX] = std::array::from_fn(|_| None);
        let mut big: Vec<Option<Bound<'py, PyAny>>> = Vec::new();
        let slots: &mut [Option<Bound<'py, PyAny>>] = if es.len() <= VC_MAX {
            &mut arr[..es.len()]
        } else {
            big.resize_with(es.len(), || None);
            &mut big[..]
        };
        for (i, x) in es.iter().enumerate() {
            slots[i] = Some(self.eval(x)?);
        }
        unsafe {
            let n = es.len() as isize;
            let c = if list { pyo3::ffi::PyList_New(n) } else { pyo3::ffi::PyTuple_New(n) };
            let cb = Bound::from_owned_ptr_or_err(py, c)?;
            for (i, s) in slots.iter_mut().enumerate() {
                let item = s.take().unwrap().into_ptr();
                if list {
                    pyo3::ffi::PyList_SetItem(cb.as_ptr(), i as isize, item);
                } else {
                    pyo3::ffi::PyTuple_SetItem(cb.as_ptr(), i as isize, item);
                }
            }
            Ok(cb)
        }
    }

    fn build_tuple(&mut self, es: &'a [Ex]) -> PyResult<Bound<'py, PyTuple>> {
        Ok(self.build_seq(es, false)?.downcast_into::<PyTuple>()?)
    }

    /// Render everything produced so far into the real output (sync mode only).
    fn sync(&mut self) -> PyResult<()> {
        let py = self.py;
        let Run { out, ctx, foreign, what, chunks, cur, .. } = self;
        let (Some(out), Some(ctx)) = (out.as_deref_mut(), *ctx) else {
            return Ok(());
        };
        for ch in chunks.drain(..) {
            match ch {
                Chunk::Html(h) => out.push_str(&h),
                Chunk::Obj(o) => render_value(o.bind(py), out, ctx, py, *foreign, what)?,
            }
        }
        out.push_str(cur);
        cur.clear();
        Ok(())
    }

    fn unbound(&self, i: usize) -> PyErr {
        PyUnboundLocalError::new_err(format!(
            "cannot access local variable '{}' where it is not associated with a value",
            self.slot_names[i]
        ))
    }

    fn lookup_global(&self, name: &Bound<'py, PyString>) -> PyResult<Bound<'py, PyAny>> {
        let py = self.py;
        if let Some(g) = self.globals {
            if let Some(v) = g.get_item(name)? {
                return Ok(v);
            }
            if let Some(b) = g.get_item(intern!(py, "__builtins__"))? {
                if let Ok(d) = b.downcast::<PyDict>() {
                    if let Some(v) = d.get_item(name)? {
                        return Ok(v);
                    }
                } else if let Ok(m) = b.downcast::<pyo3::types::PyModule>() {
                    if let Some(v) = m.dict().get_item(name)? {
                        return Ok(v);
                    }
                }
            }
        }
        Err(PyNameError::new_err(format!("name '{}' is not defined", name.to_cow()?)))
    }

    fn bind(&mut self, slots: &[usize], item: Bound<'py, PyAny>) -> PyResult<()> {
        if slots.len() == 1 {
            self.env[slots[0]] = Some(item);
            return Ok(());
        }
        let n = slots.len();
        if let Ok(t) = item.downcast::<PyTuple>() {
            if t.len() == n {
                for (i, s) in slots.iter().enumerate() {
                    self.env[*s] = Some(t.get_item(i)?);
                }
                return Ok(());
            }
        }
        let it = match item.try_iter() {
            Ok(it) => it,
            Err(e) if e.is_instance_of::<PyTypeError>(self.py) => {
                return Err(PyTypeError::new_err(format!(
                    "cannot unpack non-iterable {} object",
                    item.get_type().name()?
                )))
            }
            Err(e) => return Err(e),
        };
        let mut vals = Vec::with_capacity(n);
        for v in it {
            let v = v?;
            if vals.len() == n {
                return Err(PyValueError::new_err(format!("too many values to unpack (expected {n})")));
            }
            vals.push(v);
        }
        if vals.len() < n {
            return Err(PyValueError::new_err(format!(
                "not enough values to unpack (expected {n}, got {})",
                vals.len()
            )));
        }
        for (s, v) in slots.iter().zip(vals) {
            self.env[*s] = Some(v);
        }
        Ok(())
    }

    fn iterate(&mut self, it: &Bound<'py, PyAny>, slots: &'a [usize], body: &'a [St]) -> PyResult<Flow> {
        if let Ok(l) = it.downcast_exact::<PyList>() {
            let mut i = 0;
            while i < l.len() {
                let item = l.get_item(i)?;
                i += 1;
                self.bind(slots, item)?;
                if let Flow::Return = self.exec(body)? {
                    return Ok(Flow::Return);
                }
            }
            return Ok(Flow::Next);
        }
        for item in it.try_iter()? {
            self.bind(slots, item?)?;
            if let Flow::Return = self.exec(body)? {
                return Ok(Flow::Return);
            }
        }
        Ok(Flow::Next)
    }

    fn exec(&mut self, list: &'a [St]) -> PyResult<Flow> {
        for s in list {
            match s {
                St::Lit(t) => self.cur.push_str(t),
                St::Cell(pre, i, post) => {
                    self.cur.push_str(pre);
                    match &self.env[*i] {
                        Some(v) => emit_val(&mut self.cur, &mut self.chunks, v)?,
                        None => return Err(self.unbound(*i)),
                    }
                    self.cur.push_str(post);
                }
                St::ValSlot(i) => match &self.env[*i] {
                    Some(v) => emit_val(&mut self.cur, &mut self.chunks, v)?,
                    None => {
                        return Err(PyUnboundLocalError::new_err(format!(
                            "cannot access local variable '{}' where it is not associated with a value",
                            self.slot_names[*i]
                        )))
                    }
                },
                St::Val(e) => {
                    let v = self.eval(e)?;
                    emit_val(&mut self.cur, &mut self.chunks, &v)?;
                }
                St::Let(i, e) => {
                    let v = self.eval(e)?;
                    self.env[*i] = Some(v);
                }
                St::For(slots, e, body) => {
                    let it = self.eval(e)?;
                    if let Flow::Return = self.iterate(&it, slots, body)? {
                        return Ok(Flow::Return);
                    }
                }
                St::If(branches, els) => {
                    let mut done = false;
                    for (c, body) in branches {
                        if self.eval(c)?.is_truthy()? {
                            if let Flow::Return = self.exec(body)? {
                                return Ok(Flow::Return);
                            }
                            done = true;
                            break;
                        }
                    }
                    if !done {
                        if let Some(body) = els {
                            if let Flow::Return = self.exec(body)? {
                                return Ok(Flow::Return);
                            }
                        }
                    }
                }
                St::Blk(body) => {
                    let saved = self.sync_on;
                    self.sync_on = false;
                    let r = self.exec(body);
                    self.sync_on = saved;
                    r?;
                }
                St::Ret(body) => {
                    self.exec(body)?;
                    if self.sync_on {
                        self.sync()?;
                    }
                    return Ok(Flow::Return);
                }
                St::Y(body) => {
                    self.exec(body)?;
                    if self.sync_on {
                        self.sync()?;
                    }
                }
            }
        }
        Ok(Flow::Next)
    }
}

/// Lazily executed loop: runs (in sync mode) when rendered.
#[pyclass(frozen, module = "astrea._core")]
pub struct LoopRun {
    tmpl: Py<LoopTemplate>,
    iterable: Py<PyAny>,
    captures: Py<PyTuple>,
}

fn render_loop_run(
    lr: &LoopRun,
    out: &mut String,
    ctx: &Py<PyAny>,
    py: Python<'_>,
    foreign: bool,
    what: &str,
) -> PyResult<()> {
    let tb = lr.tmpl.bind(py);
    let t = tb.get();
    let mut run = Run {
        py,
        slot_names: &t.slot_names,
        env: (0..t.slot_names.len()).map(|_| None).collect(),
        outer: (0..t.outer_names.len()).map(|_| None).collect(),
        caps: Some(lr.captures.bind(py)),
        globals: None,
        chunks: Vec::new(),
        cur: String::new(),
        scratch: String::new(),
        out: Some(out),
        ctx: Some(ctx),
        foreign,
        what,
        sync_on: true,
    };
    run.iterate(lr.iterable.bind(py), &t.targets, &t.body)?;
    run.sync()
}

#[pymethods]
impl LoopRun {
    fn __html__(&self, py: Python<'_>) -> PyResult<String> {
        let mut out = String::new();
        render_loop_run(self, &mut out, &py.None(), py, false, "fragment")?;
        Ok(out)
    }
}

#[pyfunction]
#[pyo3(signature = (tmpl, iterable, captures, lazy=false))]
pub fn each(
    tmpl: &Bound<'_, LoopTemplate>,
    iterable: &Bound<'_, PyAny>,
    captures: &Bound<'_, PyTuple>,
    lazy: bool,
) -> PyResult<Py<PyAny>> {
    let t = tmpl.get();
    if captures.len() != t.outer_names.len() {
        return Err(PyValueError::new_err(format!(
            "loop expects {} captures, got {}",
            t.outer_names.len(),
            captures.len()
        )));
    }
    let py = iterable.py();
    if lazy {
        let lr = LoopRun {
            tmpl: tmpl.clone().unbind(),
            iterable: iterable.clone().unbind(),
            captures: captures.clone().unbind(),
        };
        return Ok(lr.into_pyobject(py)?.into_any().unbind());
    }
    let mut run = Run {
        py,
        slot_names: &t.slot_names,
        env: (0..t.slot_names.len()).map(|_| None).collect(),
        outer: (0..t.outer_names.len()).map(|_| None).collect(),
        caps: Some(captures),
        globals: None,
        chunks: Vec::new(),
        cur: String::with_capacity(t.hint.load(Ordering::Relaxed)),
        scratch: String::new(),
        out: None,
        ctx: None,
        foreign: false,
        what: "",
        sync_on: false,
    };
    run.iterate(iterable, &t.targets, &t.body_flat)?;
    if !run.cur.is_empty() {
        let last = std::mem::take(&mut run.cur);
        run.chunks.push(Chunk::Html(last));
    }
    let total: usize = run
        .chunks
        .iter()
        .map(|c| if let Chunk::Html(s) = c { s.len() } else { 0 })
        .sum();
    t.hint.store(total.min(MAX_PREALLOC), Ordering::Relaxed);
    Ok(Frag { chunks: run.chunks }.into_pyobject(py)?.into_any().unbind())
}

// ---------- fast component bodies ----------

struct BParam {
    name: String,
    pyname: Py<PyString>,
    slot: usize,
    default: Option<Ex>,
}

#[pyclass(frozen, module = "astrea._core")]
pub struct BodyTemplate {
    slot_names: Vec<String>,
    params: Vec<BParam>,
    attrs_slot: Option<usize>,
    body: Vec<St>,
    globals: Py<PyDict>,
}

#[pyfunction]
#[pyo3(name = "body")]
pub fn make_body(
    slot_names: &Bound<'_, PyTuple>,
    params: &Bound<'_, PyTuple>,
    attrs_slot: Option<usize>,
    body: &Bound<'_, PyTuple>,
    globals: &Bound<'_, PyDict>,
) -> PyResult<BodyTemplate> {
    let slot_names: Vec<String> = slot_names.iter().map(|s| d_str(&s)).collect::<PyResult<_>>()?;
    let cx = DescCx { nslots: slot_names.len(), nouter: 0, inline_y: false };
    let mut ps = Vec::new();
    for p in params.iter() {
        let pt = d_tuple(&p)?;
        d_len(&pt, 3)?;
        let name = d_str(&pt.get_item(0)?)?;
        let slot = d_idx(&pt.get_item(1)?, cx.nslots)?;
        let d = pt.get_item(2)?;
        let default = if d.is_none() { None } else { Some(d_ex(&d, &cx)?) };
        ps.push(BParam { pyname: d_pystr(&pt.get_item(0)?)?, name, slot, default });
    }
    if let Some(a) = attrs_slot {
        if a >= cx.nslots {
            return bad("attrs slot out of range");
        }
    }
    if cx.nslots == 0 {
        return bad("body needs at least the ctx slot");
    }
    let body = d_sts(body.as_any(), &cx)?;
    Ok(BodyTemplate { slot_names, params: ps, attrs_slot, body, globals: globals.clone().unbind() })
}

fn missing_args_msg(names: &[&str]) -> String {
    let q: Vec<String> = names.iter().map(|n| format!("'{n}'")).collect();
    let list = match q.len() {
        1 => q[0].clone(),
        2 => format!("{} and {}", q[0], q[1]),
        _ => {
            let (last, init) = q.split_last().unwrap();
            format!("{}, and {}", init.join(", "), last)
        }
    };
    format!(
        "__astrea_render__() missing {} required keyword-only argument{}: {}",
        q.len(),
        if q.len() == 1 { "" } else { "s" },
        list
    )
}

impl BodyTemplate {
    /// Binds ctx/params and runs the body in sync mode: every top-scope
    /// `yield`/`return` is rendered into `out` before the body continues.
    fn render_into<'py>(
        &self,
        py: Python<'py>,
        ctx: &Py<PyAny>,
        kwargs: &Bound<'py, PyDict>,
        out: &mut String,
        foreign: bool,
        what: &str,
    ) -> PyResult<()> {
        let globals = self.globals.bind(py);
        let mut run = Run {
            py,
            slot_names: &self.slot_names,
            env: (0..self.slot_names.len()).map(|_| None).collect(),
            outer: Vec::new(),
            caps: None,
            globals: Some(globals),
            chunks: Vec::new(),
            cur: String::new(),
            scratch: String::new(),
            out: Some(out),
            ctx: Some(ctx),
            foreign,
            what,
            sync_on: true,
        };
        run.env[0] = Some(ctx.bind(py).clone());
        let missing_obj = missing(py)?;
        let missing_obj = missing_obj.bind(py);
        let mut matched = 0usize;
        for p in &self.params {
            if let Some(v) = kwargs.get_item(p.pyname.bind(py))? {
                matched += 1;
                if p.default.is_some() && v.is(missing_obj) {
                    continue;
                }
                run.env[p.slot] = Some(v);
            }
        }
        let attrs = if let Some(a) = self.attrs_slot {
            let d = PyDict::new(py);
            if matched < kwargs.len() {
                for (k, v) in kwargs.iter() {
                    let key = k.downcast::<PyString>()?.to_cow()?;
                    if !self.params.iter().any(|p| p.name == *key) {
                        d.set_item(k, v)?;
                    }
                }
            }
            Some((a, d))
        } else {
            if matched < kwargs.len() {
                for k in kwargs.keys().iter() {
                    let key = k.downcast::<PyString>()?.to_cow()?;
                    if !self.params.iter().any(|p| p.name == *key) {
                        return Err(PyTypeError::new_err(format!(
                            "__astrea_render__() got an unexpected keyword argument '{key}'"
                        )));
                    }
                }
            }
            None
        };
        let missing_names: Vec<&str> = self
            .params
            .iter()
            .filter(|p| p.default.is_none() && run.env[p.slot].is_none())
            .map(|p| p.name.as_str())
            .collect();
        if !missing_names.is_empty() {
            return Err(PyTypeError::new_err(missing_args_msg(&missing_names)));
        }
        if let Some((a, d)) = attrs {
            run.env[a] = Some(d.into_any());
        }
        for p in &self.params {
            if run.env[p.slot].is_none() {
                if let Some(d) = &p.default {
                    let v = run.eval(d)?;
                    run.env[p.slot] = Some(v);
                }
            }
        }
        run.exec(&self.body)?;
        run.sync()
    }
}

// ---------- render entry points ----------

fn render_parts(parts: &Bound<'_, PyTuple>, ctx: &Py<PyAny>) -> PyResult<String> {
    let mut out = String::with_capacity(LAST_LEN.load(Ordering::Relaxed).min(MAX_PREALLOC));
    let py = parts.py();
    for p in parts.iter() {
        render_value(&p, &mut out, ctx, py, false, "render() argument")?;
    }
    LAST_LEN.store(out.len().min(MAX_PREALLOC), Ordering::Relaxed);
    Ok(out)
}

#[pyfunction]
#[pyo3(signature = (*parts, ctx=None))]
pub fn render_str(parts: &Bound<'_, PyTuple>, ctx: Option<Py<PyAny>>) -> PyResult<String> {
    let py = parts.py();
    let ctx = ctx.unwrap_or_else(|| py.None());
    render_parts(parts, &ctx)
}

#[pyfunction]
#[pyo3(signature = (*parts, ctx=None))]
pub fn render_bytes(parts: &Bound<'_, PyTuple>, ctx: Option<Py<PyAny>>) -> PyResult<Py<PyAny>> {
    let py = parts.py();
    let ctx = ctx.unwrap_or_else(|| py.None());
    let s = render_parts(parts, &ctx)?;
    Ok(PyBytes::new(py, s.as_bytes()).unbind().into())
}
