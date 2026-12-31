# Astrea

HTML-шаблонизатор для Python с ядром на Rust. Спецификация: `shab.md`.

## Сборка и тесты

Минимальная версия Python — 3.14 (`requires-python = ">=3.14"`). Free-threaded
сборки (3.14t) поддерживаются: модуль объявлен `gil_used = false`, импорт не
включает GIL; общее состояние рантайма — потоковые стеки (вложенность
компонентов, `ctx` рендера), атомарная подсказка размера буфера и настройки
(`src/config.rs`: atomic/RwLock); данных между рендерами не разделяется.
Проверка: `tests/test_threads.py` (параллельный рендер и компиляция).

```bash
uv venv --python 3.14t .venv   # или обычный 3.14
uv pip install -p .venv/bin/python maturin pytest jinja2 fastapi httpx python-multipart babel css-inline opentelemetry-sdk
.venv/bin/maturin develop --release                   # версионная сборка (по умолчанию; нужна для free-threaded 3.14t)
.venv/bin/maturin develop --release --features abi3   # переносимый abi3-wheel (не для free-threaded)
.venv/bin/python -m pytest tests -q
.venv/bin/python benches/bench_jinja.py               # только release; свои шаблоны в benches/bench_views, сверка разметки с Jinja2
.venv/bin/astrea check example/shop/views             # (из example/shop) компиляция и проверка вызовов
```

## Архитектура

- `src/compile/` — компилятор `.astrea` → исходник Python-модуля
  (`_core.compile_source(source, filename) -> (code, meta)`): `mod.rs` (вход,
  кодоген, маркеры позиций), `header.rs`, `region.rs`, `markup.rs`, `scan.rs`,
  `fastloop.rs` + `fastexpr.rs` (быстрые пути), `positions.rs`.
  `meta`: `name`, `filename`, `params`, `required`, `attrs`, `docstring`,
  `signature` (имя, аннотация, дефолт, строка), `imports`, `calls` (вызовы
  компонентов для проверки при импорте), `spans` (таблица позиций).
  - Разметка разбирается в `Part`: `Lit` (статический HTML), `Expr` (python-выражение),
    `Splat` (`*__astrea_blkN()`). Соседние `Lit` склеиваются; вложенные теги
    раскрываются в родителя без вложенных кортежей. Весь статический HTML —
    модульные константы `_astrea_cN = __rt.safe("...")` (дедуп по содержимому).
  - Контексты тега. flat — только вывод, Python-код их не видит: теги внутри
    разметки и тег, являющийся прямым операндом `yield`/`return` уровня региона
    (вне пользовательских `def`/`class`). expr — всё остальное (`x = <div/>`,
    теги в `#(...)`, аргументы вызовов): настоящий `__rt.tag(name, pre, children,
    void, self_close)`. Тег никогда не рендерится при создании: `ctx` для
    компонентов и контекст `foreign` (svg/math, от него зависит `/>` у
    самозакрывающихся тегов) известны только при рендере.
  - Динамические атрибуты: `_astrea_aN = __rt.attrs(name, items, close)`, вызов
    `_astrea_aN(v1, v2)` даёт `Safe` с началом тега. `items` — кортеж кортежей:
    `("s", name, value, quote)`, `("f", name)`, `("d", name)`, `("c", cls)`,
    `("t", prop)`, `("m",)`; все, кроме `s`/`f`, берут по одному значению.
    Простой путь (нет `c`/`t`/`m` и `d class|style`): статические куски склеены
    заранее и выводятся как написаны (дословно, спека 4.2). Общий путь:
    слияние `class`/`style` на позиции первого вхождения, `#(**mapping)`.
  - Компоненты: `__rt.mkcomp(Comp, _astrea_kN, vals, children)`, где
    `_astrea_kN = __rt.cattrs(items)`. Самозакрывающиеся не-void теги:
    `_astrea_sN = __rt.selfclose(name)` — рантайм решает между `/>` и `></x>`.
  - Режимы региона (тело компонента, `#!python:`): есть `yield` на уровне
    региона — генератор (`return x` → `yield x` + `return`, блок подставляется
    как `*__astrea_blkN()`); иначе обычная функция (`return x` как есть,
    блок — `__astrea_blkN()`).
  - Все строковые литералы в сгенерированном коде — через `py_str`
    (валидный Python; `{:?}` Rust для этого не годится).
- `src/render/` — рантайм (`value`, `attributes`, `component`, `fast/{desc,run}`,
  `ctx`, `debug`, `escape`, `url`): `Tag`, `Component`, `Safe`/`raw`, `SelfClose`,
  `AttrTemplate`, `ComponentFactory`, `render_bytes`/`render_str`. Таблицы вывода
  значений и атрибутов с быстрыми путями по точному типу (`str`, `int`, `float`,
  `bool`, tuple/list); без `extract::<bool>()` и Python-исключений на успешных
  путях. Проверка URL-схем (в т.ч. для не-str значений), JS-атрибуты,
  `render_*` предвыделяют буфер по длине прошлого вывода.
- `python/astrea/loader.py` — импортер `.astrea` через path_hook. Фабрика
  создаётся до выполнения модуля и публикуется в `sys.modules` (взаимная
  рекурсия), затем `factory._bind(func)`; код регистрируется в `_debug`
  (позиции), вызовы компонентов проверяются (`check_calls`) → `CompileError`.
  Подкласс `ComponentFactory` хранит `__name__`, `__doc__`, `__astrea_meta__`.
  Режим `reload` — `ReloadingComponent` (перекомпиляция по mtime). Валидация аргументов
  (`class_`→`class`, `_`→`-`, `**attrs`) — в Rust; `mkcomp` вызывает её напрямую,
  обычные Python-callable остаются валидными компонентами.
### Быстрые циклы

Подходящие `for` на уровне региона (тело компонента или `#!python:`-блок, вне
`def`/`class`) выполняет Rust: `yield __rt.each(_astrea_lN, (iterable), (lambda: имя, ...))`,
где `_astrea_lN = __rt.loop(slot_names, outer_names, targets, body)` — описание тела,
собранное при импорте. Отключение: `ASTREA_NO_FASTLOOP=1` или
`compile_source(..., fast_loops=False)` — тогда кодген прежний.

- Допустимо: `for T in EXPR:` (T — имя или имена через запятую), `if/elif/else`,
  `NAME = EXPR` (присваивания — только в начале списка операторов), `yield`/`return`
  с плоской разметкой или выражением, вложенные `#!python:`-блоки (`blk`;
  `return` допустим только внутри блока). Выражения: атрибуты, индексы, вызовы
  (без `*`/`**`), `+ - * / // % **`, сравнения (в т.ч. цепочки, `in`, `is`),
  `and`/`or`/`not`, `a if c else b`, tuple/list/dict, числа, строки, простые f-строки.
  Всё остальное (lambda, comprehension, срезы, `break`, `+=`, `else` у `for`, ...) —
  молча прежний кодген.
- Цикл остаётся в Python, если имя, связанное циклом (цель, `let`), встречается
  в сгенерированных строках после цикла (для вложенного в составной оператор —
  и до него).
- Имена вне цикла — «внешние»: захватываются `lambda: имя` и вычисляются один раз
  за вызов `each`, при первом использовании.
- Режимы выполнения. `#!python:`-блок вычисляется целиком и только потом рендерится
  (Python вклеивает генератор блока в кортеж родителя): `each(..., False)` возвращает
  `Frag` — чанки `Html` | `Obj`. Точные `str` (экранируются), `Safe`, `int`, `float`
  сразу пишутся в HTML; `None`/`False` — ничего; всё остальное (`True`, подклассы `str`,
  Tag, Component, списки, ...) — `Obj`, рендерится позже `render_value` с настоящими
  `ctx`/`foreign`. В теле компонента (генератор) каждый `yield` рендерится до
  продолжения генератора: `each(..., True)` возвращает `LoopRun`, при рендере он
  выполняет цикл в sync-режиме — после каждого `("y", ...)`/`("ret", ...)` верхнего
  уровня накопленное рендерится в выход, внутри `blk` синхронизация выключена.
- Грамматика описания (`("v", slot)`, `("a", e, name)`, `("c", ...)`, `("for", ...)`, ...) —
  в `src/render/fast/desc.rs` (`d_ex`/`d_st`; `val`/`let`/`for`/ветки `if` могут нести
  позицию `line, col, end`); разбор подмножества — `src/compile/fastexpr.rs` (лексер
  пропускает маркеры позиций), анализ циклов — `src/compile/fastloop.rs`.

### Быстрые тела компонентов

Если всё тело компонента попадает в подмножество быстрых циклов (те же операторы и
выражения; `return` допустим и на верхнем уровне, присваивания — только в начале), а
значения по умолчанию параметров — выражения подмножества, зависящие только от
глобалов, `ctx` и более ранних параметров, компилятор добавляет к модулю
`_astrea_b0 = __rt.body(slot_names, params, attrs_slot, body, globals())` и
`__astrea_render__.__astrea_body__ = _astrea_b0`. Python-функция остаётся как есть
(эталон и запасной вариант). `ComponentFactory`/`Component` берут `__astrea_body__`
и при рендере Component выполняют тело в Rust, не вызывая функцию: слот 0 — `ctx`,
затем параметры (значение из kwargs, `MISSING` → default), `**attrs` — новый dict
остатка kwargs. Компоненты без тела (и Python-callable) вызываются как раньше.

- Выключатели: `ASTREA_NO_FASTBODY=1`, `compile_source(..., fast_bodies=False)`;
  `ASTREA_NO_FASTLOOP=1` / `fast_loops=False` отключают и тела.
- Не-связанные имена в теле — глобалы модуля: `("g", name)` ищется в `globals()`
  модуля, затем в `__builtins__` при каждом обращении, без кеша.
- Тело выполняется в sync-режиме и пишет прямо в выход: каждый `yield`/`return`
  верхнего уровня (вне `#!python:`-блока) рендерится целиком, включая вложенные
  Component, до продолжения тела — как у Python-генератора. Блок внутри `yield`
  вычисляется целиком до рендера этого `yield`.
- Вложенность рендера компонентов ограничена 256 (`RecursionError`), счётчик
  потоковый, с Drop-гардом; относится к любому пути (функция, тело, `__html__`).
- `AttrTemplate` без `#(**mapping)` и с `class`/`style`-слиянием идёт по
  предвычисленному пути (позиции фиксированы, объединённые `class`/`style` стоят на
  позиции первого элемента, который реально что-то добавил); с mapping — общий путь.

- `Env`: `ASTREA_DEBUG=1` — `UnsafeURLError` вместо `about:invalid`;
  `ASTREA_URL_SCHEMES="sms,..."` — доп. схемы URL.

## Известные отклонения от спеки (v1)

- Аргументы компонентов проверяются при импорте шаблона (loader), не в компиляторе.
- Нет TextMate-грамматики (подсветка — плагин PyCharm).
- Ошибки значений, отрендеренных после возврата Python-функции компонента
  (например, `True` в тексте), получают только заметку со стеком компонентов.
- `if x: return <tag>` (inline return) — ошибка компиляции.
- `<` внутри Python-выражений: эвристика — тег начинается только если `<` идёт
  после оператора/скобки/ключевого слова, иначе считается сравнением (`a<b`).

## IDE

- `ide/pycharm/` — плагин PyCharm/IntelliJ с подсветкой `.astrea`: рукописный
  лексер (`AstreaLexer`) со стеком контекстов (теги ↔ Python ↔ `#!python:`/`#!raw:`
  с произвольной вложенностью). Сборка: `./gradlew buildPlugin` в `ide/pycharm`.
  Проверка лексера без IntelliJ SDK: `ide/pycharm/harness/run.sh <файл.astrea>`
  (компилирует против заглушек API, дампит токены).
- `ide/zed/` — расширение Zed с той же подсветкой: tree-sitter грамматика
  `ide/zed/grammars/tree-sitter-astrea` (`tree-sitter generate`, проверка —
  `tree-sitter parse <файл.astrea>`). Вся логика — в `src/scanner.c`, порт
  `AstreaLexer` на external-scanner API (flat token stream; взгляд назад
  заменён отслеживаемым состоянием prev_nl/line_clean/col). Установка:
  `zed: install dev extension` → каталог `ide/zed`.

## Позиции и трейсбеки

Компилятор вставляет в генерируемый код маркеры (нехарактеры U+FDD0/U+FDD1,
в шаблонах запрещены): `S line:col` — текст, скопированный из исходника,
`A line:col` — код, представляющий тег, `E` — конец. `positions::extract`
удаляет их и строит `meta["spans"]`. Рантайм при ошибке вызывает
`astrea._debug`: `rewrite_traceback` заменяет кадры сгенерированного кода
кадрами `.astrea` (с локальными переменными), `push_frame` добавляет кадр
для кода, выполненного Rust, `add_stack_note` — цепочку компонентов.

## Python-пакет (`python/astrea`)

`config` (настройки, пресеты JS-атрибутов, `[tool.astrea]`), `components`
(`@component`), `html` (`script_json`), `urls` (`url`, `Query`), `htmx`, `web`
(`RequestCtx`, CSRF/CSP/ETag, `render_response`), `starlette` (единственный
адаптер — FastAPI/Starlette), `cache`, `assets`, `forms`, `i18n`, `email`,
`telemetry`, `testing`, `preview`, `cli` (`astrea check|stubs|preview`),
`contrib/*.astrea`. Документация с примерами — `docs/`, обзор — `README.md`.
Других адаптеров (Flask, Django, Jinja) не делать.

## Документация

```bash
.venv/bin/mkdocs serve -a 127.0.0.1:8000   # сайт документации (mkdocs.yml, docs/)
.venv/bin/mkdocs build --strict            # проверка ссылок
```

Структура: `docs/index.md` (введение), `docs/tutorial/` (учебник по шагам, для
новичков, в стиле документации FastAPI), `docs/guide/` (темы: что решает и как
пользоваться), `docs/spec.md` и `docs/example.md` — симлинки на `shab.md` и
`example/shop/README.md`. Новые страницы добавлять в `nav` в `mkdocs.yml`.

## Публикация

Репозиторий — `github.com/lesteya/astrea`, пакет на PyPI — `astrea-html`
(`import astrea`). `.github/workflows/release.yml`: тег `v*` собирает wheels и
sdist, прогоняет тесты и публикует через Trusted Publishing (окружение `pypi`);
ручной запуск только собирает и проверяет. Перед тегом поднять `version` в
`pyproject.toml`. Ссылки в `README.md` — абсолютные: он же страница на PyPI.
