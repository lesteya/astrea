//! Rust-evaluated fast loops (`__rt.loop` / `__rt.each`) and component
//! bodies (`__rt.body`).

mod desc;
mod run;

use std::sync::atomic::{AtomicUsize, Ordering};

use pyo3::exceptions::{PyTypeError, PyValueError};
use pyo3::prelude::*;
use pyo3::types::{PyDict, PyString, PyTuple};

use desc::{bad, d_ex, d_idx, d_len, d_pystr, d_slots, d_str, d_sts, d_tuple, DescCx, Ex, St};
use run::Run;
use super::component::missing;
use super::ctx;
use super::debug::{push_frame, rewrite_traceback, Origin, Pos};
use super::value::{render_value, MAX_PREALLOC};

fn origin(file: Option<Bound<'_, PyString>>, name: Option<Bound<'_, PyString>>) -> Option<Origin> {
    Some(Origin { file: file?.unbind(), name: name?.unbind() })
}

// ---------- fast loops ----------

pub(crate) enum Chunk {
    Html(String),
    /// rendered later (with the real `ctx`); the position is the source expression
    Obj(Py<PyAny>, Pos),
}

/// Output of an eagerly executed loop: HTML runs and objects to render later.
#[pyclass(frozen, module = "astrea._core")]
pub struct Frag {
    chunks: Vec<Chunk>,
    origin: Option<Origin>,
}

pub(crate) fn render_frag(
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
            Chunk::Obj(o, pos) => render_value(o.bind(py), out, ctx, py, foreign, what)
                .map_err(|e| push_frame(py, e, f.origin.as_ref(), *pos, || None))?,
        }
    }
    Ok(())
}

#[pymethods]
impl Frag {
    fn __html__(&self, py: Python<'_>) -> PyResult<String> {
        let mut out = String::new();
        let ctx = ctx::current(py)?;
        render_frag(self, &mut out, &ctx, py, false, "fragment").map_err(|e| rewrite_traceback(py, e))?;
        Ok(out)
    }
}

#[pyclass(frozen, module = "astrea._core")]
pub struct LoopTemplate {
    slot_names: Vec<String>,
    outer_names: Vec<String>,
    targets: Vec<usize>,
    body: Vec<St>,
    body_flat: Vec<St>,
    hint: AtomicUsize,
    origin: Option<Origin>,
}

#[pyfunction]
#[pyo3(name = "loop", signature = (slot_names, outer_names, targets, body, file=None, name=None))]
pub fn make_loop(
    slot_names: &Bound<'_, PyTuple>,
    outer_names: &Bound<'_, PyTuple>,
    targets: &Bound<'_, PyTuple>,
    body: &Bound<'_, PyTuple>,
    file: Option<Bound<'_, PyString>>,
    name: Option<Bound<'_, PyString>>,
) -> PyResult<LoopTemplate> {
    let slot_names: Vec<String> = slot_names.iter().map(|s| d_str(&s)).collect::<PyResult<_>>()?;
    let outer_names: Vec<String> = outer_names.iter().map(|s| d_str(&s)).collect::<PyResult<_>>()?;
    let mut cx = DescCx { nslots: slot_names.len(), nouter: outer_names.len(), inline_y: false };
    let targets = d_slots(targets.as_any(), &cx)?;
    let parsed = d_sts(body.as_any(), &cx)?;
    cx.inline_y = true;
    let body_flat = d_sts(body.as_any(), &cx)?;
    Ok(LoopTemplate {
        slot_names,
        outer_names,
        targets,
        body: parsed,
        body_flat,
        hint: AtomicUsize::new(0),
        origin: origin(file, name),
    })
}

/// Lazily executed loop: runs (in sync mode) when rendered.
#[pyclass(frozen, module = "astrea._core")]
pub struct LoopRun {
    tmpl: Py<LoopTemplate>,
    iterable: Py<PyAny>,
    captures: Py<PyTuple>,
}

pub(crate) fn render_loop_run(
    lr: &LoopRun,
    out: &mut String,
    ctx: &Py<PyAny>,
    py: Python<'_>,
    foreign: bool,
    what: &str,
) -> PyResult<()> {
    let tb = lr.tmpl.bind(py);
    let t = tb.get();
    let caps = lr.captures.bind(py);
    let mut run = Run::new(py, &t.slot_names, t.outer_names.len(), t.origin.as_ref()).syncing(out, ctx, foreign, what);
    run.caps = Some(caps);
    run.iterate(lr.iterable.bind(py), &t.targets, &t.body)?;
    run.sync()
}

#[pymethods]
impl LoopRun {
    fn __html__(&self, py: Python<'_>) -> PyResult<String> {
        let mut out = String::new();
        let ctx = ctx::current(py)?;
        render_loop_run(self, &mut out, &ctx, py, false, "fragment").map_err(|e| rewrite_traceback(py, e))?;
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
    let mut run = Run::new(py, &t.slot_names, t.outer_names.len(), t.origin.as_ref());
    run.caps = Some(captures);
    run.cur.reserve(t.hint.load(Ordering::Relaxed));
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
    let frag = Frag { chunks: run.chunks, origin: t.origin.as_ref().map(|o| o.clone_ref(py)) };
    Ok(frag.into_pyobject(py)?.into_any().unbind())
}

// ---------- fast component bodies ----------

pub(crate) struct BParam {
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
    origin: Option<Origin>,
}

#[pyfunction]
#[pyo3(name = "body", signature = (slot_names, params, attrs_slot, body, globals, file=None, name=None))]
pub fn make_body(
    slot_names: &Bound<'_, PyTuple>,
    params: &Bound<'_, PyTuple>,
    attrs_slot: Option<usize>,
    body: &Bound<'_, PyTuple>,
    globals: &Bound<'_, PyDict>,
    file: Option<Bound<'_, PyString>>,
    name: Option<Bound<'_, PyString>>,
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
    Ok(BodyTemplate {
        slot_names,
        params: ps,
        attrs_slot,
        body,
        globals: globals.clone().unbind(),
        origin: origin(file, name),
    })
}

pub(crate) fn missing_args_msg(names: &[&str]) -> String {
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
    pub(crate) fn render_into<'py>(
        &self,
        py: Python<'py>,
        ctx: &Py<PyAny>,
        kwargs: &Bound<'py, PyDict>,
        out: &mut String,
        foreign: bool,
        what: &str,
    ) -> PyResult<()> {
        let globals = self.globals.bind(py);
        let mut run = Run::new(py, &self.slot_names, 0, self.origin.as_ref()).syncing(out, ctx, foreign, what);
        run.globals = Some(globals);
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
