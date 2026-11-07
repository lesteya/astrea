# Первый компонент

Компонент — это файл `.astrea`: кусочек страницы, который принимает данные и
возвращает HTML. Похоже на функцию Python, только результат — разметка.

## Шаг 1. Папка для компонентов

Создайте рядом с вашим кодом папку `views` и в ней файл `Hello.astrea`:

```text
myshop/
├── views/
│   └── Hello.astrea
└── main.py
```

!!! info "Имя файла = имя компонента"
    `Hello.astrea` становится компонентом `Hello`. Имена компонентов пишутся с
    большой буквы — так Astrea отличает их от обычных HTML-тегов.

## Шаг 2. Код компонента

```python title="views/Hello.astrea"
---
name: str
---

return <p class="greeting">Привет, #(name)!</p>
```

Разберём по частям:

- Между строками `---` — **сигнатура**: какие данные принимает компонент.
  Здесь один параметр `name` типа `str` (строка).
- После второй `---` — **тело**: обычный Python-код. Строка `return <p ...>`
  возвращает HTML-тег.
- `#(name)` — **подстановка**: на это место попадёт значение `name`.

## Шаг 3. Рендер

```python title="main.py"
import astrea  # (1)!
from views import Hello  # (2)!

html = astrea.render_str(Hello(name="Аня"))  # (3)!
print(html)
```

1. Импорт `astrea` подключает загрузчик файлов `.astrea`.
2. Файл `views/Hello.astrea` импортируется как обычный модуль Python.
3. `Hello(name="Аня")` создаёт компонент с данными, `render_str` превращает его в HTML.

Запуск:

```bash
.venv/bin/python main.py
```

```html
<p class="greeting">Привет, Аня!</p>
```

## Что произошло

1. При `from views import Hello` Astrea прочитала `Hello.astrea` и
   **скомпилировала** его в Python-код. Это происходит один раз — при импорте.
2. `Hello(name="Аня")` проверила аргументы и создала объект компонента. Сам
   HTML ещё не построен — это происходит только при рендере.
3. `render_str` построил HTML-строку. Для веб-ответа есть `render_bytes` — он
   сразу отдаёт байты, это чуть быстрее.

## Ошибки видны сразу

Компонент проверяет аргументы, как функция:

```python
Hello()                # TypeError: Hello: missing required arguments: name
Hello(name="Аня", age=3)  # TypeError: Hello: unexpected arguments: age
```

А если в шаблоне опечатка, ошибка укажет точное место в файле `.astrea`:

```text
astrea._core.CompileError: views/Hello.astrea:5:8: unclosed tag `<p>`
```

## Значения по умолчанию и документация

```python title="views/Hello.astrea"
---
"""Приветствие покупателя."""

name: str
excited: bool = False
---

mark = "!" if excited else "."
return <p class="greeting">Привет, #(name)#(mark)</p>
```

- Строка в тройных кавычках — описание компонента (видно в подсказках IDE).
- `excited: bool = False` — необязательный параметр со значением по умолчанию.
- Перед `return` можно писать любой Python-код: переменные, вычисления.

```python
astrea.render_str(Hello(name="Аня", excited=True))   # <p class="greeting">Привет, Аня!</p>
```

## Итог

- компонент — файл `Имя.astrea` в пакете (папке), импортируется как модуль;
- сигнатура между `---`, тело — Python, тег — значение, которое можно вернуть;
- `#(выражение)` подставляет значение;
- `render_str(...)` / `render_bytes(...)` превращают компонент в HTML.

Дальше — [вывод данных и экранирование](03-values.md).
