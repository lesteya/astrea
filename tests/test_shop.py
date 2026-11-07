"""End-to-end tests of the demo shop (example/shop) through its HTTP API."""

import pathlib
import sys

import pytest

SHOP = pathlib.Path(__file__).resolve().parent.parent / "example" / "shop"


@pytest.fixture(scope="module")
def shop():
    sys.path.insert(0, str(SHOP))
    try:
        from app import main
        yield main
    finally:
        sys.path.remove(str(SHOP))


@pytest.fixture
def client(shop):
    from astrea.testing import HtmxClient

    c = HtmxClient(shop.app)
    c.client.get("/products")  # CSRF cookie
    return c


def test_catalog_page(client):
    r = client.client.get("/products")
    assert r.status_code == 200
    assert "content-security-policy" in r.headers and r.headers["vary"].startswith("HX-Request")
    assert "product:1" in r.headers["cache-tag"] and r.headers["etag"]
    from astrea.testing import parse

    dom = parse(r.text)
    assert len(dom.select("article.card")) == 12 and dom.select_one("nav.categories a.active").text == "Все"
    assert dom.select_one("article.card p.price").text.endswith("₽")
    assert dom.select_one("meta[name=htmx-config]") is not None
    assert dom.select_one("link[rel=stylesheet]").get("href").startswith("/static/app.css?v=")


def test_filters_partial_and_pagination(client):
    r = client.get("/products?brand=Nike&brand=Puma&sort=-price", target="grid")
    assert {n.text for n in r.select("span.card-brand")} == {"Nike", "Puma"}
    assert r.select_one("main") is None  # only the list
    prices = [n.text for n in r.select("p.price")]
    assert prices == sorted(prices, key=lambda s: -int("".join(c for c in s if c.isdigit())))
    trigger = r.select_one(".scroll-trigger")
    assert trigger is None or "brand=Nike" in trigger.get("hx-get")


def test_add_to_cart_csrf_and_oob(client):
    assert client.client.post("/cart/add/1").status_code == 403  # no CSRF header
    r = client.post("/cart/add/1", target="buy-btn-1")
    assert r.status_code == 200 and r.select_one("#buy-btn-1").text.startswith("✓ В корзине")
    assert "1 товар" in r.oob["cart-badge"].text
    assert r.select_one("[hx-swap-oob^=beforeend] .toast-success") is not None
    assert r.trigger() == '{"cart:updated":{"qty":1}}'
    state = client.get("/fragments/state?ids=1,2")
    assert set(state.oob) == {"cart-badge", "buy-btn-1"}


def test_product_page_json_ld_and_404(client):
    r = client.client.get("/products")
    from astrea.testing import parse

    href = parse(r.text).select_one("article.card h2 a").get("href")
    page = parse(client.client.get(href).text)
    ld = [s.text for s in page.select("script[type='application/ld+json']")]
    assert any('"@type":"Product"' in s and '"priceCurrency":"RUB"' in s for s in ld)
    assert any('"@type":"BreadcrumbList"' in s for s in ld)
    missing = client.client.get("/products/no-such-thing")
    assert missing.status_code == 404 and "Страница не найдена" in missing.text


def test_checkout_flow(client, shop):
    client.post("/cart/add/2")
    form = client.client.get("/checkout")
    assert form.status_code == 200 and 'name="csrf_token"' in form.text
    bad = client.post("/checkout", data={"name": "A", "phone": "x", "email": "nope", "address": "short"})
    assert bad.status_code == 422
    assert bad.select_one("#name-error").text == "Не короче 2 символов"
    assert bad.select_one("input#email").get("aria-invalid") == "true"
    ok = client.post("/checkout", data={"name": "Иван Петров", "phone": "+7 999 123 45 67",
                                         "email": "ivan@example.com", "address": "Москва, ул. Тверская, 1"})
    assert ok.status_code == 204
    url = ok.headers["hx-redirect"]
    order = client.client.get(url)
    assert "оформлен" in order.text and "Иван Петров" in order.text
    oid, email = shop.OUTBOX[-1]
    assert url.endswith(str(oid)) and email.subject == f"Заказ №{oid} оформлен"
    assert f'href="http://testserver/orders/{oid}"' in email.html and "Итого" in email.text
    assert client.client.get(url + "/email").status_code == 200


def test_stories_render(shop):
    from app.stories import stories

    rendered = stories.render_all()
    assert len(rendered) == len(stories) and "Корзина: 3 товара" in rendered["CartBadge/3 товара"]


def test_shop_templates_check(shop):
    from astrea.cli import check

    assert check([SHOP / "views"]) == 0
