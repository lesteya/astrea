"""Component states for the gallery (`astrea preview app.stories:stories`) and tests."""

from app import db_helpers as _  # noqa: F401  (path bootstrap)
from app.ctx import AppCtx
from app.models import PRODUCTS, Cart
from app.site import i18n
from astrea.contrib import Pagination, Toast
from astrea.preview import Stories
from views import BuyButton, CartBadge, CartContent

stories = Stories("SneakerShop", ctx=AppCtx(i18n=i18n, csrf_token="preview"))

in_stock = next(p for p in PRODUCTS if p.in_stock)
sold_out = next(p for p in PRODUCTS if not p.in_stock)


def cart_with(*products, qty=1) -> Cart:
    cart = Cart()
    for p in products:
        cart.add(p, qty)
    return cart


stories.add("BuyButton/в наличии", lambda: BuyButton(product=in_stock))
stories.add("BuyButton/в корзине", lambda: BuyButton(product=in_stock, cart=cart_with(in_stock, qty=2)))
stories.add("BuyButton/нет в наличии", lambda: BuyButton(product=sold_out))
stories.add("CartBadge/пустая", lambda: CartBadge(cart=Cart()))
stories.add("CartBadge/3 товара", lambda: CartBadge(cart=cart_with(in_stock, qty=3)))
stories.add("CartContent/пустая", lambda: CartContent(cart=Cart()))
stories.add("CartContent/два товара", lambda: CartContent(cart=cart_with(*PRODUCTS[:2])))
stories.add("Pagination/середина", lambda: Pagination(page=5, pages=9, url=lambda n: f"?page={n}"))
stories.add("Toast/успех", lambda: Toast(message="Товар в корзине", level="success"))
