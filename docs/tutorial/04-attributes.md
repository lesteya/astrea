# Атрибуты

Атрибуты — это то, что пишется внутри открывающего тега: `class="btn"`,
`href="/cart"`, `disabled`.

## Статика и выражения

```html
<a class="btn" href="/cart">Корзина</a>               <!-- статика: как написано -->
<a class="btn" href=#(cart_url)>Корзина</a>           <!-- значение из Python -->
```

Правило простое: **в кавычках — всегда текст, `#(...)` — всегда Python**.
Поэтому JSON и выражения других библиотек в кавычках не нужно экранировать:

```html
<div hx-vals='{"source": "catalog"}' x-data="{ open: false }">
```

## Значение определяет результат

| Значение `#(...)` | Результат |
| :--- | :--- |
| `None`, `False` | атрибута нет |
| `True` | атрибут-флаг: `disabled` |
| `dict`, `list` | JSON: `hx-vals="{&quot;id&quot;:7}"` |
| строка, число | `attr="значение"` с экранированием |

Это убирает целый класс условий:

```html
<button disabled=#(not product.in_stock)>В корзину</button>
<input type="number" name="max_price" value=#(max_price)>   <!-- None → без value -->
<option value="run" selected=#(category == "run")>Беговые</option>
```

Исключение — `aria-*`: для них `True`/`False` превращаются в `"true"`/`"false"`,
потому что так требует стандарт доступности:

```html
<button aria-expanded=#(menu_open)>Меню</button>   <!-- aria-expanded="true" -->
```

## Сокращение `#(name)`

Если имя переменной совпадает с именем атрибута:

```html
<input #(value)>          <!-- то же, что value=#(value) -->
```

## Классы и стили по условию

Частая задача: «добавить класс, если товар — хит продаж». Вместо склейки
строк:

```html
<article class="card"
         class:card-hit=#(product.is_bestseller)
         class:sold-out=#(not product.in_stock)
         style:--discount=#(f"{discount}%")>
```

При `is_bestseller=True`, `in_stock=False`, `discount=15` получится:

```html
<article class="card card-hit sold-out" style="--discount: 15%">
```

Работают и имена из Tailwind: `class:md:hidden=#(...)`, `class:w-1/2=#(...)`.

## Атрибуты из словаря

`#(**mapping)` раскладывает словарь в атрибуты — удобно для данных, пришедших
извне:

```python
---
extra: dict
---
return <div class="box" #(**extra)></div>
```

```python
render_str(Box(extra={"id": "promo", "data-track": "banner"}))
# <div class="box" id="promo" data-track="banner"></div>
```

## Ссылки проверяются

В `href`, `src`, `action`, `hx-get` и других URL-атрибутах Astrea проверяет
схему адреса. Ссылка `javascript:alert(1)` (классический способ взлома через
ссылку) будет заменена безопасной заглушкой:

```html
<a href="about:invalid#astrea-blocked">...</a>
```

Чтобы при разработке такие места не прятались, включите режим отладки —
тогда вместо заглушки будет исключение `UnsafeURLError`
([настройки](../guide/tooling.md#настройки)).

!!! tip "Параметры в ссылках"
    Для ссылок с параметрами (`/search?q=...`) используйте t-строки:
    `href=#(t"/search?q={query}")` — значения закодируются правильно.
    Подробно — в [руководстве по ссылкам](../guide/urls.md).

## Итог

- кавычки — статика, `#(...)` — Python;
- `None`/`False` убирают атрибут, `True` — флаг, словарь — JSON;
- `class:имя=#(условие)` и `style:свойство=#(значение)` вместо склейки строк;
- URL-атрибуты защищены от `javascript:`.

Дальше — [условия и циклы](05-logic.md).
