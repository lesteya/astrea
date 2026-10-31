package me.astrea.intellij;

import com.intellij.lang.Language;

public final class AstreaLanguage extends Language {
    public static final AstreaLanguage INSTANCE = new AstreaLanguage();

    private AstreaLanguage() {
        super("Astrea");
    }
}
