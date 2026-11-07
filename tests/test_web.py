"""Web layer: Starlette adapter and middleware, HTMX helpers, caching,
assets, telemetry, forms, i18n."""

import datetime as dt
import io
from decimal import Decimal

import pytest
from pydantic import BaseModel, Field as PField
from starlette.applications import Starlette
from starlette.middleware import Middleware
from starlette.responses import PlainTextResponse
from starlette.routing import Mount, Route
from starlette.testclient import TestClient

from astrea import htmx, render_str
from astrea.assets import Assets
from astrea.cache import FragmentCache, collect_tags, tag
from astrea.forms import RU_MESSAGES, Form
from astrea.i18n import I18n, extract_astrea, money, plural, set_default
from astrea.starlette import Astrea, CSPMiddleware, CSRFMiddleware, EarlyHintsMiddleware, StaticFiles
from astrea.web import csp_header, etag_matches


# ---------- HTMX helpers ----------

def test_htmx_details_and_headers():
    d = htmx.HtmxDetails.from_headers({"HX-Request": "true", "HX-Target": "grid", "HX-Prompt": "a%20b",
                                       "HX-Prompt-URI-AutoEncoded": "true"})
    assert d.partial and d.target == "grid" and d.prompt == "a b"
    assert not htmx.HtmxDetails.from_headers({"hx-request": "true", "hx-boosted": "true"}).partial
    assert not htmx.HtmxDetails.from_headers({})
    h = htmx.trigger({"cart:updated": {"qty": 3}}) | htmx.push_url("/cart") | htmx.retarget("#form")
    assert h == {"HX-Trigger": '{"cart:updated":{"qty":3}}', "HX-Push-Url": "/cart", "HX-Retarget": "#form"}
    assert htmx.trigger(["a", "b"], after="settle") == {"HX-Trigger-After-Settle": "a, b"}
    assert htmx.location("/p", target="#main") == {"HX-Location": '{"path": "/p", "target": "#main"}'}


def test_oob_wraps_root_with_ctx(comp):
    badge = comp('return <a id="cart-badge" class="b">#(ctx.qty)</a>', name="Badge")

    class Ctx:
        qty = 3

    assert render_str(htmx.oob(badge()), ctx=Ctx()) == '<a hx-swap-oob="true" id="cart-badge" class="b">3</a>'
    assert 'hx-swap-oob="beforeend:#toasts"' in render_str(htmx.oob(badge(), "beforeend:#toasts"), ctx=Ctx())


# ---------- cache ----------

def test_fragment_cache_and_tags(comp):
    card = comp('---\nfrom astrea.cache import tag\nid: int\n---\nreturn <b>#(tag(f"product:{id}"))#(ctx.n)</b>',
                name="Card")
    cache = FragmentCache(maxsize=2)
    page = comp("---\ncache: object\ncard: object\n---\n"
                'return <div>#(cache.fragment(("card", 1), lambda: card(id=1)))</div>', name="CachedPage")

    class Ctx:
        n = 1

    with collect_tags() as tags:
        assert render_str(page(cache=cache, card=card), ctx=Ctx()) == "<div><b>1</b></div>"
    assert tags == {"product:1"}
    Ctx.n = 2  # cached: the new ctx value is not seen, the tags still are
    with collect_tags() as tags:
        assert render_str(page(cache=cache, card=card), ctx=Ctx()) == "<div><b>1</b></div>"
    assert tags == {"product:1"} and (cache.hits, cache.misses) == (1, 1)
    cache.invalidate(("card", 1))
    assert render_str(page(cache=cache, card=card), ctx=Ctx()) == "<div><b>2</b></div>"
    assert tag("x") == ""  # no collector: ignored


# ---------- Starlette adapter ----------

@pytest.fixture
def page(comp):
    return comp('---\ntitle: str\n---\nreturn <html><body hx-headers=#({"X-CSRF-Token": ctx.csrf_token})>'
                '<h1>#(title)</h1><p>#(ctx.csp_nonce)</p>#(tag("page"))</body></html>\n'.replace(
                    "---\ntitle", "---\nfrom astrea.cache import tag\ntitle"), name="Page")


def _app(page, templates=None, **kw):
    templates = templates or Astrea()

    def home(request):
        return templates.render(request, page(title="Привет"))

    async def home_async(request):
        return await templates.render_async(request, page(title="async"))

    def form(request):
        return PlainTextResponse("ok")

    def boom(request):
        raise RuntimeError("x")

    return Starlette(
        routes=[Route("/", home), Route("/async", home_async), Route("/form", form, methods=["POST"]),
                Route("/boom", boom)],
        middleware=[Middleware(CSRFMiddleware, secure=False), Middleware(CSPMiddleware)],
        **kw,
    )


def test_render_with_request_ctx_etag_vary_tags(page):
    client = TestClient(_app(page))
    r = client.get("/")
    assert r.status_code == 200 and "<h1>Привет</h1>" in r.text
    token, nonce = client.cookies["csrftoken"], r.headers["content-security-policy"].split("'nonce-")[1].split("'")[0]
    assert f"&quot;X-CSRF-Token&quot;:&quot;{token}&quot;" in r.text and f"<p>{nonce}</p>" in r.text
    assert r.headers["vary"] == "HX-Request, HX-Boosted, HX-History-Restore-Request"
    assert r.headers["cache-tag"] == "page"
    # the nonce changes per request, so the ETag does too; a stable page gives 304
    r2 = client.get("/", headers={"if-none-match": r.headers["etag"]})
    assert r2.status_code == 200
    assert client.get("/async").text.count("<h1>async</h1>") == 1


def test_etag_304(comp):
    static = comp("return <p>same</p>", name="Same")
    templates = Astrea()
    app = Starlette(routes=[Route("/", lambda request: templates.render(request, static()))])
    client = TestClient(app)
    r = client.get("/")
    r2 = client.get("/", headers={"if-none-match": r.headers["etag"]})
    assert r2.status_code == 304 and r2.content == b"" and r2.headers["etag"] == r.headers["etag"]
    assert etag_matches('W/"a", "b"', '"b"') and etag_matches("*", '"x"') and not etag_matches(None, '"x"')


def test_csrf(page):
    client = TestClient(_app(page))
    assert client.post("/form").status_code == 403  # no cookie yet
    client.get("/")
    token = client.cookies["csrftoken"]
    assert client.post("/form", headers={"x-csrf-token": "bad"}).status_code == 403
    assert client.post("/form", headers={"x-csrf-token": token}).text == "ok"
    assert client.post("/form", data={"csrf_token": token, "a": "1"}).text == "ok"
    assert client.post("/form", files={"f": ("a.txt", b"x")}, data={"csrf_token": token}).text == "ok"
    cross = client.post("/form", headers={"x-csrf-token": token, "sec-fetch-site": "cross-site"})
    assert cross.status_code == 403
    evil = client.post("/form", headers={"x-csrf-token": token, "origin": "https://evil.example"})
    assert evil.status_code == 403


def test_csp_header_policy():
    assert csp_header("N", {"script-src": "'self' 'nonce-{nonce}'"}) == "script-src 'self' 'nonce-N'"


def test_exception_handlers(page, comp):
    not_found = comp("---\npath: str\n---\nreturn <h1>Не найдено: #(path)</h1>", name="NotFound")
    oops = comp("return <h1>Ошибка</h1>", name="Oops")
    templates = Astrea()
    app = _app(page, templates, exception_handlers=templates.exception_handlers(
        not_found=lambda request, exc: not_found(path=request.url.path),
        server_error=lambda request, exc: oops()))
    client = TestClient(app, raise_server_exceptions=False)
    r = client.get("/nope")
    assert r.status_code == 404 and "Не найдено: /nope" in r.text
    r = client.get("/nope", headers={"hx-request": "true"})
    assert r.headers["hx-trigger"] == '{"astrea:error": {"status": 404}}'
    assert client.get("/boom").status_code == 500


def test_early_hints_and_static(tmp_path):
    (tmp_path / "app.css").write_text("body{}")
    assets = Assets(tmp_path, url_prefix="/static")

    def home(request):
        from starlette.responses import HTMLResponse
        return HTMLResponse("<p>x</p>")

    app = Starlette(routes=[Route("/", home), Mount("/static", StaticFiles(directory=tmp_path))],
                    middleware=[Middleware(EarlyHintsMiddleware, links=lambda: [assets.preload("app.css", "style")])])
    client = TestClient(app)
    r = client.get("/", headers={"accept": "text/html"})
    assert r.headers["link"].startswith("</static/app.css?v=") and "rel=preload; as=style" in r.headers["link"]
    s = client.get(assets.url("app.css"))
    assert s.headers["cache-control"] == "public, max-age=31536000, immutable"
    assert "immutable" not in client.get("/static/app.css").headers.get("cache-control", "")


# ---------- assets ----------

def test_assets(tmp_path):
    (tmp_path / "app.js").write_text("console.log(1)")
    a = Assets(tmp_path)
    url1 = a.url("app.js")
    assert url1.startswith("/static/app.js?v=") and a.integrity("app.js").startswith("sha384-")
    import os
    import time
    time.sleep(0.01)
    (tmp_path / "app.js").write_text("console.log(2)")
    os.utime(tmp_path / "app.js", ns=(time.time_ns(), time.time_ns()))
    assert a.url("app.js") != url1
    with pytest.raises(ValueError):
        a.url("../secret")
    (tmp_path / "manifest.json").write_text('{"src/main.js": {"file": "assets/main-abc.js", "css": ["assets/m.css"]}}')
    (tmp_path / "assets").mkdir()
    (tmp_path / "assets" / "main-abc.js").write_text("x")
    m = Assets(tmp_path, manifest=tmp_path / "manifest.json")
    assert m.url("src/main.js") == "/static/assets/main-abc.js" and m.css("src/main.js") == ["/static/assets/m.css"]
    assert m.integrity("src/main.js").startswith("sha384-")


# ---------- telemetry ----------

def test_telemetry_hooks_and_otel(comp):
    from astrea import telemetry
    from opentelemetry.sdk.trace import TracerProvider
    from opentelemetry.sdk.trace.export import SimpleSpanProcessor
    from opentelemetry.sdk.trace.export.in_memory_span_exporter import InMemorySpanExporter

    seen = []
    remove = telemetry.add_hook(seen.append)
    exporter = InMemorySpanExporter()
    provider = TracerProvider()
    provider.add_span_processor(SimpleSpanProcessor(exporter))
    telemetry.instrument(tracer_provider=provider)
    try:
        p = comp("return <p>t</p>", name="Tele")
        templates = Astrea()
        client = TestClient(Starlette(routes=[Route("/", lambda r: templates.render(r, p()))]))
        assert client.get("/").status_code == 200
    finally:
        telemetry.uninstrument()
        remove()
    assert seen and seen[0].components == ["Tele"] and seen[0].size == len("<p>t</p>")
    spans = exporter.get_finished_spans()
    assert spans[0].name == "astrea.render" and spans[0].attributes["astrea.size"] == 8


# ---------- forms ----------

class Checkout(BaseModel):
    name: str = PField(min_length=2, max_length=10, title="Имя")
    qty: int = PField(ge=1, le=9)
    subscribe: bool = False
    comment: str | None = None


def test_form_validation_and_field_attrs():
    form = Form.bind(Checkout, {"name": "A", "qty": "x", "comment": ""}, messages=RU_MESSAGES)
    assert not form.ok and form["name"].error == "Не короче 2 символов"
    assert form["qty"].error == "Введите целое число"
    attrs = form["name"].attrs
    assert attrs == {"name": "name", "id": "name", "value": "A", "required": True, "minlength": 2,
                     "maxlength": 10, "aria-invalid": True, "aria-describedby": "name-error"}
    assert form["qty"].input_type == "number" and form["qty"].attrs["min"] == 1
    assert form["subscribe"].attrs["checked"] is False and form["name"].label == "Имя"
    ok = Form.bind(Checkout, {"name": "Ivan", "qty": "2", "subscribe": "on", "comment": ""})
    assert ok.ok and ok.value == Checkout(name="Ivan", qty=2, subscribe=True, comment=None)
    ok.add_error("name", "занято")
    assert not ok.ok and ok["name"].errors == ("занято",)
    empty = Form(Checkout, initial={"name": "Pre"})
    assert empty["name"].attrs["value"] == "Pre" and "aria-invalid" not in empty["name"].attrs and not empty.ok


def test_form_in_template(comp):
    c = comp('---\nform: object\n---\nf = form["name"]\nreturn <label>#(f.label)<input type="text" #(**f.attrs)>'
             '<span id=#(f.error_id)>#(f.error)</span></label>', name="FormT")
    out = render_str(c(form=Form.bind(Checkout, {"name": "<"}, messages=RU_MESSAGES)))
    assert 'value="&lt;"' in out and 'aria-invalid="true"' in out and ">Не короче 2 символов</span>" in out


# ---------- i18n ----------

def test_i18n_formatting():
    ru = I18n("ru", currency="RUB")
    assert ru.money(12990) == "12\xa0990\xa0₽"
    assert ru.money(Decimal("12990.50")) == "12\xa0990,50\xa0₽"
    assert [ru.plural(n, "{n} товар", "{n} товара", "{n} товаров") for n in (1, 3, 5, 21, 1000)] == \
        ["1 товар", "3 товара", "5 товаров", "21 товар", "1\xa0000 товаров"]
    assert ru.date(dt.date(2026, 11, 3), "d MMMM") == "3 ноября"
    en = I18n("en", currency="USD")
    assert en.money(5) == "$5" and en.plural(2, "{n} item", "{n} items") == "2 items"
    assert en.number(1234.5) == "1,234.5" and ru.number(1234.5, 2) == "1\xa0234,50"


def test_i18n_from_render_ctx(comp):
    c = comp('---\nfrom astrea.i18n import money, plural, _\nn: int\n---\n'
             'return <p>#(_("Итого"))#(money(n))#(plural(n, "товар", "товара", "товаров"))</p>', name="I18")

    class Ctx:
        i18n = I18n("en", currency="EUR")

    assert render_str(c(n=3), ctx=Ctx()) == "<p>Итого€3товара</p>"
    set_default(I18n("ru"))
    assert render_str(c(n=3)) == "<p>Итого3\xa0₽товара</p>"
    assert money(2) == "2\xa0₽" and plural(5, "a", "b", "c") == "c"


def test_babel_extractor():
    src = b'---\nfrom astrea.i18n import _, plural\nn: int\n---\ntitle = _("Catalog")\nreturn <div>\n  <h1>#(title)</h1>\n  <p>#(_("Cart"))</p>\n  <p>#(plural(n, "item", "items"))</p>\n</div>\n'
    f = io.BytesIO(src)
    f.name = "Page.astrea"
    got = [(line, func, msg) for line, func, msg, _ in extract_astrea(f, ["_", "plural"], [], {})]
    assert got == [(5, "_", "Catalog"), (8, "_", "Cart"), (9, "plural", (None, "item", "items"))]
