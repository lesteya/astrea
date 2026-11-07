# SneakerShop — демо-магазин на Astrea

FastAPI + HTMX, данные — в памяти (`app/models.py`).

## Запуск

```bash
cd example/shop
../../.venv/bin/python -m uvicorn app.main:app --port 8877
../../.venv/bin/astrea preview app.stories:stories    # галерея состояний компонентов
../../.venv/bin/astrea check views                   # проверка шаблонов (для CI)
```

Открыть http://localhost:8877

## Что показывает пример

- **Контекст запроса** (`app/ctx.py`, `app/site.py`): `Astrea(ctx_factory=make_ctx)` —
  наследник `RequestCtx` с CSRF-токеном, CSP-nonce, HTMX-заголовками, query,
  локалью и адресом сайта; одинаково для страниц и HTMX-фрагментов.
- **Безопасность**: `CSRFMiddleware` (токен в `hx-headers` на `<body>` и
  `<CsrfInput />` в форме заказа), `CSPMiddleware` (nonce, настройки htmx под
  строгий CSP в `Layout.astrea`), SRI для CSS/JS, `script_json` для JSON-LD.
- **Каталог** (`CatalogPage`, `ProductList`): фильтры по бренду и цене,
  сортировка, `Query` для ссылок, бесконечный скролл с `<Pagination>` для
  браузеров без JS, меню категорий в кеше фрагментов, кеш-теги
  `product:N` в `Cache-Tag`, `ETag`/`304`, `Vary` для HTMX.
- **Персональное состояние** не попадает в кешируемые страницы: маячок
  `/fragments/state` возвращает бейдж и кнопки через `oob(...)`.
- **Корзина**: добавление — кнопка, бейдж out-of-band и уведомление `<Toast>`
  одним ответом, плюс событие `cart:updated` (`HX-Trigger`).
- **Деньги и множественное число** (`astrea.i18n`): `12 990 ₽`,
  «Корзина: 3 товара».
- **Страница товара**: `<Breadcrumbs>` и schema.org `Product`/`Offer`
  (JSON-LD), `<SeoHead>` в макете.
- **Оформление заказа**: форма на Pydantic (`app/forms.py`) с `<FormField>`;
  ошибки — ответ 422, который htmx вставляет (`responseHandling`); работает и без JS.
- **Письмо** с подтверждением (`OrderEmail.astrea`, `astrea.email`): абсолютные
  ссылки, текстовая версия, инлайн CSS; смотреть на `/orders/{id}/email`.
- **Страницы ошибок** 404/500 — компоненты (`templates.exception_handlers`).
- **Галерея состояний** (`app/stories.py`) и сквозные тесты — `tests/test_shop.py`.

## Эндпоинты

- `GET /products?category=&brand=&max_price=&sort=&page=` — страница или фрагмент списка;
- `GET /products/{slug}` — страница товара;
- `GET /fragments/state?ids=` — личное состояние (`no-store`), выдаёт cookie `sid`;
- `POST /cart/add/{id}`, `GET /cart`, `POST /cart/qty/{id}?delta=`, `POST /cart/remove/{id}`;
- `GET /checkout`, `POST /checkout` — оформление; `GET /orders/{id}`, `GET /orders/{id}/email`.
