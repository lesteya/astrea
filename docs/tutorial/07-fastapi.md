# Веб-приложение на FastAPI

До сих пор мы печатали HTML в терминал. Теперь отдадим его браузеру.

**FastAPI** — веб-фреймворк: он принимает HTTP-запросы («дай страницу
`/products`») и вызывает ваши функции. Astrea отвечает за то, *что* вернуть —
HTML-страницу.

## Шаг 1. Минимальное приложение

```python title="main.py"
from fastapi import FastAPI, Request

from astrea.starlette import Astrea
from views import Hello

templates = Astrea()   # (1)!
app = FastAPI()


@app.get("/")
def index(request: Request):
    return templates.render(request, Hello(name="покупатель"))  # (2)!
```

1. `Astrea` — «рендерер» для FastAPI. Создаётся один раз на приложение.
2. `render` превращает компонент в HTTP-ответ с HTML.

Запуск:

```bash
.venv/bin/python -m uvicorn main:app --reload
```

Откройте <http://127.0.0.1:8000> — на странице «Привет, покупатель.»

!!! info "Почему `astrea.starlette`"
    FastAPI построен на библиотеке Starlette, поэтому адаптер называется по
    ней. Отдельно для FastAPI ничего ставить не нужно.

## Шаг 2. Параметры из адреса

```python
from views import ProductPage


@app.get("/products/{slug}")
def product(request: Request, slug: str):
    product = find_product(slug)
    if product is None:
        raise HTTPException(404)
    return templates.render(request, ProductPage(product=product))
```

FastAPI сам достаёт `slug` из адреса `/products/nike-pegasus` и проверяет типы.

## Что `templates.render` делает за вас

По сравнению с ручным `HTMLResponse(render_bytes(...))`:

- **передаёт контекст запроса** во все компоненты (следующая глава);
- **ETag и 304**: если страница не изменилась, браузер получит короткий ответ
  «304 Not Modified» вместо всей страницы — быстрее и дешевле;
- **`Vary` для HTMX**: кеш не перепутает полную страницу и её кусочек;
- **кеш-теги** для CDN ([кеширование](../guide/caching.md));
- **метрики** рендера ([инструменты](../guide/tooling.md#телеметрия)).

Свои заголовки и код ответа:

```python
return templates.render(request, page, status_code=201, headers={"Cache-Control": "no-store"})
```

## Асинхронные обработчики

Если обработчик объявлен через `async def` (например, ждёт базу данных),
используйте `render_async` — рендер выполнится в отдельном потоке и не
задержит другие запросы:

```python
@app.get("/products")
async def products(request: Request):
    items = await db.fetch_products()
    return await templates.render_async(request, ProductList(products=items))
```

## Страницы ошибок

Вместо стандартного «{"detail": "Not Found"}» — свой компонент:

```python
app = FastAPI(exception_handlers=templates.exception_handlers(
    not_found=lambda request, exc: NotFoundPage(path=request.url.path),
    server_error=lambda request, exc: ErrorPage(),
))
```

## Статика: CSS, картинки, JavaScript

```python
from astrea.starlette import StaticFiles

app.mount("/static", StaticFiles(directory="static"), name="static")
```

Как подключать файлы так, чтобы браузер кешировал их и сразу видел новую
версию после выкладки — в [руководстве по статике](../guide/assets.md).

## Итог

- `templates = Astrea()` один раз, `templates.render(request, Компонент(...))` в обработчиках;
- `render_async` — в `async def`;
- ETag, `Vary`, страницы ошибок — уже встроены.

Дальше — [контекст запроса](08-context.md).
