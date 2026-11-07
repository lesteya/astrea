# Формы

Оформление заказа, регистрация, промокод, отзыв — везде нужна форма, и у всех
одни и те же задачи:

1. проверить, что ввёл покупатель (телефон похож на телефон, имя не пустое);
2. если есть ошибки — показать форму снова, **с уже введёнными значениями** и
   сообщениями у нужных полей;
3. подсказать браузеру те же правила (`required`, `maxlength`), чтобы ошибки
   ловились ещё до отправки;
4. сделать форму доступной для экранных дикторов (`aria-invalid`).

Писать это для каждого поля вручную — долго и легко рассинхронизировать: на
сервере `max_length=80`, а в HTML забыли `maxlength`. Модуль `astrea.forms`
берёт правила из одной модели [Pydantic](https://docs.pydantic.dev) и делает
остальное сам.

```bash
uv pip install -p .venv/bin/python pydantic
```

## Шаг 1. Модель

```python title="app/forms.py"
from pydantic import BaseModel, Field


class Checkout(BaseModel):
    name: str = Field(min_length=2, max_length=80, title="Имя и фамилия")
    phone: str = Field(pattern=r"^\+?\d[\d ]{9,18}$", title="Телефон")
    email: str = Field(pattern=r"^[^@\s]+@[^@\s]+\.[^@\s]+$", title="E-mail")
    address: str = Field(min_length=10, title="Адрес доставки")
    comment: str | None = Field(default=None, max_length=500, title="Комментарий")
    subscribe: bool = False
```

- `title` станет подписью поля;
- `min_length`, `max_length`, `pattern` — правила проверки, и они же уйдут в HTML;
- `str | None = None` — необязательное поле.

## Шаг 2. Шаблон

Готовый компонент `FormField` выводит подпись, поле и ошибку:

```python title="views/CheckoutPage.astrea"
---
from astrea.contrib import CsrfInput, FormField
from views import Layout

form: object
---

return <Layout title="Оформление заказа">
  <form method="post" action="/checkout">
    <CsrfInput />
    <FormField field=#(form["name"]) />
    <FormField field=#(form["phone"]) input_type="tel" />
    <FormField field=#(form["email"]) input_type="email" />
    <FormField field=#(form["address"]) control="textarea" />
    <FormField field=#(form["comment"]) control="textarea" hint="Необязательно" />
    <FormField field=#(form["subscribe"]) label="Сообщать о скидках" />
    <button type="submit">Подтвердить заказ</button>
  </form>
</Layout>
```

## Шаг 3. Обработчики

```python title="main.py"
from astrea.forms import RU_MESSAGES, Form
from app.forms import Checkout


@app.get("/checkout")
def checkout_form(request: Request):
    form = Form(Checkout, messages=RU_MESSAGES)          # пустая форма
    return templates.render(request, CheckoutPage(form=form))


@app.post("/checkout")
async def checkout(request: Request):
    form = Form.bind(Checkout, await request.form(), messages=RU_MESSAGES)
    if not form.ok:
        # 422 — «данные не прошли проверку»; форма покажет ошибки и введённое
        return templates.render(request, CheckoutPage(form=form), status_code=422)
    order = place_order(form.value)                       # form.value — объект Checkout
    return RedirectResponse(f"/orders/{order.id}", status_code=303)
```

Что получит покупатель, если ввёл имя из одной буквы:

```html
<div class="field field-invalid">
  <label for="name">Имя и фамилия</label>
  <input type="text" name="name" id="name" value="А" required minlength="2" maxlength="80"
         aria-invalid="true" aria-describedby="name-error">
  <p class="field-error" id="name-error">Не короче 2 символов</p>
</div>
```

!!! info "Почему перенаправление после успеха"
    После POST сервер отвечает «303 See Other» на страницу заказа. Если
    покупатель обновит страницу, браузер не отправит заказ второй раз.

## Своя разметка поля

`FormField` — не обязателен. Объект поля даёт всё нужное:

```html
#!python:
  f = form["phone"]
  return <label>
    #(f.label)
    <input type="tel" #(**f.attrs)>
    <small id=#(f.error_id)>#(f.error)</small>
  </label>
```

| Свойство | Что это |
| :--- | :--- |
| `attrs` | словарь для `#(**f.attrs)`: `name`, `id`, `value`/`checked`, `required`, ограничения, `aria-*` при ошибке |
| `value` | введённое значение (или начальное) |
| `errors`, `error` | все сообщения / первое сообщение |
| `invalid` | есть ли ошибки |
| `error_id` | `id` для элемента с ошибкой |
| `label`, `input_type`, `required` | подпись, тип поля по типу модели, обязательность |

## Ошибки, которых нет в модели

«Этот e-mail уже зарегистрирован», «промокод истёк» — проверяются уже после
модели:

```python
if user_exists(form.value.email):
    form.add_error("email", "Этот e-mail уже зарегистрирован")
if not cart.items:
    form.add_error("__all__", "Корзина пуста")       # общая ошибка: form.non_field_errors
```

## Начальные значения

Форма редактирования профиля с текущими данными:

```python
form = Form(Profile, initial=current_user)            # объект модели или словарь
```

## Сообщения об ошибках

`RU_MESSAGES` переводит стандартные сообщения Pydantic на русский. Можно
передать свои — по типу ошибки, с подстановками:

```python
messages = RU_MESSAGES | {"string_too_short": "Слишком коротко: нужно хотя бы {min_length}"}
```

## Формы с HTMX

С `hx-boost` на `<body>` формы отправляются через HTMX, а страница не
перезагружается. По умолчанию HTMX не вставляет ответы с ошибкой (4xx) — для
кода 422 это включается в настройке (как в примере магазина):

```html
<meta name="htmx-config" content=#({"responseHandling": [
    {"code": "204", "swap": False},
    {"code": "[23]..", "swap": True},
    {"code": "422", "swap": True},
    {"code": "[45]..", "swap": False, "error": True}]})>
```

После успешного заказа через HTMX отвечайте `htmx.redirect(url)` — браузер
перейдёт на страницу заказа:

```python
if templates.htmx(request).request:
    return Response(status_code=204, headers=htmx.redirect(f"/orders/{order.id}"))
```

## Итог

- правила — в одной модели Pydantic, они же уходят в HTML;
- `Form.bind(Model, данные)` → `form.ok`, `form.value`, `form["поле"]`;
- `<FormField>` или `#(**field.attrs)` в своей разметке;
- ошибка → тот же шаблон со статусом 422, успех → перенаправление.
