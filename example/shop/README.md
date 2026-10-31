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
  Вариант A: первая загрузка — обычная HTML-страница, дальше навигация как в SPA:
  `hx-boost="true"` на `body` (подмена body без перезагрузки),
  `preload="mouseover"` на ссылках (расширение htmx-ext-preload),
  `hx-swap="innerHTML transition:true"` + `view-transition-name` (картинка
  карточки «перелетает» в hero страницы товара), `hx-preserve` на бейдже корзины.
- `views/CatalogPage.astrea` — страница каталога с фильтрами
  (`hx-get`, `hx-target="#grid"`, `hx-push-url`).
- `views/ProductList.astrea` — карточки + бесконечный скролл
  (`hx-trigger="revealed"`, маячок заменяет себя следующей порцией).
- `views/ProductPage.astrea` — страница товара `/products/{slug}`: хлебные
  крошки, hero с `view-transition-name`, похожие товары.
- `static/htmx-ext-preload.min.js` — вендоренный htmx-ext-preload 2.1.2.
  Предзагрузка работает через HTTP-кеш браузера (XHR при наведении, клик
  обслуживается из кеша), поэтому каталог и страницы товаров отдаются с
  `Cache-Control: private, max-age=60`.
- Персональное состояние не попадает в кешируемый HTML: страницы нейтральны
  (бейдж «Корзина» с `hx-preserve`, кнопки «В корзину»), а маячок
  `hx-trigger="load"` делает один запрос `/fragments/state`, ответ которого
  через OOB обновляет бейдж и кнопки «✓ В корзине (N)» товаров из корзины.
- `views/BuyButton.astrea` — кнопка покупки (`#!python:` ветвление по
  наличию/корзине, `class:in-cart`, `disabled`).
- `views/CartBadge.astrea` — счётчик в шапке, обновляется через
  `hx-swap-oob` одним ответом с кнопкой.
- `views/CartPage` / `CartContent.astrea` — корзина: изменение количества,
  удаление, оформление заказа — всё частичными HTMX-рендерами.

## Эндпоинты

- `GET /products?category=&max_price=&page=` — полная страница (обычный заход,
  `hx-boost`, восстановление истории) или фрагмент списка для фильтров и скролла;
  `Vary: HX-Request, HX-Boosted, HX-History-Restore-Request`.
- `GET /products/{slug}` — страница товара.
- `GET /fragments/state?ids=` — личное состояние (`no-store`): OOB-бейдж и
  кнопки товаров из корзины; выдаёт cookie `sid`, если её ещё нет.
- `POST /cart/add/{id}` — кнопка + OOB-бейдж одним ответом.
- `GET /cart`, `POST /cart/qty/{id}?delta=`, `POST /cart/remove/{id}`,
  `POST /cart/checkout`.

Корзина хранится в памяти по cookie `sid`.
