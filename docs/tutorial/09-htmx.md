# Интерактивность с HTMX

## Проблема

Покупатель нажимает «В корзину». Классический сайт перезагрузит всю страницу —
медленно, теряется прокрутка. Современный подход — писать фронтенд на React —
требует второго приложения, API и много JavaScript.

## Решение: HTMX

[HTMX](https://htmx.org) — маленькая библиотека, которая добавляет HTML
атрибуты: «по клику отправь запрос и замени этот кусок страницы ответом».
Сервер возвращает **кусочек HTML** — а это ровно то, что умеет любой
компонент Astrea.

```html
<script src="/static/htmx.min.js" defer></script>

<button hx-post="/cart/add/42" hx-target="this" hx-swap="outerHTML">
  В корзину
</button>
```

- `hx-post` — при клике отправить POST на `/cart/add/42`;
- `hx-target="this"` — заменить саму кнопку;
- `hx-swap="outerHTML"` — заменить элемент целиком.

## Шаг 1. Обработчик возвращает компонент

```python
@app.post("/cart/add/{product_id}")
def add_to_cart(request: Request, product_id: int):
    cart.add(product_id)
    return templates.render(request, BuyButton(product=get(product_id), cart=cart))
```

Кнопка заменится на «✓ В корзине (1)». Никакого JavaScript вы не писали.

## Шаг 2. Страница или кусочек

Один адрес может отдавать и всю страницу (обычный заход, поисковик), и только
список (фильтр на странице). Узнать, кто спрашивает, помогает `ctx.htmx` /
`templates.htmx(request)`:

```python
@app.get("/products")
def products(request: Request, brand: str = ""):
    listing = ProductList(products=find(brand=brand))
    if templates.htmx(request).partial:        # фильтр: нужен только список
        return templates.render(request, listing)
    return templates.render(request, CatalogPage(listing=listing))   # вся страница
```

Форма фильтров, которая обновляет только список и адрес в браузере:

```html
<form hx-get="/products" hx-target="#grid" hx-trigger="change" hx-push-url="true">
  <select name="brand">...</select>
</form>
<div id="grid">#(listing)</div>
```

## Шаг 3. Обновить несколько мест сразу

После добавления в корзину надо обновить и кнопку, и счётчик в шапке. HTMX
умеет «out-of-band» (OOB) замену: элемент с `hx-swap-oob` вставляется по
своему `id`, где бы он ни был на странице. Функция `oob()` добавляет этот
атрибут к любому компоненту:

```python
from astrea.htmx import oob
from astrea.contrib import Toast

return templates.render(
    request,
    BuyButton(product=p, cart=cart),       # замена кнопки (hx-target="this")
    oob(CartBadge(cart=cart)),             # счётчик в шапке: <a id="cart-badge" ...>
    Toast(message="Товар в корзине"),      # всплывающее уведомление
)
```

Компоненту `CartBadge` не нужно знать, что его вставляют «out-of-band», —
главное, чтобы у корневого элемента был `id`.

## Заголовки ответа

HTMX понимает специальные заголовки ответа. Готовые функции в `astrea.htmx`
возвращают словари, их можно складывать через `|`:

```python
from astrea import htmx

headers = htmx.trigger({"cart:updated": {"qty": 3}}) | htmx.push_url("/cart")
return templates.render(request, page, headers=headers)
```

| Функция | Что делает в браузере |
| :--- | :--- |
| `trigger(events)` | вызывает событие JavaScript (например, обновить мини-корзину) |
| `redirect(url)` | переход на другую страницу |
| `push_url(url)` | меняет адрес в строке браузера |
| `retarget(selector)`, `reswap(style)` | куда и как вставить ответ |
| `refresh()` | перезагрузить страницу |

## Что вы получили

- интерактивность без собственного JavaScript;
- один компонент — и часть страницы, и ответ на клик;
- несколько мест обновляются одним ответом.

Учебник окончен. Полный рабочий магазин со всем этим — в
[примере](../example.md); дальше выбирайте темы из **Руководства**: начните с
[безопасности](../guide/security.md) и [форм](../guide/forms.md).
