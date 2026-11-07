//! Components: lazy `Component` instances, `ComponentFactory`, `mkcomp`.

use std::cell::RefCell;
use std::sync::OnceLock;

use pyo3::exceptions::{PyRecursionError, PyRuntimeError, PyTypeError, PyValueError};
use pyo3::intern;
use pyo3::prelude::*;
use pyo3::sync::PyOnceLock;
use pyo3::types::{PyDict, PyList, PyString, PyTuple};

use super::attributes::AttrTemplate;
use super::ctx;
use super::debug::{add_stack_note, rewrite_traceback};
use super::fast::BodyTemplate;
use super::value::{render_value, Safe};

pub(crate) static MISSING_OBJ: PyOnceLock<Py<PyAny>> = PyOnceLock::new();

/// Default-value placeholder of generated component functions (`__rt.MISSING`).
pub fn missing(py: Python<'_>) -> PyResult<Py<PyAny>> {
    let m = MISSING_OBJ.get_or_try_init(py, || -> PyResult<Py<PyAny>> {
        Ok(py.eval(c"object()", None, None)?.unbind())
    })?;
    Ok(m.clone_ref(py))
}

pub(crate) const MAX_NESTING: usize = 256;

thread_local! {
    /// Components being rendered on this thread, innermost last.
    static RENDERING: RefCell<Vec<*const Component>> = const { RefCell::new(Vec::new()) };
}

/// Registers a component render for nesting control and error notes.
struct NestGuard {
    too_deep: bool,
}

impl NestGuard {
    fn enter(c: &Component) -> NestGuard {
        let depth = RENDERING.with(|s| {
            let mut s = s.borrow_mut();
            s.push(c as *const Component);
            s.len()
        });
        NestGuard { too_deep: depth > MAX_NESTING }
    }
}

impl Drop for NestGuard {
    fn drop(&mut self) {
        RENDERING.with(|s| s.borrow_mut().pop());
    }
}

/// `(name, function)` of every component being rendered, outermost first.
fn rendering_stack(py: Python<'_>) -> Vec<(Py<PyAny>, Py<PyAny>)> {
    RENDERING.with(|s| {
        s.borrow()
            .iter()
            .map(|&p| {
                // SAFETY: an entry is pushed by `NestGuard::enter` for a `&Component`
                // borrowed by an active `render_component` call further up this
                // thread's stack, and popped (guard drop) before that borrow ends.
                let c = unsafe { &*p };
                (c.name.clone_ref(py).into_any(), c.func.clone_ref(py))
            })
            .collect()
    })
}

#[pyclass(frozen, module = "astrea._core")]
pub struct Component {
    func: Py<PyAny>,
    kwargs: Py<PyDict>,
    body: Option<Py<BodyTemplate>>,
    name: Py<PyString>,
}

pub(crate) fn body_of(func: &Bound<'_, PyAny>) -> Option<Py<BodyTemplate>> {
    let b = func.getattr(intern!(func.py(), "__astrea_body__")).ok()?;
    b.downcast_into::<BodyTemplate>().ok().map(|b| b.unbind())
}

pub(crate) fn render_component(
    c: &Component,
    out: &mut String,
    ctx: &Py<PyAny>,
    py: Python<'_>,
    foreign: bool,
    what: &str,
) -> PyResult<()> {
    let guard = NestGuard::enter(c);
    let res = if guard.too_deep {
        Err(PyRecursionError::new_err(format!(
            "astrea: component nesting too deep (limit {MAX_NESTING})"
        )))
    } else if let Some(b) = &c.body {
        b.get().render_into(py, ctx, c.kwargs.bind(py), out, foreign, what)
    } else {
        c.func
            .bind(py)
            .call((ctx.clone_ref(py),), Some(c.kwargs.bind(py)))
            .and_then(|res| render_value(&res, out, ctx, py, foreign, what))
    };
    // the innermost failing component sees the whole stack
    let res = res.map_err(|e| add_stack_note(py, e, rendering_stack(py)));
    drop(guard);
    res
}

#[pymethods]
impl Component {
    #[new]
    fn new(py: Python<'_>, func: Py<PyAny>, kwargs: Py<PyDict>) -> PyResult<Self> {
        let f = func.bind(py);
        let body = body_of(f);
        let name = match f.getattr(intern!(py, "__name__")) {
            Ok(n) => n.downcast_into::<PyString>()?.unbind(),
            Err(_) => PyString::intern(py, "component").unbind(),
        };
        Ok(Component { func, kwargs, body, name })
    }
    fn __html__(&self, py: Python<'_>) -> PyResult<String> {
        let mut out = String::new();
        let ctx = ctx::current(py)?;
        render_component(self, &mut out, &ctx, py, false, "component").map_err(|e| rewrite_traceback(py, e))?;
        Ok(out)
    }
    fn __repr__(&self, py: Python<'_>) -> PyResult<String> {
        Ok(format!(
            "<{} {}>",
            self.name.bind(py).to_cow()?,
            self.kwargs.bind(py).repr()?.to_cow()?
        ))
    }
}

// ---------- factories ----------

/// What a factory renders; bound after the component module has executed.
struct Target {
    func: Py<PyAny>,
    body: Option<Py<BodyTemplate>>,
}

/// Validates keyword arguments and creates `Component`s.
///
/// The loader creates the factory before running the module code (so mutually
/// recursive components can import each other) and binds the generated
/// function afterwards with `_bind`.
#[pyclass(subclass, frozen, module = "astrea._core")]
pub struct ComponentFactory {
    target: OnceLock<Target>,
    params: Vec<String>,
    required: Vec<String>,
    attrs: Option<String>,
    name: Py<PyString>,
}

impl ComponentFactory {
    fn build(&self, py: Python<'_>, kwargs: Bound<'_, PyDict>) -> PyResult<Component> {
        let name = self.name.bind(py);
        let target = self.target.get().ok_or_else(|| {
            PyRuntimeError::new_err(format!(
                "{name}: component is not initialized yet (used while its module is still importing?)"
            ))
        })?;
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
                let attr = base.replace('_', "-");
                if let Some(v) = kwargs.get_item(&key)? {
                    extra.set_item(attr, v)?;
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
                        "{name}: unexpected arguments: {}",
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
                "{name}: missing required arguments: {}",
                missing.join(", ")
            )));
        }
        Ok(Component {
            func: target.func.clone_ref(py),
            kwargs: kwargs.unbind(),
            body: target.body.as_ref().map(|b| b.clone_ref(py)),
            name: self.name.clone_ref(py),
        })
    }
}

#[pymethods]
impl ComponentFactory {
    #[new]
    #[pyo3(signature = (func, meta))]
    fn new(py: Python<'_>, func: Option<Py<PyAny>>, meta: &Bound<'_, PyDict>) -> PyResult<Self> {
        let get = |k: &str| -> PyResult<Bound<'_, PyAny>> {
            meta.get_item(k)?
                .ok_or_else(|| PyValueError::new_err(format!("meta is missing `{k}`")))
        };
        let params: Vec<String> = get("params")?.extract()?;
        let mut required: Vec<String> = get("required")?.extract()?;
        required.sort();
        let name: String = get("name")?.extract()?;
        let factory = ComponentFactory {
            target: OnceLock::new(),
            params,
            required,
            attrs: get("attrs")?.extract()?,
            name: PyString::intern(py, &name).unbind(),
        };
        if let Some(f) = func {
            factory._bind(py, f)?;
        }
        Ok(factory)
    }

    /// Binds the component function (once).
    fn _bind(&self, py: Python<'_>, func: Py<PyAny>) -> PyResult<()> {
        let body = body_of(func.bind(py));
        self.target
            .set(Target { func, body })
            .map_err(|_| PyRuntimeError::new_err("component function is already bound"))
    }

    /// The bound component function (`None` until bound).
    #[getter]
    fn __astrea_func__(&self, py: Python<'_>) -> Option<Py<PyAny>> {
        self.target.get().map(|t| t.func.clone_ref(py))
    }

    #[pyo3(signature = (**kwargs))]
    fn __call__(&self, py: Python<'_>, kwargs: Option<&Bound<'_, PyDict>>) -> PyResult<Component> {
        let kw = match kwargs {
            Some(k) => k.copy()?,
            None => PyDict::new(py),
        };
        self.build(py, kw)
    }

    fn __repr__(&self, py: Python<'_>) -> PyResult<String> {
        Ok(format!("<component {}>", self.name.bind(py).to_cow()?))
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
