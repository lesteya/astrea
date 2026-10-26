import pytest

import astrea
from astrea import CompileError, UnsafeURLError, raw, render_str


def render(factory, **kw):
    return render_str(factory(**kw))


# ---------- basic output ----------

def test_simple(comp):
    c = comp('return <div class="x">Hello</div>')
    assert render(c) == '<div class="x">Hello</div>'


def test_escaping(comp):
    c = comp('''---
v: str
---
return <p>#(v)</p>''')
    assert render_str(c(v='<a&"b\'>')) == "<p>&lt;a&amp;&quot;b&#x27;&gt;</p>"


def test_static_not_escaped(comp):
    c = comp('return <p>a & b < c</p>')
    assert render(c) == "<p>a & b < c</p>"


def test_yield_multiple(comp):
    c = comp('''---
items: list
---
for i in items:
  yield <li>#(i)</li>
''')
    assert render(c, items=[1, 2, 3]) == "<li>1</li><li>2</li><li>3</li>"


def test_empty_return_none(comp):
    c = comp('''---
flag: bool
---
if flag:
  return <p>yes</p>
''')
    assert render(c, flag=False) == ""
    assert render(c, flag=True) == "<p>yes</p>"


def test_no_return_is_error(comp):
    with pytest.raises(CompileError):
        comp("x = 1\nprint(x)")


def test_none_and_false_render_nothing(comp):
    c = comp('return <p>a#(None)b#(False)c</p>')
    assert render(c) == "<p>abc</p>"


def test_true_is_typeerror(comp):
    c = comp('return <p>#(True)</p>')
    with pytest.raises(TypeError):
        render(c)


def test_dict_is_typeerror(comp):
    c = comp('return <p>#({"a": 1})</p>')
    with pytest.raises(TypeError):
        render(c)


def test_iterable_renders(comp):
    c = comp('return <ul>#([<li>1</li>, <li>2</li>])</ul>')
    assert render(c) == "<ul><li>1</li><li>2</li></ul>"


def test_raw(comp):
    c = comp('''---
from astrea import raw
---
return <div>#(raw("<b>x</b>"))</div>''')
    assert render(c) == "<div><b>x</b></div>"


def test_html_protocol(comp):
    class T:
        def __html__(self):
            return "<i>hi</i>"
    c = comp('''---
obj: object
---
return <div>#(obj)</div>''')
    assert render_str(c(obj=T())) == "<div><i>hi</i></div>"


def test_numbers_str(comp):
    c = comp('return <p>#(42) #(3.14)</p>')
    assert render(c) == "<p>42 3.14</p>"


# ---------- attributes ----------

def test_attr_flag(comp):
    c = comp('return <input type="text" disabled>')
    assert render(c) == '<input type="text" disabled>'


def test_attr_dyn(comp):
    c = comp('''---
dis: bool = False
val: object = None
---
return <button disabled=#(dis) value=#(val) hidden=#(False)>x</button>
''')
    assert render(c, dis=True, val=0) == '<button disabled value="0">x</button>'
    assert render(c, dis=False, val=None) == '<button>x</button>'


def test_attr_json(comp):
    c = comp('return <div hx-vals=#({"id": 7})></div>')
    assert render(c) == '<div hx-vals="{&quot;id&quot;:7}"></div>'


def test_attr_shorthand(comp):
    c = comp('''---
cart: str
---
return <div #(cart)></div>
''')
    assert render(c, cart="v") == '<div cart="v"></div>'


def test_attr_unpack(comp):
    c = comp('return <div #(**{"data-x": 1, "id": "a"})></div>')
    assert render(c) == '<div data-x="1" id="a"></div>'


def test_attr_unpack_last_wins(comp):
    c = comp('return <div id="a" #(**{"id": "b"})></div>')
    assert render(c) == '<div id="b"></div>'


def test_attr_bare_value_error(comp):
    with pytest.raises(CompileError):
        comp('return <div class=foo></div>')


def test_attr_dup_error(comp):
    with pytest.raises(CompileError):
        comp('return <div id="a" id="b"></div>')


def test_class_merge(comp):
    c = comp('''---
a: bool = True
b: bool = True
---
return <div class="base" class:x=#(a) class:y=#(b) class:z=#(False)></div>
''')
    assert render(c) == '<div class="base x y"></div>'


def test_class_dedup(comp):
    c = comp('return <div class="a b" class:b=#(True) class:c=#(True)></div>')
    assert render(c) == '<div class="a b c"></div>'


def test_style_merge(comp):
    c = comp('''---
pct: int = 40
---
return <div style="color: red" style:--progress=#(f"{pct}%") style:x=#(None)></div>
''')
    assert render(c) == '<div style="color: red; --progress: 40%"></div>'


def test_class_dyn_str_only(comp):
    c = comp('return <div class=#(5)></div>')
    with pytest.raises(TypeError):
        render(c)


def test_aria_bool(comp):
    c = comp('return <button aria-expanded=#(True) aria-hidden=#(False)>x</button>')
    assert render(c) == '<button aria-expanded="true" aria-hidden="false">x</button>'


# ---------- #!python: ----------

def test_pyblock_if(comp):
    c = comp('''---
stock: int
---
return <div>
  #!python:
    if stock > 5:
      return <span class="g">Много</span>
    elif stock > 0:
      return <span class="y">Мало</span>
    else:
      return <span class="r">Нет</span>
</div>
''')
    assert render(c, stock=10) == '<div>\n<span class="g">Много</span></div>'
    assert render(c, stock=1) == '<div>\n<span class="y">Мало</span></div>'
    assert render(c, stock=0) == '<div>\n<span class="r">Нет</span></div>'


def test_pyblock_for(comp):
    c = comp('''---
items: list
---
return <ul>
  #!python:
    for i in items:
      yield <li>#(i)</li>
</ul>
''')
    assert render(c, items=[1, 2]) == '<ul>\n<li>1</li><li>2</li></ul>'


def test_pyblock_nested(comp):
    c = comp('''---
groups: list
---
return <ul>
  #!python:
    for g in groups:
      yield <li>
        #!python:
          for s in g:
            yield <b>#(s)</b>
      </li>
</ul>
''')
    out = render(c, groups=[[1, 2], [3]])
    assert "<b>1</b><b>2</b>" in out and "<b>3</b>" in out


def test_pyblock_no_return_error(comp):
    with pytest.raises(CompileError):
        comp('''return <div>
  #!python:
    x = 1
</div>
''')


def test_pyblock_scope(comp):
    # loop var must not leak outside the block
    c = comp('''---
items: list
---
return <div>
  #!python:
    for i in items:
      yield <i>#(i)</i>
  #(i)
</div>
''')
    with pytest.raises(NameError):
        render(c, items=[1])


def test_pyblock_returns_str(comp):
    c = comp('''return <button>
  #!python:
    return "Купить"
</button>
''')
    assert render(c) == "<button>\nКупить</button>"


# ---------- raw / comments / whitespace ----------

def test_raw_block(comp):
    c = comp('''return <pre>
  #!raw:
    a < b #(not expr)
    c & d
</pre>
''')
    assert render(c) == "<pre>\na < b #(not expr)\nc & d\n</pre>"


def test_comment(comp):
    c = comp('''return <div>
  <p>a</p>
  #! это комментарий
  <p>b</p>
</div>
''')
    out = render(c)
    assert "комментарий" not in out
    assert "<p>a</p>" in out and "<p>b</p>" in out


def test_html_comment(comp):
    c = comp("return <div><!-- hi #(x) --><p>a</p></div>")
    assert render(c) == "<div><!-- hi #(x) --><p>a</p></div>"


# ---------- script / style ----------

def test_script_raw(comp):
    c = comp('''---
nonce: str = ""
---
return <script nonce=#(nonce)>
  #!raw:
    let x = #("not interpolated") && a < b;
</script>
''')
    out = render(c, nonce="n")
    assert 'let x = #("not interpolated") && a < b;' in out
    assert 'nonce="n"' in out


def test_script_expr_error(comp):
    with pytest.raises(CompileError):
        comp('return <script>#(x)</script>')


def test_script_tag_error(comp):
    with pytest.raises(CompileError):
        comp('return <script>if (a <b) {}</script>')


# ---------- fragments / doctype / void ----------

def test_fragment(comp):
    c = comp('return <><a>1</a><b>2</b></>')
    assert render(c) == "<a>1</a><b>2</b>"


def test_doctype(comp):
    c = comp('return <>\n  <!DOCTYPE html>\n  <html></html>\n</>')
    assert render(c).startswith("\n  <!DOCTYPE html>")


def test_void(comp):
    c = comp('return <div><br><img src="/x.png"><input type="text"></div>')
    assert render(c) == '<div><br><img src="/x.png"><input type="text"></div>'


def test_selfclose_html(comp):
    c = comp('return <div><span /></div>')
    assert render(c) == "<div><span></span></div>"


def test_selfclose_svg(comp):
    c = comp('return <svg><path d="M0 0" /></svg>')
    assert render(c) == '<svg><path d="M0 0"/></svg>'


# ---------- components ----------

def test_component(comp):
    inner = comp('''---
title: str
children: object = None
---
return <h1>#(title)</h1>''', name="Header")
    # imported name resolution happens in module globals; simulate via exec
    code, meta = astrea._core.compile_source('''---
from x import Header
---
return <div><Header title="Hi"/></div>''', "Outer.astrea")
    import sys, types
    m = types.ModuleType("x"); m.Header = inner; sys.modules["x"] = m
    g = {"__rt": astrea._core}
    exec(compile(code, "x", "exec"), g)
    out = render_str(g["__astrea_render__"](None))
    assert out == "<div><h1>Hi</h1></div>"


def test_component_children(comp):
    btn = comp('''---
children: object
**attrs
---
return <button class="btn" #(**attrs)>#(children)</button>''', name="Button")
    code, meta = astrea._core.compile_source('''---
from x import Button
---
return <Button variant="danger" class="mt-4" hx-confirm="Sure?">Del</Button>''', "Page.astrea")
    import sys, types
    m = types.ModuleType("x"); m.Button = btn; sys.modules["x"] = m
    g = {"__rt": astrea._core}
    exec(compile(code, "x", "exec"), g)
    out = render_str(g["__astrea_render__"](None))
    assert out == '<button class="btn mt-4" variant="danger" hx-confirm="Sure?">Del</button>'


def test_component_slot_arg(comp):
    modal = comp('''---
title: str
actions: object = None
---
return <div><h2>#(title)</h2>#(actions)</div>''', name="Modal")
    code, _ = astrea._core.compile_source('''---
from x import Modal
---
return <Modal title="T" actions=#(<button>✕</button>)></Modal>''', "P.astrea")
    import sys, types
    m = types.ModuleType("x"); m.Modal = modal; sys.modules["x"] = m
    g = {"__rt": astrea._core}
    exec(compile(code, "x", "exec"), g)
    out = render_str(g["__astrea_render__"](None))
    assert out == "<div><h2>T</h2><button>✕</button></div>"


def test_factory_arg_validation(comp):
    c = comp('''---
a: int
b: int = 1
---
return <p>x</p>''')
    with pytest.raises(TypeError):
        c()  # missing required
    with pytest.raises(TypeError):
        c(a=1, unknown=2)  # unknown arg, no **attrs


def test_factory_attrs_rename(comp):
    c = comp('''---
**attrs
---
return <div #(**attrs)></div>''')
    out = render_str(c(**{"class_": "x", "hx_post": "/y"}))
    assert out == '<div class="x" hx-post="/y"></div>'


# ---------- ctx ----------

def test_ctx(comp):
    c = comp('return <div>#(ctx.token)</div>')
    class C:
        token = "abc"
    factory = c
    comp_obj = factory()
    assert render_str(comp_obj, ctx=C()) == "<div>abc</div>"


# ---------- security ----------

def test_url_blocked(comp):
    c = comp('''---
u: str
---
return <a href=#(u)>x</a>''')
    out = render_str(c(u="javascript:alert(1)"))
    assert "about:invalid#astrea-blocked" in out


def test_url_tab_evasion(comp):
    c = comp('''---
u: str
---
return <a href=#(u)>x</a>''')
    out = render_str(c(u="java\tscript:alert(1)"))
    assert "about:invalid#astrea-blocked" in out


def test_url_allowed(comp):
    c = comp('''---
u: str
---
return <a href=#(u)>x</a>''')
    for u in ["/path", "https://ok", "mailto:a@b", "tel:+1"]:
        assert f'href="{u}"' in render_str(c(u=u))


def test_url_data_img(comp):
    c = comp('''---
u: str
---
return <img src=#(u)>''')
    out = render_str(c(u="data:image/png;base64,AAA"))
    assert "data:image/png" in out
    out = render_str(c(u="data:image/svg+xml;base64,AAA"))
    assert "about:invalid" in out


def test_js_attr(comp):
    c = comp('return <div x-data=#({"open": False, "n": 2})></div>')
    assert render(c) == '<div x-data="{&quot;open&quot;:false,&quot;n&quot;:2}"></div>'


def test_js_attr_str_error(comp):
    with pytest.raises(CompileError):
        comp('return <div onclick=#("alert(1)")></div>')


def test_js_attr_dyn_str_error(comp):
    c = comp('''---
s: str
---
return <div onclick=#(s)></div>''')
    with pytest.raises(TypeError):
        render(c, s="x()")


def test_render_multiple(comp):
    c1 = comp('return <a>1</a>')
    c2 = comp('return <b>2</b>')
    assert render_str(c1(), c2()) == "<a>1</a><b>2</b>"


def test_render_bytes(comp):
    c = comp('return <p>х</p>')
    assert astrea.render_bytes(c()) == "<p>х</p>".encode()


def test_error_is_atomic(comp):
    c = comp('return <p>#(1/0)</p>')
    with pytest.raises(ZeroDivisionError):
        render(c)


# ---------- importer (real files) ----------

def test_import_end_to_end(views):
    (views / "BuyButton.astrea").write_text('''---
product: str
cart: str
---

in_cart = False

return <button id=#(f"buy-{product}")
               class="btn"
               hx-post=#(f"/cart/add/{product}")>
  #!python:
    if in_cart:
      return "В корзине"
    return "Купить"
</button>
''', encoding="utf-8")
    (views / "Page.astrea").write_text('''---
from views import BuyButton

product: str
cart: str
---

return <div class="page"><BuyButton #(product) #(cart) /></div>
''', encoding="utf-8")
    from views import Page
    out = render_str(Page(product="p1", cart="c1"))
    assert out == ('<div class="page"><button id="buy-p1" class="btn" '
                   'hx-post="/cart/add/p1">\nКупить</button></div>')


def test_import_module_attr(views):
    (views / "Chip.astrea").write_text('return <span class="chip">#(label)</span>\n', encoding="utf-8")
    # no signature section needed? label is unbound — use ctx-free param instead
    (views / "Chip.astrea").write_text('''---
label: str
---
return <span class="chip">#(label)</span>
''', encoding="utf-8")
    import views
    from views import Chip
    assert render_str(Chip(label="L")) == '<span class="chip">L</span>'


def test_unknown_component_error(views):
    (views / "Bad.astrea").write_text('return <NoSuch/>\n', encoding="utf-8")
    with pytest.raises(CompileError):
        import views.Bad  # noqa


def test_defaults_not_shared(comp):
    c = comp('''---
items: list = []
---
items.append(1)
return <p>#(len(items))</p>''')
    render(c)
    assert render(c) == "<p>1</p>"  # default re-evaluated per call


# ---------- render paths: laziness, foreign context, value types ----------

import sys as _sys
import types as _types


def _module(name, **attrs):
    m = _types.ModuleType(name)
    m.__dict__.update(attrs)
    _sys.modules[name] = m


class _Ctx:
    x = "X"


def test_genexpr_components_in_dynamic_tag_get_ctx(comp):
    _module("m_ctx1", Inner=comp('return <span>#(ctx.x)</span>', name="Inner"))
    c = comp('''---
from m_ctx1 import Inner
cls: str = "a"
---
return <div class=#(cls)>#(Inner() for _ in range(2))</div>''')
    assert render_str(c(), ctx=_Ctx()) == '<div class="a"><span>X</span><span>X</span></div>'


def test_tag_bound_to_name_renders_lazily_with_ctx(comp):
    _module("m_ctx2", Inner=comp('return <span>#(ctx.x)</span>', name="Inner"))
    c = comp('''---
from m_ctx2 import Inner
---
x = <div>#(Inner() for _ in range(2))</div>
return x''')
    assert render_str(c(), ctx=_Ctx()) == '<div><span>X</span><span>X</span></div>'


def test_svg_dynamic_attr_genexpr_selfclose(comp):
    c = comp('''---
vb: str = "0 0 1 1"
---
return <svg viewBox=#(vb)>#(<circle r="1"/> for _ in range(2))</svg>''')
    assert render(c) == '<svg viewBox="0 0 1 1"><circle r="1"/><circle r="1"/></svg>'


def test_selfclose_dynamic_attr_svg_vs_html(comp):
    c = comp('''---
d: str = "M0"
---
return <><svg><path d=#(d)/></svg><div><span id=#(d)/></div></>''')
    assert render(c) == '<svg><path d="M0"/></svg><div><span id="M0"></span></div>'


def test_selfclose_component_inside_svg(comp):
    icon = comp('return <path d="M0"/>', name="Icon")
    _module("m_icon", Icon=icon)
    c = comp('''---
from m_icon import Icon
---
return <svg><Icon/></svg>''')
    assert render(c) == '<svg><path d="M0"/></svg>'
    assert render(icon) == '<path d="M0"></path>'


def test_tags_passed_to_python_code_are_tags(comp):
    for kw in ("return", "yield"):
        c = comp(f'''---
from astrea import Tag
---
def kind(x):
    return "tag" if isinstance(x, Tag) else type(x).__name__
{kw} kind(<b>x</b>)''')
        assert render(c) == "tag"


def test_scalar_values_in_text(comp):
    c = comp('return <p>#(0)|#(-7)|#(10**30)|#(2.5)|#(1e16)|#(False)|#(None)</p>')
    assert render(c) == f"<p>0|-7|{10**30}|2.5|1e+16||</p>"


def test_int_subclasses_use_str(comp):
    import enum

    class Color(enum.IntEnum):
        RED = 1

    class Weird(int):
        def __str__(self):
            return "<w>"

    c = comp('''---
a: object
b: object
---
return <p>#(a)#(b)</p>''')
    assert render_str(c(a=Color.RED, b=Weird(3))) == "<p>1&lt;w&gt;</p>"


def test_str_subclass_with_html_is_trusted(comp):
    class Markup(str):
        def __html__(self):
            return str(self)

    c = comp('''---
m: object
---
return <p>#(m)</p>''')
    assert render_str(c(m=Markup("<b>x</b>"))) == "<p><b>x</b></p>"


def test_url_attr_non_str_value_is_checked(comp):
    class U:
        def __str__(self):
            return "javascript:alert(1)"

    c = comp('''---
u: object
---
return <a href=#(u)>x</a>''')
    assert render_str(c(u=U())) == '<a href="about:invalid#astrea-blocked">x</a>'


def test_url_normalized_output(comp):
    c = comp('''---
u: str
---
return <a href=#(u)>x</a>''')
    assert render_str(c(u=" /p\tq ")) == '<a href="/pq">x</a>'


def test_attr_scalar_values(comp):
    c = comp('''---
n: object = 5
f: object = 1.5
---
return <div data-n=#(n) data-f=#(f) hidden=#(True) aria-busy=#(False)></div>''')
    assert render(c) == '<div data-n="5" data-f="1.5" hidden aria-busy="false"></div>'


def test_mapping_rules_by_key(comp):
    c = comp('return <a #(**{"href": "javascript:x", "aria-hidden": True, "class": "k"}) class="b">x</a>')
    assert render(c) == '<a href="about:invalid#astrea-blocked" aria-hidden="true" class="k b">x</a>'


def test_static_attrs_verbatim_next_to_dynamic(comp):
    c = comp('''---
v: str = "1"
---
return <div title='say "hi"' data-a="x &amp; y" id=#(v)></div>''')
    assert render(c) == '<div title=\'say "hi"\' data-a="x &amp; y" id="1"></div>'


def test_style_merge_escapes_static_part(comp):
    c = comp('''return <div style='font-family: "A"' style:color=#("red")></div>''')
    assert render(c) == '<div style="font-family: &quot;A&quot;; color: red"></div>'


def test_component_static_attr_entities(comp):
    got = {}

    def Link(**kw):
        got.update(kw)
        return None

    _module("m_link", Link=Link)
    c = comp('''---
from m_link import Link
---
return <div><Link href="/a?x=1&y=2" title="Tom &amp; Jerry" n="&#35;1" open/></div>''')
    assert render(c) == "<div></div>"
    assert got == {"href": "/a?x=1&y=2", "title": "Tom & Jerry", "n": "#1", "open": True}


def test_control_chars_in_template_text(comp):
    c = comp('return <p title="a\u00adb">x\x1by\u00adz\u2028w\\q "q"</p>')
    assert render(c) == '<p title="a\u00adb">x\x1by\u00adz\u2028w\\q "q"</p>'


def test_codegen_static_markup_is_one_constant():
    code, _ = astrea._core.compile_source(
        'return <div class="a"><p>x</p>\n  <br><!-- c --></div>\n', "S.astrea")
    head, body = code.split("def __astrea_render__", 1)
    assert "__rt.safe(" not in body
    assert head.count("__rt.safe(") == 1


# ---------- function mode / native factory ----------

import inspect as _inspect


def _exec(src, name="F"):
    code, meta = astrea._core.compile_source(src, f"{name}.astrea")
    g = {"__rt": astrea._core}
    exec(compile(code, f"{name}.astrea", "exec"), g)
    return code, g["__astrea_render__"]


def test_function_mode_body_and_block():
    code, fn = _exec('''---
n: int
---
return <p>
  #!python:
    if n:
      return "a"
    return "b"
</p>
''')
    assert not _inspect.isgeneratorfunction(fn)
    assert "*__astrea_blk" not in code
    assert render_str(fn(None, n=1)) == "<p>\na</p>"
    assert render_str(fn(None, n=0)) == "<p>\nb</p>"


def test_generator_mode_kept_when_yield_present():
    code, fn = _exec('''---
items: list
---
for i in items:
  yield <li>#(i)</li>
if not items:
  return <p>empty</p>
''')
    assert _inspect.isgeneratorfunction(fn)
    assert render_str(fn(None, items=[1, 2])) == "<li>1</li><li>2</li>"
    assert render_str(fn(None, items=[])) == "<p>empty</p>"


def test_pyblock_yield_and_return_mixed(comp):
    c = comp('''---
items: list
---
return <p>
  #!python:
    for i in items:
      yield <i>#(i)</i>
    return <b>end</b>
</p>''')
    assert render(c, items=[1, 2]) == "<p>\n<i>1</i><i>2</i><b>end</b></p>"


def test_function_mode_bare_return_renders_nothing(comp):
    c = comp('''---
flag: bool
---
if flag:
  return <p>yes</p>
return
''')
    assert render(c, flag=False) == ""
    assert render(c, flag=True) == "<p>yes</p>"


def test_factory_is_native_and_keeps_metadata(comp):
    c = comp('''---
"""Кнопка."""
a: int = 1
---
return <p>#(a)</p>''', name="Btn")
    assert isinstance(c, astrea._core.ComponentFactory)
    assert c.__name__ == "Btn"
    assert c.__doc__ == "Кнопка."
    assert repr(c) == "<component Btn>"
    c.__module__ = "views.Btn"
    assert c.__module__ == "views.Btn"
    with pytest.raises(TypeError, match="Btn: unexpected arguments: b, c-d"):
        c(c_d=1, b=2)
    with pytest.raises(TypeError):
        c(1)


def test_factory_missing_required_message(comp):
    c = comp('''---
a: int
b: int
---
return <p>#(a)#(b)</p>''', name="Two")
    with pytest.raises(TypeError, match="Two: missing required arguments: a, b"):
        c()


def test_factory_kwargs_order_params_then_attrs(comp):
    c = comp('''---
x: str = "1"
**attrs
---
return <div #(**attrs) data-x=#(x)></div>''')
    assert render_str(c(hx_get="/g", x="2", class_="k")) == '<div hx-get="/g" class="k" data-x="2"></div>'


# ---------- fast loops (Rust-evaluated `for`) ----------

from astrea.loader import ComponentFactory as _CF


def _compile(src, fast, name="L"):
    code, meta = astrea._core.compile_source(src, f"{name}.astrea", fast_loops=fast)
    g = {"__rt": astrea._core}
    exec(compile(code, f"{name}.astrea", "exec"), g)
    return code, _CF(g["__astrea_render__"], meta)


def _same(src, ctx=None, **kw):
    """Fast-loop output must equal the plain-Python output."""
    code, fast = _compile(src, True)
    _, slow = _compile(src, False)
    assert "__rt.each(" in code, code
    out = render_str(fast(**kw), ctx=ctx)
    assert out == render_str(slow(**kw), ctx=ctx)
    return code, out


class _Item:
    def __init__(self, **kw):
        self.__dict__.update(kw)


def test_fastloop_table_nested_blocks():
    src = '''---
rows: list
---
return <table>
  #!python:
    for row in rows:
      yield <tr>
        #!python:
          for c in row:
            yield <td>#(c)</td>
      </tr>
</table>'''
    code, out = _same(src, rows=[["a", "<b>"], [1, 2.5], [None, False]])
    assert "<td>&lt;b&gt;</td>" in out and "<td>2.5</td>" in out
    assert code.count("def __astrea_blk") == 1


def test_fastloop_expressions():
    src = '''---
items: list
sel: int = 1
fmt: object = None
---
for i, it in items:
  yield <li class:on=#(it.id == sel) data-n=#(i * 2 + 1) style:width=#(f"{it.price}px") title=#(f"{it.name!r:>8}|{it.price:,.2f}")>
    #(it.name.upper() if it.price > 10 and not it.hidden else "-")
    #(it.tags[0]) #(it.meta["k"]) #(len(it.tags)) #(fmt(it.price, digits=1))
    #(str(1 < it.price <= 100)) #(str(it.id in (1, 3))) #(str(it.id is None)) #(-it.price // 3 % 7)
    #("%s-%s" % (it.id, it.name)) #(it.name + "!" * 2) #(2 ** it.id) #(<b>x</b> if it.hidden else None)
  </li>
'''
    items = list(enumerate([
        _Item(id=1, name="ab", price=12.5, hidden=False, tags=["x", "y"], meta={"k": "<k>"}),
        _Item(id=2, name="cd", price=5, hidden=True, tags=["z"], meta={"k": 0}),
    ]))
    _same(src, items=items, fmt=lambda v, digits: round(v, digits))


def test_fastloop_statements_and_blocks():
    src = '''---
groups: list
---
for g in groups:
  title = g["title"]
  n = len(g["items"])
  if n == 0:
    yield <h4 class="empty">#(title)</h4>
  elif n == 1:
    yield <h4>#(title) (1)</h4>
  else:
    yield <h4>#(title) (#(n))</h4>
  for s in g["items"]:
    yield <p>
      #!python:
        label = s.upper()
        if s.startswith("x"):
          return <b>#(label)</b>
        yield <i>#(label)</i>
        yield <u>#(s)</u>
      #!raw:
        a < b
      <!-- c -->
    </p>
  yield g["title"]
'''
    groups = [{"title": "A", "items": []}, {"title": "B", "items": ["xa"]},
              {"title": "C<", "items": ["y", "xz"]}]
    _same(src, groups=groups)


def test_fastloop_components_ctx_and_attrs(comp):
    badge = comp('''---
label: str
**attrs
---
return <span #(**attrs)>#(ctx.prefix)#(label)</span>''', name="Badge")
    _module("m_fl", Badge=badge)
    src = '''---
from m_fl import Badge
items: list
---
for it in items:
  yield <div hx-vals=#({"id": it["id"], "tags": [it["id"], "t"]}) #(**it["extra"])>
    #(ctx.prefix)<Badge label=#(it["name"]) class="b" data-id=#(it["id"])/>
    <svg><path d=#(it["d"])/></svg>
  </div>
'''

    class C:
        prefix = "#"

    items = [{"id": 1, "name": "a", "extra": {"title": "t1"}, "d": "M0"},
             {"id": 2, "name": "<b>", "extra": {}, "d": "M1"}]
    code, out = _same(src, ctx=C(), items=items)
    assert '<path d="M0"/>' in out and "#a</span>" in out


def test_fastloop_iterables():
    src = '''---
gen: object
d: dict
---
for a, b in gen():
  yield <i>#(a)#(b)</i>
for k, v in d.items():
  yield <b>#(k)=#(v)</b>
for key in d:
  yield <u>#(key)</u>
'''
    _same(src, gen=lambda: ((i, i * i) for i in range(3)), d={"x": 1, "y": "<"})


def test_fastloop_errors():
    _, fast = _compile('''---
it: list
---
for a, b in it:
  yield <i>#(a)</i>
''', True)
    with pytest.raises(ValueError, match="not enough values to unpack"):
        render_str(fast(it=[(1,)]))
    with pytest.raises(ValueError, match="too many values to unpack"):
        render_str(fast(it=[(1, 2, 3)]))
    _, fast2 = _compile('''---
it: list
---
for x in it:
  yield <i>#(x.missing)</i>
''', True)
    with pytest.raises(AttributeError):
        render_str(fast2(it=[object()]))


def test_fastloop_outer_name_only_when_needed():
    code, fast = _compile('''---
items: list
---
if items:
  header = "H"
for x in items:
  yield <i>#(header)#(x)</i>
''', True)
    assert "__rt.each(" in code
    assert render_str(fast(items=[])) == ""
    assert render_str(fast(items=[1])) == "<i>H1</i>"


@pytest.mark.parametrize("body", [
    "yield <i>#((lambda: x)())</i>",
    "yield <i>#([y for y in x])</i>",
    "yield <i>#(x[1:])</i>",
    "yield <i>#(f(*x))</i>",
    "yield <i>#(x | 1)</i>",
    "if x:\n    break\n  yield <i>#(x)</i>",
    "total = x\n  total += 1\n  yield <i>#(total)</i>",
    "yield <i>#(x)</i>\n  y = x",
    "yield <i>#(rf'{x}')</i>",
    "yield <i>#(f'{x=}')</i>",
])
def test_fastloop_ineligible_falls_back(body):
    src = f'''---
items: list
f: object = None
---
for x in items:
  {body}
'''
    code, _ = astrea._core.compile_source(src, "N.astrea")
    assert "__rt.each(" not in code


def test_fastloop_scoping_rules():
    def fast(src):
        return "__rt.each(" in astrea._core.compile_source(src, "S.astrea")[0]
    assert not fast('''---
items: list
---
for x in items:
  yield <i>#(x)</i>
yield <b>#(x)</b>
''')
    assert not fast('''---
items: list
---
for x in items:
  yield <i>#(x)</i>
else:
  yield <b>none</b>
''')
    assert not fast('''---
items: list
---
for x in items:
  if x:
    return <i>#(x)</i>
''')
    assert fast('''---
products: list
---
for p in products:
  yield <i>#(p)</i>
yield <p class="x">no p here</p>
''')


def test_fastloop_used_by_shop_templates():
    import pathlib
    views = pathlib.Path(__file__).resolve().parent.parent / "example" / "shop" / "views"
    for name in ("ProductList", "CartContent", "CatalogPage"):
        p = views / f"{name}.astrea"
        code, _ = astrea._core.compile_source(p.read_text(encoding="utf-8"), str(p))
        assert "__rt.each(" in code, name


def test_fastloop_rebinding_same_function_scope():
    head = "---\nxs: list\n---\n"
    cases = [
        ("""for x in xs:
  y = 1
  if x:
    y = 2
    yield <i>#(y)</i>
  yield <b>#(y)</b>
""", [0, 1]),
        ("""for x in xs:
  for x in [x, x * 10]:
    yield <i>#(x)</i>
  yield <b>#(x)</b>
""", [1, 2]),
        ("""for x in xs:
  y = x
  for y in [7, 8]:
    yield <i>#(y)</i>
  yield <b>#(y)</b>
""", [1]),
        ("""for x in xs:
  y = x
  for z in [1, 2]:
    y = z * 100
    yield <i>#(y)</i>
  yield <b>#(y)</b>
""", [1, 2]),
        ("""for x in xs:
  y = x
  for z in []:
    y = z
    yield <i>#(y)</i>
  yield <b>#(y)</b>
""", [5]),
        ("""for x in xs:
  y = x
  yield <p>
    #!python:
      y = "inner"
      return y
  </p>
  yield <b>#(y)</b>
""", [1]),
    ]
    for body, xs in cases:
        _same(head + body, xs=xs)


def test_codegen_no_dead_constants():
    import re
    src = '''---
rows: list
---
return <table>
  #!python:
    for row in rows:
      yield <tr>
        #!python:
          for c in row:
            yield <td>#(c)</td>
      </tr>
</table>'''
    code, _ = astrea._core.compile_source(src, "D.astrea")
    head, body = code.split("def __astrea_render__", 1)
    defined = re.findall(r"^(_astrea_\w+) = ", head, re.M)
    for name in defined:
        rest = code.replace(f"{name} = ", "", 1)
        assert re.search(rf"\b{name}\b", rest), f"{name} is defined but never used"


# ---------- fast component bodies (Rust-evaluated) ----------

def _same_body(src, ctx_factory=lambda: None, name="B", **kw):
    """Rendering through Component (Rust body) must equal rendering the result
    of a direct call of the generated Python function."""
    code, meta = astrea._core.compile_source(src, f"{name}.astrea")
    g = {"__rt": astrea._core}
    exec(compile(code, f"{name}.astrea", "exec"), g)
    fn = g["__astrea_render__"]
    assert getattr(fn, "__astrea_body__", None) is not None, code
    g[name] = factory = _CF(fn, meta)
    fast = render_str(factory(**kw), ctx=ctx_factory())
    ctx = ctx_factory()
    slow = render_str(fn(ctx, **kw), ctx=ctx)
    assert fast == slow
    return code, fast


class _Cart:
    def __init__(self, ids):
        self.ids = set(ids)

    def qty_of(self, i):
        return 2 if i in self.ids else 0


def test_fastbody_buybutton_like():
    src = '''---
product: object
cart: object
---
in_cart = product.id in cart.ids
qty = cart.qty_of(product.id)
return <button id=#(f"buy-{product.id}") class="btn" class:in-cart=#(in_cart) hx-post=#(f"/cart/add/{product.id}") disabled=#(not product.in_stock)>
  #!python:
    if not product.in_stock:
      return "Нет"
    elif in_cart:
      return f"✓ ({qty})"
    else:
      return "Купить"
</button>'''
    outs = set()
    for stock in (0, 3):
        for ids in ((), (1,)):
            _, out = _same_body(src, product=_Item(id=1, in_stock=stock > 0), cart=_Cart(ids))
            outs.add(out)
    assert len(outs) == 4


def test_fastbody_defaults_attrs_globals():
    src = '''---
import math
a: int = 1
b: int = a + 1
items: list = []
label: str = "x"
**attrs
---
n = len(items)
yield <div #(**attrs) data-n=#(n) data-b=#(b)>#(label)#(math.floor(2.7))</div>
for i in items:
  yield <i>#(i)</i>
'''
    _same_body(src)
    _, out = _same_body(src, a=5, items=[1, 2], **{"class": "k", "hx-get": "/g"})
    assert 'data-b="6"' in out and "<i>2</i>" in out and 'class="k"' in out


def test_fastbody_nested_components_evaluation_order(comp):
    _module("m_ord", Inner=comp('return <i id=#(ctx.next())></i>', name="Inner"))

    class Ctx:
        def __init__(self):
            self.n = 0

        def next(self):
            self.n += 1
            return self.n

    _, out = _same_body('''---
from m_ord import Inner
---
return <div><Inner/><b id=#(ctx.next())></b><Inner/></div>''', ctx_factory=Ctx)
    assert out == '<div><i id="2"></i><b id="1"></b><i id="3"></i></div>'


def test_fastbody_recursion_and_early_return():
    src = '''---
node: dict
---
if not node["kids"]:
  return <b>#(node["name"])</b>
yield <ul><li>#(node["name"])</li>
  #!python:
    for k in node["kids"]:
      yield <Tree node=#(k)/>
</ul>'''
    tree = {"name": "r", "kids": [{"name": "a", "kids": []},
                                  {"name": "b", "kids": [{"name": "c", "kids": []}]}]}
    _, out = _same_body(src, name="Tree", node=tree)
    assert "<b>c</b>" in out


def test_component_infinite_recursion_raises_recursionerror():
    for fast in (True, False):
        code, meta = astrea._core.compile_source(
            'return <div><Loop/></div>', "Loop.astrea", fast_loops=fast)
        g = {"__rt": astrea._core}
        exec(compile(code, "Loop.astrea", "exec"), g)
        g["Loop"] = f = _CF(g["__astrea_render__"], meta)
        with pytest.raises(RecursionError):
            render_str(f())


@pytest.mark.parametrize("body", [
    "items.append(1)\nreturn <p>x</p>",
    "d = {}\nd['k'] = 1\nreturn <p>x</p>",
    "def h():\n    return 1\nreturn <p>#(h())</p>",
    "return <p>#((lambda: 1)())</p>",
    "x = 1\nyield <p>#(x)</p>\ny = 2\nyield <p>#(y)</p>",
])
def test_fastbody_ineligible(body):
    src = "---\nitems: list = []\n---\n" + body + "\n"
    code, meta = astrea._core.compile_source(src, "N.astrea")
    g = {"__rt": astrea._core}
    exec(compile(code, "N.astrea", "exec"), g)
    assert getattr(g["__astrea_render__"], "__astrea_body__", None) is None


def test_fastbody_switches():
    src = "---\nx: int = 1\n---\nreturn <p>#(x)</p>\n"
    for kw in ({"fast_bodies": False}, {"fast_loops": False}):
        code, _ = astrea._core.compile_source(src, "S.astrea", **kw)
        assert "__astrea_body__" not in code
    code, _ = astrea._core.compile_source(src, "S.astrea")
    assert "__astrea_body__" in code


def test_fastbody_used_by_shop_components():
    import pathlib
    views = pathlib.Path(__file__).resolve().parent.parent / "example" / "shop" / "views"
    for name in ("BuyButton", "CartBadge", "Layout"):
        p = views / f"{name}.astrea"
        code, _ = astrea._core.compile_source(p.read_text(encoding="utf-8"), str(p))
        assert "__astrea_body__" in code, name


def test_attr_merge_evaluation_order(comp):
    calls = []

    class B:
        def __bool__(self):
            calls.append("bool")
            return True

    class S:
        def __str__(self):
            calls.append("str")
            return "v"

    c = comp('''---
t: object
s: object
---
return <div class="a" data-x=#(s) class:b=#(t)></div>''')
    assert render_str(c(t=B(), s=S())) == '<div class="a b" data-x="v"></div>'
    assert calls == ["str", "bool"]


class _Counter:
    def __init__(self):
        self.n = 0

    def next(self):
        self.n += 1
        return self.n


def _three_way(src, name="O", **kw):
    """Pure Python, fast loops only, fast loops + fast body: identical output."""
    outs = []
    for opts in ({"fast_loops": False}, {"fast_bodies": False}, {}):
        code, meta = astrea._core.compile_source(src, f"{name}.astrea", **opts)
        g = {"__rt": astrea._core}
        exec(compile(code, f"{name}.astrea", "exec"), g)
        g[name] = f = _CF(g["__astrea_render__"], meta)
        outs.append(render_str(f(**kw), ctx=_Counter()))
    assert outs[0] == outs[1] == outs[2], outs
    return outs[0]


def test_generator_bodies_render_each_yield_before_resuming(comp):
    _module("m_sync", Inner=comp('return <i id=#(ctx.next())></i>', name="Inner"))
    head = "---\nfrom m_sync import Inner\nxs: list = [1, 2]\n---\n"
    assert _three_way(head + """for x in xs:
  yield <Inner/>
  yield <b id=#(ctx.next())></b>
""") == '<i id="1"></i><b id="2"></b><i id="3"></i><b id="4"></b>'
    assert _three_way(head + """yield <Inner/>
yield <b id=#(ctx.next())></b>
""") == '<i id="1"></i><b id="2"></b>'
    assert _three_way(head + """for x in xs:
  for y in [x]:
    yield <Inner/>
  yield <b id=#(ctx.next())></b>
""") == '<i id="1"></i><b id="2"></b><i id="3"></i><b id="4"></b>'
    assert _three_way(head + """yield <Inner/>
return <b id=#(ctx.next())></b>
""") == '<i id="1"></i><b id="2"></b>'
    # a `#!python:` block is spliced into its parent tuple: evaluated fully first
    assert _three_way(head + """yield <div>
  #!python:
    for x in xs:
      yield <Inner/>
      yield <b id=#(ctx.next())></b>
</div>
""") == '<div>\n<i id="3"></i><b id="1"></b><i id="4"></i><b id="2"></b></div>'
