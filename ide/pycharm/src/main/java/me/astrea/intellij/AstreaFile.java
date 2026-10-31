package me.astrea.intellij;

import com.intellij.extapi.psi.PsiFileBase;
import com.intellij.openapi.fileTypes.FileType;
import com.intellij.psi.FileViewProvider;
import org.jetbrains.annotations.NotNull;

public class AstreaFile extends PsiFileBase {
    public AstreaFile(@NotNull FileViewProvider viewProvider) {
        super(viewProvider, AstreaLanguage.INSTANCE);
    }

    @Override public @NotNull FileType getFileType() { return AstreaFileType.INSTANCE; }
    @Override public String toString() { return "Astrea file"; }
}
