"""E-mail rendering, testing helpers, component gallery, CLI, contrib components."""

import pytest

from astrea import render_str
from astrea.email import render_email
from astrea.forms import Form
from astrea.preview import Stories
from astrea.testing import HtmxClient, assert_no_blocked_urls, assert_snapshot, parse, render_html


# ---------- testing helpers ----------

def test_dom_selectors():
    dom = parse('<div id="a" class="x y"><p>one</p><ul><li class="on"><a href="/1" data-k="v w">1</a></li>'
                "<li><a href='/2'>2</a></li></ul><img src=/i.png alt=i></div>")
    assert [n.text for n in dom.select("li a")] == ["1", "2"]
    assert dom.select_one("#a > p").text == "one" and dom.select("div > a") == []
    assert dom.select_one("li.on a[href='/1']").get("data-k") == "v w"
    assert len(dom.select("a[data-k~=w], img[alt]")) == 2
    assert dom.select_one("a[href^='/2']").text == "2" and dom.select_one("div.x.y").id == "a"
    with pytest.raises(ValueError):
        dom.select("a:hover")


def test_render_html_and_blocked_urls(comp):
    c = comp("---\nu: str\n---\nreturn <a href=#(u)>x</a>", name="Link")
    assert render_html(c(u="/ok")).select_one("a").get("href") == "/ok"
    with pytest.raises(AssertionError, match="blocked URL"):
        render_html(c(u="javascript:x"))
    assert_no_blocked_urls("<p>fine</p>")


def test_snapshots(tmp_path, monkeypatch, astrea_snapshot):
    path = tmp_path / "s.html"
    assert_snapshot("<div><p>a</p></div>", path)
    assert path.read_text() == "<div>\n<p>a</p>\n</div>\n"
    assert_snapshot("<div>  <p>a</p></div>", path)
    with pytest.raises(AssertionError, match="snapshot mismatch"):
        assert_snapshot("<div><p>b</p></div>", path)
    monkeypatch.setenv("ASTREA_UPDATE_SNAPSHOTS", "1")
    assert_snapshot("<div><p>b</p></div>", path)
    assert "b" in path.read_text()
    monkeypatch.delenv("ASTREA_UPDATE_SNAPSHOTS")
    astrea_snapshot("<p>fixture</p>")


def test_htmx_client(comp):
    from starlette.applications import Starlette
    from starlette.middleware import Middleware
    from starlette.routing import Route

    from astrea.htmx import oob
    from astrea.starlette import Astrea, CSRFMiddleware

    button = comp('return <button id="b">#(ctx.htmx.target)</button>', name="Btn")
    badge = comp('return <a id="badge">3</a>', name="Badge2")
    templates = Astrea()
    app = Starlette(routes=[Route("/", lambda r: templates.render(r, button())),
                            Route("/add", lambda r: templates.render(r, button(), oob(badge())), methods=["POST"])],
                    middleware=[Middleware(CSRFMiddleware, secure=False)])
    client = HtmxClient(app)
    assert client.get("/", target="b").select_one("#b").text == "b"
    r = client.post("/add", target="b")
    assert r.status_code == 200 and list(r.oob) == ["badge"] and [n.id for n in r.main] == ["b"]


# ---------- e-mail ----------

def test_render_email(comp):
    mail = comp('---\nname: str\n---\nreturn <html><head><title>Заказ №7</title><style>p{color:red}</style></head>'
                '<body><p>Здравствуйте, #(name)!</p><a href="/orders/7">Заказ</a>'
                '<img src="/logo.png" srcset="/l.png 1x, /l2.png 2x" alt="Logo"></body></html>', name="Mail")
    email = render_email(mail(name="Иван"), base_url="https://shop.example", inline_css=True)
    assert email.subject == "Заказ №7"
    assert 'href="https://shop.example/orders/7"' in email.html
    assert 'srcset="https://shop.example/l.png 1x, https://shop.example/l2.png 2x"' in email.html
    assert 'style="color: red;"' in email.html
    assert "Здравствуйте, Иван!" in email.text and "Заказ (https://shop.example/orders/7)" in email.text
    msg = email.to_message(sender="shop@example.com", to="a@b.c")
    assert msg["Subject"] == "Заказ №7" and msg.get_content_type() == "multipart/alternative"
    with pytest.raises(ValueError, match="/orders/7"):
        render_email(mail(name="x"))


# ---------- gallery ----------

def test_stories(comp):
    btn = comp("---\nlabel: str\n---\nreturn <button>#(label)</button>", name="SBtn")
    stories = Stories("Kit")
    stories.add("Button/primary", lambda: btn(label="OK"))

    @stories.story("Button/broken")
    def _():
        return btn(label=1 / 0)

    with pytest.raises(ZeroDivisionError) as ei:
        stories.render_all()
    assert "in story 'Button/broken'" in "".join(ei.value.__notes__)
    from starlette.testclient import TestClient
    client = TestClient(stories.app())
    assert '/s/button-primary' in client.get("/").text
    assert "<button>OK</button>" in client.get("/s/button-primary").text
    assert client.get("/s/nope").status_code == 404


# ---------- CLI ----------

def test_cli_check_and_stubs(tmp_path, monkeypatch, capsys):
    from astrea.cli import main

    pkg = tmp_path / "ui"
    pkg.mkdir()
    (pkg / "Card.astrea").write_text('---\n"""A card."""\nfrom astrea import Slot\ntitle: str\nchildren: Slot | None = None\n'
                                     "**attrs\n---\nreturn <div>#(title)#(children)</div>\n", encoding="utf-8")
    (pkg / "List.astrea").write_text("---\nfrom ui import Card\nitems: list\n---\nfor i in items:\n  yield <Card title=#(i) />\n",
                                     encoding="utf-8")
    monkeypatch.chdir(tmp_path)
    monkeypatch.syspath_prepend(str(tmp_path))
    assert main(["check", "ui"]) == 0
    assert main(["stubs", "ui"]) == 0
    stub = (pkg / "__init__.pyi").read_text()
    assert "def Card(*, title: str, children: Slot | None = ..., **attrs: Any) -> Component:" in stub
    assert '"""A card."""' in stub and "def List(*, items: list) -> Component" in stub
    assert "from ui import" not in stub and "from astrea import Slot" in stub
    assert main(["stubs", "ui", "--check"]) == 0
    (pkg / "Bad.astrea").write_text("---\nfrom ui import Card\n---\nreturn <Card />\n", encoding="utf-8")
    assert main(["check", "ui"]) == 1
    assert "missing required argument `title`" in capsys.readouterr().err
    assert main(["stubs", "ui", "--check"]) == 1


# ---------- contrib ----------

def test_contrib_components():
    from astrea.contrib import Breadcrumbs, CsrfInput, FormField, Pagination, Picture, SeoHead, Toast, Toasts

    head = render_html(SeoHead(title="Кеды", description="Лучшие", canonical="https://s.example/p", image="https://s.example/i.jpg",
                               alternates={"en": "https://s.example/en/p"}, json_ld={"@type": "Product", "name": "Кеды"}))
    assert head.select_one("title").text == "Кеды" and head.select_one("link[rel=canonical]").get("href") == "https://s.example/p"
    assert head.select_one("meta[property='og:image']") and head.select_one("link[hreflang=en]")
    assert '"@type":"Product"' in head.select_one("script[type='application/ld+json']").text
    crumbs = render_str(Breadcrumbs(items=[("Каталог", "/products"), ("Кеды", None)], base_url="https://s.example"))
    dom = parse(crumbs)
    assert dom.select_one("nav ol li a").get("href") == "/products" and dom.select_one("li[aria-current=page]").text == "Кеды"
    assert '"item":"https://s.example/products"' in crumbs
    pages = parse(render_str(Pagination(page=5, pages=10, url=lambda n: f"/p?page={n}")))
    assert [n.text for n in pages.select("a.page, span.page-current, span.page-gap")] == \
        ["1", "…", "3", "4", "5", "6", "7", "…", "10"]
    assert pages.select_one("a[rel=prev]").get("href") == "/p?page=4"
    assert render_str(Pagination(page=1, pages=1, url=str)) == ""
    img = parse(render_str(Picture(src=lambda w: f"/img/{w}.jpg", alt="a", widths=[320, 640], sizes="50vw",
                                   width=640, height=480))).select_one("img")
    assert img.get("srcset") == "/img/320.jpg 320w, /img/640.jpg 640w" and img.get("src") == "/img/640.jpg"
    assert img.get("loading") == "lazy"
    assert 'hx-swap-oob="beforeend:#toasts"' in render_str(Toast(message="Готово", level="success"))
    assert render_str(Toasts()) == '<div id="toasts" class="toasts" aria-live="polite"></div>'

    class Ctx:
        csrf_token = "t"

    assert render_str(CsrfInput(), ctx=Ctx()) == '<input type="hidden" name="csrf_token" value="t">'
    from pydantic import BaseModel, Field

    class M(BaseModel):
        email: str = Field(min_length=3, title="E-mail")

    field = parse(render_str(FormField(field=Form.bind(M, {"email": "a"})["email"], input_type="email")))
    assert field.select_one("div.field.field-invalid label[for=email]").text == "E-mail"
    assert field.select_one("input[type=email][aria-invalid=true]") and field.select_one("p.field-error#email-error")
