package me.astrea.intellij;

import com.intellij.psi.tree.IElementType;

/** Token types produced by {@link AstreaLexer}. */
public final class AstreaTokenTypes {
    private AstreaTokenTypes() {}

    // signature header --- ... ---
    public static final IElementType HEADER_DELIM = new IElementType("HEADER_DELIM", AstreaLanguage.INSTANCE);

    // Python regions: file body, signature header, #(...) expressions, #!python: blocks
    public static final IElementType PY_KEYWORD = new IElementType("PY_KEYWORD", AstreaLanguage.INSTANCE);
    public static final IElementType PY_NAME = new IElementType("PY_NAME", AstreaLanguage.INSTANCE);
    public static final IElementType PY_NUMBER = new IElementType("PY_NUMBER", AstreaLanguage.INSTANCE);
    public static final IElementType PY_STRING = new IElementType("PY_STRING", AstreaLanguage.INSTANCE);
    public static final IElementType PY_COMMENT = new IElementType("PY_COMMENT", AstreaLanguage.INSTANCE);
    public static final IElementType PY_OP = new IElementType("PY_OP", AstreaLanguage.INSTANCE);
    public static final IElementType FSTR_BRACE = new IElementType("FSTR_BRACE", AstreaLanguage.INSTANCE); // { } : ! in f-strings

    // tags and attributes
    public static final IElementType TAG_OPEN = new IElementType("TAG_OPEN", AstreaLanguage.INSTANCE);   // < </
    public static final IElementType TAG_NAME = new IElementType("TAG_NAME", AstreaLanguage.INSTANCE);
    public static final IElementType TAG_CLOSE = new IElementType("TAG_CLOSE", AstreaLanguage.INSTANCE); // > />
    public static final IElementType ATTR_PREFIX = new IElementType("ATTR_PREFIX", AstreaLanguage.INSTANCE); // class: style:
    public static final IElementType ATTR_NAME = new IElementType("ATTR_NAME", AstreaLanguage.INSTANCE);
    public static final IElementType ATTR_EQ = new IElementType("ATTR_EQ", AstreaLanguage.INSTANCE);
    public static final IElementType ATTR_STRING = new IElementType("ATTR_STRING", AstreaLanguage.INSTANCE);

    // template constructs
    public static final IElementType EXPR_OPEN = new IElementType("EXPR_OPEN", AstreaLanguage.INSTANCE);   // #(
    public static final IElementType EXPR_CLOSE = new IElementType("EXPR_CLOSE", AstreaLanguage.INSTANCE); // matching )
    public static final IElementType BLOCK_MARK = new IElementType("BLOCK_MARK", AstreaLanguage.INSTANCE); // #!python: #!raw:
    public static final IElementType TPL_COMMENT = new IElementType("TPL_COMMENT", AstreaLanguage.INSTANCE); // #! ...

    // markup content
    public static final IElementType HTML_TEXT = new IElementType("HTML_TEXT", AstreaLanguage.INSTANCE);
    public static final IElementType HTML_COMMENT = new IElementType("HTML_COMMENT", AstreaLanguage.INSTANCE);
    public static final IElementType ENTITY = new IElementType("ENTITY", AstreaLanguage.INSTANCE); // &amp; &#35;
    public static final IElementType RAW_TEXT = new IElementType("RAW_TEXT", AstreaLanguage.INSTANCE); // #!raw: content
}
