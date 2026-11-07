"""SneakerShop — demo shop on Astrea + FastAPI + HTMX (in-memory data)."""

import importlib.util
import secrets
from typing import Annotated

from fastapi import FastAPI, HTTPException, Query, Request
from fastapi.responses import HTMLResponse, RedirectResponse, Response
from pydantic import BeforeValidator
from starlette.middleware import Middleware

from app import db_helpers as _  # noqa: F401  (path bootstrap)
from app.forms import Checkout
from app.models import (
    CATEGORIES,
    ORDERS,
    find_products,
    get_cart,
    get_category,
    get_product,
    get_product_by_slug,
    place_order,
    related_products,
)
from app.site import STATIC_DIR, assets, templates
from astrea import htmx
from astrea.contrib import Toast
from astrea.email import render_email
from astrea.forms import RU_MESSAGES, Form
from astrea.htmx import oob
from astrea.starlette import CSPMiddleware, CSRFMiddleware, EarlyHintsMiddleware, StaticFiles
from views import (
    BuyButton,
    CartBadge,
    CartContent,
    CartPage,
    CatalogPage,
    CheckoutPage,
    ErrorPage,
    NotFoundPage,
    OrderEmail,
    OrderPage,
    ProductList,
    ProductPage,
)

# Catalog and product pages are the same for everyone: cacheable. Personal
# state (cart badge, "in cart" buttons) comes from /fragments/state.
CACHEABLE = {"Cache-Control": "private, max-age=60"}
NO_STORE = {"Cache-Control": "no-store"}
SESSION_COOKIE = "sid"

#: sent e-mails (a real shop hands them to SMTP / a queue)
OUTBOX: list = []

EmptyStrToNone = BeforeValidator(lambda v: None if v == "" else v)


def preload_links() -> list[str]:
    return [assets.preload("app.css", "style"), assets.preload("htmx.min.js", "script")]


app = FastAPI(
    middleware=[
        Middleware(CSRFMiddleware, secure=False),  # secure=True behind HTTPS
        Middleware(CSPMiddleware),
        Middleware(EarlyHintsMiddleware, links=preload_links),
    ],
    exception_handlers=templates.exception_handlers(
        not_found=lambda request, exc: NotFoundPage(path=request.url.path),
        server_error=lambda request, exc: ErrorPage(),
    ),
)
app.mount("/static", StaticFiles(directory=STATIC_DIR), name="static")


def get_sid(request: Request) -> tuple[str, bool]:
    sid = request.cookies.get(SESSION_COOKIE)
    return (sid, False) if sid else (secrets.token_hex(16), True)


def remember_sid(resp: Response, sid: str, new: bool) -> Response:
    if new:
        resp.set_cookie(SESSION_COOKIE, sid, httponly=True, samesite="lax")
    return resp


@app.get("/")
def index():
    return RedirectResponse("/products")


@app.get("/products")
def list_products(
    request: Request,
    category: str = "",
    brand: Annotated[list[str] | None, Query()] = None,
    max_price: Annotated[int | None, EmptyStrToNone] = None,
    sort: str = "popular",
    page: int = 1,
):
    items, pages = find_products(category=category, brands=tuple(brand or ()), max_price=max_price, sort=sort, page=page)
    listing = ProductList(products=items, page=page, pages=pages)
    # filters and infinite scroll: only the list
    if templates.htmx(request).partial:
        return templates.render(request, listing, headers=CACHEABLE)
    # search engines, direct visits, boosted navigation, history restore: the page
    page_ = CatalogPage(categories=CATEGORIES, listing=listing, category=category)
    return templates.render(request, page_, headers=CACHEABLE)


@app.get("/products/{slug}")
def product_page(request: Request, slug: str):
    product = get_product_by_slug(slug)
    if product is None:
        raise HTTPException(404)
    page_ = ProductPage(product=product, category=get_category(product.category), related=related_products(product))
    return templates.render(request, page_, headers=CACHEABLE)


@app.get("/fragments/state")
def page_state(request: Request, ids: str = ""):
    sid, new = get_sid(request)
    cart = get_cart(sid)
    wanted = {int(i) for i in ids.split(",")[:100] if i.isdigit()}
    in_cart = [cart.items[pid].product for pid in sorted(wanted & cart.product_ids)]
    parts = [oob(CartBadge(cart=cart)), *(oob(BuyButton(product=p, cart=cart)) for p in in_cart)]
    return remember_sid(templates.render(request, *parts, headers=NO_STORE), sid, new)


@app.post("/cart/add/{product_id}")
def add_to_cart(request: Request, product_id: int):
    sid, new = get_sid(request)
    cart = get_cart(sid)
    product = get_product(product_id)
    if product is None:
        raise HTTPException(404)
    cart.add(product)
    # one response: the button, the badge (out of band) and a notification
    resp = templates.render(
        request,
        BuyButton(product=product, cart=cart),
        oob(CartBadge(cart=cart)),
        Toast(message=f"«{product.name}» в корзине", level="success"),
        headers=NO_STORE | htmx.trigger({"cart:updated": {"qty": cart.total_qty}}),
    )
    return remember_sid(resp, sid, new)


@app.get("/cart")
def cart_page(request: Request):
    cart = get_cart(get_sid(request)[0])
    return templates.render(request, CartPage(cart=cart), headers=NO_STORE)


def _cart_update(request: Request):
    cart = get_cart(get_sid(request)[0])
    return templates.render(request, CartContent(cart=cart), oob(CartBadge(cart=cart)), headers=NO_STORE)


@app.post("/cart/qty/{product_id}")
def change_qty(request: Request, product_id: int, delta: int):
    get_cart(get_sid(request)[0]).change_qty(product_id, delta)
    return _cart_update(request)


@app.post("/cart/remove/{product_id}")
def remove_from_cart(request: Request, product_id: int):
    get_cart(get_sid(request)[0]).remove(product_id)
    return _cart_update(request)


@app.get("/checkout")
def checkout_form(request: Request):
    cart = get_cart(get_sid(request)[0])
    if not cart.items:
        return RedirectResponse("/cart", status_code=303)
    form = Form(Checkout, messages=RU_MESSAGES)
    return templates.render(request, CheckoutPage(form=form, cart=cart), headers=NO_STORE)


@app.post("/checkout")
async def checkout(request: Request):
    cart = get_cart(get_sid(request)[0])
    form = Form.bind(Checkout, await request.form(), messages=RU_MESSAGES)
    if not cart.items:
        form.add_error("__all__", "Корзина пуста")
    if not form.ok:
        page_ = CheckoutPage(form=form, cart=cart)
        return await templates.render_async(request, page_, status_code=422, headers=NO_STORE)
    order = place_order(cart, **form.value.model_dump())
    OUTBOX.append((order.id, render_email(
        OrderEmail(order=order),
        ctx=templates.ctx(request),
        base_url=str(request.base_url).rstrip("/"),
        inline_css=importlib.util.find_spec("css_inline") is not None,
    )))
    url = f"/orders/{order.id}"
    if templates.htmx(request).request:
        return Response(status_code=204, headers=htmx.redirect(url))
    return RedirectResponse(url, status_code=303)


@app.get("/orders/{order_id}")
def order_page(request: Request, order_id: int):
    order = ORDERS.get(order_id)
    if order is None:
        raise HTTPException(404)
    return templates.render(request, OrderPage(order=order), headers=NO_STORE)


@app.get("/orders/{order_id}/email", response_class=HTMLResponse)
def order_email(order_id: int):
    email = next((e for oid, e in OUTBOX if oid == order_id), None)
    if email is None:
        raise HTTPException(404)
    # the e-mail has inline styles: its own policy instead of the site one
    return HTMLResponse(email.html, headers={"Content-Security-Policy": "default-src 'none'; style-src 'unsafe-inline'"})
