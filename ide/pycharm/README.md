# Astrea для PyCharm (IntelliJ)

Плагин подсветки синтаксиса `.astrea`: заголовок `--- … ---`, Python-код,
теги и атрибуты, выражения `#(...)`, блоки `#!python:` / `#!raw:`,
комментарии `#!` и `<!-- -->`.

Лексер — `src/main/java/me/astrea/intellij/AstreaLexer.java`, написан вручную
и поддерживает произвольную вложенность (тег в `#(...)`, `#!python:` внутри
тега внутри `#!python:` и т. д.) через стек контекстов.

## Сборка

Нужен JDK 21+:

```bash
cd ide/pycharm
./gradlew buildPlugin
```

Если сетевые запросы Gradle периодически падают с `Remote host terminated the
handshake` — просто повторите команду: уже скачанные артефакты закешированы,
сборка продолжится с места обрыва. В `gradle.properties` уже включён
`-Djava.net.preferIPv4Stack=true`.

Готовый zip появится в `build/distributions/`. При первой сборке Gradle
скачет PyCharm Community SDK (~1 ГБ) — это нормально.

Установка: Settings → Plugins → ⚙ → Install Plugin from Disk… → выбрать zip.

Отладка без установки: `./gradlew runIde` поднимает PyCharm с плагином.

## Проверка лексера без IntelliJ SDK

```bash
./harness/run.sh ../../example/shop/views/CatalogPage.astrea
```

Скрипт компилирует лексер против минимальных заглушек IntelliJ API и печатает
все токены файла.
