# Условия и циклы

В Astrea нет специальных команд вроде `{% if %}` — используется обычный Python.

## В теле компонента

`return` возвращает один результат, `yield` — выдаёт части по очереди (как в
генераторах Python):

```python title="views/ProductList.astrea"
---
products: list
---

if not products:
  return <p class="empty">Товаров пока нет</p>

for p in products:
  yield <article class="card">
    <h2>#(p.name)</h2>
    <p>#(p.price) ₽</p>
  </article>
```

- если список пуст — сработает `return`, и компонент выведет одну строку;
- иначе каждый `yield` добавит карточку.

## Внутри тега: блок `#!python:`

Когда условие или цикл нужны **внутри** разметки, откройте блок `#!python:`.
Всё, что написано с отступом под ним, — Python:

```html
<ul class="menu">
  #!python:
    for item in items:
      yield <li><a href=#(item.url)>#(item.title)</a></li>
</ul>
```

Условие внутри кнопки:

```html
<button class="btn" disabled=#(not product.in_stock)>
  #!python:
    if not product.in_stock:
      return "Нет в наличии"
    elif in_cart:
      return f"✓ В корзине ({qty})"
    else:
      return "В корзину"
</button>
```

Правила блока:

- он заканчивается там, где отступ возвращается назад (как `if` в Python);
- в нём обязательно есть `return` или `yield`;
- переменные блока не видны снаружи — как в функции.

Блоки можно вкладывать:

```html
<ul>
  #!python:
    for group in groups:
      yield <li>
        <h4>#(group.title)</h4>
        <ul>
          #!python:
            for sub in group.items:
              yield <li>#(sub.name)</li>
        </ul>
      </li>
</ul>
```

## Несколько тегов без обёртки

Фрагмент `<>...</>` объединяет теги, не добавляя лишнего `<div>`:

```python
if user.is_admin:
  return <>
    <a href="/admin">Админка</a>
    <a href="/logout">Выйти</a>
  </>
```

## Сырой текст: `#!raw:`

Для кода, который не надо разбирать (CSS, JavaScript, примеры кода):

```html
<style>
  #!raw:
    .card { display: grid; gap: 1rem; }
</style>
```

## Быстрые циклы

Простые циклы и компоненты Astrea выполняет внутри Rust, не вызывая Python
на каждой строке — это и даёт скорость. Делать для этого ничего не нужно; если
код выходит за рамки простого подмножества (`lambda`, срезы, `break`…), он
просто выполнится обычным Python. Результат одинаковый.

## Итог

- условия и циклы — обычный Python: `if`, `for`, `return`, `yield`;
- внутри разметки — блок `#!python:` с отступом;
- `<>...</>` — несколько тегов без обёртки, `#!raw:` — текст как есть.

Дальше — [компоненты внутри компонентов](06-components.md).
