# Astrea

Строгий и быстрый HTML-шаблонизатор для Python с ядром на Rust. Шаблон
`.astrea` — это компонент: сигнатура в `--- … ---` и тело на Python, в
котором HTML-теги являются выражениями. Спецификация языка — [`shab.md`](shab.md).

```python
---
"""Карточка товара."""
from astrea.i18n import money
from app.models import Product
from views import BuyButton

product: Product
---

return <article class="card" class:sold-out=#(not product.in_stock)>
  <h2><a href=#(t"/products/{product.slug}")>#(product.name)</a></h2>
  <p class="price">#(money(product.price))</p>
  <BuyButton #(product) />
</article>
```

```python
from fastapi import FastAPI, Request
from astrea.starlette import Astrea
from views import ProductCard

templates = Astrea()                      # контекст рендера на каждый запрос
app = FastAPI()

@app.get("/products/{slug}")
def product(request: Request, slug: str):
    return templates.render(request, ProductCard(product=find(slug)))
```

## Сборка и тесты

Python ≥ 3.14 (поддерживается free-threaded 3.14t), Rust ≥ 1.80.

```bash
uv venv --python 3.14t .venv
uv pip install -p .venv/bin/python maturin pytest jinja2 fastapi httpx python-multipart babel css-inline opentelemetry-sdk
.venv/bin/maturin develop --release
.venv/bin/python -m pytest tests -q
.venv/bin/python benches/bench_jinja.py     # сравнение с Jinja2 (release-сборка)
```

Пример магазина на FastAPI + HTMX: [`example/shop`](example/shop/README.md).

## Что входит

| Модуль | Назначение | Документация |
| :--- | :--- | :--- |
| `astrea` | компоненты `.astrea`, `render_bytes`/`render_str`, `raw`, `current_ctx`, `use_ctx`, `@component`, `script_json`, `url`, `Query`, `configure` | [components](docs/guide/components.md) |
| `astrea.starlette` | адаптер FastAPI: контекст запроса, HTMX, ETag/`Vary`/кеш-теги, страницы ошибок, CSRF/CSP/Early Hints, статика | [fastapi](docs/tutorial/07-fastapi.md) |
| `astrea.htmx` | заголовки `HX-*` запроса и ответа, `oob()` | [fastapi](docs/tutorial/09-htmx.md) |
| `astrea.i18n` | деньги, числа, даты, множественное число (Babel), переводы, экстрактор `pybabel` | [i18n](docs/guide/i18n.md) |
| `astrea.forms` | формы поверх Pydantic: значения, ошибки, HTML-атрибуты из ограничений | [data](docs/guide/forms.md) |
| `astrea.urls` | URL из t-строк с кодированием по позиции, `Query` для фильтров и пагинации | [data](docs/guide/urls.md) |
| `astrea.cache` | кеш фрагментов, кеш-теги для CDN | [data](docs/guide/caching.md) |
| `astrea.assets` | версии файлов по хешу, манифест Vite, SRI, preload | [data](docs/guide/assets.md) |
| `astrea.email` | письма: абсолютные URL, текстовая версия, инлайн CSS | [testing](docs/guide/email.md) |
| `astrea.testing`, `astrea.preview` | DOM с CSS-селекторами, снапшоты, HTMX-клиент, галерея состояний | [testing](docs/guide/testing.md) |
| `astrea.contrib` | `SeoHead`, `Breadcrumbs`, `Pagination`, `Picture`, `Toast`, `CsrfInput`, `FormField` | [components](docs/guide/components.md#готовые-компоненты) |
| `astrea.telemetry` | метрики и трассировка рендера (OpenTelemetry) | [tooling](docs/guide/tooling.md#телеметрия) |
| `astrea` CLI | `astrea check`, `astrea stubs`, `astrea preview` | [tooling](docs/guide/tooling.md) |

Безопасность (экранирование, URL, JS-атрибуты, CSRF, CSP): [docs/guide/security.md](docs/guide/security.md).

Документация с учебником: `.venv/bin/mkdocs serve` → http://127.0.0.1:8000 (исходники в `docs/`).
