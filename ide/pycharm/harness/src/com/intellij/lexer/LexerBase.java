package com.intellij.lexer;

import com.intellij.psi.tree.IElementType;
import org.jetbrains.annotations.NotNull;
import org.jetbrains.annotations.Nullable;

/** Minimal stub of com.intellij.lexer.LexerBase. */
public abstract class LexerBase {
    public abstract void start(@NotNull CharSequence buffer, int startOffset, int endOffset, int initialState);
    public abstract int getState();
    public abstract @Nullable IElementType getTokenType();
    public abstract int getTokenStart();
    public abstract int getTokenEnd();
    public abstract void advance();
    public abstract @NotNull CharSequence getBufferSequence();
    public abstract int getBufferEnd();
}
