"""Core features around the compiler and runtime: error positions, import-time
call checks, mutual recursion, render context, settings, attribute rules,
t-strings, script_json, @component, reload mode."""

import os
import time
import traceback
from decimal import Decimal

import pytest

import astrea
from astrea import CompileError, Query, component, raw, render_str, script_json, url, use_ctx
from astrea.config import DATASTAR


def _frames(exc):
    return [(f.filename.rsplit("/", 1)[-1], f.lineno, f.name, (f.line or "").strip())
            for f in traceback.extract_tb(exc.__traceback__)]


# ---------- error positions ----------

BOOM = """---
x: int
---

y = x + 1

return <div>
  <p>#(y)</p>
  <p>#(missing_name)</p>
</div>
"""


@pytest.mark.parametrize("fast", [True, False])
def test_traceback_points_at_template_line(views, fast):
    (views / "Boom.astrea").write_text(BOOM, encoding="utf-8")
    (views / "Page.astrea").write_text("---\nfrom views import Boom\n---\nreturn <main>\n  <Boom x=#(1) />\n</main>\n",
                                       encoding="utf-8")
    if not fast:
        os.environ["ASTREA_NO_FASTBODY"] = "1"
    try:
        from views import Page
        with pytest.raises(NameError) as ei:
            render_str(Page())
    finally:
        os.environ.pop("ASTREA_NO_FASTBODY", None)
    frames = _frames(ei.value)
    assert ("Boom.astrea", 9, "Boom", "<p>#(missing_name)</p>") in frames
    if fast:  # Rust-executed bodies also get a frame for the parent tag
        assert ("Page.astrea", 5, "Page", "<Boom x=#(1) />") in frames
    note = "".join(ei.value.__notes__)
    assert "while rendering Page" in note and "Boom (" in note


def test_traceback_python_frame_keeps_locals(comp):
    c = comp("---\nx: int\n---\ny = x * 2\nreturn <p>#(y / 0)</p>\n", name="Div")
    with pytest.raises(ZeroDivisionError) as ei:
        render_str(c(x=21))
    tb = ei.value.__traceback__
    while tb.tb_next is not None and tb.tb_frame.f_code.co_filename != "Div.astrea":
        tb = tb.tb_next
    assert tb.tb_frame.f_code.co_filename == "Div.astrea"
    assert tb.tb_lineno == 5
    assert tb.tb_frame.f_locals.get("y") == 42


def test_error_in_fast_loop_has_frame(comp):
    c = comp("---\nitems: list\n---\nfor it in items:\n  yield <li>#(it.title)</li>\n", name="Loop")
    with pytest.raises(AttributeError) as ei:
        render_str(c(items=[object()]))
    assert ("Loop.astrea", 5, "Loop", "yield <li>#(it.title)</li>") in _frames(ei.value)


def test_stack_note_collapses_recursion(comp):
    src = "---\nn: int\n---\nif n == 0:\n  return <i>#(1 / n)</i>\nreturn <b><Tree n=#(n - 1) /></b>\n"
    tree = comp(src, name="Tree")
    with pytest.raises(ZeroDivisionError) as ei:
        render_str(tree(n=3))
    assert "Tree (Tree.astrea) ×4" in "".join(ei.value.__notes__)


def test_noncharacters_rejected():
    with pytest.raises(CompileError, match="U\\+FDD0"):
        astrea._core.compile_source("return <p>\ufdd0</p>", "N.astrea")


def test_compile_meta_positions_and_signature():
    code, meta = astrea._core.compile_source(
        '---\n"""Doc."""\nfrom m import X\nlabel: str = "a"\ncount: int\n---\nreturn <p>#(label)</p>\n', "S.astrea")
    assert "\ufdd0" not in code
    assert meta["signature"] == [("label", "str", '"a"', 4), ("count", "int", None, 5)]
    assert meta["imports"] == ["from m import X"]
    assert any(s[4] == 7 and s[6] for s in meta["spans"])


# ---------- import-time component call checks ----------

def test_call_check_missing_and_unknown(views):
    (views / "Btn.astrea").write_text("---\nlabel: str\n---\nreturn <button>#(label)</button>\n", encoding="utf-8")
    (views / "Bad.astrea").write_text("---\nfrom views import Btn\n---\nreturn <div><Btn titel=\"x\" /></div>\n",
                                      encoding="utf-8")
    with pytest.raises(CompileError) as ei:
        import views.Bad  # noqa: F401
    msg = str(ei.value)
    assert "Bad.astrea:4:13: Btn: unexpected argument `titel`" in msg
    assert "missing required argument `label`" in msg


def test_call_check_children_and_spread(views):
    (views / "Box.astrea").write_text("---\ntitle: str\n---\nreturn <div>#(title)</div>\n", encoding="utf-8")
    (views / "Kids.astrea").write_text("---\nfrom views import Box\n---\nreturn <Box title=\"t\">x</Box>\n",
                                       encoding="utf-8")
    with pytest.raises(CompileError, match="does not accept children"):
        import views.Kids  # noqa: F401
    # with `#(**mapping)` the required arguments are known only at render time
    (views / "Spread.astrea").write_text("---\nfrom views import Box\nd: dict\n---\nreturn <Box #(**d) />\n",
                                         encoding="utf-8")
    from views import Spread
    assert render_str(Spread(d={"title": "ok"})) == "<div>ok</div>"


def test_call_check_ok_with_attrs_and_class(views):
    (views / "Chip.astrea").write_text("---\nlabel: str\n**attrs\n---\nreturn <span #(**attrs)>#(label)</span>\n",
                                       encoding="utf-8")
    (views / "Uses.astrea").write_text(
        "---\nfrom views import Chip\n---\nreturn <Chip label=\"a\" class=\"c\" class:on=#(True) hx-get=\"/x\" />\n",
        encoding="utf-8")
    from views import Uses
    # `class` and `class:*` are merged into one `class` argument (after the others)
    assert render_str(Uses()) == '<span hx-get="/x" class="c on">a</span>'


def test_mutual_recursion(views):
    (views / "Even.astrea").write_text(
        "---\nfrom views import Odd\nn: int\n---\nif n == 0:\n  return <i>even</i>\nreturn <Odd n=#(n - 1) />\n",
        encoding="utf-8")
    (views / "Odd.astrea").write_text(
        "---\nfrom views import Even\nn: int\n---\nif n == 0:\n  return <i>odd</i>\nreturn <Even n=#(n - 1) />\n",
        encoding="utf-8")
    from views import Even
    assert render_str(Even(n=3)) == "<i>odd</i>"
    assert render_str(Even(n=4)) == "<i>even</i>"


# ---------- render context ----------

def test_current_ctx_in_helpers_and_nested_render(comp):
    def helper():
        return astrea.current_ctx().prefix

    inner = comp("return <b>#(ctx.prefix)</b>", name="Inner")

    def nested():
        return raw(render_str(inner()))  # inherits the ctx of the outer render

    c = comp("---\nhelper: object\nnested: object\n---\nreturn <p>#(helper())#(nested())</p>", name="Outer")

    class Ctx:
        prefix = "#"

    assert render_str(c(helper=helper, nested=nested), ctx=Ctx()) == "<p>#<b>#</b></p>"
    assert astrea.current_ctx() is None


def test_html_protocol_uses_ambient_ctx(comp):
    c = comp("return <p>#(ctx.locale)</p>", name="Loc")

    class Ctx:
        locale = "ru"

    with pytest.raises(AttributeError):
        c().__html__()
    with use_ctx(Ctx()):
        assert c().__html__() == "<p>ru</p>"
        assert str(Ctx.locale) == "ru"
    assert astrea.current_ctx() is None


# ---------- settings and attribute rules ----------

@pytest.fixture
def config():
    saved = astrea.get_config()
    yield astrea.configure
    astrea.configure(debug=saved["debug"], url_schemes=saved["url_schemes"],
                     js_attr_prefixes=saved["js_attr_prefixes"], reload=saved["reload"])


def test_configure_url_schemes(comp, config):
    c = comp("---\nu: str\n---\nreturn <a href=#(u)>x</a>")
    assert "about:invalid" in render_str(c(u="tg://resolve?domain=shop"))
    config(url_schemes=["tg", "WhatsApp:"])
    assert render_str(c(u="tg://resolve?domain=shop")) == '<a href="tg://resolve?domain=shop">x</a>'
    assert astrea.get_config()["url_schemes"] == ["tg", "whatsapp"]
    with pytest.raises(ValueError):
        config(url_schemes=["javascript"])


def test_configure_debug_raises(comp, config):
    config(debug=True)
    c = comp("---\nu: str\n---\nreturn <a href=#(u)>x</a>")
    with pytest.raises(astrea.UnsafeURLError):
        render_str(c(u="javascript:alert(1)"))


def test_js_attribute_presets(comp, config):
    config(js_attr_prefixes=DATASTAR)
    c = comp("---\nv: object\n---\nreturn <div data-on:click=#(v) data-id=#(1)></div>", name="DS")
    with pytest.raises(TypeError, match="JS attribute `data-on:click`"):
        render_str(c(v="alert(1)"))
    assert render_str(c(v={"a": 1})) == '<div data-on:click="{&quot;a&quot;:1}" data-id="1"></div>'
    with pytest.raises(CompileError):
        comp('return <div data-on:click=#("x")></div>', name="DS2")


@pytest.mark.parametrize("attr, value", [
    ("hx-vals", "js:{a: alert(1)}"),
    ("hx-vals", "  JavaScript:x"),
    ("hx-headers", "js:x"),
    ("hx-trigger", "click[alert(1)]"),
    ("up-on-loaded", "alert(1)"),
    ("hx-vars", "a:alert(1)"),
])
def test_htmx_and_unpoly_js_values_rejected(comp, attr, value):
    c = comp(f"---\nv: object\n---\nreturn <div {attr}=#(v)></div>", name="Hx")
    with pytest.raises(TypeError):
        render_str(c(v=value))


def test_htmx_values_allowed(comp):
    c = comp("---\nv: object\nt: object\n---\nreturn <div hx-vals=#(v) hx-trigger=#(t)></div>", name="HxOk")
    assert render_str(c(v={"id": 1}, t="load delay:1s")) == \
        '<div hx-vals="{&quot;id&quot;:1}" hx-trigger="load delay:1s"></div>'
    assert 'hx-trigger="keyup[key==&#x27;Enter&#x27;]"' in render_str(c(v=None, t=raw("keyup[key=='Enter']")))


# ---------- t-strings and URLs ----------

def test_tstring_in_url_attributes(comp):
    c = comp('---\nslug: str\nq: str\n---\nreturn <a href=#(t"/p/{slug}?q={q}") hx-get=#(t"/x/{slug}")>x</a>',
             name="TS")
    assert render_str(c(slug="a/b c", q="x&y=1")) == \
        '<a href="/p/a%2Fb%20c?q=x%26y%3D1" hx-get="/x/a%2Fb%20c">x</a>'


def test_tstring_nested_quotes_compile(comp):
    c = comp('---\nd: dict\n---\nreturn <a href=#(t"/c/{d["k"]}")>x</a>', name="TQ")
    assert render_str(c(d={"k": "v w"})) == '<a href="/c/v%20w">x</a>'


def test_tstring_rejected_outside_urls(comp):
    c = comp('---\nx: str = "a"\n---\nreturn <p title=#(t"{x}")>#(t"{x}")</p>', name="TBad")
    with pytest.raises(TypeError, match="URL attributes"):
        render_str(c())
    c2 = comp('---\nx: str = "a"\n---\nreturn <p>#(t"{x}")</p>', name="TBad2")
    with pytest.raises(TypeError, match="f-string"):
        render_str(c2())


def test_url_function():
    base, slug, page, q = "https://cdn.example", "nike/air max", 2, Query(brand=["nike", "puma"], size="")
    assert url(t"{base}/img/{slug}.jpg") == "https://cdn.example/img/nike%2Fair%20max.jpg"
    assert url(t"/products?page={page}&q={'a b'}") == "/products?page=2&q=a+b"
    assert url(t"/products?{q}") == "/products?brand=nike&brand=puma"
    assert url(t"/products?{Query()}") == "/products"
    assert url(t"/c/{['men', 'shoes x']}") == "/c/men/shoes%20x"
    assert url(t"/p#{'a b'}") == "/p#a%20b"
    assert url(t"/p/{3.5:.2f}") == "/p/3.50"
    assert url("/plain") == "/plain"


def test_query():
    q = Query.parse("brand=nike&size=42&page=3")
    assert q.first("page") == "3" and q.has("size", 42) and not q.has("size", "43")
    assert q.toggle("size", "43").without("page").url("/products") == "/products?brand=nike&size=42&size=43"
    assert q.toggle("size", 42).url("/p") == "/p?brand=nike&page=3"
    assert q.set(page=None, sort="price").url() == "?brand=nike&size=42&sort=price"
    assert q.only("brand") == Query(brand="nike")
    assert Query(a="").url("/x") == "/x" and Query().url() == "?"


# ---------- script_json ----------

def test_script_json_escapes_and_nonce(comp):
    data = {"name": "Кеды </script><script>alert(1)</script>", "price": Decimal("12990.00"), "sep": "\u2028"}
    out = str(script_json(data, type="application/ld+json", nonce="n1"))
    assert out.startswith('<script type="application/ld+json" nonce="n1">')
    assert "</script><script>" not in out and "\\u003c/script\\u003e" in out and "\\u2028" in out
    assert '"price":"12990.00"' in out
    c = comp("---\nfrom astrea import script_json\n---\nreturn <head>#(script_json({'a': 1}, id='d'))</head>",
             name="SJ")

    class Ctx:
        csp_nonce = "abc"

    assert render_str(c(), ctx=Ctx()) == '<head><script type="application/json" id="d" nonce="abc">{"a":1}</script></head>'


# ---------- @component ----------

def test_component_decorator(comp):
    calls = []

    @component
    def Price(ctx, *, amount: int, **attrs):
        """Цена."""
        calls.append((amount, attrs))
        return f"{amount:,} {ctx.cur}".replace(",", "\u00a0")

    @component
    def Stars(*, n: int):
        return "★" * n

    import sys
    import types
    m = types.ModuleType("m_price")
    m.Price, m.Stars = Price, Stars
    sys.modules["m_price"] = m
    c = comp('---\nfrom m_price import Price, Stars\n---\nt = <p><Price amount=#(12990) class="x" /><Stars n=#(2) /></p>\n'
             'return t', name="UsesPrice")
    assert calls == []

    class Ctx:
        cur = "₽"

    assert render_str(c(), ctx=Ctx()) == "<p>12\u00a0990 ₽★★</p>"
    assert calls == [(12990, {"class": "x"})]
    assert Price.__doc__ == "Цена." and Price.__name__ == "Price"
    with pytest.raises(TypeError, match="missing required arguments: amount"):
        Price()
    with pytest.raises(TypeError, match="unexpected arguments"):
        Stars(n=1, extra=2)
    with pytest.raises(CompileError, match="missing required argument `n`"):
        comp("---\nfrom m_price import Stars\n---\nreturn <Stars />", name="NoN")


# ---------- reload mode ----------

def test_reload_mode(views, config):
    config(reload=True)
    f = views / "Live.astrea"
    f.write_text("return <p>v1</p>\n", encoding="utf-8")
    (views / "Host.astrea").write_text("---\nfrom views import Live\n---\nreturn <div><Live /></div>\n",
                                       encoding="utf-8")
    from views import Host, Live
    assert render_str(Host()) == "<div><p>v1</p></div>"

    def edit(text):
        time.sleep(0.01)
        f.write_text(text, encoding="utf-8")
        os.utime(f, ns=(time.time_ns(), time.time_ns()))

    edit("return <p>v2</p>\n")
    assert render_str(Host()) == "<div><p>v2</p></div>"
    edit("return <p>broken\n")
    with pytest.raises(CompileError):
        render_str(Host())
    edit("return <p>v3</p>\n")
    assert render_str(Live()) == "<p>v3</p>"
