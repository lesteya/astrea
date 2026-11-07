//! Attribute values and attribute templates (`__rt.attrs` / `__rt.cattrs`).

use std::borrow::Cow;
use std::collections::{HashMap, HashSet};

use pyo3::exceptions::{PyTypeError, PyValueError};
use pyo3::prelude::*;
use pyo3::types::{PyBool, PyBytes, PyDict, PyFloat, PyInt, PyList, PyString, PyTuple};

use super::component::Component;
use super::ctx;
use super::escape::{decode_entities, escape_into};
use super::url::{check_url_scheme, template_url, URL_ATTRS};
use super::value::{has_html, is_iterable, is_numpy_bool, is_template, push_int, render_value, Safe, SelfClose, Tag};
use crate::config::is_js_attr;

pub(crate) fn is_attr_name_ok(name: &str) -> bool {
    !name.is_empty()
        && name
            .chars()
            .all(|c| !c.is_whitespace() && !c.is_control() && !matches!(c, '"' | '\'' | '>' | '/' | '='))
}

pub(crate) fn json_dumps(py: Python<'_>, v: &Bound<'_, PyAny>) -> PyResult<String> {
    let json = py.import("json")?;
    let kw = PyDict::new(py);
    kw.set_item("separators", PyTuple::new(py, [",", ":"])?)?;
    kw.set_item("ensure_ascii", false)?;
    json.getattr("dumps")?.call((v,), Some(&kw))?.extract::<String>()
}

// ---------- attribute values ----------

#[derive(Clone, Copy)]
pub(crate) enum Rule {
    Aria,
    Js,
    Url,
    Srcdoc,
    /// `hx-vals` / `hx-headers`: JSON, or a string that is not `js:`-evaluated
    HxValues,
    /// `hx-trigger`: event filters `[...]` are JavaScript
    HxTrigger,
    Plain,
}

pub(crate) fn rule_for(name: &str) -> Rule {
    if name.starts_with("aria-") {
        Rule::Aria
    } else if is_js_attr(name) {
        Rule::Js
    } else if URL_ATTRS.contains(&name) {
        Rule::Url
    } else {
        match name {
            "srcdoc" => Rule::Srcdoc,
            "hx-vals" | "hx-headers" => Rule::HxValues,
            "hx-trigger" => Rule::HxTrigger,
            _ => Rule::Plain,
        }
    }
}

/// Dynamic strings that htmx would evaluate as JavaScript.
fn check_htmx_str(name: &str, rule: Rule, s: &str) -> PyResult<()> {
    let evaluated = match rule {
        Rule::HxValues => {
            let t = s.trim_start().to_ascii_lowercase();
            t.starts_with("js:") || t.starts_with("javascript:")
        }
        Rule::HxTrigger => s.contains('['),
        _ => false,
    };
    if !evaluated {
        return Ok(());
    }
    let what = if let Rule::HxTrigger = rule {
        "event filters `[...]` are evaluated as JavaScript"
    } else {
        "a `js:` value is evaluated as JavaScript; pass a dict (JSON)"
    };
    Err(PyTypeError::new_err(format!(
        "attribute `{name}`: {what}; write the value statically or mark trusted code with raw()"
    )))
}

pub(crate) enum AttrOut<'a> {
    Str(Cow<'a, str>),
    Flag,
}

pub(crate) fn url_check<'a>(rule: Rule, name: &str, s: Cow<'a, str>) -> PyResult<Cow<'a, str>> {
    if let Rule::Url = rule {
        return match s {
            Cow::Borrowed(b) => check_url_scheme(b, name),
            Cow::Owned(o) => Ok(Cow::Owned(check_url_scheme(&o, name)?.into_owned())),
        };
    }
    Ok(s)
}

pub(crate) fn bool_attr<'a>(name: &str, rule: Rule, b: bool) -> PyResult<Option<AttrOut<'a>>> {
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

pub(crate) fn not_allowed(name: &str, v: &Bound<'_, PyAny>) -> PyErr {
    match v.get_type().name() {
        Ok(t) => PyTypeError::new_err(format!("attribute `{name}`: value of type {t} is not allowed")),
        Err(e) => e,
    }
}

pub(crate) fn attr_value<'a>(name: &str, rule: Rule, v: &'a Bound<'_, PyAny>) -> PyResult<Option<AttrOut<'a>>> {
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
                render_value(v, &mut out, &ctx::current(py)?, py, false, "attribute")?;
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
        Rule::HxValues | Rule::HxTrigger => {
            // raw() marks a string as trusted code
            if let Ok(s) = v.downcast::<Safe>() {
                return Ok(Some(AttrOut::Str(Cow::Borrowed(&s.get().html))));
            }
        }
        _ => {}
    }
    if let Ok(s) = v.downcast::<PyString>() {
        let s = s.to_str()?;
        check_htmx_str(name, rule, s)?;
        return Ok(Some(AttrOut::Str(url_check(rule, name, Cow::Borrowed(s))?)));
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
    if is_template(v) {
        if let Rule::Url = rule {
            // t-string: every interpolation is encoded by its position in the URL
            let s = template_url(v)?;
            return Ok(Some(AttrOut::Str(url_check(rule, name, Cow::Owned(s))?)));
        }
        return Err(PyTypeError::new_err(format!(
            "attribute `{name}`: t-strings are supported only in URL attributes (href, src, hx-get, ...)"
        )));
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
    let s = v.str()?.to_cow()?.into_owned();
    check_htmx_str(name, rule, &s)?;
    Ok(Some(AttrOut::Str(url_check(rule, name, Cow::Owned(s))?)))
}

pub(crate) fn push_attr_out(out: &mut String, name: &str, val: AttrOut<'_>) {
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
pub(crate) enum Special {
    None,
    Class,
    Style,
}

pub(crate) fn special_for(name: &str) -> Special {
    match name {
        "class" => Special::Class,
        "style" => Special::Style,
        _ => Special::None,
    }
}

pub(crate) enum Item {
    Static { name: String, raw: String, text: String, sp: Special },
    Flag { name: String, sp: Special },
    Dyn { name: String, rule: Rule, sp: Special },
    Cls(String),
    Sty(String),
    Map,
}

pub(crate) enum Seg {
    Lit(String),
    Slot { name: String, rule: Rule },
}

pub(crate) enum AttrVal {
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

pub(crate) enum MSeg {
    Lit(String),
    Dyn(usize),
}

pub(crate) enum MOp {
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
pub(crate) struct Merged {
    segs: Vec<MSeg>,
    ops: Vec<MOp>,
    n_attrs: usize,
}

pub(crate) fn build_merged(name: &str, items: &[Item]) -> Merged {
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

pub(crate) fn add_class_str(acc: &mut String, val: &str) {
    for tok in val.split_whitespace() {
        if !acc.split(' ').any(|t| t == tok) {
            if !acc.is_empty() {
                acc.push(' ');
            }
            acc.push_str(tok);
        }
    }
}

pub(crate) fn add_style_str(acc: &mut String, decl: &str) {
    let d = decl.trim();
    if d.is_empty() {
        return;
    }
    if !acc.is_empty() {
        acc.push_str("; ");
    }
    acc.push_str(d.trim_end_matches(';').trim());
}

pub(crate) fn skip_value(v: &Bound<'_, PyAny>) -> bool {
    v.is_none() || matches!(v.downcast_exact::<PyBool>(), Ok(b) if !b.is_true())
}

pub(crate) fn push_merged(out: &mut String, name: &str, acc: &str) {
    if !acc.is_empty() {
        out.push(' ');
        out.push_str(name);
        out.push_str("=\"");
        escape_into(out, acc);
        out.push('"');
    }
}

pub(crate) fn emit_merged_at(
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

pub(crate) fn append_class(class_acc: &mut Option<String>, seen: &mut HashSet<String>, val: &str) {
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

pub(crate) fn append_style(style_acc: &mut Option<String>, decl: &str) {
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

pub(crate) struct Acc {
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

pub(crate) fn mapping_entries<'py>(v: &Bound<'py, PyAny>) -> PyResult<Vec<(String, Bound<'py, PyAny>)>> {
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

pub(crate) fn build_items(items: &Bound<'_, PyTuple>, component: bool) -> PyResult<Vec<Item>> {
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

pub(crate) fn make_template(name: String, items: &Bound<'_, PyTuple>, close: bool, component: bool) -> PyResult<AttrTemplate> {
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

    pub(crate) fn build_kwargs<'py>(&self, py: Python<'py>, vals: &Bound<'py, PyTuple>) -> PyResult<Bound<'py, PyDict>> {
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
