//! Descriptions of Rust-evaluated loops/bodies: the `Ex`/`St` trees and
//! their parsing from the tuples emitted by the compiler.
//!
//! Statements that evaluate an expression may end with its source position
//! `line, col, end_col` (`("val", e, 12, 5, 9)`); errors raised while
//! evaluating it get a traceback frame at that position.

use pyo3::exceptions::PyValueError;
use pyo3::prelude::*;
use pyo3::types::{PyString, PyTuple};

use crate::render::debug::Pos;

#[derive(Clone, Copy)]
pub(crate) enum UOp {
    Neg,
    Pos,
    Not,
}

#[derive(Clone, Copy)]
pub(crate) enum BOp {
    Add,
    Sub,
    Mul,
    Div,
    FloorDiv,
    Rem,
    Pow,
}

#[derive(Clone, Copy)]
pub(crate) enum COp {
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

pub(crate) enum FPart {
    Lit(String),
    Field { e: Ex, conv: u8, spec: Option<Py<PyString>> },
}

pub(crate) enum Ex {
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

pub(crate) enum St {
    Lit(String),
    ValSlot(usize, Pos),
    /// literal, slot value, literal
    Cell(String, usize, Pos, String),
    Val(Ex, Pos),
    Let(usize, Ex, Pos),
    For(Vec<usize>, Ex, Pos, Vec<St>),
    If(Vec<(Ex, Pos, Vec<St>)>, Option<Vec<St>>),
    Blk(Vec<St>),
    Ret(Vec<St>),
    /// one `yield`: output statements; a sync point in sync mode
    Y(Vec<St>),
}

pub(crate) fn bad<T>(msg: impl Into<String>) -> PyResult<T> {
    Err(PyValueError::new_err(format!("loop description: {}", msg.into())))
}

pub(crate) struct DescCx {
    pub(crate) nslots: usize,
    pub(crate) nouter: usize,
    /// splice `("y", ...)` groups into their parent list (eager execution)
    pub(crate) inline_y: bool,
}

pub(crate) fn d_tuple<'py>(v: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyTuple>> {
    match v.downcast::<PyTuple>() {
        Ok(t) => Ok(t.clone()),
        Err(_) => bad("expected a tuple"),
    }
}

pub(crate) fn d_str(v: &Bound<'_, PyAny>) -> PyResult<String> {
    match v.downcast::<PyString>() {
        Ok(s) => Ok(s.to_str()?.to_string()),
        Err(_) => bad("expected a str"),
    }
}

pub(crate) fn d_pystr<'py>(v: &Bound<'py, PyAny>) -> PyResult<Py<PyString>> {
    match v.downcast::<PyString>() {
        Ok(s) => Ok(s.clone().unbind()),
        Err(_) => bad("expected a str"),
    }
}

pub(crate) fn d_idx(v: &Bound<'_, PyAny>, limit: usize) -> PyResult<usize> {
    let n: usize = match v.extract() {
        Ok(n) => n,
        Err(_) => return bad("expected a non-negative int"),
    };
    if n >= limit {
        return bad("index out of range");
    }
    Ok(n)
}

pub(crate) fn d_len(t: &Bound<'_, PyTuple>, n: usize) -> PyResult<()> {
    if t.len() != n {
        return bad(format!("expected a tuple of {n} items"));
    }
    Ok(())
}

pub(crate) fn d_exs(v: &Bound<'_, PyAny>, cx: &DescCx) -> PyResult<Vec<Ex>> {
    d_tuple(v)?.iter().map(|e| d_ex(&e, cx)).collect()
}

pub(crate) fn d_ex(v: &Bound<'_, PyAny>, cx: &DescCx) -> PyResult<Ex> {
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

pub(crate) fn d_sts(v: &Bound<'_, PyAny>, cx: &DescCx) -> PyResult<Vec<St>> {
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
            (St::Lit(b), Some(St::Cell(_, _, _, post))) => post.push_str(&b),
            (St::ValSlot(i, pos), Some(St::Lit(_))) => {
                if let Some(St::Lit(a)) = out.pop() {
                    out.push(St::Cell(a, i, pos, String::new()));
                }
            }
            (st, _) => out.push(st),
        }
    }
    Ok(out)
}

/// A tuple of `n` items, optionally followed by a source position (3 items).
fn d_len_pos(t: &Bound<'_, PyTuple>, n: usize) -> PyResult<Pos> {
    if t.len() == n {
        return Ok(Pos::default());
    }
    if t.len() != n + 3 {
        return bad(format!("expected a tuple of {n} items (+ position)"));
    }
    let get = |i: usize| -> PyResult<u32> {
        t.get_item(i)?.extract().or_else(|_| bad("expected a source position"))
    };
    Ok(Pos { line: get(n)?, col: get(n + 1)?, end: get(n + 2)? })
}

pub(crate) fn d_st(v: &Bound<'_, PyAny>, cx: &DescCx) -> PyResult<St> {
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
            let pos = d_len_pos(&t, 2)?;
            match d_ex(&t.get_item(1)?, cx)? {
                Ex::Slot(i) => St::ValSlot(i, pos),
                e => St::Val(e, pos),
            }
        }
        "let" => {
            let pos = d_len_pos(&t, 3)?;
            St::Let(d_idx(&t.get_item(1)?, cx.nslots)?, d_ex(&t.get_item(2)?, cx)?, pos)
        }
        "for" => {
            let pos = d_len_pos(&t, 4)?;
            let slots = d_slots(&t.get_item(1)?, cx)?;
            St::For(slots, d_ex(&t.get_item(2)?, cx)?, pos, d_sts(&t.get_item(3)?, cx)?)
        }
        "if" => {
            d_len(&t, 3)?;
            let mut branches = Vec::new();
            for b in d_tuple(&t.get_item(1)?)?.iter() {
                let bt = d_tuple(&b)?;
                let pos = d_len_pos(&bt, 2)?;
                branches.push((d_ex(&bt.get_item(0)?, cx)?, pos, d_sts(&bt.get_item(1)?, cx)?));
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

pub(crate) fn d_slots(v: &Bound<'_, PyAny>, cx: &DescCx) -> PyResult<Vec<usize>> {
    let slots: Vec<usize> = d_tuple(v)?
        .iter()
        .map(|s| d_idx(&s, cx.nslots))
        .collect::<PyResult<_>>()?;
    if slots.is_empty() {
        return bad("loop without targets");
    }
    Ok(slots)
}
