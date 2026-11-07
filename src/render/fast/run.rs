//! Interpreter of `Ex`/`St` trees.

use pyo3::basic::CompareOp;
use pyo3::exceptions::{PyNameError, PyTypeError, PyUnboundLocalError, PyValueError};
use pyo3::intern;
use pyo3::prelude::*;
use pyo3::types::{PyBool, PyDict, PyFloat, PyInt, PyList, PyString, PyTuple};

use super::desc::{BOp, COp, Ex, FPart, St, UOp};
use super::Chunk;
use crate::render::debug::{push_frame, Origin, Pos};
use crate::render::escape::escape_into;
use crate::render::value::{push_int, render_value, Safe};

pub(crate) const VC_MAX: usize = 6;

pub(crate) enum Flow {
    Next,
    Return,
}

pub(crate) fn flush_cur(cur: &mut String, chunks: &mut Vec<Chunk>) {
    if !cur.is_empty() {
        chunks.push(Chunk::Html(cur.clone()));
        cur.clear();
    }
}

/// Appends a value: scalars are written as HTML right away, everything else
/// (components, tags, lists, ...) is kept as an object rendered later.
pub(crate) fn emit_val(cur: &mut String, chunks: &mut Vec<Chunk>, v: &Bound<'_, PyAny>, pos: Pos) -> PyResult<()> {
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
    chunks.push(Chunk::Obj(v.clone().unbind(), pos));
    Ok(())
}

/// Executes a loop or a component body.
///
/// Eager mode collects the output into `chunks` (a `Frag`); sync mode
/// (`out` + `ctx` set) renders pending output after every top-scope
/// `yield`/`return`, like the Python generator it replaces.
pub(crate) struct Run<'a, 'py> {
    pub(crate) py: Python<'py>,
    pub(crate) slot_names: &'a [String],
    pub(crate) env: Vec<Option<Bound<'py, PyAny>>>,
    pub(crate) outer: Vec<Option<Bound<'py, PyAny>>>,
    pub(crate) caps: Option<&'a Bound<'py, PyTuple>>,
    pub(crate) globals: Option<&'a Bound<'py, PyDict>>,
    pub(crate) chunks: Vec<Chunk>,
    pub(crate) cur: String,
    pub(crate) scratch: String,
    /// sync mode: pending output is rendered into `out` after each top-scope `y`/`ret`
    pub(crate) out: Option<&'a mut String>,
    pub(crate) ctx: Option<&'a Py<PyAny>>,
    pub(crate) foreign: bool,
    pub(crate) what: &'a str,
    pub(crate) sync_on: bool,
    /// template file and component name, for error frames
    pub(crate) origin: Option<&'a Origin>,
}

pub(crate) fn py_bool<'py>(py: Python<'py>, b: bool) -> Bound<'py, PyAny> {
    PyBool::new(py, b).to_owned().into_any()
}

impl<'a, 'py> Run<'a, 'py> {
    /// An eager run with empty slots.
    pub(crate) fn new(py: Python<'py>, slot_names: &'a [String], nouter: usize, origin: Option<&'a Origin>) -> Self {
        Run {
            py,
            slot_names,
            env: vec![None; slot_names.len()],
            outer: vec![None; nouter],
            caps: None,
            globals: None,
            chunks: Vec::new(),
            cur: String::new(),
            scratch: String::new(),
            out: None,
            ctx: None,
            foreign: false,
            what: "",
            sync_on: false,
            origin,
        }
    }

    /// Switches to sync mode: output goes to `out`, rendered with `ctx`.
    pub(crate) fn syncing(mut self, out: &'a mut String, ctx: &'a Py<PyAny>, foreign: bool, what: &'a str) -> Self {
        self.out = Some(out);
        self.ctx = Some(ctx);
        self.foreign = foreign;
        self.what = what;
        self.sync_on = true;
        self
    }

    fn locate(&self, err: PyErr, pos: Pos) -> PyErr {
        push_frame(self.py, err, self.origin, pos, || self.locals())
    }

    /// Bound slots as a dict (local variables of the error frame).
    fn locals(&self) -> Option<Py<PyDict>> {
        let d = PyDict::new(self.py);
        for (name, v) in self.slot_names.iter().zip(&self.env) {
            if let Some(v) = v {
                d.set_item(name, v).ok()?;
            }
        }
        Some(d.unbind())
    }

    pub(crate) fn eval(&mut self, e: &'a Ex) -> PyResult<Bound<'py, PyAny>> {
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
    pub(crate) fn sync(&mut self) -> PyResult<()> {
        let py = self.py;
        let Run { out, ctx, foreign, what, chunks, cur, origin, .. } = self;
        let (Some(out), Some(ctx)) = (out.as_deref_mut(), *ctx) else {
            return Ok(());
        };
        for ch in chunks.drain(..) {
            match ch {
                Chunk::Html(h) => out.push_str(&h),
                Chunk::Obj(o, pos) => render_value(o.bind(py), out, ctx, py, *foreign, what)
                    .map_err(|e| push_frame(py, e, *origin, pos, || None))?,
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

    pub(crate) fn iterate(&mut self, it: &Bound<'py, PyAny>, slots: &'a [usize], body: &'a [St]) -> PyResult<Flow> {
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

    pub(crate) fn exec(&mut self, list: &'a [St]) -> PyResult<Flow> {
        for s in list {
            match s {
                St::Lit(t) => self.cur.push_str(t),
                St::Cell(pre, i, pos, post) => {
                    self.cur.push_str(pre);
                    match &self.env[*i] {
                        Some(v) => emit_val(&mut self.cur, &mut self.chunks, v, *pos)?,
                        None => return Err(self.locate(self.unbound(*i), *pos)),
                    }
                    self.cur.push_str(post);
                }
                St::ValSlot(i, pos) => match &self.env[*i] {
                    Some(v) => emit_val(&mut self.cur, &mut self.chunks, v, *pos)?,
                    None => return Err(self.locate(self.unbound(*i), *pos)),
                },
                St::Val(e, pos) => {
                    let v = self.eval(e).map_err(|err| self.locate(err, *pos))?;
                    emit_val(&mut self.cur, &mut self.chunks, &v, *pos)?;
                }
                St::Let(i, e, pos) => {
                    let v = self.eval(e).map_err(|err| self.locate(err, *pos))?;
                    self.env[*i] = Some(v);
                }
                St::For(slots, e, pos, body) => {
                    let it = self.eval(e).map_err(|err| self.locate(err, *pos))?;
                    if let Flow::Return = self.iterate(&it, slots, body)? {
                        return Ok(Flow::Return);
                    }
                }
                St::If(branches, els) => {
                    let mut done = false;
                    for (c, pos, body) in branches {
                        let cond = self.eval(c).and_then(|v| v.is_truthy()).map_err(|err| self.locate(err, *pos))?;
                        if cond {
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
