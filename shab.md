# Astrea — Спецификация и документация шаблонизатора для Python

**Astrea** — лаконичный, строго типизированный на уровне контракта и ортогональный HTML-шаблонизатор для Python, спроектированный по принципу **80/20** специально для современной серверной веб-разработки (SSR, HTMX, Hotwire, Unpoly).

Astrea — это шаблонизатор **исключительно для HTML-разметки**. Он не пытается парсить или компилировать CSS и JavaScript, не вводит собственный язык фильтров и решает задачи построения серверного интерфейса минимальным набором правил.

---

## Содержание

1. [Философия и принципы проектирования](#1-философия-и-принципы-проектирования)
2. [Требования к шаблонизатору (Техническое задание)](#2-требования-к-шаблонизатору-техническое-задание)
3. [Синтаксис и документация](#3-синтаксис-и-документация)
   - [3.1. Заголовок файла: разделение сигнатуры и кода (`---` и `--`)](#31-заголовок-файла-разделение-сигнатуры-и-кода----и---)
   - [3.2. Строгое правило выражений: `"текст"` против `{expr}`](#32-строгое-правило-выражений-текст-против-expr)
   - [3.3. Комментарии и необрабатываемые блоки (`{# ... #}`, `{raw# ... #}`)](#33-комментарии-и-необрабатываемые-блоки----raw--)
   - [3.4. Умные атрибуты](#34-умные-атрибуты)
   - [3.5. Управление потоком (`@for`, `@if`, `@elif`, `@else`)](#35-управление-потоком-for-if-elif-else)
   - [3.6. Компоненты и слоты (`<Component>`, `<slot />`)](#36-компоненты-и-слоты-component-slot-)
   - [3.7. Частичный рендеринг для HTMX через компоненты](#37-частичный-рендеринг-для-htmx-через-компоненты)
4. [Python API](#4-python-api)
5. [Архитектура движка на Rust (PyO3) — как это работает под капотом](#5-архитектура-движка-на-rust-pyo3--как-это-работает-под-капотом)
6. [Полный сквозной пример: Интернет-магазин на FastAPI + HTMX](#6-полный-сквозной-пример-интернет-магазин-на-fastapi--htmx)

---

## 1. Философия и принципы проектирования

Традиционные шаблонизаторы Python (Jinja2, Django Templates, Mako) несут наследие 2000-х годов:
- **Нарушение ортогональности:** для композиции вёрстки одновременно существуют `extends`, `block`, `include`, `macro`, `call`, `import`.
- **Параллельный язык выражений:** собственные фильтры (`|default`, `|round`, `|length`) с нестандартными правилами приоритета вместо нативного Python.
- **Визуальный шум:** необходимость закрывать и HTML-теги (`</div>`), и теги шаблона (`{% endif %}`, `{% endfor %}`, `{% endblock %}`).
- **Отсутствие контракта при вызове:** шаблон принимает обезличенный `dict`, из-за чего ни IDE, ни тайпчекеры (`mypy`, `pyright`) в Python-коде не знают, какие аргументы нужно передать в шаблон.

### Принцип 80/20 и ортогональности в Astrea

Astrea фокусируется исключительно на генерации HTML и опирается на **4 базовых механизма**:

| Задача | Что выброшено из Jinja2 | Механизм в Astrea |
| :--- | :--- | :--- |
| Сигнатура и локальный код | Неявный `context: dict`, фильтр `\|default`, `{% set %}` | Блок `---` с явным разделителем `--` между входными аргументами и локальным кодом |
| Выражения и строки | `{{ ... }}`, фильтры `\|`, кастомная интерполяция в кавычках | `attr="текст"` — всегда статика; `{expr}` — всегда чистый Python (включая `f"..."`) |
| Условия и циклы | `{% if %}...{% endif %}`, `{% for %}...{% endfor %}` | Директивы `@for`, `@if`, `@elif`, `@else` прямо на HTML-тегах |
| Композиция и частичный рендер | `extends`, `block`, `include`, `macro`, `import` | **Файл = Компонент = Единица рендера** (`<Layout>`, `<Card>`, `<slot />`) |

---

## 2. Требования к шаблонизатору (Техническое задание)

### 2.1. Функциональные требования

1. **Двухсекционный заголовок файла (Frontmatter `---` и разделитель `--`):**
   - Каждый файл `.astrea` может начинаться с блока `--- ... ---`.
   - Блок делится строкой `--` на две логические части:
     1. **Секция сигнатуры (до `--`):** импорты типов/компонентов и объявления входных параметров с типами и значениями по умолчанию (`title: str`, `page: int = 1`). Эта секция строго декларативна и определяет публичный контракт компонента для Python-кода. Значения по умолчанию вычисляются заново при каждом вызове.
     2. **Секция произвольного кода (после `--`, необязательная):** любые импорты и исполняемый код Python, который выполняется в начале рендера шаблона в единой локальной области видимости вместе с входными параметрами.
   - При вызове компонента без обязательного аргумента или с неизвестным аргументом выбрасывается стандартный Python `TypeError`.

2. **Строгое разделение статики и Python-выражений (`"..."` vs `{expr}`):**
   - `attr="текст"` и `attr='текст'` — **всегда статическая строка**. Внутри кавычек никакие `{...}` не интерполируются. Это позволяет писать JSON в атрибутах (`hx-vals='{"id": 1}'`) без экранирования.
   - `{expr}` (в тексте или в значении атрибута `attr={expr}`) — **всегда обычное выражение Python**.
   - Для подстановки переменных в строки и форматирования чисел/дат используется стандартный механизм Python — **f-строки**: `href={f"/items/{item.id}"}`, `{f"{price:,.0f}"} ₽`.
   - Запрет на кастомные пайп-фильтры (`|`).

3. **Только HTML и механизм игнорирования блоков (комментирование для шаблонизатора):**
   - Astrea работает исключительно с HTML-разметкой и не занимается разбором CSS или JavaScript.
   - Шаблонные комментарии `{# ... #}` полностью вырезаются из итогового HTML и не анализируются шаблонизатором.
   - Блок `{raw# ... #}` отключает анализ шаблонизатора внутри себя: всё содержимое между `{raw#` и `#}` вообще не парсится на предмет `{expr}` или `@`-директив и передаётся в выходной буфер байт-в-байт (сами маркеры `{raw#` и `#}` снимаются). Это позволяет при необходимости вставить любой кусок JS, CSS или сторонней разметки со скобками `{}` без конфликтов с шаблонизатором.
   - Обычные HTML-комментарии `<!-- ... -->` также не интерполируют `{expr}` внутри себя и выводятся в HTML как статика.

4. **Умная обработка HTML-атрибутов (по типу возвращаемого значения Python):**
   - Шаблонизатор **не хранит** зашитый список «булевых имён атрибутов», а определяет поведение строго по результату вычисления `val` в `attr={val}` (через оператор идентичности `is`):
     - `val is None` или `val is False` — атрибут полностью опускается из итогового HTML (`""`);
     - `val is True` — рендерится только имя атрибута без значения (`disabled`, `selected`);
     - любое другое значение (`str`, `int`, `float`, включая `0` и `""`) — рендерится как `attr="значение"` с экранированием.
   - В текстовых узлах `{expr}` значение `None` рендерится как пустая строка `""` (чтобы в вёрстку никогда не попадал текст `"None"`).
   - Сокращённая запись одноимённых атрибутов: `{src}` эквивалентно `src={src}`.
   - Условные CSS-классы: `class:active={is_active}` добавляет класс `active` к основному атрибуту `class`, только если `bool(is_active)` истинно.
   - Распаковка словаря атрибутов: `{...attrs}` рендерит пары ключ-значение из словаря по тому же правилу (`None` и `False` опускаются, `True` рендерит флаг) с валидацией имён атрибутов.

5. **Декларативное управление потоком на тегах:**
   - Только фиксированный список `@`-атрибутов является директивами шаблонизатора: `@for`, `@if`, `@elif`, `@else`, `@slot`.
   - Директивы `@for`, `@if`, `@elif`, `@else` записываются на самом HTML-теге или компоненте; граница действия директивы совпадает с закрывающим тегом этого элемента.
   - При наличии `@for` и `@if` на одном и том же теге порядок вычисления строго фиксирован: **сначала `@for`, затем `@if` как фильтр итерации** (аналог `[x for x in items if cond]`). Также поддерживается запись фильтра прямо в цикле: `@for={x in items if cond}`.
   - Директива `@else` (и `@elif`) на непосредственно следующем соседнем теге срабатывает как для `@if`, так и для `@for` (если коллекция пуста или все элементы были отфильтрованы условием).
   - Для группировки нескольких тегов без создания обёрточного DOM-элемента поддерживается виртуальный тег `<> ... </>` (например, `<@if={user.is_admin}> ... </>`).

6. **Компонентная модель (Компонент = Единица рендера):**
   - Любой тег с заглавной буквы (`<Layout>`, `<ProductList>`, `<BuyButton>`) разрешается в соответствующий компонент (импортированный в секции `---` или расположенный в текущем пакете шаблонов).
   - Вложенное содержимое передаётся в дочерний компонент через `<slot />`. Поддерживаются именованные слоты (`<slot name="actions" />` и атрибут `@slot="actions"`).
   - Частичный рендеринг для HTMX / Hotwire выполняется через **прямой рендер нужного компонента** (или нескольких компонентов для Out-of-Band обновлений), у каждого из которых своя чёткая и минимальная сигнатура входных параметров.

### 2.2. Нефункциональные требования (Безопасность, Производительность, DX)

1. **Автоэкранирование HTML и защита атрибутов (XSS-безопасность):**
   - Шаблоны `.astrea` являются частью исходного кода приложения (как `.py`-файлы) и не предназначены для выполнения пользовательских шаблонов из ненадёжных источников.
   - Все значения `{expr}` в теле тегов и атрибутах по умолчанию приводятся к строке и экранируются (`&`, `<`, `>`, `"`, `'`).
   - При подстановке `attr={expr}` в URL-атрибуты (`href`, `src`, `action`, `formaction`, `poster`, `hx-get`, `hx-post`, `hx-put`, `hx-delete`, `hx-patch`) значение нормализуется (удаляются управляющие символы и пробелы в начале) и проверяется в нижнем регистре: опасные схемы (`javascript:`, `vbscript:`, `data:`) блокируются.
   - При распаковке `{...attrs}` ключи словаря проверяются на допустимость символов имени HTML-атрибута (запрещены пробелы, кавычки, `>`, `/`, `=`).
   - Вывод сырого HTML возможен только через встроенный враппер `raw(html_str)` или поддержку стандартного протокола `__html__()` (совместимость с `MarkupSafe`).

2. **Производительность и архитектура на Rust (PyO3) без генерации `.py`-файлов:**
   - Ядро шаблонизатора (лексер, парсер, компилятор инструкций, буфер вывода и XSS-экранировщик) реализуется на **Rust (через PyO3)** без генерации промежуточных `.py`-файлов на диске.
   - Статические фрагменты HTML (включая блоки `{raw# ... #}`) хранятся в памяти Rust как готовые UTF-8 байты (`&[u8]`), а сборка ответа происходит в единый преаллоцированный буфер `Vec<u8>` в памяти Rust.
   - f-строки вида `{f"/items/{item.id}"}` разбираются парсером Rust на этапе компиляции в последовательность статических байтовых кусков и прямых чтений переменных без создания временных строк в Python.
   - Простые выражения (`{p.name}`, `{not p.in_stock}`, `{category == "run"}`) исполняются напрямую из Rust через CPython C-API (`PyObject_GetAttr`, сравнение указателей `Py_True`/`Py_False`/`Py_None`).
   - Произвольный Python-код (секция после `--` и сложные выражения с вызовами функций) компилируется один раз при загрузке в памяти в `PyCodeObject` без записи на диск.
   - Экранирование HTML выполняется в Rust с использованием **SIMD-инструкций** (AVX2 / SSE2 / NEON) при записи в выходной буфер `Vec<u8>`.

3. **Типизация контракта компонентов для IDE:**
   - Типизация проверяет внешний контракт компонента (вызов шаблона из Python-кода и передачу аргументов), не усложняя движок проверкой типов внутри самого HTML-шаблона.
   - Поскольку секция аргументов (до `--`) отделена от произвольного кода, генератор `.pyi` стабов мгновенно извлекает сигнатуру всех компонентов без выполнения их кода, обеспечивая автодополнение и проверку `mypy` / `pyright` при вызове `render(CatalogPage(...))`.

---

## 3. Синтаксис и документация

### 3.1. Заголовок файла: разделение сигнатуры и кода (`---` и `--`)

В начале файла блок `--- ... ---` чётко разделяет **входные аргументы шаблона** и **произвольно выполняемый Python-код** с помощью линии `--`:

```python
---
from app.models import Cart, Product

# 1. Секция аргументов (строгая сигнатура компонента)
title: str
cart: Cart
products: list[Product] = []
--
# 2. Секция произвольного кода (выполняется при каждом рендере)
from random import random

r = random()
in_stock_count = sum(1 for p in products if p.in_stock)
---
```

**Почему это важно:**
- **Честный контракт:** глядя на верхнюю часть до `--`, разработчик и тайпчекер в Python сразу видят точный список аргументов, которые нужно передать при вызове компонента.
- **Безопасные значения по умолчанию:** выражения дефолтных значений в секции сигнатуры (`products: list[Product] = []`) вычисляются заново на каждый вызов, поэтому мутабельные дефолты не разделяются между запросами.
- **Никаких ограничений на Python-код:** после `--` можно писать любые импорты, вызовы функций, генераторы и вычисления в единой области видимости с аргументами, не боясь, что локальная переменная случайно станет входным параметром шаблона.
- Если произвольный код не нужен, секция `--` просто опускается:
  ```python
  ---
  from app.models import Cart

  title: str
  cart: Cart
  ---
  ```

---

### 3.2. Строгое правило выражений: `"текст"` против `{expr}`

В Astrea действует простое правило:

1. **`attr="текст"` — всегда статическая строка.** Внутри кавычек ничего и никогда не интерполируется.
2. **`{expr}` — всегда обычное выражение Python.** Если нужно собрать строку из переменных или отформатировать число, в Python уже есть **f-строки**: `href={f"/items/{item.id}"}`, `{f"{price:,.0f}"}`.
3. **Удвоенные скобки `{{` и `}}`** в тексте выводят литеральные символы `{` и `}`.

#### Примеры:
```html
<!-- Статическая строка: скобки внутри кавычек игнорируются шаблонизатором! -->
<!-- Удобно для JSON в атрибутах HTMX без всякого экранирования: -->
<div hx-vals='{"source": "catalog", "version": 2}'>

  <!-- Python-выражение в атрибуте через обычную f-строку -->
  <a href={f"/products/{product.slug}?ref={r}"}>
    {product.name}
  </a>

  <!-- Форматирование цены и даты штатными средствами Python -->
  <p class="price">{f"{product.price:,.0f}"} ₽</p>
  <time>{f"{product.created_at:%d.%m.%Y}"}</time>

  <!-- Тернарный оператор Python -->
  <span>{"В наличии" if product.in_stock else "Нет на складе"}</span>

  <!-- Вывод доверенного HTML без экранирования -->
  <div class="prose">{raw(product.description_html)}</div>
</div>
```

---

### 3.3. Комментарии и необрабатываемые блоки (`{# ... #}`, `{raw# ... #}`)

Поскольку Astrea является шаблонизатором исключительно для HTML, он не парсит JS или CSS. Для комментирования и вывода произвольного кода без участия анализатора предусмотрены три механизма:

#### 1. Комментарии шаблона (`{# ... #}`)
Полностью игнорируются парсером выражений и **удаляются** из итогового HTML:
```html
{# Временно отключённый блок:
   <BuyButton product={p} {cart} />
   Даже {несуществующий_код()} здесь не вызовет ошибку! #}
```

#### 2. Обычные HTML-комментарии (`<!-- ... -->`)
Передаются в итоговый HTML как есть, но `{...}` внутри них **не интерполируются**.

#### 3. Необрабатываемый (сырой) блок (`{raw# ... #}`)
Если в HTML всё же нужно вставить блок со множеством фигурных скобок (например, внешний сниппет JS, JSON-LD разметку или примеры кода), который **не должен анализироваться шаблонизатором**, используется блок `{raw# ... #}`.

Шаблонизатор снимает маркеры `{raw#` и `#}`, а всё содержимое внутри копирует в HTML-ответ байт-в-байт, вообще не запуская на нём парсер `{expr}` и `@`-директив:

```html
{raw#
<script type="application/ld+json">
{
  "@context": "https://schema.org",
  "@type": "Store",
  "name": "SneakerShop"
}
</script>
<script>
  document.addEventListener("htmx:configRequest", (e) => {
    const meta = { client: "web" };
    console.log(meta);
  });
</script>
#}
```

Или для вывода примеров самого синтаксиса шаблонизатора:
```html
{raw#<code class="example">Пример синтаксиса: {product.name} и @if={cond}</code>#}
```

---

### 3.4. Умные атрибуты

Поскольку `attr={expr}` принимает любой объект Python, шаблонизатор автоматически обрабатывает типичные задачи вёрстки:

#### 1. Сокращённая передача одноимённых переменных
Если имя атрибута (или пропа компонента) совпадает с именем переменной в Python:
```html
<!-- Вместо id={id} src={src} alt={alt} -->
<img {id} {src} {alt}>

<!-- Вместо <CartBadge cart={cart} /> -->
<CartBadge {cart} />
```

#### 2. Единое правило значения атрибута (`is True`, `is False`, `is None`)
Astrea не гадает по имени атрибута, булевый он или строковый — всё решает **тип значения**, которое вернуло выражение `attr={val}`:

| Значение `val` в Python | Результат в HTML | Пример |
| :--- | :--- | :--- |
| `val is None` или `val is False` | Атрибут не рендерится | `disabled={False}` → *(пусто)*<br>`value={None}` → *(пусто)* |
| `val is True` | Только имя атрибута (флаг) | `disabled={True}` → `disabled` |
| Любое другое (`str`, `int`, `0`, `""`) | `attr="значение"` | `src={img_src}` → `src="/a.jpg"`<br>`value={0}` → `value="0"` |

```html
<img src={img_src}>
<input type="number" name="max_price" value={max_price}>
<button disabled={not product.in_stock}>Купить</button>
<option value="run" selected={category == "run"}>Беговые</option>
```
- Если `max_price = None`, атрибут `value` просто исчезнет (без `value="None"`).
- Если `max_price = 0`, то `0 is False` ложно → выведется `value="0"`.
- Если для HTMX или ARIA нужна именно строка `"true"` или `"false"`, передаётся строка: `hx-swap-oob={"true" if oob else None}`, `aria-expanded={"true" if is_open else "false"}`.

#### 3. Динамические CSS-классы (`class:имя={условие}`)
```html
<article class="card"
         class:card-hit={product.is_bestseller}
         class:out-of-stock={not product.in_stock}>
```
Если оба условия истинны, сгенерируется:
```html
<article class="card card-hit out-of-stock">
```

#### 4. Спред-атрибуты (`{...dict}`)
Распаковывает словарь Python в атрибуты тега:
```html
<button class="btn" {...extra_attrs}>Нажми</button>
```

---

### 3.5. Управление потоком (`@for`, `@if`, `@elif`, `@else`)

Условия и циклы пишутся как атрибуты того тега, который нужно повторить или скрыть. Никаких закрывающих `endif` и `endfor` нет.

#### Условия (`@if`, `@elif`, `@else`)
```html
<span class="badge-green" @if={product.stock > 5}>Много</span>
<span class="badge-yellow" @elif={product.stock > 0}>Осталось {product.stock} шт.</span>
<span class="badge-gray" @else>Нет в наличии</span>
```

#### Циклы (`@for` + `@else`)
```html
<ul>
  <li @for={item in cart.items}>
    {item.name} — {item.qty} × {f"{item.price:,.0f}"} ₽
  </li>
  <li class="empty" @else>Ваша корзина пуста</li>
</ul>
```
Распаковка кортежей и `enumerate` работают штатно, как в заголовке цикла `for` в Python:
```html
<tr @for={idx, (title, value) in enumerate(product.specs.items(), start=1)}>
  <td>{idx}</td>
  <td>{title}</td>
  <td>{value}</td>
</tr>
```

#### Фильтрация в цикле (`@for` с `if` или `@if` на одном теге)
Отфильтровать элементы можно прямо в выражении `@for` (как в списковом включении Python) либо атрибутом `@if` на том же теге. Если ни один элемент не прошёл фильтр (или список был пуст), сработает соседний `@else`:

```html
<article class="card" @for={p in products if p.in_stock}>
  <h3>{p.name}</h3>
</article>
<p class="empty" @else>Доступных товаров сейчас нет</p>
```

#### Группировка нескольких тегов без лишнего `<div>` (`<> ... </>`)
Когда условие или цикл должны обернуть сразу несколько соседних тегов или текст, не создавая лишней обёртки в DOM:

```html
<@if={user.is_admin}>
  <a href={f"/admin/products/{product.id}/edit"}>Редактировать</a>
  <button hx-delete={f"/admin/products/{product.id}"}>Удалить</button>
</>
```

---

### 3.6. Компоненты и слоты (`<Component>`, `<slot />`)

В Astrea **любой файл шаблона является компонентом**. Нет разницы между «страницей», «лейаутом», «макросом» и «паршалом».

#### Создание компонента (`views/Modal.astrea`)
```html
---
title: str
open: bool = False
---

<div class="modal-backdrop" hidden={not open}>
  <div class="modal-window">
    <header class="modal-header">
      <h2>{title}</h2>
      <slot name="actions" />
    </header>

    <div class="modal-body">
      <slot>Пустое окно</slot>
    </div>
  </div>
</div>
```

#### Использование компонента
```html
<Modal title="Быстрый просмотр" open={True}>
  <button @slot="actions" class="close-btn">✕</button>
  <p>Описание товара {product.name}</p>
</Modal>
```

---

### 3.7. Частичный рендеринг для HTMX через компоненты

Почему в Astrea **нет** частичного рендера произвольного куска по `fragment="id"` внутри огромной страницы:
- Если страница `CatalogPage` требует в своих аргументах `categories`, `banners`, `user`, `seo_meta`, то при попытке отрендерить из неё одну кнопку непонятно, какие аргументы обязательны, а какие нет.
- Вместо этой магии работает чистое правило: **Компонент = Единица рендера**.

Если какой-то блок интерфейса может обновляться отдельно через HTMX (список товаров при скролле, кнопка покупки, бейдж корзины), он является обычным компонентом со своей собственной честной сигнатурой в `---`:

1. **`CartBadge.astrea`** принимает только `cart: Cart` (и опциональный `oob: bool = False`).
2. **`BuyButton.astrea`** принимает только `product: Product` и `cart: Cart`.
3. **`ProductList.astrea`** принимает только `products`, `cart`, `category`, `max_price` и `next_page`.

А когда серверу нужно в одном ответе HTMX вернуть **сразу несколько компонентов** (например, обновлённую кнопку + обновлённый бейдж корзины в шапке с `hx-swap-oob="true"`), функция `render()` просто принимает несколько вызовов компонентов подряд:

```python
return render(
    BuyButton(product=product, cart=cart),
    CartBadge(cart=cart, oob=True),
)
```
Никаких лишних аргументов, никакой магии: каждый компонент требует ровно те данные, которые нужны лично ему.

---

## 4. Python API

Каждый `.astrea` файл импортируется как вызываемый типизированный компонент.
- `render(*components, status_code=200, headers=None)` склеивает их HTML и возвращает HTTP-ответ (`HTMLResponse`);
- `render_bytes(*components)` возвращает готовый `bytes` (UTF-8);
- `render_str(*components)` возвращает строку `str`.

```python
from astrea import render, render_bytes, render_str
from views import CatalogPage, ProductList, BuyButton, CartBadge

# 1. Рендер полной страницы (проверяются все аргументы CatalogPage)
response = render(
    CatalogPage(
        products=items,
        cart=cart,
        category="run",
        next_page=2,
    ),
    headers={"Vary": "HX-Request"},
)

# 2. Рендер только порции товаров для фильтрации или бесконечного скролла
response = render(
    ProductList(
        products=items,
        cart=cart,
        category="run",
        next_page=2,
    ),
    headers={"Vary": "HX-Request"},
)

# 3. Рендер нескольких независимых компонентов в одном ответе (HTMX Out-of-Band)
response = render(
    BuyButton(product=product, cart=cart),
    CartBadge(cart=cart, oob=True),
)
```

---

## 5. Архитектура движка на Rust (PyO3) — как это работает под капотом

Чтобы добиться высокой скорости рендеринга и **не генерировать промежуточные `.py`-файлы на диске**, ядро Astrea написано на **Rust (PyO3)** и работает напрямую с CPython C-API в памяти:

### 1. Компиляция в плоскую ленту инструкций (Instruction Tape) в памяти
При первой загрузке `.astrea`-файла парсер на Rust разбирает его в компактный массив инструкций в памяти Rust (`EmitStaticBytes`, `EvalFastAttr`, `EvalPyCode`, `RenderAttr`, `RenderClassList`, `LoopStart`, `BranchIf`). Блоки `{raw# ... #}` на этапе лексера сразу превращаются в `EmitStaticBytes`, а комментарии `{# ... #}` отбрасываются.

### 2. Единый байтовый буфер `Vec<u8>` и декомпозиция f-строк
В обычных шаблонизаторах Python создаются тысячи мелких объектов `str`, которые затем склеиваются через `"".join()`, нагружая аллокатор и сборщик мусора.
В Astrea:
- Все статические куски HTML склеиваются на этапе парсинга и лежат в памяти Rust как готовые UTF-8 срезы `&[u8]`.
- Выражения с f-строками вида `{f"/products/{p.slug}?ref={r}"}` разбираются парсером Rust на этапе компиляции в цепочку статических срезов и прямых подстановок переменных — без создания промежуточной Python-строки.
- На каждый вызов `render()` Rust выделяет **один непрерывный буфер `Vec<u8>`** с преаллоцированной ёмкостью (размер статики + оценка для динамических узлов).
- Для ASGI-фреймворков (FastAPI / Starlette / Litestar) Rust отдаёт готовый `bytes` напрямую в HTTP-ответ, пропуская этап перекодирования `str → utf-8`.

### 3. Двухуровневое выполнение выражений (Fast-Path C-API + In-Memory `PyCodeObject`)
1. **Fast-Path без вызова интерпретатора:**
   Парсер на Rust распознаёт частые паттерны: чтение переменных и цепочек атрибутов (`{p.name}`, `{cart.total_qty}`), отрицание (`{not p.in_stock}`), простые сравнения (`{category == "run"}`) и итерацию (`@for={p in products}`).
   Rust выполняет их напрямую через вызовы CPython C-API (`PyObject_GetAttr`, `PyObject_GetIter`, проверка указателей `val is Py_True / Py_False / Py_None`) без создания стекового фрейма Python.
2. **In-Memory `PyCodeObject` для произвольного Python (сложные выражения и блок `--`):**
   Секция кода после `--` и сложные выражения (генераторы, вызовы функций, нестандартные форматтеры) один раз при загрузке шаблона оборачиваются и компилируются в памяти в `PyCodeObject`, где входные параметры компонента доступны как быстрые локальные переменные (`FAST` locals), благодаря чему генераторы и замыкания корректно видят все аргументы шаблона.

### 4. SIMD-экранирование и обработка атрибутов в Rust
- Когда выражение возвращает строку Python, Rust читает её буфер напрямую (для ASCII — zero-copy, для UCS-2/UCS-4 кириллицы — прямое кодирование из внутреннего представления CPython в выходной `Vec<u8>` без создания кэша в куче Python) и прогоняет через **SIMD-экранировщик** (SSE2 / AVX2 / ARM NEON).
- Правило атрибутов (`None`/`False` → пропуск, `True` → флаг, остальное → `attr="val"`) и сборка условных классов `class:name={cond}` выполняются целиком в Rust.

---

## 6. Полный сквозной пример: Интернет-магазин на FastAPI + HTMX

Ниже приведён полный код витрины интернет-магазина (чистый HTML + HTMX, без встроенного JS и CSS в шаблонах):
- полноценная SEO-индексация;
- фильтрация без перезагрузки страницы с обновлением URL и корректной работой кнопки «Назад»;
- бесконечный скролл (`revealed`);
- JSON-LD микроразметка внутри необрабатываемого блока `{raw# ... #}`;
- добавление товара в корзину с одновременным обновлением кнопки и счётчика в шапке.

### 1. Бейдж корзины (`views/CartBadge.astrea`)

```html
---
from app.models import Cart

cart: Cart
oob: bool = False
---

<a id="cart-badge"
   href="/cart"
   class="cart-link"
   hx-swap-oob={"true" if oob else None}>
  Корзина: {cart.total_qty} шт. ({f"{cart.total_price:,.0f}"} ₽)
</a>
```

### 2. Кнопка покупки (`views/BuyButton.astrea`)

```html
---
from app.models import Product, Cart

product: Product
cart: Cart
--
in_cart = product.id in cart.product_ids
qty = cart.qty_of(product.id)
---

<button id={f"buy-btn-{product.id}"}
        hx-post={f"/cart/add/{product.id}"}
        hx-target="this"
        hx-swap="outerHTML"
        disabled={not product.in_stock}
        class="btn"
        class:in-cart={in_cart}>
  <@if={not product.in_stock}>Нет в наличии</>
  <@elif={in_cart}>✓ В корзине ({qty})</>
  <@else>В корзину</>
</button>
```

### 3. Список карточек + бесконечный скролл (`views/ProductList.astrea`)

```html
---
from app.models import Product, Cart
from views import BuyButton

products: list[Product]
cart: Cart
category: str = ""
max_price: int | None = None
next_page: int | None = None
--
from urllib.parse import urlencode

next_url = None
if next_page is not None:
    params = {"page": next_page}
    if category:
        params["category"] = category
    if max_price is not None:
        params["max_price"] = max_price
    next_url = f"/products?{urlencode(params)}"
---

<article class="card" @for={p in products}>
  <h2><a href={f"/products/{p.slug}"}>{p.name}</a></h2>
  <p class="price">{f"{p.price:,.0f}"} ₽</p>
  <BuyButton product={p} {cart} />
</article>

<p class="empty-state" @else>
  По вашему запросу ничего не найдено.
</p>

{# Маячок бесконечного скролла: заменяет сам себя (outerHTML) на следующую порцию ProductList #}
<div @if={next_url}
     hx-get={next_url}
     hx-trigger="revealed"
     hx-target="this"
     hx-swap="outerHTML"
     class="scroll-trigger">
  <a href={next_url}>Загружаем ещё товары...</a>
</div>
```

### 4. Базовый макет (`views/Layout.astrea`)

```html
---
from app.models import Cart
from views import CartBadge

title: str
cart: Cart
---

<!DOCTYPE html>
<html lang="ru">
<head>
  <meta charset="utf-8">
  <title>{title} — Магазин</title>
  <link rel="stylesheet" href="/static/app.css">
  <script src="/static/htmx.min.js" defer></script>
  {raw#
  <script type="application/ld+json">
  {
    "@context": "https://schema.org",
    "@type": "Store",
    "name": "SneakerShop"
  }
  </script>
  #}
</head>
<body>
  <header class="site-header">
    <a href="/products" class="logo">SneakerShop</a>
    <CartBadge {cart} />
  </header>

  <main class="container">
    <slot />
  </main>
</body>
</html>
```

### 5. Полная страница каталога (`views/CatalogPage.astrea`)

```html
---
from app.models import Product, Cart
from views import Layout, ProductList

products: list[Product]
cart: Cart
category: str = ""
max_price: int | None = None
next_page: int | None = None
---

<Layout title="Каталог кроссовок" {cart}>
  <h1>Каталог кроссовок</h1>

  <details class="size-help">
    <summary>Как подобрать размер?</summary>
    <p>Измерьте стопу в сантиметрах вечером.</p>
  </details>

  {# Форма фильтров: обновляет внутренность #grid и URL в адресной строке #}
  <form hx-get="/products"
        hx-target="#grid"
        hx-swap="innerHTML"
        hx-trigger="change, keyup delay:400ms from:input"
        hx-push-url="true"
        class="filters">

    <select name="category">
      <option value="" selected={category == ""}>Все категории</option>
      <option value="run" selected={category == "run"}>Беговые</option>
      <option value="winter" selected={category == "winter"}>Зимние</option>
    </select>

    <input type="number"
           name="max_price"
           value={max_price}
           placeholder="Цена до, ₽">
  </form>

  <div id="grid" class="products-grid">
    <ProductList {products} {cart} {category} {max_price} {next_page} />
  </div>
</Layout>
```

### 6. Сервер на FastAPI (`app/main.py`)

```python
from typing import Annotated
from fastapi import FastAPI, Request
from pydantic import BeforeValidator
from astrea import render
from views import CatalogPage, ProductList, BuyButton, CartBadge

app = FastAPI()

# Пустое поле <input type="number" name="max_price"> браузер отправляет как ?max_price=
EmptyStrToNone = BeforeValidator(lambda v: None if v == "" else v)


def is_htmx_partial(request: Request) -> bool:
    return (
        request.headers.get("HX-Request") == "true"
        and request.headers.get("HX-History-Restore-Request") != "true"
    )


@app.get("/products")
def list_products(
    request: Request,
    category: str = "",
    max_price: Annotated[int | None, EmptyStrToNone] = None,
    page: int = 1,
):
    cart = get_current_cart(request)
    items, has_more = db.find_products(
        category=category,
        max_price=max_price,
        page=page,
        per_page=12,
    )
    next_page = page + 1 if has_more else None

    # Если запрос пришёл от HTMX (фильтр ИЛИ бесконечный скролл) —
    # рендерим только компонент ProductList.
    if is_htmx_partial(request):
        return render(
            ProductList(
                products=items,
                cart=cart,
                category=category,
                max_price=max_price,
                next_page=next_page,
            ),
            headers={"Vary": "HX-Request"},
        )

    # Для поисковых роботов, прямого входа и восстановления истории — полная страница.
    return render(
        CatalogPage(
            products=items,
            cart=cart,
            category=category,
            max_price=max_price,
            next_page=next_page,
        ),
        headers={"Vary": "HX-Request"},
    )


@app.post("/cart/add/{product_id}")
def add_to_cart(request: Request, product_id: int):
    cart = get_current_cart(request)
    product = db.get_product(product_id)
    cart.add(product)

    # Рендерим два маленьких компонента, каждый со своими честными аргументами:
    # 1) BuyButton — заменит нажатую кнопку
    # 2) CartBadge(oob=True) — фоном обновит счётчик в шапке
    return render(
        BuyButton(product=product, cart=cart),
        CartBadge(cart=cart, oob=True),
    )
```
