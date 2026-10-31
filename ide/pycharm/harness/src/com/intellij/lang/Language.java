package com.intellij.lang;

/** Minimal stub of com.intellij.lang.Language for standalone lexer testing. */
public class Language {
    private final String id;

    protected Language(String id) {
        this.id = id;
    }

    public String getID() { return id; }
}
