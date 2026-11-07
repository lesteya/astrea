# Компоненты и слоты

Настоящая страница собирается из маленьких компонентов: шапка, карточка товара,
кнопка «В корзину». Каждый живёт в своём файле и используется как тег.

## Компонент внутри компонента

```python title="views/BuyButton.astrea"
---
product: object
---

return <button class="btn" disabled=#(not product.in_stock)>В корзину</button>
```

```python title="views/ProductCard.astrea"
---
from views import BuyButton

product: object
---

return <article class="card">
  <h2>#(product.name)</h2>
  <BuyButton product=#(product) />
</article>
```

- компонент нужно **импортировать** в сигнатуре — как в обычном Python;
- аргументы передаются как атрибуты: `product=#(product)`; сокращение —
  `<BuyButton #(product) />`;
- если забыть обязательный аргумент или ошибиться в имени, ошибка возникнет
  **при импорте шаблона** с указанием строки — а не у покупателя на сайте:

```text
CompileError: views/ProductCard.astrea:7:3: BuyButton: missing required argument `product`
```

## Слоты: передать разметку внутрь

Макет страницы одинаков для всех страниц, меняется только середина. Разметка
между открывающим и закрывающим тегом попадает в параметр `children`:

```python title="views/Layout.astrea"
---
from astrea import Slot

title: str
children: Slot
---

return <>
  <!DOCTYPE html>
  <html lang="ru">
  <head><title>#(title) — SneakerShop</title></head>
  <body>
    <header><a href="/">SneakerShop</a></header>
    <main>#(children)</main>
  </body>
  </html>
</>
```

```python title="views/CartPage.astrea"
---
from views import Layout
---

return <Layout title="Корзина">
  <h1>Корзина</h1>
  <p>Пока пусто</p>
</Layout>
```

Именованные слоты — это просто параметры, в которые передают теги:

```html
<Modal title="Быстрый просмотр" actions=#(<button>✕</button>)>
  <p>Описание товара</p>
</Modal>
```

## Произвольные HTML-атрибуты: `**attrs`

Кнопка-компонент должна принимать любые атрибуты (`class`, `id`, `hx-post`…),
не перечисляя их все в сигнатуре:

```python title="views/Button.astrea"
---
from astrea import Slot

variant: str = "primary"
children: Slot
**attrs
---

return <button class=#(f"btn btn-{variant}") #(**attrs)>#(children)</button>
```

```html
<Button variant="danger" class="mt-4" hx-delete=#(f"/cart/{item.id}")>Удалить</Button>
```

```html
<button class="btn btn-danger mt-4" hx-delete="/cart/7">Удалить</button>
```

Классы сливаются: и свой `class`, и переданный, и `class:имя`.

## Компоненты из Python

Компонент — это вызываемый объект, его можно создать и в Python-коде:

```python
from views import Button
Button(variant="danger", class_="mt-4", hx_post="/x", children="Удалить")
```

Имена с `_` превращаются в HTML: `class_` → `class`, `hx_post` → `hx-post`.

## Итог

- компоненты импортируются в сигнатуре и используются как теги;
- ошибки в аргументах находятся при импорте;
- `children: Slot` — содержимое тега, именованные слоты — обычные параметры;
- `**attrs` — любые дополнительные HTML-атрибуты.

Дальше — [первое веб-приложение](07-fastapi.md).
