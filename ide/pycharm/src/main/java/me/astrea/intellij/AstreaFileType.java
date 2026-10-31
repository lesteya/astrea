package me.astrea.intellij;

import com.intellij.openapi.fileTypes.LanguageFileType;
import org.jetbrains.annotations.NotNull;
import org.jetbrains.annotations.Nullable;

import javax.swing.Icon;

public final class AstreaFileType extends LanguageFileType {
    public static final AstreaFileType INSTANCE = new AstreaFileType();

    private AstreaFileType() {
        super(AstreaLanguage.INSTANCE);
    }

    @Override public @NotNull String getName() { return "Astrea"; }
    @Override public @NotNull String getDescription() { return "Astrea template"; }
    @Override public @NotNull String getDefaultExtension() { return "astrea"; }
    @Override public @Nullable Icon getIcon() { return AstreaIcons.FILE; }
}
