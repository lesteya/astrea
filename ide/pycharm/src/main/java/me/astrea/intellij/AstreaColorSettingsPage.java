package me.astrea.intellij;

import com.intellij.openapi.editor.colors.TextAttributesKey;
import com.intellij.openapi.fileTypes.SyntaxHighlighter;
import com.intellij.openapi.options.colors.AttributesDescriptor;
import com.intellij.openapi.options.colors.ColorDescriptor;
import com.intellij.openapi.options.colors.ColorSettingsPage;
import org.jetbrains.annotations.NotNull;
import org.jetbrains.annotations.Nullable;

import javax.swing.Icon;
import java.util.Map;

public class AstreaColorSettingsPage implements ColorSettingsPage {

    private static final AttributesDescriptor[] DESCRIPTORS = new AttributesDescriptor[]{
            new AttributesDescriptor("Signature delimiter (---)", AstreaSyntaxHighlighter.HEADER_DELIM),
            new AttributesDescriptor("Python//Keyword", AstreaSyntaxHighlighter.KEYWORD),
            new AttributesDescriptor("Python//Identifier", AstreaSyntaxHighlighter.IDENTIFIER),
            new AttributesDescriptor("Python//Number", AstreaSyntaxHighlighter.NUMBER),
            new AttributesDescriptor("Python//String", AstreaSyntaxHighlighter.STRING),
            new AttributesDescriptor("Python//Comment", AstreaSyntaxHighlighter.LINE_COMMENT),
            new AttributesDescriptor("Python//Operator", AstreaSyntaxHighlighter.OPERATION),
            new AttributesDescriptor("Python//f-string braces", AstreaSyntaxHighlighter.FSTRING_BRACE),
            new AttributesDescriptor("Markup//Tag name", AstreaSyntaxHighlighter.TAG),
            new AttributesDescriptor("Markup//Tag bracket", AstreaSyntaxHighlighter.TAG_BRACKET),
            new AttributesDescriptor("Markup//Attribute name", AstreaSyntaxHighlighter.ATTRIBUTE),
            new AttributesDescriptor("Markup//Attribute prefix (class: style:)", AstreaSyntaxHighlighter.ATTR_PREFIX),
            new AttributesDescriptor("Markup//Text", AstreaSyntaxHighlighter.MARKUP_TEXT),
            new AttributesDescriptor("Markup//Entity", AstreaSyntaxHighlighter.ENTITY),
            new AttributesDescriptor("Markup//HTML comment", AstreaSyntaxHighlighter.HTML_COMMENT),
            new AttributesDescriptor("Template//#( ) and #!python: / #!raw:", AstreaSyntaxHighlighter.TEMPLATE_MARK),
            new AttributesDescriptor("Template//Comment #!", AstreaSyntaxHighlighter.TPL_COMMENT),
            new AttributesDescriptor("Template//Raw block content", AstreaSyntaxHighlighter.RAW),
            new AttributesDescriptor("Bad character", AstreaSyntaxHighlighter.BAD),
    };

    private static final String DEMO = """
            ---
            from astrea import Slot
            from app.models import Cart, Category

            cart: Cart
            categories: list[Category]
            listing: Slot
            max_price: int | None = None
            ---

            # python comment
            return <Layout title="Catalog" #(cart)>
              <h1 class="title" class:hit=#(cart.featured)>Каталог</h1>

              #! template comment
              <form hx-get="/products" hx-vals=#({"page": 1})>
                <select name="category">
                  #!python:
                    for item in categories:
                      yield <option value=#(item.slug)>#(item.title)</option>
                </select>
                <input type="number" value=#(max_price) min="0">
                <a href=#(f"/p/{cart.id}?q={max_price:,.0f}")>Link</a>
              </form>

              <div id="grid" data-n=&#35;>#(listing)</div>
              <br/>
              <script>
                #!raw:
                  console.log("unparsed");
              </script>
            </Layout>
            """;

    @Override public @Nullable Icon getIcon() { return AstreaIcons.FILE; }
    @Override public @NotNull SyntaxHighlighter getHighlighter() { return new AstreaSyntaxHighlighter(); }
    @Override public @NotNull String getDemoText() { return DEMO; }
    @Override public @Nullable Map<String, TextAttributesKey> getAdditionalHighlightingTagToDescriptorMap() { return null; }
    @Override public AttributesDescriptor @NotNull [] getAttributeDescriptors() { return DESCRIPTORS; }
    @Override public ColorDescriptor @NotNull [] getColorDescriptors() { return ColorDescriptor.EMPTY_ARRAY; }
    @Override public @NotNull String getDisplayName() { return "Astrea"; }
}
