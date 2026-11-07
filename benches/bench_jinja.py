"""Astrea vs Jinja2: скорость рендера на сопоставимых шаблонах + время компиляции.

Запуск (только release-сборка): .venv/bin/python benches/bench_jinja.py
Шаблоны Astrea — в benches/bench_views, данные и шаблоны Jinja2 — здесь;
перед замером проверяется, что разметка обоих движков совпадает.
"""

import os
import statistics
import sys
import time
from dataclasses import dataclass, field

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)

import jinja2  # noqa: E402

import astrea  # noqa: E402
from astrea import render_str  # noqa: E402
from astrea import loader  # noqa: E402

# ---------- data ----------


@dataclass(frozen=True, slots=True)
class Product:
    id: int
    slug: str
    name: str
    price: int
    stock: int
    brand: str

    @property
    def in_stock(self) -> bool:
        return self.stock > 0


@dataclass
class Cart:
    items: dict[int, int] = field(default_factory=dict)

    @property
    def product_ids(self) -> set[int]:
        return set(self.items)

    @property
    def total_qty(self) -> int:
        return sum(self.items.values())

    @property
    def total_price(self) -> int:
        return sum(q * 1000 for q in self.items.values())

    def qty_of(self, product_id: int) -> int:
        return self.items.get(product_id, 0)


BRANDS = ["Nike", "Adidas", "New Balance", "Asics", "Puma", "Salomon"]
p50 = [
    Product(i + 1, f"model-{i + 1}", f"{BRANDS[i % 6]} Model {i}", 4_990 + (i * 730) % 18_000,
            0 if i % 9 == 4 else 1 + (i * 7) % 20, BRANDS[i % 6])
    for i in range(50)
]
p1 = p50[0]
cart = Cart({1: 2, 5: 1, 9: 3})

# ---------- astrea components ----------

from bench_views import BuyButton, CartBadge, ProductList  # noqa: E402

listing50 = lambda: ProductList(products=p50, cart=cart, has_more=True)  # noqa: E731

# ---------- jinja2 equivalents ----------

env = jinja2.Environment(
    loader=jinja2.DictLoader({
        "list.html": """\
{% for p in products %}<article class="card">
    <a class="card-img" href="/products/{{ p.slug }}">
      <span class="card-brand">{{ p.brand }}</span>
    </a>
    <h2><a href="/products/{{ p.slug }}">{{ p.name }}</a></h2>
    <p class="price">{{ "{:,.0f}".format(p.price) }} ₽</p>
    <button id="buy-btn-{{ p.id }}"
               class="btn{% if p.id in cart.product_ids %} in-cart{% endif %}"
               hx-post="/cart/add/{{ p.id }}"
               hx-target="this"
               hx-swap="outerHTML"
               {% if not p.in_stock %}disabled{% endif %}>
  {%- if not p.in_stock %}Нет в наличии
  {%- elif p.id in cart.product_ids %}✓ В корзине ({{ cart.qty_of(p.id) }})
  {%- else %}В корзину{% endif %}</button>
  </article>{% endfor %}
{% if has_more %}<div class="scroll-trigger" hx-get="/products?page=2" hx-trigger="revealed" hx-target="this" hx-swap="outerHTML">
    <a href="/products?page=2">Показать ещё</a>
  </div>{% endif %}""",
        "btn.html": """\
<button id="buy-btn-{{ p.id }}" class="btn{% if p.id in cart.product_ids %} in-cart{% endif %}"
        hx-post="/cart/add/{{ p.id }}" hx-target="this" hx-swap="outerHTML"
        {% if not p.in_stock %}disabled{% endif %}>
{%- if not p.in_stock %}Нет в наличии
{%- elif p.id in cart.product_ids %}✓ В корзине ({{ cart.qty_of(p.id) }})
{%- else %}В корзину{% endif %}</button>""",
        "badge.html": """\
<a id="cart-badge" href="/cart" class="cart-link"{% if oob %} hx-swap-oob="true"{% endif %}>
  Корзина: {{ cart.total_qty }} шт. ({{ "{:,.0f}".format(cart.total_price) }} ₽)
</a>""",
        "table.html": """\
<table>{% for row in rows %}<tr>{% for c in row %}<td>{{ c }}</td>{% endfor %}</tr>{% endfor %}</table>""",
    }),
    autoescape=True,
)

j_list = env.get_template("list.html")
j_btn = env.get_template("btn.html")
j_badge = env.get_template("badge.html")
j_table = env.get_template("table.html")


def bench(name, fn, n=1000, warmup=100):
    for _ in range(warmup):
        fn()
    # a few rounds, take best median
    ts = []
    for _ in range(7):
        t0 = time.perf_counter_ns()
        for _ in range(n):
            fn()
        ts.append((time.perf_counter_ns() - t0) / n)
    med = statistics.median(ts) / 1000  # µs
    print(f"{name:52s} {med:9.1f} µs")
    return med


def same(a_html, j_html, what):
    """Both engines must produce the same markup (modulo whitespace)."""
    if "".join(a_html.split()) != "".join(j_html.split()):
        raise SystemExit(f"output mismatch in scenario: {what}")


print(f"python {sys.version.split()[0]}, jinja2 {jinja2.__version__}\n")

# 1. Catalog list, 50 products (spec target: <= 80 µs)
same(render_str(listing50()), j_list.render(products=p50, cart=cart, has_more=True), "ProductList")
a = bench("astrea: ProductList, 50 товаров", lambda: render_str(listing50()))
j = bench("jinja2:  то же (list.html)", lambda: j_list.render(products=p50, cart=cart, has_more=True))
print(f"  -> astrea {j / a:.1f}x быстрее\n")

# 2. Small component (full render of one component)
same(render_str(BuyButton(product=p1, cart=cart)), j_btn.render(p=p1, cart=cart), "BuyButton")
a = bench("astrea: BuyButton", lambda: render_str(BuyButton(product=p1, cart=cart)), n=5000)
j = bench("jinja2:  то же (btn.html)", lambda: j_btn.render(p=p1, cart=cart), n=5000)
print(f"  -> astrea {j / a:.1f}x быстрее\n")

# 3. HTMX response of two small components (spec target: <= 10 µs)
same(
    render_str(BuyButton(product=p1, cart=cart), CartBadge(cart=cart, oob=True)),
    j_btn.render(p=p1, cart=cart) + j_badge.render(cart=cart, oob=True),
    "htmx",
)
a = bench("astrea: HTMX-ответ BuyButton + CartBadge(oob)",
          lambda: render_str(BuyButton(product=p1, cart=cart), CartBadge(cart=cart, oob=True)), n=5000)
j = bench("jinja2:  то же", lambda: j_btn.render(p=p1, cart=cart) + j_badge.render(cart=cart, oob=True), n=5000)
print(f"  -> astrea {j / a:.1f}x быстрее\n")

# 4. Table 1000 x 10 (spec target: <= 250 µs)
rows = [[f"c{r}_{i}" for i in range(10)] for r in range(1000)]

TABLE = """---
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
</table>
"""


def load(source, name):
    """Compile + execute a template the same way the import hook does."""
    return loader.load_source(source, f"{name}.astrea", name)


tbl_factory = load(TABLE, "Table1000")
tbl = tbl_factory(rows=rows)
same(render_str(tbl), j_table.render(rows=rows), "table str")
a = bench("astrea: таблица 1000x10", lambda: render_str(tbl), n=200)
j = bench("jinja2:  то же (table.html)", lambda: j_table.render(rows=rows), n=200)
print(f"  -> astrea {j / a:.1f}x быстрее\n")

# 5. Same table, int cells (non-str values in text)
int_rows = [[r * 10 + i for i in range(10)] for r in range(1000)]
tbl_int = tbl_factory(rows=int_rows)
same(render_str(tbl_int), j_table.render(rows=int_rows), "table int")
a = bench("astrea: таблица 1000x10, int-ячейки", lambda: render_str(tbl_int), n=200)
j = bench("jinja2:  то же (table.html, int)", lambda: j_table.render(rows=int_rows), n=200)
print(f"  -> astrea {j / a:.1f}x быстрее\n")

# 6. Compilation: a typical ~200-line template (target <= 2 ms) and a cold start of
#    100 templates (target <= 200 ms), both through the import-hook code path.
with open(os.path.join(HERE, "bench_views", "ProductList.astrea"), encoding="utf-8") as f:
    unit = f.read().split("---\n", 2)[2]
big = "---\nproducts: list\ncart: object\nhas_more: bool = False\nBuyButton: object = None\n---\n" + "\n".join(
    unit.replace("<BuyButton product=#(p) #(cart) />", f"<p>#({k})</p>") for k in range(9)
)
print(f"типичный шаблон: {big.count(chr(10))} строк")
bench("astrea: компиляция шаблона (~200 строк)", lambda: load(big, "Big"), n=50, warmup=5)
t0 = time.perf_counter()
for k in range(100):
    load(big.replace("card", f"card{k}"), f"Cold{k}")
print(f"{'astrea: холодный старт, 100 шаблонов':52s} {(time.perf_counter() - t0) * 1000:9.1f} ms")
