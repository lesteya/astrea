# Astrea

Строгий и быстрый HTML-шаблонизатор для Python с ядром на Rust.

Файл `.astrea` — это компонент: сигнатура между `---` и тело на обычном Python,
в котором HTML-теги являются выражениями.

**`views/ProductCard.astrea`**

```python
---
product: object
---

return <article class="card" class:sold-out=#(not product.in_stock)>
  <h2><a href=#(t"/products/{product.slug}")>#(product.name)</a></h2>
</article>
```

- **Обычный Python вместо языка шаблонов.** Условия — `if`, циклы — `for`,
  форматирование — f-строки.
- **Компоненты с сигнатурой.** Забытый или лишний аргумент в вызове
  компонента — ошибка при импорте шаблона, с файлом и строкой.
- **Безопасность по умолчанию.** Текст экранируется, ссылки `javascript:`
  блокируются, в JS-атрибуты нельзя подставить строку.
- **Скорость.** Компилятор и рендер написаны на Rust: в
  [бенчмарке](#производительность) в 1,3–9 раз быстрее Jinja2.
- **FastAPI и HTMX.** Контекст запроса, CSRF, CSP, ETag, out-of-band фрагменты.
- **Понятные ошибки.** Трейсбек указывает на строку в `.astrea`, а не в
  сгенерированном коде.

## Содержание

[Установка](#установка) ·
[Быстрый старт](#быстрый-старт) ·
[Язык шаблонов](#язык-шаблонов) ·
[FastAPI и HTMX](#fastapi-и-htmx) ·
[Формы](#формы) ·
[Ссылки](#ссылки-и-параметры) ·
[Локализация](#локализация) ·
[Кеш](#кеширование) ·
[Безопасность](#безопасность) ·
[Тестирование](#тестирование) ·
[CLI и настройки](#cli-и-настройки) ·
[Модули](#что-входит) ·
[Разработка](#разработка)

## Установка

Нужен **Python 3.14 или новее**; free-threaded сборка (3.14t) поддерживается.

```bash
pip install astrea-hx
```

Пакет называется `astrea-hx`, а импортируется как `astrea`: имя `astrea` на
PyPI занято другим проектом.

Дополнительные зависимости ставятся по необходимости:

| Команда | Для чего |
| :--- | :--- |
| `pip install "astrea-hx[fastapi]"` | адаптер `astrea.starlette` (сам FastAPI ставится отдельно) |
| `pip install "astrea-hx[forms]"` | формы на Pydantic |
| `pip install "astrea-hx[i18n]"` | деньги, даты, переводы (Babel) |
| `pip install "astrea-hx[email]"` | инлайн CSS в письмах |
| `pip install "astrea-hx[otel]"` | метрики и трассировка OpenTelemetry |
| `pip install "astrea-hx[preview]"` | галерея компонентов |

## Быстрый старт

Создайте пакет `views` с пустым `__init__.py` и первым компонентом. Имя файла —
это имя компонента.

**`views/Hello.astrea`**

```python
---
"""Приветствие покупателя."""

name: str
excited: bool = False
---

mark = "!" if excited else "."
return <p class="greeting">Привет, #(name)#(mark)</p>
```

**`main.py`**

```python
import astrea  # подключает импорт файлов .astrea
from views import Hello

print(astrea.render_str(Hello(name="<Аня>", excited=True)))
```

Результат `python main.py`:

```html
<p class="greeting">Привет, &lt;Аня&gt;!</p>
```

Аргументы проверяются, как у функции:

```python
Hello()                   # TypeError: Hello: missing required arguments: name
Hello(name="Аня", age=3)  # TypeError: Hello: unexpected arguments: age
```

`render_str` возвращает строку, `render_bytes` — байты для HTTP-ответа.

## Язык шаблонов

### Значения

`#(...)` принимает любое выражение Python.

| Значение | В тексте | В атрибуте |
| :--- | :--- | :--- |
| `str`, числа, даты | текст с экранированием | `attr="значение"` |
| `None`, `False` | ничего | атрибута нет |
| `True` | ошибка | атрибут-флаг: `disabled` |
| `list` | каждый элемент по очереди | JSON |
| `dict` | ошибка | JSON |
| тег, компонент, `raw("<b>…</b>")` | HTML | — |

`raw()` отключает экранирование; передавайте в него только доверенный HTML.

### Атрибуты

В кавычках — всегда текст, в `#(...)` — всегда Python:

```html
<a class="btn" href=#(cart_url)>Корзина</a>
<button disabled=#(not product.in_stock)>В корзину</button>
<input #(value)>                                  <!-- то же, что value=#(value) -->
<div hx-vals=#({"id": product.id})></div>         <!-- словарь станет JSON -->
<div class="box" #(**extra)></div>                <!-- атрибуты из словаря -->
<article class="card" class:hit=#(is_hit) style:--discount=#(f"{discount}%")></article>
```

### Условия и циклы

`return` возвращает один результат, `yield` выдаёт части по очереди. Внутри
разметки Python пишется в блоке `#!python:`, который заканчивается вместе с
отступом.

**`views/BuyButton.astrea`**

```python
---
product: object
qty: int = 0
---

return <button id=#(f"buy-{product.id}") class="btn" class:in-cart=#(qty > 0)
        hx-post=#(t"/cart/add/{product.id}") hx-swap="outerHTML"
        disabled=#(not product.in_stock)>
  #!python:
    if not product.in_stock:
      return "Нет в наличии"
    elif qty:
      return f"В корзине: {qty}"
    else:
      return "В корзину"
</button>
```

**`views/ProductList.astrea`**

```python
---
from views import BuyButton

products: list
---

if not products:
  return <p class="empty">Товаров пока нет</p>

yield <h1>Каталог</h1>
for p in products:
  yield <article class="card">
    <h2><a href=#(t"/products/{p.slug}")>#(p.name)</a></h2>
    <BuyButton product=#(p) />
  </article>
```

Ещё из синтаксиса: `<>…</>` объединяет несколько тегов без обёртки, `#!raw:`
выводит блок как есть (CSS, JavaScript), `#! текст` — комментарий, который не
попадает в HTML.

### Компоненты и слоты

Компоненты импортируются в сигнатуре и используются как теги. Содержимое тега
попадает в параметр `children`.

**`views/Layout.astrea`**

```python
---
from astrea import Slot

title: str
children: Slot
---

return <>
  <!DOCTYPE html>
  <html lang="ru">
  <head>
    <title>#(title)</title>
    <script src="/static/htmx.min.js" defer></script>
  </head>
  <body hx-headers=#({"X-CSRF-Token": ctx.csrf_token})>
    <main>#(children)</main>
  </body>
  </html>
</>
```

**`views/CatalogPage.astrea`**

```python
---
from views import Layout, ProductList

products: list
---

return <Layout title="Каталог">
  <ProductList products=#(products) />
</Layout>
```

`ctx` — контекст рендера, доступный во всех компонентах без передачи
параметрами. В веб-приложении его создаёт адаптер.

`**attrs` принимает любые HTML-атрибуты, классы при этом сливаются:

**`views/Button.astrea`**

```python
---
from astrea import Slot

variant: str = "primary"
children: Slot
**attrs
---

return <button class=#(f"btn btn-{variant}") #(**attrs)>#(children)</button>
```

```python
Button(variant="danger", class_="mt-4", hx_delete="/cart/7", children="Удалить")
```

```html
<button class="btn btn-danger mt-4" hx-delete="/cart/7">Удалить</button>
```

Полное описание языка — в [спецификации](https://github.com/lesteya/astrea/blob/HEAD/shab.md).

## FastAPI и HTMX

Приложение ниже использует компоненты из предыдущих разделов. Кнопка «В корзину»
обновляется без перезагрузки: обработчик возвращает тот же `BuyButton`, что и
страница.

```bash
pip install "astrea-hx[fastapi]" fastapi uvicorn
```

**`app.py`**

```python
from dataclasses import dataclass

from fastapi import FastAPI, HTTPException, Request
from starlette.middleware import Middleware

from astrea.starlette import Astrea, CSRFMiddleware
from views import BuyButton, CatalogPage


@dataclass
class Product:
    id: int
    slug: str
    name: str
    in_stock: bool = True


PRODUCTS = {
    1: Product(1, "pegasus", "Nike Pegasus"),
    2: Product(2, "suede", "Puma Suede", in_stock=False),
}
cart: dict[int, int] = {}  # одна корзина на всех — только для примера

templates = Astrea()
# secure=False — для http://localhost; в продакшене уберите
app = FastAPI(middleware=[Middleware(CSRFMiddleware, secure=False)])


@app.get("/")
def catalog(request: Request):
    return templates.render(request, CatalogPage(products=list(PRODUCTS.values())))


@app.post("/cart/add/{product_id}")
def add_to_cart(request: Request, product_id: int):
    product = PRODUCTS.get(product_id)
    if product is None or not product.in_stock:
        raise HTTPException(404)
    cart[product_id] = cart.get(product_id, 0) + 1
    return templates.render(request, BuyButton(product=product, qty=cart[product_id]))
```

Запуск: `uvicorn app:app --reload`. Чтобы кнопка работала в браузере, положите
[htmx](https://htmx.org) в `static/htmx.min.js` и подключите каталог:

```python
from astrea.starlette import StaticFiles

app.mount("/static", StaticFiles(directory="static"), name="static")
```

`templates.render` передаёт компонентам контекст запроса и сам выставляет `ETag`
(с ответом 304) и `Vary` для HTMX. В `async def` используйте
`await templates.render_async(...)`: рендер выполнится в отдельном потоке.

Один ответ может обновить несколько мест страницы:

```python
from astrea.contrib import Toast
from astrea.htmx import oob

return templates.render(
    request,
    BuyButton(product=product, qty=1),   # замена кнопки
    oob(CartBadge(cart=cart)),           # счётчик в шапке, по его id
    Toast(message="Товар в корзине"),    # уведомление
)
```

Подробнее: [FastAPI](https://github.com/lesteya/astrea/blob/HEAD/docs/tutorial/07-fastapi.md),
[контекст запроса](https://github.com/lesteya/astrea/blob/HEAD/docs/tutorial/08-context.md),
[HTMX](https://github.com/lesteya/astrea/blob/HEAD/docs/tutorial/09-htmx.md).

## Формы

Правила проверки берутся из модели Pydantic и попадают и на сервер, и в
HTML-атрибуты.

**`forms.py`**

```python
from pydantic import BaseModel, Field


class Checkout(BaseModel):
    name: str = Field(min_length=2, max_length=80, title="Имя")
    email: str = Field(pattern=r"^[^@\s]+@[^@\s]+$", title="E-mail")
```

**`views/CheckoutPage.astrea`**

```python
---
from astrea.contrib import CsrfInput, FormField

form: object
---

return <form method="post" action="/checkout">
  <CsrfInput />
  <FormField field=#(form["name"]) />
  <FormField field=#(form["email"]) input_type="email" />
  <button type="submit">Оформить</button>
</form>
```

Обработчик (нужен пакет `python-multipart`):

```python
from astrea.forms import RU_MESSAGES, Form


@app.post("/checkout")
async def checkout(request: Request):
    form = Form.bind(Checkout, await request.form(), messages=RU_MESSAGES)
    if not form.ok:
        return templates.render(request, CheckoutPage(form=form), status_code=422)
    place_order(form.value)  # form.value — объект Checkout
    return RedirectResponse("/thanks", status_code=303)
```

Если имя слишком короткое, форма вернётся с введённым значением и ошибкой:

```html
<input type="text" name="name" id="name" value="А" required minlength="2" maxlength="80" aria-invalid="true" aria-describedby="name-error"><p class="field-error" id="name-error">Не короче 2 символов</p>
```

Подробнее — [формы](https://github.com/lesteya/astrea/blob/HEAD/docs/guide/forms.md).

## Ссылки и параметры

t-строки кодируют каждое значение по его месту в адресе. В URL-атрибутах они
работают сами, в Python-коде — через `url()`:

```python
from astrea import Query, url

slug, q, page = "nike/air max", "кеды&sort", 2
url(t"/products/{slug}")           # /products/nike%2Fair%20max
url(t"/search?q={q}&page={page}")  # /search?q=%D0%BA%D0%B5%D0%B4%D1%8B%26sort&page=2

filters = Query.parse("brand=nike&brand=puma&page=3")
filters.set(page=4).url("/products")              # /products?brand=nike&brand=puma&page=4
filters.toggle("brand", "puma").url("/products")  # /products?brand=nike&page=3
filters.without("page").url("/products")          # /products?brand=nike&brand=puma
```

Параметры текущего запроса доступны в шаблоне как `ctx.query`. Подробнее —
[ссылки](https://github.com/lesteya/astrea/blob/HEAD/docs/guide/urls.md).

## Локализация

```python
import datetime
from astrea.i18n import I18n, date, money, plural, set_default

set_default(I18n("ru", currency="RUB"))

money(12990)                                      # 12 990 ₽
plural(3, "{n} товар", "{n} товара", "{n} товаров")  # 3 товара
date(datetime.date(2026, 11, 3), "d MMMM")        # 3 ноября
```

Язык можно выбирать для каждого запроса через `ctx.i18n`. Переводы хранятся в
gettext, строки из `.astrea` извлекает `pybabel`. Подробнее —
[локализация](https://github.com/lesteya/astrea/blob/HEAD/docs/guide/i18n.md).

## Кеширование

Фрагменты, одинаковые для всех посетителей, можно кешировать в памяти или Redis:

```python
from astrea.cache import FragmentCache

fragments = FragmentCache(maxsize=512, ttl=300)
```

```html
<nav>#(fragments.fragment(("menu", "ru"), lambda: CategoryNav(items=load_categories())))</nav>
```

`load_categories()` вызывается только при промахе. Для CDN есть кеш-теги:
`tag(f"product:{p.id}")` в шаблоне попадает в заголовок `Cache-Tag`. Подробнее —
[кеширование](https://github.com/lesteya/astrea/blob/HEAD/docs/guide/caching.md).

## Безопасность

Работает без настройки:

- экранирование всех значений в тексте и атрибутах;
- проверка схем в `href`, `src`, `hx-get` и других URL-атрибутах: опасный адрес
  заменяется на `about:invalid#astrea-blocked`;
- атрибуты с кодом (`onclick`, `hx-on*`, `x-*`) принимают только данные —
  словарь или список, а строка вызывает `TypeError`.

Подключается отдельно:

- `CSRFMiddleware` и `<CsrfInput />`;
- `CSPMiddleware` с nonce в `ctx.csp_nonce`;
- `script_json(data)` — безопасный JSON внутри `<script>`.

Подробнее — [безопасность](https://github.com/lesteya/astrea/blob/HEAD/docs/guide/security.md).

## Тестирование

`render_html` разбирает вывод в дерево с поиском по CSS-селекторам. `HtmxClient`
отправляет запросы так же, как HTMX. Для клиента нужен пакет `httpx`.

**`test_shop.py`**

```python
from app import PRODUCTS, app
from astrea.testing import HtmxClient, render_html
from views import BuyButton


def test_sold_out():
    button = render_html(BuyButton(product=PRODUCTS[2])).select_one("button")
    assert button.text == "Нет в наличии"
    assert "disabled" in button.attrs


def test_add_to_cart():
    client = HtmxClient(app)
    client.client.get("/")  # получить cookie с CSRF-токеном
    response = client.post("/cart/add/1", target="buy-1")
    assert response.select_one("#buy-1").text == "В корзине: 1"
```

Есть также снапшоты и галерея состояний компонентов — см.
[тестирование](https://github.com/lesteya/astrea/blob/HEAD/docs/guide/testing.md).

## CLI и настройки

```bash
astrea check views                    # скомпилировать все шаблоны и проверить вызовы, для CI
astrea stubs views                    # .pyi с сигнатурами компонентов для IDE и mypy
astrea preview app.stories:stories    # галерея компонентов в браузере
```

Настройки задаются до импорта компонентов:

```python
import astrea

astrea.configure(
    debug=True,                      # опасная ссылка вызывает UnsafeURLError
    reload=True,                     # перечитывать изменённые шаблоны
    url_schemes=["tg", "whatsapp"],  # дополнительные схемы ссылок
)
```

То же можно указать в `[tool.astrea]` в `pyproject.toml` или переменными
окружения `ASTREA_DEBUG`, `ASTREA_RELOAD`, `ASTREA_URL_SCHEMES`. Подробнее —
[инструменты](https://github.com/lesteya/astrea/blob/HEAD/docs/guide/tooling.md).

## Что входит

| Модуль | Назначение |
| :--- | :--- |
| `astrea` | рендер, `raw`, `url`, `Query`, `script_json`, `@component`, `configure` |
| `astrea.starlette` | адаптер FastAPI/Starlette, CSRF, CSP, Early Hints, статика, страницы ошибок |
| `astrea.htmx` | заголовки `HX-*`, `oob()` |
| `astrea.forms` | формы на Pydantic |
| `astrea.i18n` | деньги, числа, даты, множественное число, переводы |
| `astrea.cache` | кеш фрагментов, кеш-теги |
| [`astrea.assets`](https://github.com/lesteya/astrea/blob/HEAD/docs/guide/assets.md) | версии файлов по хешу, манифест Vite, SRI, preload |
| [`astrea.email`](https://github.com/lesteya/astrea/blob/HEAD/docs/guide/email.md) | письма: абсолютные ссылки, текстовая версия, инлайн CSS |
| [`astrea.contrib`](https://github.com/lesteya/astrea/blob/HEAD/docs/guide/components.md) | `SeoHead`, `Breadcrumbs`, `Pagination`, `Picture`, `Toast`, `FormField` и другие |
| `astrea.testing`, `astrea.preview` | тесты и галерея компонентов |
| `astrea.telemetry` | метрики и трассировка рендера |

Подсветка синтаксиса: плагин для
[PyCharm](https://github.com/lesteya/astrea/tree/HEAD/ide/pycharm) и расширение для
[Zed](https://github.com/lesteya/astrea/tree/HEAD/ide/zed).

Полный пример — [магазин на FastAPI и HTMX](https://github.com/lesteya/astrea/tree/HEAD/example/shop).

## Производительность

Apple M1 Pro, Python 3.14.6 (free-threaded), Jinja2 3.1.6:

| Шаблон | Astrea | Jinja2 | Разница |
| :--- | ---: | ---: | ---: |
| Список из 50 товаров | 144 мкс | 193 мкс | 1,3× |
| Кнопка | 2,1 мкс | 6,5 мкс | 3,1× |
| HTMX-ответ: кнопка и счётчик | 3,6 мкс | 12,7 мкс | 3,5× |
| Таблица 1000×10 | 329 мкс | 3039 мкс | 9,2× |

Повторить: `python benches/bench_jinja.py`. Простые циклы и компоненты
выполняются целиком в Rust, остальные — обычным Python с тем же результатом.

## Разработка

Нужны Rust и [uv](https://docs.astral.sh/uv/).

```bash
git clone https://github.com/lesteya/astrea
cd astrea
uv venv --python 3.14 .venv
uv pip install -p .venv/bin/python maturin pytest jinja2 fastapi httpx python-multipart babel css-inline opentelemetry-sdk
.venv/bin/maturin develop --release
.venv/bin/python -m pytest tests -q
```

Документация с учебником лежит в
[`docs/`](https://github.com/lesteya/astrea/blob/HEAD/docs/index.md). Локальный сайт:
`uv pip install -p .venv/bin/python mkdocs-material`, затем `.venv/bin/mkdocs serve`.

## Лицензия

[MIT](https://github.com/lesteya/astrea/blob/HEAD/LICENSE)
