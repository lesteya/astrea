//! Output of values: the `#(value)` table, `Safe`, `Tag`, render entry points.

use std::borrow::Cow;
use std::fmt::Write as _;
use std::sync::atomic::{AtomicUsize, Ordering};

use pyo3::exceptions::PyTypeError;
use pyo3::intern;
use pyo3::prelude::*;
use pyo3::sync::PyOnceLock;
use pyo3::types::{PyBool, PyBytes, PyDict, PyFloat, PyInt, PyIterator, PyList, PyString, PyTuple, PyType};

use super::component::{render_component, Component};
use super::ctx;
use super::debug::rewrite_traceback;
use super::escape::escape_into;
use super::fast::{render_frag, render_loop_run, Frag, LoopRun};

static TEMPLATE_TYPE: PyOnceLock<Option<Py<PyType>>> = PyOnceLock::new();

/// Whether `v` is a t-string (`string.templatelib.Template`, Python 3.14+).
pub(crate) fn is_template(v: &Bound<'_, PyAny>) -> bool {
    let py = v.py();
    let ty = TEMPLATE_TYPE.get_or_init(py, || {
        let t = py.import("string.templatelib").and_then(|m| m.getattr("Template")).ok()?;
        t.downcast_into::<PyType>().ok().map(|t| t.unbind())
    });
    ty.as_ref().is_some_and(|t| v.is_instance(t.bind(py)).unwrap_or(false))
}

/// Exception-free attribute presence check (swallows errors).
pub(crate) fn has_attr(v: &Bound<'_, PyAny>, name: &Bound<'_, PyString>) -> bool {
    unsafe { pyo3::ffi::PyObject_HasAttr(v.as_ptr(), name.as_ptr()) != 0 }
}

pub(crate) fn has_html(v: &Bound<'_, PyAny>) -> bool {
    has_attr(v, intern!(v.py(), "__html__"))
}

pub(crate) fn is_iterable(v: &Bound<'_, PyAny>) -> bool {
    let py = v.py();
    has_attr(v, intern!(py, "__iter__")) || has_attr(v, intern!(py, "__getitem__"))
}

pub(crate) fn is_numpy_bool(v: &Bound<'_, PyAny>) -> bool {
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

pub(crate) fn push_int(out: &mut String, v: &Bound<'_, PyAny>) -> PyResult<()> {
    match v.extract::<i64>() {
        Ok(n) => {
            let _ = write!(out, "{n}");
        }
        Err(_) => out.push_str(&v.str()?.to_cow()?),
    }
    Ok(())
}

// ---------- value -> output ----------

pub(crate) static LAST_LEN: AtomicUsize = AtomicUsize::new(0);
pub(crate) const MAX_PREALLOC: usize = 4 << 20;

pub(crate) fn render_value(v: &Bound<'_, PyAny>, out: &mut String, ctx: &Py<PyAny>, py: Python<'_>, foreign: bool, what: &str) -> PyResult<()> {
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
    if is_template(v) {
        return Err(PyTypeError::new_err(format!(
            "{what}: a t-string cannot be rendered as text (t-strings are for URL attributes); use an f-string"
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
    pub(crate) html: String,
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

pub(crate) fn push_selfclose(s: &SelfClose, out: &mut String, foreign: bool) {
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
        let ctx = ctx::current(py)?;
        render_tag(self, &mut out, &ctx, py, false).map_err(|e| rewrite_traceback(py, e))?;
        Ok(out)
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

pub(crate) fn render_tag(t: &Tag, out: &mut String, ctx: &Py<PyAny>, py: Python<'_>, foreign: bool) -> PyResult<()> {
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

// ---------- render entry points ----------

pub(crate) fn render_parts(parts: &Bound<'_, PyTuple>, ctx: &Py<PyAny>) -> PyResult<String> {
    let mut out = String::with_capacity(LAST_LEN.load(Ordering::Relaxed).min(MAX_PREALLOC));
    let py = parts.py();
    let _scope = ctx::enter(py, ctx);
    for p in parts.iter() {
        render_value(&p, &mut out, ctx, py, false, "render() argument").map_err(|e| rewrite_traceback(py, e))?;
    }
    LAST_LEN.store(out.len().min(MAX_PREALLOC), Ordering::Relaxed);
    Ok(out)
}

/// `ctx` of a render call: the given one, else the current render context
/// (an enclosing render or `use_ctx()`), else `None`.
fn render_ctx(py: Python<'_>, ctx: Option<Py<PyAny>>) -> PyResult<Py<PyAny>> {
    match ctx {
        Some(c) => Ok(c),
        None => ctx::current(py),
    }
}

#[pyfunction]
#[pyo3(signature = (*parts, ctx=None))]
pub fn render_str(parts: &Bound<'_, PyTuple>, ctx: Option<Py<PyAny>>) -> PyResult<String> {
    let py = parts.py();
    render_parts(parts, &render_ctx(py, ctx)?)
}

#[pyfunction]
#[pyo3(signature = (*parts, ctx=None))]
pub fn render_bytes(parts: &Bound<'_, PyTuple>, ctx: Option<Py<PyAny>>) -> PyResult<Py<PyAny>> {
    let py = parts.py();
    let s = render_parts(parts, &render_ctx(py, ctx)?)?;
    Ok(PyBytes::new(py, s.as_bytes()).unbind().into())
}
