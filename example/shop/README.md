# SneakerShop — демо-магазин на Astrea

FastAPI + HTMX, данные — моки в памяти (`app/models.py`).

## Запуск

```bash
cd example/shop
../../.venv/bin/python -m uvicorn app.main:app --port 8877
```

Открыть http://localhost:8877

## Что внутри

- `views/Layout.astrea` — макет: DOCTYPE, htmx, `hx-headers` с CSRF из `ctx`.
- `views/CatalogPage.astrea` — страница каталога с фильтрами
  (`hx-get`, `hx-target="#grid"`, `hx-push-url`).
- `views/ProductList.astrea` — карточки + бесконечный скролл
  (`hx-trigger="revealed"`, маячок заменяет себя следующей порцией).
- `views/BuyButton.astrea` — кнопка покупки (`#!python:` ветвление по
  наличию/корзине, `class:in-cart`, `disabled`).
- `views/CartBadge.astrea` — счётчик в шапке, обновляется через
  `hx-swap-oob` одним ответом с кнопкой.
- `views/CartPage` / `CartContent.astrea` — корзина: изменение количества,
  удаление, оформление заказа — всё частичными HTMX-рендерами.

## Эндпоинты

- `GET /products?category=&max_price=&page=` — полная страница или фрагмент
  списка для HTMX (заголовок `Vary` выставлен).
- `POST /cart/add/{id}` — кнопка + OOB-бейдж одним ответом.
- `GET /cart`, `POST /cart/qty/{id}?delta=`, `POST /cart/remove/{id}`,
  `POST /cart/checkout`.

Корзина хранится в памяти по cookie `sid`.
