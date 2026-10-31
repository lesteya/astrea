package com.intellij.psi.tree;

import com.intellij.lang.Language;

/** Minimal stub of com.intellij.psi.tree.IElementType. */
public class IElementType {
    private final String debugName;

    public IElementType(String debugName, Language language) {
        this.debugName = debugName;
    }

    @Override public String toString() { return debugName; }
}
