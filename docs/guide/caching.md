# Кеширование

Кеш — сохранённый результат, который не нужно считать заново. В магазине он
работает на трёх уровнях: в браузере, в CDN и на сервере.

## 1. Браузер: ETag и 304

**Проблема.** Покупатель переходит назад на страницу каталога — браузер снова
скачивает её целиком, хотя ничего не изменилось.

**Решение — работает само.** `templates.render` добавляет к ответу `ETag` —
«отпечаток» содержимого. В следующий раз браузер присылает его обратно, и
если страница та же, сервер отвечает коротким `304 Not Modified` без тела.

Сколько браузер может не спрашивать сервер вообще — задаёт `Cache-Control`:

```python
CACHEABLE = {"Cache-Control": "private, max-age=60"}     # минуту без запросов
NO_STORE = {"Cache-Control": "no-store"}                 # корзина: никогда не кешировать

return templates.render(request, CatalogPage(...), headers=CACHEABLE)
```

## 2. Сервер: кеш фрагментов

**Проблема.** Меню категорий, подвал, блок «популярное» одинаковы для всех и
меняются редко, но рендерятся (и ходят в базу) на каждом запросе.

**Решение.** `FragmentCache` хранит готовый HTML фрагмента:

```python title="app/site.py"
from astrea.cache import FragmentCache

fragments = FragmentCache(maxsize=512, ttl=300)     # до 512 фрагментов, по 5 минут
```

```html title="views/CatalogPage.astrea"
#(fragments.fragment(("menu", ctx.i18n.locale), lambda: CategoryMenu(categories=load_categories())))
```

- первый аргумент — **ключ**: всё, от чего зависит фрагмент (здесь — язык);
- второй — функция, которая создаёт компонент. Она вызывается только при
  промахе кеша, поэтому `load_categories()` не пойдёт в базу, пока фрагмент
  в кеше;
- фрагмент рендерится с текущим контекстом.

```python
fragments.invalidate(("menu", "ru"))    # сбросить после изменения категорий
fragments.clear()                       # сбросить всё
fragments.hits, fragments.misses        # статистика
```

!!! warning "Не кешируйте личное"
    В ключ должно входить всё, что влияет на HTML. Корзину, имя пользователя
    и цены со скидкой конкретного покупателя в общий кеш класть нельзя.

Несколько серверов — общий кеш в Redis:

```python
import redis
from astrea.cache import FragmentCache, RedisBackend

fragments = FragmentCache(backend=RedisBackend(redis.Redis()), ttl=300)
```

## 3. CDN: кеш-теги

**Проблема.** CDN (Cloudflare, Fastly) отдаёт страницы с ближайшего к
покупателю сервера — очень быстро. Но если изменилась цена товара №42, нужно
сбросить в CDN **все** страницы с этим товаром: карточку, категории, поиск…
Какие именно — неизвестно.

**Решение.** Компонент помечает, какие данные он показал:

```html title="views/ProductCard.astrea"
---
from astrea.cache import tag
product: object
---
return <article class="card">
  #(tag(f"product:{product.id}"))
  <h2>#(product.name)</h2>
</article>
```

`tag()` ничего не выводит. Адаптер собирает все теги страницы в заголовок
ответа:

```text
Cache-Tag: product:7,product:12,product:42
```

При изменении цены вызывается API CDN «сбросить тег `product:42`» — и
сбрасываются ровно нужные страницы. Теги кешированных фрагментов тоже
учитываются.

Для Fastly заголовок называется иначе:

```python
templates = Astrea(cache_tag_header="Surrogate-Key", cache_tag_separator=" ")
```

## Личное поверх общего

Как кешировать каталог, если в каждой карточке кнопка «✓ В корзине» —
личная? Пример магазина делает так:

1. страница каталога **нейтральна**: кнопки «В корзину», бейдж «Корзина» —
   её можно кешировать;
2. на странице есть невидимый элемент, который после загрузки запрашивает
   `/fragments/state` (с `Cache-Control: no-store`);
3. этот ответ через `oob(...)` заменяет бейдж и кнопки товаров, уже лежащих
   в корзине.

```html
<div hidden hx-get=#(t"/fragments/state?ids={ids}") hx-trigger="load" hx-swap="none"></div>
```

## Итог

- ETag/304 — само; `Cache-Control` — через `headers=`;
- `FragmentCache` — общие фрагменты на сервере;
- `tag()` + `Cache-Tag` — точечный сброс CDN;
- личное — отдельным запросом поверх кешируемой страницы.
