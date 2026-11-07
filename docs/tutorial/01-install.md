# Установка

В этой главе вы установите Astrea и отрендерите первую строку HTML.

## Что понадобится

- **Python 3.14** или новее. Проверить версию:

    ```bash
    python3 --version
    ```

- **Rust** — ядро Astrea написано на Rust и собирается из исходников.
  Установить: <https://rustup.rs> (одна команда в терминале).
- **uv** — быстрый менеджер пакетов для Python (можно и обычный `pip`).
  Установить: <https://docs.astral.sh/uv/>.

!!! info "Что такое виртуальное окружение"
    Это отдельная папка (`.venv`) со своим Python и своими библиотеками. Так
    библиотеки одного проекта не мешают другому. Все команды ниже используют
    Python именно оттуда: `.venv/bin/python`.

## Шаг 1. Окружение и зависимости

В папке проекта Astrea:

```bash
uv venv --python 3.14 .venv
uv pip install -p .venv/bin/python maturin pytest fastapi uvicorn httpx python-multipart babel
```

- `maturin` собирает Rust-часть в модуль Python;
- `fastapi` и `uvicorn` — веб-фреймворк и сервер, на них мы сделаем сайт;
- `httpx`, `pytest` — для тестов; `python-multipart` — чтобы FastAPI читал формы;
- `babel` — форматирование цен и дат.

## Шаг 2. Сборка

```bash
.venv/bin/maturin develop --release
```

Команда компилирует ядро (первый раз — около минуты) и устанавливает пакет
`astrea` в окружение. После изменений в Rust-коде её нужно повторить; при
изменениях только в Python — не нужно.

## Шаг 3. Проверка

```bash
.venv/bin/python -c "import astrea; print(astrea.render_str(astrea.raw('<b>Работает!</b>')))"
```

Должно вывести:

```html
<b>Работает!</b>
```

!!! tip "Free-threaded Python"
    Astrea поддерживает сборку Python без GIL (`3.14t`): тогда несколько
    страниц рендерятся параллельно в разных потоках. Для начала это не важно —
    подойдёт обычный 3.14.

Дальше — [первый компонент](02-first-component.md).
