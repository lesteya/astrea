# Ошибки и отладка

Хороший инструмент не только работает, но и понятно сообщает, когда что-то
не так. Ниже — какие ошибки бывают и где их искать.

## Ошибки в шаблоне: при импорте

Опечатки в разметке находятся сразу при импорте компонента, с файлом,
строкой и столбцом:

```text
astrea._core.CompileError: views/ProductCard.astrea:12:5: unclosed tag `<div>`
```

Сюда же относятся неправильные вызовы компонентов — забыли обязательный
аргумент, ошиблись в имени, передали содержимое компоненту без `children`:

```text
CompileError: views/CatalogPage.astrea:18:7: BuyButton: missing required argument `product`
views/CatalogPage.astrea:21:7: BuyButton: unexpected argument `prodcut`
```

Это значит, что приложение не запустится с такой ошибкой — она не дойдёт до
покупателей.

!!! tip "Проверить все шаблоны сразу"
    `astrea check views` компилирует все шаблоны и выводит все ошибки разом.
    Добавьте эту команду в CI ([инструменты](tooling.md)).

## Ошибки при рендере: трейсбек

Если ошибка возникла при выполнении шаблона — например, опечатка в имени
поля, — трейсбек укажет **строку в `.astrea`-файле**, а не во внутреннем коде:

```text
Traceback (most recent call last):
  File "app/main.py", line 92, in list_products
    return templates.render(request, page_, headers=CACHEABLE)
  ...
  File "views/CatalogPage.astrea", line 31, in CatalogPage
    <ProductList products=#(items) />
  File "views/ProductList.astrea", line 17, in ProductList
    <p class="price">#(money(p.prise))</p>
                             ^^^^^^^
AttributeError: 'Product' object has no attribute 'prise'. Did you mean: 'price'?
astrea: while rendering CatalogPage (views/CatalogPage.astrea) → ProductList (views/ProductList.astrea)
```

- строка с `^^^^^^^` показывает точное место;
- последняя строка — цепочка компонентов, внутри которых случилась ошибка;
- в отладчике (`pdb`, PyCharm) у кадра шаблона видны его переменные (`p`, `items`).

Ошибки отправляются в Sentry и подобные системы так же, как обычные
исключения Python, — с теми же строками `.astrea`.

## Частые ошибки и что они значат

| Сообщение | Причина |
| :--- | :--- |
| `TypeError: True cannot be rendered` | в тексте оказалось `True` — скорее всего, нужно условие |
| `TypeError: value of type method cannot be rendered` | забыты скобки: `#(p.get_name)` вместо `#(p.get_name())` |
| `TypeError: value of type dict cannot be rendered` | словарь в тексте; в атрибуте он стал бы JSON |
| ``TypeError: JS attribute `onclick` accepts only dict/list/tuple (JSON), got str`` | строка в атрибуте с кодом — [безопасность](security.md#javascript-в-атрибутах) |
| `TypeError: a t-string cannot be rendered as text (t-strings are for URL attributes)` | t-строка вне ссылки — нужна f-строка |
| `RecursionError: astrea: component nesting too deep (limit 256)` | компонент бесконечно вызывает сам себя |
| `href="about:invalid#astrea-blocked"` в HTML | ссылка с запрещённой схемой — [безопасность](security.md#опасные-ссылки) |

## Режим отладки

```python
astrea.configure(debug=True)
```

В режиме отладки заблокированная ссылка вызывает исключение `UnsafeURLError`
вместо тихой подмены — удобно при разработке и в тестах.

## Изменения без перезапуска

При разработке включите перезагрузку шаблонов (до импорта компонентов):

```python
astrea.configure(reload=True)       # или переменная окружения ASTREA_RELOAD=1
```

Отредактировали `.astrea` → следующий запрос использует новую версию, сервер
перезапускать не нужно. Если правка сломала шаблон, страница покажет
`CompileError`, пока вы не исправите файл.

Альтернатива — перезапуск сервера при изменениях:

```bash
.venv/bin/python -m uvicorn app.main:app --reload --reload-include '*.astrea'
```
