"""SneakerShop — магазин на Astrea + FastAPI + HTMX. Данные: моки в памяти."""

import secrets
from typing import Annotated

from fastapi import FastAPI, HTTPException, Request, Response
from fastapi.responses import HTMLResponse
from fastapi.staticfiles import StaticFiles
from pydantic import BeforeValidator

import astrea
from app import db_helpers as _  # noqa: F401  (path bootstrap)
from app.ctx import AppCtx
from app.models import (
    CATEGORIES,
    get_cart,
    find_products,
    get_category,
    get_product,
    get_product_by_slug,
    related_products,
)
from views import (
    BuyButton,
    CartBadge,
    CartContent,
    CartPage,
    CatalogPage,
    ProductList,
    ProductPage,
)

app = FastAPI()
app.mount("/static", StaticFiles(directory="static"), name="static")

# Один URL отдаёт и страницу, и фрагмент — кеш должен различать оба варианта
VARY = {"Vary": "HX-Request, HX-Boosted, HX-History-Restore-Request"}
CACHEABLE = {"Cache-Control": "private, max-age=60"}
NO_STORE = {"Cache-Control": "no-store"}

SESSION_COOKIE = "sid"

EmptyStrToNone = BeforeValidator(lambda v: None if v == "" else v)


def render(*parts, ctx=None, status_code=200, headers=None):
    return HTMLResponse(
        astrea.render_bytes(*parts, ctx=ctx),
        status_code=status_code,
        headers=headers,
    )


def is_htmx_partial(request: Request) -> bool:
    return (
        request.headers.get("HX-Request") == "true"
        and request.headers.get("HX-Boosted") != "true"
        and request.headers.get("HX-History-Restore-Request") != "true"
    )


def remember_sid(resp: HTMLResponse, sid: str, new: bool) -> HTMLResponse:
    if new:
        resp.set_cookie(SESSION_COOKIE, sid, httponly=True)
    return resp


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
    max_price: Annotated[int | None, EmptyStrToNone] = None,
    page: int = 1,
):
    items, has_more = find_products(category=category, max_price=max_price, page=page)
    listing = ProductList(
        products=items,
        category=category,
        max_price=max_price,
        page=page,
        has_more=has_more,
    )

    # Фильтр или бесконечный скролл — только список
    if is_htmx_partial(request):
        return render(listing, headers=CACHEABLE | VARY)

    # Поисковики, прямой заход, восстановление истории — полная страница
    return render(
        CatalogPage(
            categories=CATEGORIES,
            listing=listing,
            category=category,
            max_price=max_price,
        ),
        ctx=ctx_of(request),
        headers=CACHEABLE | VARY,
    )


@app.get("/products/{slug}")
def product_page(request: Request, slug: str):
    product = get_product_by_slug(slug)
    if product is None:
        raise HTTPException(404)
    return render(
        ProductPage(
            product=product,
            category=get_category(product.category),
            related=related_products(product),
        ),
        ctx=ctx_of(request),
        headers=CACHEABLE,
    )


@app.get("/fragments/state")
def page_state(request: Request, ids: str = ""):
    sid, new = get_sid(request)
    cart = get_cart(sid)
    wanted = {int(i) for i in ids.split(",")[:100] if i.isdigit()}
    in_cart = [cart.items[pid].product for pid in sorted(wanted & cart.product_ids)]
    return remember_sid(
        render(
            CartBadge(cart=cart, oob=True),
            *(BuyButton(product=p, cart=cart, oob=True) for p in in_cart),
            headers=NO_STORE,
        ),
        sid,
        new,
    )


@app.post("/cart/add/{product_id}")
def add_to_cart(request: Request, product_id: int):
    sid, new = get_sid(request)
    cart = get_cart(sid)
    product = get_product(product_id)
    if product is None:
        raise HTTPException(404)
    cart.add(product)

    # Одним ответом обновляем кнопку и счётчик в шапке (HX OOB swap)
    return remember_sid(
        render(
            BuyButton(product=product, cart=cart),
            CartBadge(cart=cart, oob=True),
        ),
        sid,
        new,
    )


@app.get("/cart")
def cart_page(request: Request):
    cart = get_cart(get_sid(request)[0])
    return render(CartPage(cart=cart), ctx=ctx_of(request), headers=NO_STORE)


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
