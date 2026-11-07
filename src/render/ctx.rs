//! The render context: `ctx` of the innermost active `render_*` call.
//!
//! Every `render_str` / `render_bytes` pushes its `ctx` onto a thread-local
//! stack for the duration of the (synchronous) render, so Python helpers called
//! from templates can read it with `current_ctx()`. Outside of a render the
//! value comes from a `contextvars.ContextVar` set by `astrea.use_ctx()`; that
//! keeps it correct for `__html__()` calls from other template engines and is
//! safe for concurrent asyncio tasks.

use std::cell::RefCell;

use pyo3::prelude::*;
use pyo3::sync::PyOnceLock;
use pyo3::types::PyDict;

thread_local! {
    static STACK: RefCell<Vec<Py<PyAny>>> = const { RefCell::new(Vec::new()) };
}

static AMBIENT: PyOnceLock<Py<PyAny>> = PyOnceLock::new();

/// The `ContextVar` behind `astrea.use_ctx()`.
pub fn ambient_var(py: Python<'_>) -> PyResult<&Py<PyAny>> {
    AMBIENT.get_or_try_init(py, || {
        let kw = PyDict::new(py);
        kw.set_item("default", py.None())?;
        Ok(py
            .import("contextvars")?
            .getattr("ContextVar")?
            .call(("astrea_ctx",), Some(&kw))?
            .unbind())
    })
}

/// Pops the pushed `ctx` when dropped.
pub(crate) struct CtxScope(());

impl Drop for CtxScope {
    fn drop(&mut self) {
        // drop the reference outside of the borrow: a finalizer may read the stack
        let popped = STACK.with(|s| s.borrow_mut().pop());
        drop(popped);
    }
}

pub(crate) fn enter(py: Python<'_>, ctx: &Py<PyAny>) -> CtxScope {
    STACK.with(|s| s.borrow_mut().push(ctx.clone_ref(py)));
    CtxScope(())
}

/// `ctx` of the innermost active render, else the `use_ctx()` value, else `None`.
pub(crate) fn current(py: Python<'_>) -> PyResult<Py<PyAny>> {
    if let Some(c) = STACK.with(|s| s.borrow().last().map(|c| c.clone_ref(py))) {
        return Ok(c);
    }
    Ok(ambient_var(py)?.bind(py).call_method0("get")?.unbind())
}

/// Returns the render context (`ctx`) available to the current template code.
#[pyfunction]
pub fn current_ctx(py: Python<'_>) -> PyResult<Py<PyAny>> {
    current(py)
}
