# Инструменты и настройки

## Команда `astrea`

После установки пакета в окружении есть команда `astrea`:

```bash
.venv/bin/astrea check views              # проверить все шаблоны
.venv/bin/astrea stubs views              # подсказки типов для IDE
.venv/bin/astrea preview app.stories:stories   # галерея компонентов
```

### `astrea check` — проверка в CI

Компилирует все `.astrea`-файлы, проверяет вызовы компонентов и печатает все
ошибки сразу. Код возврата 1, если есть ошибки, — CI остановит выкладку:

```text
views/ProductCard.astrea:14:5: BuyButton: missing required argument `product`
astrea check: 14 templates, 1 error(s)
```

### `astrea stubs` — подсказки для IDE

Когда компонент создаётся в Python-коде (`ProductList(products=...)`), IDE
не знает его параметров. `astrea stubs` пишет файл `views/__init__.pyi` с
описанием всех компонентов:

```python
def ProductList(*, products: list[Product], page: int = ..., pages: int = ...) -> Component: ...
```

Теперь IDE подсказывает параметры, а mypy/pyright проверяют типы. В CI
`astrea stubs --check` проверит, что файл не устарел.

### `astrea preview` — галерея

Показывает [истории компонентов](testing.md#галерея-состояний) в браузере.

## Настройки

В коде — до импорта компонентов:

```python
import astrea

astrea.configure(
    debug=True,                        # заблокированные ссылки → исключение
    url_schemes=["tg", "whatsapp"],    # дополнительные схемы ссылок
    js_attr_prefixes=["data-on"],      # атрибуты с JavaScript вашего фреймворка
    reload=True,                       # перезагрузка шаблонов при изменении
)
```

Или в `pyproject.toml`:

```toml
[tool.astrea]
packages = ["views"]                   # для astrea check / stubs без аргументов
url-schemes = ["tg", "whatsapp"]
js-attribute-presets = ["datastar"]    # datastar, vue, hyperscript
```

```python
astrea.load_pyproject()                # применить настройки из pyproject.toml
```

Переменные окружения (читаются при импорте `astrea`): `ASTREA_DEBUG=1`,
`ASTREA_URL_SCHEMES=tg,sms`, `ASTREA_JS_ATTRS=data-on`, `ASTREA_RELOAD=1`.

## Телеметрия

Сколько времени уходит на рендер страниц и какие компоненты самые тяжёлые?
Подключите OpenTelemetry — стандарт метрик и трассировки (Grafana, Jaeger,
Datadog его понимают):

```python
from astrea import telemetry

telemetry.instrument()
```

Каждый рендер станет участком трассы `astrea.render`, а длительность и
размер попадут в метрики `astrea.render.duration` и `astrea.render.size`.

Без OpenTelemetry — простой хук, например в лог:

```python
telemetry.add_hook(lambda info: log.info("%s: %.1f мс, %d байт",
                                         info.components, info.duration * 1000, info.size))
```

## Производительность

Делать ничего не нужно, но полезно знать:

- шаблоны компилируются один раз при импорте;
- простые циклы и компоненты выполняются в Rust — обычно они в 1,2–10 раз
  быстрее Jinja2 (`benches/bench_jinja.py`);
- на free-threaded Python (3.14t) с `render_async` страницы рендерятся
  параллельно на всех ядрах.
