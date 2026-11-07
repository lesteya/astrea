# Ссылки и параметры

## Проблема

Ссылки в магазине почти всегда собираются из данных: `/products/{slug}`,
`/search?q={запрос}`, `/products?brand=nike&page=2`. Обычные f-строки здесь
ломаются:

- запрос `кеды&sort=price` превратится в **два** параметра;
- `/` в значении сломает путь, пробел или `#` — обрежет адрес;
- при смене страницы каталога надо сохранить все выбранные фильтры —
  собирать такую ссылку руками утомительно.

## t-строки

В Python 3.14 появились **t-строки**: пишутся как f-строки, но с буквой `t`.
Разница в том, что t-строка не склеивается сразу — Astrea видит отдельно
текст и подставленные значения и кодирует каждое значение по его месту в
адресе.

В URL-атрибутах шаблона t-строки работают сами:

```html
<a href=#(t"/products/{p.slug}")>#(p.name)</a>
<a href=#(t"/search?q={query}&page={page}")>Найти</a>
<button hx-post=#(t"/cart/add/{p.id}")>В корзину</button>
```

В Python-коде — через функцию `url()`:

```python
from astrea import url

url(t"/products/{slug}")                 # slug="nike/air max" → /products/nike%2Fair%20max
url(t"/search?q={q}&page={page}")        # q="кеды&sort" → /search?q=%D0%BA%D0%B5%D0%B4%D1%8B%26sort&page=2
url(t"/products?{filters}")              # словарь → /products?brand=nike&size=42
url(t"{CDN}/img/{p.image}")              # значение в самом начале — база, не кодируется
url(t"/c/{['men', 'shoes']}")            # список в пути → /c/men/shoes
url(t"/p/{price:.2f}")                   # форматирование как в f-строках
```

Правила:

| Где стоит значение | Как кодируется |
| :--- | :--- |
| в начале строки | без изменений (адрес CDN, базовый путь) |
| в пути | всё, кроме букв и цифр, включая `/` |
| в параметрах после `=` | как значение параметра (`&`, `=`, `+` кодируются) |
| в параметрах без `=` | словарь / `Query` / список пар → `a=1&b=2` |
| после `#` | как фрагмент |

`None` превращается в пустую строку, лишние `?` и `&` в конце убираются.

!!! warning "t-строки — только для адресов"
    t-строка в обычном тексте или не-URL атрибуте — ошибка: там ей нечего
    кодировать, и, скорее всего, вы хотели f-строку.

## Query: фильтры и страницы каталога

Каталог с фильтрами — это адрес вида `/products?brand=nike&brand=puma&sort=price&page=3`.
Ссылка «страница 4» должна сохранить фильтры, ссылка «сбросить бренд» —
убрать только бренд. `Query` — неизменяемый набор параметров: каждое действие
возвращает новый объект, исходный не меняется.

```python
from astrea import Query

q = Query.parse("brand=nike&brand=puma&sort=price&page=3")

q.set(page=4).url("/products")          # /products?brand=nike&brand=puma&sort=price&page=4
q.toggle("brand", "puma").url()          # ?brand=nike&sort=price&page=3   (убрать/добавить)
q.without("page", "sort").url("/products")   # /products?brand=nike&brand=puma
q.set(sort=None)                         # None или "" удаляют параметр
q.has("brand", "nike")                   # True — для checked у чекбокса
q.first("page")                          # "3"
q["brand"]                               # ("nike", "puma")
```

В шаблонах текущие параметры уже лежат в `ctx.query`:

```html
<fieldset>
  #!python:
    for brand in BRANDS:
      yield <label>
        <input type="checkbox" name="brand" value=#(brand) checked=#(ctx.query.has("brand", brand))>
        #(brand)
      </label>
</fieldset>

<a href=#(ctx.query.set(sort="price").url("/products"))>Сначала дешевле</a>
<a href=#(ctx.query.without("brand").url("/products"))>Сбросить бренд</a>
```

Пагинация с сохранением фильтров — готовым компонентом:

```html
<Pagination page=#(page) pages=#(pages) url=#(lambda n: ctx.query.set(page=n).url("/products")) />
```

## Адреса маршрутов по имени

Чтобы не дублировать пути в шаблонах, FastAPI умеет строить адрес по имени
маршрута:

```python
@app.get("/products/{slug}", name="product")
def product(...): ...
```

```html
<a href=#(ctx.url_for("product", slug=p.slug))>#(p.name)</a>
```

## Итог

- t-строки в URL-атрибутах и `url(t"...")` кодируют значения правильно;
- `Query` и `ctx.query` — ссылки фильтров, сортировки и страниц без ручной склейки.
