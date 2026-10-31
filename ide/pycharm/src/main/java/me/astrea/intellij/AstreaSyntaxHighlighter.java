package me.astrea.intellij;

import com.intellij.lexer.Lexer;
import com.intellij.openapi.editor.DefaultLanguageHighlighterColors;
import com.intellij.openapi.editor.HighlighterColors;
import com.intellij.openapi.editor.XmlHighlighterColors;
import com.intellij.openapi.editor.colors.TextAttributesKey;
import com.intellij.openapi.fileTypes.SyntaxHighlighterBase;
import com.intellij.psi.TokenType;
import com.intellij.psi.tree.IElementType;
import org.jetbrains.annotations.NotNull;

import java.util.Map;

import static com.intellij.openapi.editor.colors.TextAttributesKey.createTextAttributesKey;

public class AstreaSyntaxHighlighter extends SyntaxHighlighterBase {

    public static final TextAttributesKey HEADER_DELIM =
            createTextAttributesKey("ASTREA_HEADER_DELIM", DefaultLanguageHighlighterColors.METADATA);
    public static final TextAttributesKey KEYWORD =
            createTextAttributesKey("ASTREA_KEYWORD", DefaultLanguageHighlighterColors.KEYWORD);
    public static final TextAttributesKey IDENTIFIER =
            createTextAttributesKey("ASTREA_IDENTIFIER", DefaultLanguageHighlighterColors.IDENTIFIER);
    public static final TextAttributesKey NUMBER =
            createTextAttributesKey("ASTREA_NUMBER", DefaultLanguageHighlighterColors.NUMBER);
    public static final TextAttributesKey STRING =
            createTextAttributesKey("ASTREA_STRING", DefaultLanguageHighlighterColors.STRING);
    public static final TextAttributesKey LINE_COMMENT =
            createTextAttributesKey("ASTREA_LINE_COMMENT", DefaultLanguageHighlighterColors.LINE_COMMENT);
    public static final TextAttributesKey OPERATION =
            createTextAttributesKey("ASTREA_OPERATION", DefaultLanguageHighlighterColors.OPERATION_SIGN);
    public static final TextAttributesKey FSTRING_BRACE =
            createTextAttributesKey("ASTREA_FSTRING_BRACE", DefaultLanguageHighlighterColors.KEYWORD);

    public static final TextAttributesKey TAG =
            createTextAttributesKey("ASTREA_TAG", XmlHighlighterColors.HTML_TAG_NAME);
    public static final TextAttributesKey TAG_BRACKET =
            createTextAttributesKey("ASTREA_TAG_BRACKET", XmlHighlighterColors.HTML_TAG);
    public static final TextAttributesKey ATTRIBUTE =
            createTextAttributesKey("ASTREA_ATTRIBUTE", XmlHighlighterColors.HTML_ATTRIBUTE_NAME);
    public static final TextAttributesKey ATTR_PREFIX =
            createTextAttributesKey("ASTREA_ATTR_PREFIX", DefaultLanguageHighlighterColors.PREDEFINED_SYMBOL);
    public static final TextAttributesKey MARKUP_TEXT =
            createTextAttributesKey("ASTREA_MARKUP_TEXT", HighlighterColors.TEXT);
    public static final TextAttributesKey TEMPLATE_MARK =
            createTextAttributesKey("ASTREA_TEMPLATE_MARK", DefaultLanguageHighlighterColors.KEYWORD);
    public static final TextAttributesKey TPL_COMMENT =
            createTextAttributesKey("ASTREA_TPL_COMMENT", DefaultLanguageHighlighterColors.BLOCK_COMMENT);
    public static final TextAttributesKey HTML_COMMENT =
            createTextAttributesKey("ASTREA_HTML_COMMENT", XmlHighlighterColors.HTML_COMMENT);
    public static final TextAttributesKey ENTITY =
            createTextAttributesKey("ASTREA_ENTITY", XmlHighlighterColors.HTML_ENTITY_REFERENCE);
    public static final TextAttributesKey RAW =
            createTextAttributesKey("ASTREA_RAW", DefaultLanguageHighlighterColors.STRING);
    public static final TextAttributesKey BAD =
            createTextAttributesKey("ASTREA_BAD", HighlighterColors.BAD_CHARACTER);

    private static final Map<IElementType, TextAttributesKey> KEYS = Map.ofEntries(
            Map.entry(AstreaTokenTypes.HEADER_DELIM, HEADER_DELIM),
            Map.entry(AstreaTokenTypes.PY_KEYWORD, KEYWORD),
            Map.entry(AstreaTokenTypes.PY_NAME, IDENTIFIER),
            Map.entry(AstreaTokenTypes.PY_NUMBER, NUMBER),
            Map.entry(AstreaTokenTypes.PY_STRING, STRING),
            Map.entry(AstreaTokenTypes.PY_COMMENT, LINE_COMMENT),
            Map.entry(AstreaTokenTypes.PY_OP, OPERATION),
            Map.entry(AstreaTokenTypes.FSTR_BRACE, FSTRING_BRACE),
            Map.entry(AstreaTokenTypes.TAG_OPEN, TAG_BRACKET),
            Map.entry(AstreaTokenTypes.TAG_CLOSE, TAG_BRACKET),
            Map.entry(AstreaTokenTypes.TAG_NAME, TAG),
            Map.entry(AstreaTokenTypes.ATTR_PREFIX, ATTR_PREFIX),
            Map.entry(AstreaTokenTypes.ATTR_NAME, ATTRIBUTE),
            Map.entry(AstreaTokenTypes.ATTR_EQ, OPERATION),
            Map.entry(AstreaTokenTypes.ATTR_STRING, STRING),
            Map.entry(AstreaTokenTypes.EXPR_OPEN, TEMPLATE_MARK),
            Map.entry(AstreaTokenTypes.EXPR_CLOSE, TEMPLATE_MARK),
            Map.entry(AstreaTokenTypes.BLOCK_MARK, TEMPLATE_MARK),
            Map.entry(AstreaTokenTypes.TPL_COMMENT, TPL_COMMENT),
            Map.entry(AstreaTokenTypes.HTML_COMMENT, HTML_COMMENT),
            Map.entry(AstreaTokenTypes.HTML_TEXT, MARKUP_TEXT),
            Map.entry(AstreaTokenTypes.ENTITY, ENTITY),
            Map.entry(AstreaTokenTypes.RAW_TEXT, RAW),
            Map.entry(TokenType.BAD_CHARACTER, BAD)
    );

    @Override
    public @NotNull Lexer getHighlightingLexer() {
        return new AstreaLexer();
    }

    @Override
    public TextAttributesKey @NotNull [] getTokenHighlights(IElementType tokenType) {
        TextAttributesKey key = KEYS.get(tokenType);
        return key == null ? TextAttributesKey.EMPTY_ARRAY : pack(key);
    }
}
