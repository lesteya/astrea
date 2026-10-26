"""Astrea vs Jinja2: скорость рендера на сопоставимых шаблонах."""

import statistics
import sys
import time

sys.path.insert(0, "example/shop")

import jinja2

import astrea
from astrea import render_str
from app.models import CATEGORIES, find_products, get_cart, Product

# ---------- data ----------

cart = get_cart("bench")


def products(n=50):
    items, _ = find_products(per_page=n)
    return items


# ---------- astrea components (same as in shop) ----------

from views import BuyButton, ProductList

# data is fetched once, outside the timed lambdas, for both engines
p50 = products(50)
p1 = p50[0]
listing50 = lambda: ProductList(products=p50, cart=cart, has_more=True)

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
        "table.html": """\
<table>{% for row in rows %}<tr>{% for c in row %}<td>{{ c }}</td>{% endfor %}</tr>{% endfor %}</table>""",
    }),
    autoescape=True,
)

j_list = env.get_template("list.html")
j_btn = env.get_template("btn.html")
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

# 2. Small component (spec: 2000 calls <= 400 µs => ~0.2 µs/call for component only;
#    here we count full render)
same(render_str(BuyButton(product=p1, cart=cart)), j_btn.render(p=p1, cart=cart), "BuyButton")
a = bench("astrea: BuyButton", lambda: render_str(BuyButton(product=p1, cart=cart)), n=5000)
j = bench("jinja2:  то же (btn.html)", lambda: j_btn.render(p=p1, cart=cart), n=5000)
print(f"  -> astrea {j / a:.1f}x быстрее\n")

# 3. Table 1000 x 10 (spec target: <= 250 µs)
rows = [[f"c{r}_{i}" for i in range(10)] for r in range(1000)]

src = """---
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
sys.path.insert(0, "tests")
from conftest import make_component

factory, _ = make_component(src, "Table1000")
tbl = factory(rows=rows)
same(render_str(tbl), j_table.render(rows=rows), "table str")
a = bench("astrea: таблица 1000x10", lambda: render_str(tbl), n=200)
j = bench("jinja2:  то же (table.html)", lambda: j_table.render(rows=rows), n=200)
print(f"  -> astrea {j / a:.1f}x быстрее\n")

# 4. Same table, int cells (non-str values in text)
int_rows = [[r * 10 + i for i in range(10)] for r in range(1000)]
tbl_int = factory(rows=int_rows)
same(render_str(tbl_int), j_table.render(rows=int_rows), "table int")
a = bench("astrea: таблица 1000x10, int-ячейки", lambda: render_str(tbl_int), n=200)
j = bench("jinja2:  то же (table.html, int)", lambda: j_table.render(rows=int_rows), n=200)
print(f"  -> astrea {j / a:.1f}x быстрее")
