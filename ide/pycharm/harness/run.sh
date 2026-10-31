#!/bin/bash
# Compiles AstreaLexer against minimal IntelliJ API stubs and dumps tokens.
# Usage: harness/run.sh <file.astrea> [restartOffset]
set -e
cd "$(dirname "$0")/.."
OUT=harness/out
rm -rf "$OUT"
mkdir -p "$OUT"
javac -d "$OUT" \
    harness/src/org/jetbrains/annotations/*.java \
    harness/src/com/intellij/lang/Language.java \
    harness/src/com/intellij/psi/tree/IElementType.java \
    harness/src/com/intellij/psi/TokenType.java \
    harness/src/com/intellij/lexer/LexerBase.java \
    src/main/java/me/astrea/intellij/AstreaLanguage.java \
    src/main/java/me/astrea/intellij/AstreaTokenTypes.java \
    src/main/java/me/astrea/intellij/AstreaLexer.java \
    harness/src/me/astrea/test/LexMain.java
java -cp "$OUT" me.astrea.test.LexMain "$@"
