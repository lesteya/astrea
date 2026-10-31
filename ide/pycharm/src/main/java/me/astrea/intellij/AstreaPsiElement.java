package me.astrea.intellij;

import com.intellij.extapi.psi.ASTWrapperPsiElement;
import com.intellij.lang.ASTNode;
import org.jetbrains.annotations.NotNull;

public class AstreaPsiElement extends ASTWrapperPsiElement {
    public AstreaPsiElement(@NotNull ASTNode node) {
        super(node);
    }
}
