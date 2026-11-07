# Компоненты на Python и готовые компоненты

## Компонент из Python-функции

Иногда компонент проще написать на Python: значок по имени, цена со скидкой,
звёзды рейтинга. Обычную функцию тоже можно вызвать как тег, но она
выполнится сразу при построении страницы и не получит `ctx`. Декоратор
`@component` делает из функции настоящий компонент:

```python title="app/ui.py"
from astrea import component


@component
def Stars(*, rating: float):
    """Рейтинг звёздами."""
    full = round(rating)
    return "★" * full + "☆" * (5 - full)


@component
def Price(ctx, *, amount, old=None):
    """Цена; со старой ценой — со скидкой."""
    text = ctx.i18n.money(amount)
    return text if old is None else f"{text} (было {ctx.i18n.money(old)})"
```

```html
---
from app.ui import Price, Stars
---
<p><Stars rating=#(4.6) /> <Price amount=#(p.price) old=#(p.old_price) /></p>
```

- первый параметр `ctx` — необязателен: объявите его, если нужен контекст;
- остальные параметры передаются по имени и проверяются, как у `.astrea`-компонентов
  (в том числе при импорте шаблона);
- вернуть можно строку (экранируется), другой компонент, `raw(...)` с
  доверенным HTML или список.

## Контекст вне рендера

`current_ctx()` возвращает контекст текущего рендера — в любой функции,
вызванной из шаблона:

```python
from astrea import current_ctx

def discount_label(product):
    user = current_ctx().user
    return "Ваша цена" if user and user.is_vip else "Цена"
```

`use_ctx(ctx)` задаёт контекст вне `render_*`, например для `str(компонент)`
или `component.__html__()`:

```python
from astrea import use_ctx

with use_ctx(ctx):
    html = component.__html__()
```

## Готовые компоненты

`astrea.contrib` — компоненты, которые нужны почти каждому магазину.
Импортируются как обычные:

```python
---
from astrea.contrib import Breadcrumbs, CsrfInput, FormField, Pagination, Picture, SeoHead, Toast, Toasts
---
```

### SeoHead — теги для поисковиков и соцсетей

Заголовок, описание, канонический адрес, превью ссылки в мессенджерах (Open
Graph), версии на других языках и структурированные данные:

```html
<head>
  <SeoHead title=#(f"{product.name} — купить в SneakerShop")
           description=#(product.description)
           canonical=#(ctx.absolute(ctx.path))
           image=#(product.image_url)
           site_name="SneakerShop" locale="ru_RU"
           alternates=#({"en": f"https://shop.example/en/products/{product.slug}"})
           json_ld=#(product_schema) />
</head>
```

### Breadcrumbs — «хлебные крошки»

Навигация «Каталог / Беговые / Nike Pegasus» и разметка для поисковиков (они
показывают путь в выдаче):

```html
<Breadcrumbs items=#([("Каталог", "/products"),
                      ("Беговые", "/products?category=run"),
                      (product.name, None)])
             base_url="https://shop.example" />
```

Последний пункт — текущая страница (без ссылки).

### Pagination — номера страниц

```html
<Pagination page=#(page) pages=#(pages) url=#(lambda n: ctx.query.set(page=n).url("/products")) />
```

```text
← Назад  1 … 4 5 [6] 7 8 … 20  Вперёд →
```

`url` — функция «номер страницы → адрес»; так сохраняются фильтры.

### Picture — адаптивная картинка

```html
<Picture src=#(lambda w: f"https://img.example.com/{p.image}?w={w}")
         widths=#([320, 640, 960]) sizes="(min-width: 768px) 33vw, 100vw"
         alt=#(p.name) width=#(960) height=#(720) />
```

### Toasts и Toast — всплывающие уведомления

`<Toasts />` один раз в макете — контейнер. `Toast(...)` в HTMX-ответе
добавляет туда уведомление:

```python
return templates.render(request, BuyButton(...), Toast(message="Товар в корзине", level="success"))
```

Уровни: `info`, `success`, `warning`, `error` (класс `toast-<уровень>` для стилей).

### CsrfInput и FormField — формы

`<CsrfInput />` — скрытое поле с токеном защиты ([безопасность](security.md)),
`<FormField field=#(form["email"]) />` — поле формы с подписью и ошибкой
([формы](forms.md)).
