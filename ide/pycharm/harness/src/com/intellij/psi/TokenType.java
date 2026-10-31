package com.intellij.psi;

import com.intellij.psi.tree.IElementType;

/** Minimal stub of com.intellij.psi.TokenType. */
public interface TokenType {
    IElementType WHITE_SPACE = new IElementType("WHITE_SPACE", null);
    IElementType BAD_CHARACTER = new IElementType("BAD_CHARACTER", null);
}
