//! Error locations: bridges to `astrea._debug`, which maps generated-code
//! positions back to `.astrea` source lines and adds frames for code that the
//! Rust runtime executed itself (fast loops and bodies).
//!
//! Everything here runs only on the error path, and never replaces the
//! original error with a new one: if a helper fails, the error is returned as is.

use pyo3::prelude::*;
use pyo3::sync::PyOnceLock;
use pyo3::types::{PyDict, PyString};

static HELPERS: PyOnceLock<Option<Helpers>> = PyOnceLock::new();

struct Helpers {
    rewrite: Py<PyAny>,
    push_frame: Py<PyAny>,
    add_stack_note: Py<PyAny>,
}

fn helpers(py: Python<'_>) -> Option<&Helpers> {
    HELPERS
        .get_or_init(py, || {
            let m = py.import("astrea._debug").ok()?;
            Some(Helpers {
                rewrite: m.getattr("rewrite_traceback").ok()?.unbind(),
                push_frame: m.getattr("push_frame").ok()?.unbind(),
                add_stack_note: m.getattr("add_stack_note").ok()?.unbind(),
            })
        })
        .as_ref()
}

fn call(py: Python<'_>, err: PyErr, f: impl FnOnce(&Helpers, Bound<'_, PyAny>) -> PyResult<()>) -> PyErr {
    let Some(h) = helpers(py) else { return err };
    let exc = err.value(py).clone().into_any();
    match f(h, exc.clone()) {
        Ok(()) => PyErr::from_value(exc),
        Err(_) => err,
    }
}

/// Replaces frames of generated template code with frames at `.astrea` positions.
pub(crate) fn rewrite_traceback(py: Python<'_>, err: PyErr) -> PyErr {
    call(py, err, |h, exc| h.rewrite.bind(py).call1((exc,)).map(|_| ()))
}

/// Source position of an expression evaluated by the Rust runtime:
/// 1-based line and columns (characters); `end` is exclusive, 0 when unknown.
#[derive(Clone, Copy, Default)]
pub(crate) struct Pos {
    pub(crate) line: u32,
    pub(crate) col: u32,
    pub(crate) end: u32,
}

impl Pos {
    pub(crate) fn known(&self) -> bool {
        self.line > 0
    }
}

/// Where Rust-executed template code comes from.
pub(crate) struct Origin {
    pub(crate) file: Py<PyString>,
    pub(crate) name: Py<PyString>,
}

impl Origin {
    pub(crate) fn clone_ref(&self, py: Python<'_>) -> Origin {
        Origin { file: self.file.clone_ref(py), name: self.name.clone_ref(py) }
    }
}

/// Adds a traceback frame `file:line` (in component `name`) on top of `err`'s
/// traceback; `locals` become the frame's local variables (for debuggers).
pub(crate) fn push_frame(
    py: Python<'_>,
    err: PyErr,
    origin: Option<&Origin>,
    pos: Pos,
    locals: impl FnOnce() -> Option<Py<PyDict>>,
) -> PyErr {
    let Some(origin) = origin.filter(|_| pos.known()) else { return err };
    let locals = locals();
    call(py, err, |h, exc| {
        h.push_frame
            .bind(py)
            .call1((exc, origin.file.bind(py), origin.name.bind(py), pos.line, pos.col, pos.end, locals))
            .map(|_| ())
    })
}

/// Adds the "while rendering A → B → C" note (once, by the innermost component).
pub(crate) fn add_stack_note(py: Python<'_>, err: PyErr, stack: Vec<(Py<PyAny>, Py<PyAny>)>) -> PyErr {
    call(py, err, |h, exc| h.add_stack_note.bind(py).call1((exc, stack)).map(|_| ()))
}
