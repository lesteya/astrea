package me.astrea.intellij;

import com.intellij.lang.ASTNode;
import com.intellij.lang.ParserDefinition;
import com.intellij.lang.PsiParser;
import com.intellij.lexer.Lexer;
import com.intellij.openapi.project.Project;
import com.intellij.psi.FileViewProvider;
import com.intellij.psi.PsiElement;
import com.intellij.psi.PsiFile;
import com.intellij.psi.TokenType;
import com.intellij.psi.tree.IFileElementType;
import com.intellij.psi.tree.TokenSet;
import org.jetbrains.annotations.NotNull;

/**
 * Minimal parser definition: the file is a flat token stream, structure is
 * not analyzed. Exists so .astrea files get real PSI instead of plain text.
 */
public class AstreaParserDefinition implements ParserDefinition {

    public static final IFileElementType FILE =
            new IFileElementType("ASTREA_FILE", AstreaLanguage.INSTANCE);

    private static final TokenSet WHITESPACE = TokenSet.create(TokenType.WHITE_SPACE);
    private static final TokenSet COMMENTS = TokenSet.create(
            AstreaTokenTypes.PY_COMMENT, AstreaTokenTypes.TPL_COMMENT, AstreaTokenTypes.HTML_COMMENT);
    private static final TokenSet STRINGS = TokenSet.create(
            AstreaTokenTypes.PY_STRING, AstreaTokenTypes.ATTR_STRING);

    @Override public @NotNull Lexer createLexer(Project project) { return new AstreaLexer(); }
    @Override public @NotNull PsiParser createParser(Project project) { return new AstreaParser(); }
    @Override public @NotNull IFileElementType getFileNodeType() { return FILE; }
    @Override public @NotNull TokenSet getWhitespaceTokens() { return WHITESPACE; }
    @Override public @NotNull TokenSet getCommentTokens() { return COMMENTS; }
    @Override public @NotNull TokenSet getStringLiteralElements() { return STRINGS; }
    @Override public @NotNull PsiElement createElement(ASTNode node) { return new AstreaPsiElement(node); }
    @Override public @NotNull PsiFile createFile(@NotNull FileViewProvider viewProvider) {
        return new AstreaFile(viewProvider);
    }
    @Override public SpaceRequirements spaceExistenceTypeBetweenTokens(ASTNode left, ASTNode right) {
        return SpaceRequirements.MAY;
    }
}
