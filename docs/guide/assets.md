# Статика: CSS, JavaScript, картинки

## Проблема

Чтобы сайт открывался быстро, браузер должен кешировать `app.css` и
`app.js` надолго. Но тогда после выкладки новой версии покупатели неделю
видят старые стили — браузер не знает, что файл изменился.

Классическое решение — добавлять к адресу «версию»: `app.css?v=3f9a1c2b`.
Файл изменился → версия другая → браузер скачивает новый. Писать версии
руками нельзя: забудете.

## Решение: `Assets`

```python title="app/site.py"
from astrea.assets import Assets

assets = Assets("static", url_prefix="/static")
```

```html title="views/Layout.astrea"
<link rel="stylesheet" href=#(assets.url("app.css"))>
<script src=#(assets.url("app.js")) defer></script>
```

```html
<link rel="stylesheet" href="/static/app.css?v=8c1d2e9f0a3b">
```

Версия — это хеш содержимого файла. Он пересчитывается сам, когда файл
меняется, — и при разработке, и после выкладки.

Чтобы браузер действительно кешировал такие файлы надолго, раздавайте их
через `StaticFiles` из Astrea: для адресов с `?v=` он отправляет
`Cache-Control: public, max-age=31536000, immutable` («этот файл не
изменится никогда»):

```python
from astrea.starlette import StaticFiles

app.mount("/static", StaticFiles(directory="static"), name="static")
```

## Целостность файлов (SRI)

Атрибут `integrity` содержит хеш файла: если файл подменят (взломанный CDN,
«прокси» провайдера), браузер откажется его выполнять. Для страниц оплаты
этого требует стандарт PCI DSS.

```html
<script src=#(assets.url("pay.js")) integrity=#(assets.integrity("pay.js")) defer></script>
```

```html
<script src="/static/pay.js?v=…" integrity="sha384-oqVuAfXRKap7fdgcCY5uykM6+R9GqQ8K/uxy9rx7HNQlGYl1kPzQho1wx4JwY8wC" defer></script>
```

## Сборщики: Vite и esbuild

Если фронтенд собирается Vite, имена файлов уже содержат хеш
(`assets/main-4f3a.js`), а соответствие записано в манифесте:

```python
assets = Assets("static", url_prefix="/static", manifest="static/.vite/manifest.json")
```

```html
<script type="module" src=#(assets.url("src/main.js"))></script>
#!python:
  for css in assets.css("src/main.js"):
    yield <link rel="stylesheet" href=#(css)>
```

## Early Hints: начать загрузку раньше

Сервер ещё строит страницу (ходит в базу), а браузер уже мог бы качать CSS.
Ответ `103 Early Hints` подсказывает браузеру, что понадобится:

```python
from astrea.starlette import EarlyHintsMiddleware

def preload_links():
    return [assets.preload("app.css", "style"), assets.preload("app.js", "script")]

app = FastAPI(middleware=[Middleware(EarlyHintsMiddleware, links=preload_links)])
```

Сервер, поддерживающий 103 (например, Hypercorn), отправит подсказку сразу;
к HTML-ответу в любом случае добавится заголовок `Link` — Cloudflare сам
превращает его в Early Hints.

## Картинки товаров

Компонент `Picture` строит адаптивное изображение: браузер сам выберет
размер под экран, картинки ниже экрана грузятся лениво:

```html
---
from astrea.contrib import Picture
---
<Picture src=#(lambda w: f"https://img.example.com/{p.image}?w={w}")
         widths=#([320, 640, 960])
         sizes="(min-width: 768px) 33vw, 100vw"
         alt=#(p.name) width=#(960) height=#(720) />
```

`width`/`height` задают пропорции заранее, чтобы страница не «прыгала» при
загрузке картинок.

## Итог

- `assets.url()` — адрес с версией, `StaticFiles` из Astrea — вечное кеширование;
- `assets.integrity()` — защита от подмены файла;
- манифест Vite, Early Hints, `Picture` — по необходимости.
