"""SneakerShop — магазин на Astrea + FastAPI + HTMX. Данные: моки в памяти."""

import secrets

from fastapi import FastAPI, HTTPException, Request, Response
from fastapi.responses import HTMLResponse
from fastapi.staticfiles import StaticFiles

import astrea
from app import db_helpers as _  # noqa: F401  (path bootstrap)
from app.ctx import AppCtx
from app.models import CATEGORIES, get_cart, find_products, get_product
from views import (
    BuyButton,
    CartBadge,
    CartContent,
    CartPage,
    CatalogPage,
    ProductList,
)

app = FastAPI()
app.mount("/static", StaticFiles(directory="static"), name="static")

# Один URL отдаёт и страницу, и фрагмент — кеш должен различать оба варианта
VARY = {"Vary": "HX-Request, HX-History-Restore-Request"}

SESSION_COOKIE = "sid"


def render(*parts, ctx=None, status_code=200, headers=None):
    return HTMLResponse(
        astrea.render_bytes(*parts, ctx=ctx),
        status_code=status_code,
        headers=headers,
    )


def is_htmx_partial(request: Request) -> bool:
    return (
        request.headers.get("HX-Request") == "true"
        and request.headers.get("HX-History-Restore-Request") != "true"
    )


def get_sid(request: Request) -> tuple[str, bool]:
    sid = request.cookies.get(SESSION_COOKIE)
    return (sid, False) if sid else (secrets.token_hex(16), True)


def ctx_of(request: Request) -> AppCtx:
    return AppCtx(csrf_token=request.cookies.get("csrf", "demo-token"))


@app.get("/")
def index():
    from fastapi.responses import RedirectResponse

    return RedirectResponse("/products")


@app.get("/products")
def list_products(
    request: Request,
    category: str = "",
    max_price: int | None = None,
    page: int = 1,
):
    sid, new = get_sid(request)
    cart = get_cart(sid)
    items, has_more = find_products(category=category, max_price=max_price, page=page)
    listing = ProductList(
        products=items,
        cart=cart,
        category=category,
        max_price=max_price,
        page=page,
        has_more=has_more,
    )

    # Фильтр или бесконечный скролл — только список
    if is_htmx_partial(request):
        return render(listing, headers=VARY)

    # Поисковики, прямой заход, восстановление истории — полная страница
    resp = render(
        CatalogPage(
            cart=cart,
            categories=CATEGORIES,
            listing=listing,
            category=category,
            max_price=max_price,
        ),
        ctx=ctx_of(request),
        headers=VARY,
    )
    if new:
        resp.set_cookie(SESSION_COOKIE, sid, httponly=True)
    return resp


@app.post("/cart/add/{product_id}")
def add_to_cart(request: Request, product_id: int):
    cart = get_cart(get_sid(request)[0])
    product = get_product(product_id)
    if product is None:
        raise HTTPException(404)
    cart.add(product)

    # Одним ответом обновляем кнопку и счётчик в шапке (HX OOB swap)
    return render(
        BuyButton(product=product, cart=cart),
        CartBadge(cart=cart, oob=True),
    )


@app.get("/cart")
def cart_page(request: Request):
    cart = get_cart(get_sid(request)[0])
    return render(CartPage(cart=cart), ctx=ctx_of(request))


@app.post("/cart/qty/{product_id}")
def change_qty(request: Request, product_id: int, delta: int):
    cart = get_cart(get_sid(request)[0])
    cart.change_qty(product_id, delta)
    return render(
        CartContent(cart=cart),
        CartBadge(cart=cart, oob=True),
    )


@app.post("/cart/remove/{product_id}")
def remove_from_cart(request: Request, product_id: int):
    cart = get_cart(get_sid(request)[0])
    cart.remove(product_id)
    return render(
        CartContent(cart=cart),
        CartBadge(cart=cart, oob=True),
    )


@app.post("/cart/checkout")
def checkout(request: Request):
    sid, _ = get_sid(request)
    cart = get_cart(sid)
    cart.items.clear()
    return render(
        CartContent(cart=cart),
        CartBadge(cart=cart, oob=True),
        astrea.raw('<p class="order-ok">Заказ оформлен! Спасибо за покупку.</p>'),
    )
