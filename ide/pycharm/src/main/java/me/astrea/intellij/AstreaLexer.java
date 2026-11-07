package me.astrea.intellij;

import com.intellij.lexer.LexerBase;
import com.intellij.psi.TokenType;
import com.intellij.psi.tree.IElementType;
import org.jetbrains.annotations.NotNull;
import org.jetbrains.annotations.Nullable;

import java.util.ArrayDeque;
import java.util.Arrays;
import java.util.Deque;
import java.util.HashSet;
import java.util.Set;

/**
 * Hand-written lexer for the Astrea template language.
 *
 * The file is Python with first-class HTML tags:
 * <pre>
 *   --- signature/imports ---        (HEADER, python)
 *   python body                      (BODY)
 *   &lt;tag attr=#(expr)&gt;text&lt;/tag&gt;      (TAG / MARKUP)
 *   #!python: / #!raw:               (PYBLOCK / RAWBLOCK, indentation-scoped)
 *   #(expr)                          (PEXPR, paren-depth scoped)
 * </pre>
 *
 * Contexts are kept on an explicit stack because markup, expressions and
 * blocks nest arbitrarily. On a mid-file restart {@link #start} replays the
 * buffer from offset 0 to rebuild the stack; {@link #getState} returns a hash
 * of the full machine state.
 */
public class AstreaLexer extends LexerBase {

    // modes
    private static final int BODY = 0;     // top-level python
    private static final int HEADER = 1;   // --- ... --- signature (python)
    private static final int MARKUP = 2;   // inside a tag, between child nodes
    private static final int TAG = 3;      // inside < ... >
    private static final int PEXPR = 4;    // inside #( ... )
    private static final int PYBLOCK = 5;  // #!python: block
    private static final int RAWBLOCK = 6; // #!raw: block
    private static final int FSTR = 7;     // f-string literal part; indent holds quote flags
    private static final int FEXPR = 8;    // python inside f-string { }
    private static final int FSPEC = 9;    // f-string format spec after ':'

    // FSTR flags stored in `indent`
    private static final int F_DOUBLE = 1, F_TRIPLE = 2;

    private static final Set<String> KEYWORDS = new HashSet<>(Arrays.asList(
            "return", "yield", "if", "elif", "else", "for", "while", "in", "not",
            "and", "or", "is", "None", "True", "False", "import", "from", "def",
            "class", "lambda", "with", "as", "try", "except", "finally", "raise",
            "match", "case", "pass", "break", "continue", "global", "nonlocal",
            "assert", "del", "await", "async", "type"));

    private CharSequence buffer;
    private int endOffset;
    private int tokenStart;
    private int tokenEnd;
    private IElementType tokenType;

    // machine state (all of it is hashed into getState())
    private int mode = BODY;
    private int indent;        // indent column of the innermost PYBLOCK/RAWBLOCK
    private int parenDepth;    // open brackets inside the innermost PEXPR
    private int tagDepth;      // open tags inside the innermost MARKUP
    private boolean expectName;   // TAG: next token is the tag name
    private boolean closingTag;   // TAG: this is a </name> tag
    private boolean headerOpen;   // HEADER: opening --- was seen
    private final Deque<Integer> stack = new ArrayDeque<>();

    // packed stack entry: mode(4) | indent(12) | paren(8) | tagDepth(8)
    private int pack() {
        return (mode << 28) | ((indent & 0xFFF) << 16) | ((parenDepth & 0xFF) << 8) | (tagDepth & 0xFF);
    }

    private void unpack(int e) {
        mode = (e >>> 28) & 0xF;
        indent = (e >>> 16) & 0xFFF;
        parenDepth = (e >>> 8) & 0xFF;
        tagDepth = e & 0xFF;
        expectName = false;
        closingTag = false;
    }

    private void push() { stack.push(pack()); }

    private void pop() {
        if (!stack.isEmpty()) unpack(stack.pop());
        else { mode = BODY; indent = parenDepth = tagDepth = 0; }
    }

    @Override
    public void start(@NotNull CharSequence buf, int startOffset, int endOffset, int initialState) {
        buffer = buf;
        this.endOffset = endOffset;
        reset();
        // Rebuild the real machine state by replaying tokens from offset 0.
        int p = 0;
        while (p < startOffset) {
            tokenStart = p;
            step();
            if (tokenEnd <= p) tokenEnd = p + 1;
            p = tokenEnd;
        }
        tokenStart = tokenEnd = startOffset;
        locateToken();
    }

    private void reset() {
        stack.clear();
        indent = parenDepth = tagDepth = 0;
        expectName = closingTag = false;
        headerOpen = false;
        mode = startsWith(0, "---") && lineTailBlank(3) ? HEADER : BODY;
    }

    private void locateToken() {
        tokenStart = tokenEnd;
        if (tokenStart >= endOffset) { tokenType = null; return; }
        step();
        if (tokenEnd <= tokenStart) { tokenEnd = tokenStart + 1; tokenType = TokenType.BAD_CHARACTER; }
    }

    /** Scans one token at {@link #tokenStart}; sets tokenEnd/tokenType and mutates the machine. */
    private void step() {
        int pos = tokenStart;
        // Indentation-scoped blocks end on the first non-blank line that dedents.
        while ((mode == PYBLOCK || mode == RAWBLOCK) && isLineStart(pos)) {
            LineInfo li = lineInfo(pos);
            if (li.blank) {
                tokenEnd = li.nextLineStart;
                tokenType = TokenType.WHITE_SPACE;
                return;
            }
            if (li.indent <= indent) { pop(); continue; }
            break;
        }
        switch (mode) {
            case MARKUP -> lexMarkup(pos);
            case TAG -> lexTag(pos);
            case RAWBLOCK -> lexRaw(pos);
            case FSTR, FSPEC -> lexFString(pos);
            default -> lexPython(pos); // BODY, HEADER, PEXPR, PYBLOCK, FEXPR
        }
    }

    // ---------------------------------------------------------------- python

    private void lexPython(int pos) {
        char c = buffer.charAt(pos);
        if (isWs(c)) {
            // In indentation-scoped blocks whitespace must not cross a newline,
            // so the next token starts exactly at a line start for the dedent check.
            tokenEnd = (mode == PYBLOCK || mode == RAWBLOCK) ? scanWsLine(pos) : scanWs(pos);
            tokenType = TokenType.WHITE_SPACE; return;
        }

        if (mode == HEADER && isLineStart(pos) && startsWith(pos, "---") && lineTailBlank(pos + 3)) {
            tokenEnd = pos + 3;
            tokenType = AstreaTokenTypes.HEADER_DELIM;
            if (headerOpen) mode = BODY; else headerOpen = true;
            return;
        }

        if (c == '#' && mode != FEXPR) { tokenEnd = scanToEol(pos); tokenType = AstreaTokenTypes.PY_COMMENT; return; }

        int fOpen = fstringOpenEnd(pos);
        if (fOpen > 0) {
            char q = buffer.charAt(fOpen - 1);
            boolean triple = fOpen - pos >= 3 && buffer.charAt(fOpen - 2) == q && buffer.charAt(fOpen - 3) == q;
            push();
            mode = FSTR;
            indent = (q == '"' ? F_DOUBLE : 0) | (triple ? F_TRIPLE : 0);
            parenDepth = tagDepth = 0;
            tokenEnd = fOpen;
            tokenType = AstreaTokenTypes.PY_STRING;
            return;
        }

        int strEnd = stringEnd(pos, true);
        if (strEnd > 0) { tokenEnd = strEnd; tokenType = AstreaTokenTypes.PY_STRING; return; }

        if (isDigit(c)) {
            int i = pos + 1;
            while (i < endOffset && (isWordChar(buffer.charAt(i)) || buffer.charAt(i) == '.')) i++;
            tokenEnd = i; tokenType = AstreaTokenTypes.PY_NUMBER; return;
        }

        if (isIdentStart(c)) {
            int i = pos + 1;
            while (i < endOffset && isWordChar(buffer.charAt(i))) i++;
            tokenEnd = i;
            tokenType = KEYWORDS.contains(buffer.subSequence(pos, i).toString())
                    ? AstreaTokenTypes.PY_KEYWORD : AstreaTokenTypes.PY_NAME;
            return;
        }

        if (c == '<' && mode != FEXPR && pos + 1 < endOffset) {
            char n = buffer.charAt(pos + 1);
            if (isIdentStart(n) || n == '>') {
                push();
                mode = TAG;
                expectName = true;
                closingTag = false;
                tagDepth = 1;
                tokenEnd = pos + 1;
                tokenType = AstreaTokenTypes.TAG_OPEN;
                return;
            }
        }

        if (c == '(' || c == '[' || c == '{') {
            if (mode == PEXPR || mode == FEXPR) parenDepth++;
            tokenEnd = pos + 1; tokenType = AstreaTokenTypes.PY_OP; return;
        }
        if (mode == FEXPR && parenDepth == 0) {
            if (c == '}') { pop(); tokenEnd = pos + 1; tokenType = AstreaTokenTypes.FSTR_BRACE; return; }
            if (c == ':') { mode = FSPEC; tokenEnd = pos + 1; tokenType = AstreaTokenTypes.FSTR_BRACE; return; }
            if (c == '!' && pos + 1 < endOffset && buffer.charAt(pos + 1) != '=') {
                tokenEnd = pos + 1; tokenType = AstreaTokenTypes.FSTR_BRACE; return;
            }
        }
        if (c == ')' || c == ']' || c == '}') {
            tokenEnd = pos + 1;
            if (mode == FEXPR) {
                if (parenDepth > 0) parenDepth--;
                tokenType = AstreaTokenTypes.PY_OP;
            } else if (mode == PEXPR) {
                if (parenDepth > 0) { parenDepth--; tokenType = AstreaTokenTypes.PY_OP; }
                else if (c == ')') { pop(); tokenType = AstreaTokenTypes.EXPR_CLOSE; }
                else tokenType = AstreaTokenTypes.PY_OP;
            } else tokenType = AstreaTokenTypes.PY_OP;
            return;
        }

        tokenEnd = pos + 1;
        tokenType = AstreaTokenTypes.PY_OP;
    }

    // -------------------------------------------------------------- f-string

    /** If pos starts an f/t-string, returns the offset right after its opening quote(s), else -1. */
    private int fstringOpenEnd(int pos) {
        int p = pos;
        boolean f = false;
        while (p < endOffset && p < pos + 2 && isStrPrefix(buffer.charAt(p))) {
            char ch = buffer.charAt(p);
            if (ch == 'f' || ch == 'F' || ch == 't' || ch == 'T') f = true;
            p++;
        }
        if (!f || p >= endOffset) return -1;
        char q = buffer.charAt(p);
        if (q != '"' && q != '\'') return -1;
        if (p > pos && isWordChar(pos > 0 ? buffer.charAt(pos - 1) : ' ')) return -1;
        return startsWith(p, "" + q + q + q) ? p + 3 : p + 1;
    }

    /** Literal text of an f-string (FSTR) or its format spec (FSPEC). */
    private void lexFString(int pos) {
        if (mode == FSPEC) {
            // the enclosing FSTR entry is on the stack top; read its quote flags
            int e = stack.isEmpty() ? 0 : stack.peek();
            lexFStringText(pos, (e >>> 16) & 0xFFF, true);
        } else {
            lexFStringText(pos, indent, false);
        }
    }

    private void lexFStringText(int pos, int flags, boolean spec) {
        char q = (flags & F_DOUBLE) != 0 ? '"' : '\'';
        boolean triple = (flags & F_TRIPLE) != 0;
        char c = buffer.charAt(pos);

        if (!spec && c == q && (!triple || startsWith(pos, "" + q + q + q))) {
            tokenEnd = pos + (triple ? 3 : 1);
            tokenType = AstreaTokenTypes.PY_STRING;
            pop();
            return;
        }
        if (!spec && (startsWith(pos, "{{") || startsWith(pos, "}}"))) {
            tokenEnd = pos + 2; tokenType = AstreaTokenTypes.PY_STRING; return;
        }
        if (c == '{') {
            push();
            mode = FEXPR; parenDepth = 0;
            tokenEnd = pos + 1; tokenType = AstreaTokenTypes.FSTR_BRACE;
            return;
        }
        if (c == '}') {
            tokenEnd = pos + 1;
            tokenType = spec ? AstreaTokenTypes.FSTR_BRACE : AstreaTokenTypes.PY_STRING;
            if (spec) pop(); // FSPEC replaced FEXPR in place; back to FSTR
            return;
        }
        if (c == '\n' && !triple) { // unterminated single-line string: bail out
            if (spec) pop();
            pop();
            tokenEnd = pos + 1; tokenType = TokenType.WHITE_SPACE;
            return;
        }
        int i = pos;
        while (i < endOffset) {
            char ch = buffer.charAt(i);
            if (ch == '\\') { i += 2; continue; }
            if (ch == '{' || ch == '}' || (ch == '\n' && !triple)) break;
            if (ch == q && !spec) break;
            if (spec && ch == q) break;
            i++;
        }
        tokenEnd = Math.min(Math.max(i, pos + 1), endOffset);
        tokenType = AstreaTokenTypes.PY_STRING;
        return;
    }

    // ---------------------------------------------------------------- markup

    private void lexMarkup(int pos) {
        char c = buffer.charAt(pos);
        if (isWs(c)) { tokenEnd = scanWs(pos); tokenType = TokenType.WHITE_SPACE; return; }

        if (c == '#' && pos + 1 < endOffset) {
            char n = buffer.charAt(pos + 1);
            if (n == '(') {
                push();
                mode = PEXPR;
                parenDepth = 0;
                tokenEnd = pos + 2;
                tokenType = AstreaTokenTypes.EXPR_OPEN;
                return;
            }
            if (n == '!' && isFirstNonWs(pos)) {
                if (startsWith(pos + 2, "python:")) {
                    push();
                    mode = PYBLOCK;
                    indent = columnOf(pos);
                    tokenEnd = pos + 9;
                    tokenType = AstreaTokenTypes.BLOCK_MARK;
                    return;
                }
                if (startsWith(pos + 2, "raw:")) {
                    push();
                    mode = RAWBLOCK;
                    indent = columnOf(pos);
                    tokenEnd = pos + 6;
                    tokenType = AstreaTokenTypes.BLOCK_MARK;
                    return;
                }
                tokenEnd = scanToEol(pos);
                tokenType = AstreaTokenTypes.TPL_COMMENT;
                return;
            }
        }

        if (startsWith(pos, "<!--")) {
            int close = indexOf(pos + 4, "-->");
            tokenEnd = close < 0 ? endOffset : close + 3;
            tokenType = AstreaTokenTypes.HTML_COMMENT;
            return;
        }

        if (c == '<' && pos + 1 < endOffset) {
            char n = buffer.charAt(pos + 1);
            if (n == '/') {
                mode = TAG; expectName = true; closingTag = true;
                tokenEnd = pos + 2; tokenType = AstreaTokenTypes.TAG_OPEN; return;
            }
            if (isIdentStart(n) || n == '>') {
                tagDepth++;
                mode = TAG; expectName = true; closingTag = false;
                tokenEnd = pos + 1; tokenType = AstreaTokenTypes.TAG_OPEN; return;
            }
        }

        if (c == '&') {
            int e = entityEnd(pos);
            if (e > 0) { tokenEnd = e; tokenType = AstreaTokenTypes.ENTITY; return; }
        }

        // plain text run: stop at anything that may open a construct
        int i = pos;
        while (i < endOffset) {
            char ch = buffer.charAt(i);
            if (ch == '<' && i + 1 < endOffset) {
                char n = buffer.charAt(i + 1);
                if (isIdentStart(n) || n == '/' || n == '>' || n == '!') break;
            }
            if (ch == '#') {
                if (i + 1 < endOffset && buffer.charAt(i + 1) == '(') break;
                if (i + 1 < endOffset && buffer.charAt(i + 1) == '!' && isFirstNonWs(i)) break;
            }
            if (ch == '&' && entityEnd(i) > 0) break;
            i++;
        }
        tokenEnd = Math.max(i, pos + 1);
        tokenType = AstreaTokenTypes.HTML_TEXT;
    }

    // ------------------------------------------------------------------- tag

    private void lexTag(int pos) {
        char c = buffer.charAt(pos);

        if (expectName) {
            if (c == '>') { // fragment <> or </>
                tokenEnd = pos + 1;
                tokenType = AstreaTokenTypes.TAG_CLOSE;
                closeOrEnterMarkup();
                return;
            }
            int i = pos;
            while (i < endOffset && isTagNameChar(buffer.charAt(i))) i++;
            if (i > pos) {
                tokenEnd = i; tokenType = AstreaTokenTypes.TAG_NAME;
                expectName = false;
                return;
            }
        }

        if (isWs(c)) { tokenEnd = scanWs(pos); tokenType = TokenType.WHITE_SPACE; return; }

        if (c == '>') {
            tokenEnd = pos + 1; tokenType = AstreaTokenTypes.TAG_CLOSE;
            closeOrEnterMarkup(); return;
        }
        if (c == '/' && pos + 1 < endOffset && buffer.charAt(pos + 1) == '>') {
            tokenEnd = pos + 2; tokenType = AstreaTokenTypes.TAG_CLOSE;
            tagDepth--;
            if (tagDepth <= 0) pop(); else mode = MARKUP;
            return;
        }
        if (c == '=') { tokenEnd = pos + 1; tokenType = AstreaTokenTypes.ATTR_EQ; return; }
        if (c == '"' || c == '\'') {
            tokenEnd = quotedEnd(pos, buffer.charAt(pos));
            tokenType = AstreaTokenTypes.ATTR_STRING; return;
        }
        if (c == '#' && pos + 1 < endOffset && buffer.charAt(pos + 1) == '(') {
            push();
            mode = PEXPR; parenDepth = 0;
            tokenEnd = pos + 2; tokenType = AstreaTokenTypes.EXPR_OPEN;
            return;
        }
        if (startsWith(pos, "class:")) {
            tokenEnd = pos + 6; tokenType = AstreaTokenTypes.ATTR_PREFIX; return;
        }
        if (startsWith(pos, "style:")) {
            tokenEnd = pos + 6; tokenType = AstreaTokenTypes.ATTR_PREFIX; return;
        }
        // attribute name
        int i = pos;
        while (i < endOffset) {
            char ch = buffer.charAt(i);
            if (isWs(ch) || ch == '=' || ch == '>' || ch == '\'' || ch == '"') break;
            if (ch == '/' && i + 1 < endOffset && buffer.charAt(i + 1) == '>') break;
            if (ch == '#' && i + 1 < endOffset && buffer.charAt(i + 1) == '(') break;
            i++;
        }
        tokenEnd = Math.max(i, pos + 1);
        tokenType = AstreaTokenTypes.ATTR_NAME;
    }

    /** After '>' : close an opening tag into markup, or finish a closing tag. */
    private void closeOrEnterMarkup() {
        expectName = false;
        if (closingTag) {
            closingTag = false;
            tagDepth--;
            if (tagDepth <= 0) pop(); else mode = MARKUP;
        } else {
            mode = MARKUP;
        }
    }

    // ---------------------------------------------------------------- raw

    private void lexRaw(int pos) {
        if (buffer.charAt(pos) == '\n') { tokenEnd = pos + 1; tokenType = TokenType.WHITE_SPACE; return; }
        tokenEnd = scanToEol(pos);
        tokenType = AstreaTokenTypes.RAW_TEXT;
    }

    // -------------------------------------------------------------- helpers

    private boolean startsWith(int pos, String s) {
        if (pos + s.length() > endOffset) return false;
        for (int i = 0; i < s.length(); i++)
            if (buffer.charAt(pos + i) != s.charAt(i)) return false;
        return true;
    }

    private int indexOf(int from, String s) {
        outer:
        for (int i = from; i + s.length() <= endOffset; i++) {
            for (int j = 0; j < s.length(); j++)
                if (buffer.charAt(i + j) != s.charAt(j)) continue outer;
            return i;
        }
        return -1;
    }

    private boolean isLineStart(int pos) {
        return pos == 0 || buffer.charAt(pos - 1) == '\n';
    }

    private boolean isFirstNonWs(int pos) {
        int i = pos - 1;
        while (i >= 0 && buffer.charAt(i) != '\n') {
            char c = buffer.charAt(i);
            if (c != ' ' && c != '\t') return false;
            i--;
        }
        return true;
    }

    private int columnOf(int pos) {
        int i = pos - 1, col = 0;
        while (i >= 0 && buffer.charAt(i) != '\n') {
            col += buffer.charAt(i) == '\t' ? 8 - col % 8 : 1;
            i--;
        }
        return col;
    }

    private record LineInfo(int indent, boolean blank, int nextLineStart) {}

    /** Indent and blankness of the line starting at pos (pos must be a line start). */
    private LineInfo lineInfo(int pos) {
        int i = pos, ind = 0;
        while (i < endOffset) {
            char c = buffer.charAt(i);
            if (c == ' ') { ind++; i++; }
            else if (c == '\t') { ind += 8 - ind % 8; i++; }
            else break;
        }
        boolean blank = i >= endOffset || buffer.charAt(i) == '\n';
        int next = blank ? Math.min(i + 1, endOffset) : i;
        return new LineInfo(ind, blank, next);
    }

    /** True if the rest of the line starting at pos is whitespace only. */
    private boolean lineTailBlank(int pos) {
        int i = pos;
        while (i < endOffset) {
            char c = buffer.charAt(i);
            if (c == '\n') return true;
            if (c != ' ' && c != '\t') return false;
            i++;
        }
        return true;
    }

    private int scanWs(int pos) {
        int i = pos;
        while (i < endOffset && isWs(buffer.charAt(i))) i++;
        return i;
    }

    /** Whitespace run that ends right after the first '\n'. */
    private int scanWsLine(int pos) {
        int i = pos;
        while (i < endOffset && isWs(buffer.charAt(i))) {
            if (buffer.charAt(i) == '\n') return i + 1;
            i++;
        }
        return i;
    }

    private int scanToEol(int pos) {
        int i = pos;
        while (i < endOffset && buffer.charAt(i) != '\n') i++;
        return i;
    }

    /** End of a string literal at pos (with optional py prefixes), or -1. */
    private int stringEnd(int pos, boolean python) {
        int i = pos;
        if (python) {
            int p = i;
            while (p < endOffset && p < pos + 3 && isStrPrefix(buffer.charAt(p))) p++;
            if (p < endOffset && (buffer.charAt(p) == '"' || buffer.charAt(p) == '\'')) i = p;
            else if (buffer.charAt(i) != '"' && buffer.charAt(i) != '\'') return -1;
        } else if (buffer.charAt(i) != '"' && buffer.charAt(i) != '\'') return -1;
        return quotedEnd(i, buffer.charAt(i));
    }

    private int quotedEnd(int pos, char q) {
        boolean triple = pos + 2 < endOffset
                && buffer.charAt(pos + 1) == q && buffer.charAt(pos + 2) == q;
        int i = pos + (triple ? 3 : 1);
        while (i < endOffset) {
            char c = buffer.charAt(i);
            if (c == '\\' && !triple) { i += 2; continue; }
            if (c == '\\' && triple) { i += 2; continue; }
            if (c == q) {
                if (triple) {
                    if (i + 2 < endOffset && buffer.charAt(i + 1) == q && buffer.charAt(i + 2) == q)
                        return i + 3;
                } else return i + 1;
            }
            if (c == '\n' && !triple) return i; // unterminated
            i++;
        }
        return endOffset;
    }

    private int entityEnd(int pos) {
        int i = pos + 1;
        while (i < endOffset && i < pos + 32) {
            char c = buffer.charAt(i);
            if (c == ';') return i + 1;
            if (!isWordChar(c) && c != '#') return -1;
            i++;
        }
        return -1;
    }

    private static boolean isWs(char c) { return c == ' ' || c == '\t' || c == '\n' || c == '\r'; }
    private static boolean isDigit(char c) { return c >= '0' && c <= '9'; }
    private static boolean isIdentStart(char c) {
        return c == '_' || (c >= 'a' && c <= 'z') || (c >= 'A' && c <= 'Z') || c >= 0x80;
    }
    private static boolean isWordChar(char c) { return isIdentStart(c) || isDigit(c); }
    private static boolean isStrPrefix(char c) {
        return c == 'r' || c == 'R' || c == 'b' || c == 'B' || c == 'f' || c == 'F' || c == 't' || c == 'T' || c == 'u' || c == 'U';
    }
    private static boolean isTagNameChar(char c) {
        return isWordChar(c) || c == '-' || c == '.' || c == ':';
    }

    // ------------------------------------------------------------ Lexer API

    @Override public int getState() {
        int h = mode;
        h = h * 31 + indent;
        h = h * 31 + parenDepth;
        h = h * 31 + tagDepth;
        h = h * 31 + (expectName ? 1 : 0);
        h = h * 31 + (closingTag ? 1 : 0);
        h = h * 31 + (headerOpen ? 1 : 0);
        for (int e : stack) h = h * 31 + e;
        return h;
    }

    @Override public @Nullable IElementType getTokenType() { return tokenType; }
    @Override public int getTokenStart() { return tokenStart; }
    @Override public int getTokenEnd() { return tokenEnd; }
    @Override public @NotNull CharSequence getBufferSequence() { return buffer; }
    @Override public int getBufferEnd() { return endOffset; }

    @Override public void advance() {
        locateToken();
    }
}
