# Письма покупателям

Подтверждение заказа, «заказ отправлен», восстановление пароля — это тоже
HTML, и его удобно делать теми же компонентами. Но у писем свои правила:

- **ссылки должны быть полными**: `/orders/42` в почтовой программе никуда не
  ведёт, нужен `https://shop.example/orders/42`;
- **стили — прямо в тегах**: Gmail и Outlook вырезают `<style>`, работает
  только `style="..."` у каждого элемента;
- **нужна текстовая версия**: некоторые программы показывают только текст, а
  спам-фильтры не любят письма без неё;
- **нет запроса**: письмо часто отправляет фоновая задача, у которой нет
  HTTP-запроса и `request`.

`astrea.email.render_email` решает всё это одной функцией.

## Шаг 1. Шаблон письма

```python title="views/OrderEmail.astrea"
---
from astrea.i18n import money
from app.models import Order

order: Order
---

return <html lang="ru">
<head>
  <meta charset="utf-8">
  <title>#(f"Заказ №{order.id} оформлен")</title>
  <style>
    #!raw:
      body { font-family: Arial, sans-serif; color: #222; }
      .total { font-weight: bold; }
  </style>
</head>
<body>
  <p>Здравствуйте, #(order.name)!</p>
  <table>
    #!python:
      for item in order.items:
        yield <tr><td>#(item.product.name)</td><td>× #(item.qty)</td><td>#(money(item.total))</td></tr>
  </table>
  <p class="total">Итого: #(money(order.total))</p>
  <p><a href=#(t"/orders/{order.id}")>Страница заказа</a></p>
</body>
</html>
```

Ссылка относительная — `render_email` сделает её полной.

## Шаг 2. Рендер и отправка

```python
import smtplib
from astrea.email import render_email

email = render_email(
    OrderEmail(order=order),
    ctx=ctx,                                  # любой объект: в фоне запроса нет
    base_url="https://shop.example",          # для относительных ссылок
    inline_css=True,                          # <style> → style="..." (пакет css-inline)
)

email.subject   # "Заказ №1001 оформлен" — из <title>
email.html      # HTML со встроенными стилями и полными ссылками
email.text      # текстовая версия

with smtplib.SMTP("localhost") as smtp:
    smtp.send_message(email.to_message(sender="shop@shop.example", to=order.email))
```

`to_message` собирает стандартное письмо Python с HTML и текстом
(`multipart/alternative`).

Текстовая версия выглядит так:

```text
Здравствуйте, Иван!

Nike Pegasus  × 1  12 990 ₽

Итого: 12 990 ₽

Страница заказа (https://shop.example/orders/1001)
```

## Защита от ошибок

Если забыть `base_url`, а в письме есть относительная ссылка, `render_email`
выбросит ошибку с её адресом — лучше узнать это в тесте, чем из жалоб
покупателей:

```text
ValueError: relative URLs in an e-mail (pass base_url=...): /orders/1001
```

Для `inline_css=True` нужен пакет `css-inline`
(`uv pip install -p .venv/bin/python css-inline`); можно передать и свою функцию
`inline_css=моя_функция`.
