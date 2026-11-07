# Контекст запроса

## Проблема

Некоторые данные нужны почти каждому компоненту: CSRF-токен для форм, язык и
валюта, текущий адрес страницы, вошедший пользователь. Передавать их
параметрами через все уровни (`Layout` → `Header` → `CartBadge` → ...) —
утомительно и легко забыть.

## Решение: `ctx`

У каждого рендера есть **контекст** — один объект, доступный во всех
компонентах под именем `ctx`:

```html
<body hx-headers=#({"X-CSRF-Token": ctx.csrf_token})>
  <a href="/" class:active=#(ctx.path == "/")>Главная</a>
</body>
```

Адаптер FastAPI создаёт его сам для каждого запроса. По умолчанию это объект
`RequestCtx` с полями:

| Поле | Что это |
| :--- | :--- |
| `ctx.csrf_token` | токен защиты форм ([безопасность](../guide/security.md)) |
| `ctx.csp_nonce` | одноразовый ключ для `<script>` ([безопасность](../guide/security.md)) |
| `ctx.htmx` | пришёл ли запрос от HTMX ([следующая глава](09-htmx.md)) |
| `ctx.path` | путь страницы, например `/products` |
| `ctx.query` | параметры адреса (`?brand=nike&page=2`) как `Query` |
| `ctx.url_for(name, **params)` | адрес маршрута по имени |
| `ctx.i18n` | язык и валюта ([локализация](../guide/i18n.md)) |

## Свой контекст

Добавим, например, пользователя и название сайта. Контекст — это `dataclass`,
наследник `RequestCtx`:

```python title="app/ctx.py"
from dataclasses import dataclass

from astrea.starlette import Astrea
from astrea.web import RequestCtx


@dataclass(frozen=True, slots=True, kw_only=True)
class AppCtx(RequestCtx):
    site_name: str = "SneakerShop"
    user: object = None


def make_ctx(request):
    return Astrea.default_ctx(request, AppCtx, user=current_user(request))
```

```python title="main.py"
templates = Astrea(ctx_factory=make_ctx)
```

Теперь в любом компоненте:

```html
<title>#(title) — #(ctx.site_name)</title>
#!python:
  if ctx.user:
    return <a href="/account">#(ctx.user.name)</a>
  return <a href="/login">Войти</a>
```

!!! tip "Что класть в контекст"
    Только сквозные данные уровня запроса. Товары, корзину и прочие данные
    предметной области передавайте явно параметрами: так компоненты понятнее
    и их проще тестировать.

## Контекст в Python-функциях

Функция, вызванная из шаблона, получает контекст через `current_ctx()`:

```python
from astrea import current_ctx

def price(amount):
    return current_ctx().i18n.money(amount)
```

## Итог

- `ctx` — один объект на рендер, виден во всех компонентах;
- адаптер создаёт его сам; свой — через `Astrea(ctx_factory=...)`;
- `current_ctx()` — тот же контекст в Python-коде.

Дальше — [интерактивность с HTMX](09-htmx.md).
