# Тестирование и галерея компонентов

## Зачем тестировать шаблоны

Шаблоны ломаются незаметно: переименовали поле модели — и кнопка «Купить»
пропала со страницы товара; поменяли условие — и «Нет в наличии» показывается
у всех товаров. Тест на компонент пишется за минуту и ловит это до
покупателей.

```bash
uv pip install -p .venv/bin/python pytest httpx
```

## Проверка HTML через селекторы

Сравнивать HTML строками неудобно: лишний пробел — и тест падает.
`render_html` рендерит компонент и разбирает результат в дерево, по которому
ищут элементы **CSS-селекторами** — так же, как в CSS:

```python title="tests/test_buy_button.py"
from astrea.testing import render_html
from views import BuyButton


def test_in_stock(product):
    dom = render_html(BuyButton(product=product))
    button = dom.select_one("button.btn")
    assert button.text == "В корзину"
    assert button.get("hx-post") == f"/cart/add/{product.id}"
    assert button.get("disabled") is None


def test_sold_out(sold_out_product):
    button = render_html(BuyButton(product=sold_out_product)).select_one("button")
    assert button.text == "Нет в наличии"
    assert "disabled" in button.attrs
```

| Селектор | Найдёт |
| :--- | :--- |
| `button`, `.btn`, `#cart-badge` | по тегу, классу, id |
| `button.btn.in-cart` | всё сразу |
| `[disabled]`, `[href="/cart"]`, `[href^="/products"]` | по атрибуту (есть, равен, начинается с) |
| `nav a`, `ul > li` | потомок, прямой потомок |
| `h1, h2` | любой из |

У найденного элемента: `.text` (текст без лишних пробелов), `.get("attr")`,
`.attrs`, `.classes`, `.id`, `.select(...)` внутри него.

!!! tip "Заблокированные ссылки ловятся сами"
    `render_html` падает, если в выводе есть `about:invalid#astrea-blocked` —
    значит, где-то получилась опасная или сломанная ссылка.

## Контекст в тестах

```python
from app.ctx import AppCtx
from astrea.i18n import I18n

ctx = AppCtx(i18n=I18n("ru"), csrf_token="test")
dom = render_html(CartBadge(cart=cart), ctx=ctx)
assert dom.select_one("#cart-badge").text == "Корзина: 3 товара · 12 990 ₽"
```

## Снапшоты

Снапшот — сохранённый эталонный HTML: при первом запуске он записывается в
файл, дальше тест сравнивает с ним и показывает разницу. Удобно для больших
компонентов, где проверять каждый элемент долго.

```python title="tests/conftest.py"
pytest_plugins = ["astrea.testing"]
```

```python
def test_product_card(astrea_snapshot, product):
    astrea_snapshot(render_str(ProductCard(product=product)))
```

Файлы лежат в `tests/__snapshots__/`. Изменили компонент намеренно — обновите
эталоны:

```bash
ASTREA_UPDATE_SNAPSHOTS=1 .venv/bin/python -m pytest
```

## Тесты целиком: HtmxClient

`HtmxClient` отправляет запросы к приложению так, как это делает HTMX
(с заголовками `HX-Request`, `HX-Target` и CSRF-токеном), и разбирает ответ:

```python title="tests/test_cart.py"
from astrea.testing import HtmxClient
from app.main import app


def test_add_to_cart():
    client = HtmxClient(app)
    client.client.get("/products")                       # получить cookie с CSRF-токеном

    r = client.post("/cart/add/1", target="buy-btn-1")
    assert r.status_code == 200
    assert r.select_one("#buy-btn-1").text.startswith("✓ В корзине")
    assert "1 товар" in r.oob["cart-badge"].text         # out-of-band фрагменты по id
    assert r.trigger() == '{"cart:updated":{"qty":1}}'   # заголовок HX-Trigger
```

- `r.oob` — элементы с `hx-swap-oob`, по `id`;
- `r.main` — остальные элементы верхнего уровня;
- `client.client` — обычный `TestClient` Starlette для запросов без HTMX.

## Галерея состояний

У компонента много состояний: товар в наличии, нет в наличии, уже в
корзине, со скидкой. Чтобы дизайнер или вы сами могли посмотреть их все на
одной странице — без того, чтобы собирать корзину руками, — опишите их как
«истории»:

```python title="app/stories.py"
from astrea.preview import Stories
from app.ctx import AppCtx
from views import BuyButton, CartBadge

stories = Stories("SneakerShop", ctx=AppCtx(i18n=i18n))

stories.add("BuyButton/в наличии", lambda: BuyButton(product=in_stock))
stories.add("BuyButton/нет в наличии", lambda: BuyButton(product=sold_out))
stories.add("BuyButton/в корзине", lambda: BuyButton(product=in_stock, cart=cart_with(in_stock)))
stories.add("CartBadge/3 товара", lambda: CartBadge(cart=cart_with(in_stock, qty=3)))
```

Посмотреть в браузере:

```bash
.venv/bin/astrea preview app.stories:stories        # http://127.0.0.1:8001
```

И один тест, который рендерит все состояния — дешёвая проверка, что ни один
компонент не сломан:

```python
def test_all_stories_render():
    from app.stories import stories
    stories.render_all()
```

Если история падает, в ошибке будет её название.
