"""In-memory data: products, categories, carts and orders."""

from __future__ import annotations

import datetime as dt
import itertools
import threading
from dataclasses import dataclass, field
from decimal import Decimal


@dataclass(frozen=True, slots=True)
class Category:
    slug: str
    title: str


@dataclass(frozen=True, slots=True)
class Product:
    id: int
    slug: str
    name: str
    category: str
    price: Decimal
    stock: int
    brand: str
    description: str

    @property
    def in_stock(self) -> bool:
        return self.stock > 0


@dataclass
class CartItem:
    product: Product
    qty: int

    @property
    def total(self) -> Decimal:
        return self.product.price * self.qty


@dataclass
class Cart:
    items: dict[int, CartItem] = field(default_factory=dict)

    @property
    def product_ids(self) -> set[int]:
        return set(self.items)

    @property
    def total_qty(self) -> int:
        return sum(i.qty for i in self.items.values())

    @property
    def total_price(self) -> Decimal:
        return sum((i.total for i in self.items.values()), Decimal(0))

    def qty_of(self, product_id: int) -> int:
        item = self.items.get(product_id)
        return item.qty if item else 0

    def add(self, product: Product, qty: int = 1) -> None:
        if product.id in self.items:
            self.items[product.id].qty += qty
        else:
            self.items[product.id] = CartItem(product, qty)

    def remove(self, product_id: int) -> None:
        self.items.pop(product_id, None)

    def change_qty(self, product_id: int, delta: int) -> None:
        item = self.items.get(product_id)
        if not item:
            return
        item.qty += delta
        if item.qty <= 0:
            self.remove(product_id)


@dataclass(frozen=True, slots=True)
class Order:
    id: int
    items: tuple[CartItem, ...]
    total: Decimal
    name: str
    phone: str
    email: str
    address: str
    comment: str | None
    created_at: dt.datetime


CATEGORIES = [
    Category("run", "Беговые"),
    Category("street", "Уличные"),
    Category("basket", "Баскетбольные"),
    Category("trail", "Трейловые"),
]
BRANDS = ["Nike", "Adidas", "New Balance", "Asics", "Puma", "Salomon"]
_NAMES = [
    "Air Zoom", "Ultra Boost", "Fresh Foam", "Gel-Kayano", "Velocity Nitro",
    "Speedcross", "Pegasus", "Solar Glide", "FuelCell Rebel", "Novablast",
    "Deviate", "Sense Ride", "Cortez", "Forum Low", "990v6", "GT-2000",
    "RS-X", "XT-6", "Blazer Mid", "Campus 00s", "550", "Metaspeed",
]

#: sort key → (title, key function, reverse)
SORTS = {
    "popular": ("По популярности", lambda p: p.id, False),
    "price": ("Сначала дешевле", lambda p: p.price, False),
    "-price": ("Сначала дороже", lambda p: p.price, True),
}


def _gen_products() -> list[Product]:
    out = []
    for i in range(96):
        cat = CATEGORIES[i % len(CATEGORIES)]
        brand = BRANDS[i % len(BRANDS)]
        name = f"{brand} {_NAMES[i % len(_NAMES)]}"
        out.append(Product(
            id=i + 1,
            slug=f"{name.lower().replace(' ', '-')}-{i + 1}",
            name=name,
            category=cat.slug,
            price=Decimal(4_990 + (i * 730) % 18_000),
            stock=0 if i % 9 == 4 else 1 + (i * 7) % 20,
            brand=brand,
            description=f"{name} — модель категории «{cat.title.lower()}» от {brand}.",
        ))
    return out


PRODUCTS = _gen_products()
PRODUCTS_BY_ID = {p.id: p for p in PRODUCTS}
PRODUCTS_BY_SLUG = {p.slug: p for p in PRODUCTS}
CATEGORIES_BY_SLUG = {c.slug: c for c in CATEGORIES}

PER_PAGE = 12


def find_products(
    category: str = "",
    brands: tuple[str, ...] = (),
    max_price: int | None = None,
    sort: str = "popular",
    page: int = 1,
    per_page: int = PER_PAGE,
) -> tuple[list[Product], int]:
    """A page of products and the number of pages."""
    items = PRODUCTS
    if category:
        items = [p for p in items if p.category == category]
    if brands:
        items = [p for p in items if p.brand in brands]
    if max_price is not None:
        items = [p for p in items if p.price <= max_price]
    _, key, reverse = SORTS.get(sort, SORTS["popular"])
    items = sorted(items, key=key, reverse=reverse)
    pages = max(1, -(-len(items) // per_page))
    start = (page - 1) * per_page
    return items[start:start + per_page], pages


def get_product(product_id: int) -> Product | None:
    return PRODUCTS_BY_ID.get(product_id)


def get_product_by_slug(slug: str) -> Product | None:
    return PRODUCTS_BY_SLUG.get(slug)


def get_category(slug: str) -> Category | None:
    return CATEGORIES_BY_SLUG.get(slug)


def related_products(product: Product, limit: int = 4) -> list[Product]:
    return [p for p in PRODUCTS if p.category == product.category and p.id != product.id][:limit]


# ---------- carts and orders (keyed by the session cookie) ----------

_lock = threading.Lock()
_CARTS: dict[str, Cart] = {}
ORDERS: dict[int, Order] = {}
_order_ids = itertools.count(1001)


def get_cart(sid: str) -> Cart:
    with _lock:
        return _CARTS.setdefault(sid, Cart())


def place_order(cart: Cart, *, name: str, phone: str, email: str, address: str, comment: str | None) -> Order:
    with _lock:
        order = Order(
            id=next(_order_ids),
            items=tuple(CartItem(i.product, i.qty) for i in cart.items.values()),
            total=cart.total_price,
            name=name,
            phone=phone,
            email=email,
            address=address,
            comment=comment,
            created_at=dt.datetime.now(dt.UTC),
        )
        ORDERS[order.id] = order
        cart.items.clear()
    return order
