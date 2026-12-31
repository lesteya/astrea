// External scanner for tree-sitter-astrea.
//
// A port of the PyCharm plugin's AstreaLexer (ide/pycharm/.../AstreaLexer.java)
// to the tree-sitter external-scanner API. The file is a flat token stream;
// this scanner reproduces the original tokenization: a context stack
// (markup <-> tags <-> #(expr) <-> #!python:/#!raw: blocks <-> f-strings) and
// indentation-scoped block dedents.
//
// Backward-looking helpers of the original (isLineStart / isFirstNonWs /
// columnOf) are replaced by state maintained while consuming: prev_nl,
// line_clean and col. The whole machine state is serialized so incremental
// reparsing can resume at any token boundary.

#include "tree_sitter/parser.h"

#include <stdlib.h>
#include <string.h>

#define MAX_STACK 120

// modes
enum {
    BODY = 0,
    HEADER = 1,
    MARKUP = 2,
    TAG = 3,
    PEXPR = 4,
    PYBLOCK = 5,
    RAWBLOCK = 6,
    FSTR = 7,
    FEXPR = 8,
    FSPEC = 9,
};

// FSTR flags stored in `indent`
#define F_DOUBLE 1
#define F_TRIPLE 2

// token types; must match the order of `externals` in grammar.js
typedef enum {
    T_WS,
    T_HEADER_DELIM,
    T_PY_COMMENT,
    T_PY_STRING,
    T_PY_NUMBER,
    T_PY_KEYWORD,
    T_PY_NAME,
    T_PY_OP,
    T_FSTR_BRACE,
    T_TAG_OPEN,
    T_TAG_CLOSE,
    T_TAG_NAME,
    T_ATTR_EQ,
    T_ATTR_STRING,
    T_ATTR_PREFIX,
    T_ATTR_NAME,
    T_EXPR_OPEN,
    T_EXPR_CLOSE,
    T_BLOCK_MARK,
    T_TPL_COMMENT,
    T_HTML_COMMENT,
    T_HTML_TEXT,
    T_ENTITY,
    T_RAW_TEXT,
    T_BAD_CHARACTER,
} Tok;

// Scanner->flags bits
#define F_EXP 0x01   // expectName
#define F_CLOS 0x02  // closingTag
#define F_HDR 0x04   // headerOpen
#define F_PNL 0x08   // previous consumed char was '\n' (or offset 0)
#define F_LCL 0x10   // only spaces/tabs so far on this line
#define F_1ST 0x20   // first scan call happened (file-start header probe done)

typedef struct {
    uint32_t stack[MAX_STACK];
    uint32_t depth;
    uint32_t mode;
    uint32_t indent;
    uint32_t paren;
    uint32_t tagdepth;
    uint32_t col;
    uint8_t flags;
} Scanner;

// ------------------------------------------------------------ char classes

static bool is_ws(int32_t c) { return c == ' ' || c == '\t' || c == '\n' || c == '\r'; }
static bool is_digit(int32_t c) { return c >= '0' && c <= '9'; }
static bool is_ident_start(int32_t c) {
    return c == '_' || (c >= 'a' && c <= 'z') || (c >= 'A' && c <= 'Z') || c >= 0x80;
}
static bool is_word_char(int32_t c) { return is_ident_start(c) || is_digit(c); }
static bool is_str_prefix(int32_t c) {
    switch (c) {
        case 'r': case 'R': case 'b': case 'B': case 'f': case 'F':
        case 't': case 'T': case 'u': case 'U':
            return true;
        default:
            return false;
    }
}
static bool is_tag_name_char(int32_t c) {
    return is_word_char(c) || c == '-' || c == '.' || c == ':';
}

static bool is_keyword(const char *w, unsigned n) {
    static const char *KWS[] = {
        "return", "yield", "if", "elif", "else", "for", "while", "in", "not",
        "and", "or", "is", "None", "True", "False", "import", "from", "def",
        "class", "lambda", "with", "as", "try", "except", "finally", "raise",
        "match", "case", "pass", "break", "continue", "global", "nonlocal",
        "assert", "del", "await", "async", "type",
    };
    for (unsigned i = 0; i < sizeof(KWS) / sizeof(KWS[0]); i++)
        if (strlen(KWS[i]) == n && memcmp(KWS[i], w, n) == 0)
            return true;
    return false;
}

// ---------------------------------------------------------------- machine

static uint32_t pack(Scanner *s) {
    return (s->mode << 28) | ((s->indent & 0xFFF) << 16) |
           ((s->paren & 0xFF) << 8) | (s->tagdepth & 0xFF);
}

static void unpack(Scanner *s, uint32_t e) {
    s->mode = (e >> 28) & 0xF;
    s->indent = (e >> 16) & 0xFFF;
    s->paren = (e >> 8) & 0xFF;
    s->tagdepth = e & 0xFF;
    s->flags &= ~(F_EXP | F_CLOS);
}

static void push(Scanner *s) {
    if (s->depth < MAX_STACK) s->stack[s->depth++] = pack(s);
}

static void pop(Scanner *s) {
    if (s->depth > 0) {
        unpack(s, s->stack[--s->depth]);
    } else {
        s->mode = BODY;
        s->indent = s->paren = s->tagdepth = 0;
    }
}

/** Consume one char, updating column / line-tracking state. */
static void eat(Scanner *s, TSLexer *lexer) {
    int32_t c = lexer->lookahead;
    lexer->advance(lexer, false);
    if (c == '\n') {
        s->col = 0;
        s->flags |= F_LCL | F_PNL;
    } else {
        s->col += (c == '\t') ? 8 - s->col % 8 : 1;
        if (c != ' ' && c != '\t') s->flags &= ~F_LCL;
        s->flags &= ~F_PNL;
    }
}

static bool line_start(Scanner *s) { return (s->flags & F_PNL) != 0; }
static bool line_clean(Scanner *s) { return (s->flags & F_LCL) != 0; }

#define SET(t) lexer->result_symbol = (t)

static void scan_to_eol(Scanner *s, TSLexer *lexer) {
    while (!lexer->eof(lexer) && lexer->lookahead != '\n') eat(s, lexer);
}

/** Rest of a string after the opening quote(s) were consumed. */
static void scan_quoted_tail(Scanner *s, TSLexer *lexer, int32_t q, bool triple) {
    while (!lexer->eof(lexer)) {
        int32_t c = lexer->lookahead;
        if (c == '\\') {
            eat(s, lexer);
            if (!lexer->eof(lexer)) eat(s, lexer);
            continue;
        }
        if (c == q) {
            if (triple) {
                eat(s, lexer);
                if (lexer->lookahead == q) {
                    eat(s, lexer);
                    if (lexer->lookahead == q) {
                        eat(s, lexer);
                        return;
                    }
                }
                continue;
            }
            eat(s, lexer);
            return;
        }
        if (c == '\n' && !triple) return; // unterminated
        eat(s, lexer);
    }
}

/** String literal with the lookahead on the opening quote. */
static void scan_quoted(Scanner *s, TSLexer *lexer) {
    int32_t q = lexer->lookahead;
    eat(s, lexer);
    if (lexer->lookahead == q) {
        eat(s, lexer);
        if (lexer->lookahead == q) {
            eat(s, lexer);
            scan_quoted_tail(s, lexer, q, true);
            return;
        }
        return; // '' or "" — empty string already complete
    }
    scan_quoted_tail(s, lexer, q, false);
}

/** entityEnd: '&' already consumed; true if a ';' closes within 31 chars. */
static bool scan_entity_tail(Scanner *s, TSLexer *lexer) {
    for (int i = 0; i < 31 && !lexer->eof(lexer); i++) {
        int32_t c = lexer->lookahead;
        if (c == ';') {
            eat(s, lexer);
            return true;
        }
        if (!is_word_char(c) && c != '#') return false;
        eat(s, lexer);
    }
    return false;
}

// ------------------------------------------------------------------- tag

static void close_or_enter_markup(Scanner *s) {
    s->flags &= ~F_EXP;
    if (s->flags & F_CLOS) {
        s->flags &= ~F_CLOS;
        if (s->tagdepth > 0) s->tagdepth--;
        if (s->tagdepth == 0) pop(s);
        else s->mode = MARKUP;
    } else {
        s->mode = MARKUP;
    }
}

static void scan_attr_name(Scanner *s, TSLexer *lexer) {
    while (!lexer->eof(lexer)) {
        int32_t c = lexer->lookahead;
        if (is_ws(c) || c == '=' || c == '>' || c == '\'' || c == '"') break;
        if (c == '/') {
            lexer->mark_end(lexer);
            eat(s, lexer);
            if (lexer->lookahead == '>') return;
            continue;
        }
        if (c == '#') {
            lexer->mark_end(lexer);
            eat(s, lexer);
            if (lexer->lookahead == '(') return;
            continue;
        }
        eat(s, lexer);
    }
    lexer->mark_end(lexer);
}

static void lex_tag(Scanner *s, TSLexer *lexer) {
    int32_t c = lexer->lookahead;

    if (s->flags & F_EXP) {
        if (c == '>') {
            eat(s, lexer);
            SET(T_TAG_CLOSE);
            close_or_enter_markup(s);
            return;
        }
        if (is_tag_name_char(c)) {
            while (!lexer->eof(lexer) && is_tag_name_char(lexer->lookahead))
                eat(s, lexer);
            SET(T_TAG_NAME);
            s->flags &= ~F_EXP;
            return;
        }
    }

    if (is_ws(c)) {
        while (!lexer->eof(lexer) && is_ws(lexer->lookahead)) eat(s, lexer);
        SET(T_WS);
        return;
    }
    if (c == '>') {
        eat(s, lexer);
        SET(T_TAG_CLOSE);
        close_or_enter_markup(s);
        return;
    }
    if (c == '/') {
        eat(s, lexer);
        if (lexer->lookahead == '>') {
            eat(s, lexer);
            SET(T_TAG_CLOSE);
            if (s->tagdepth > 0) s->tagdepth--;
            if (s->tagdepth == 0) pop(s);
            else s->mode = MARKUP;
            return;
        }
        scan_attr_name(s, lexer);
        SET(T_ATTR_NAME);
        return;
    }
    if (c == '=') {
        eat(s, lexer);
        SET(T_ATTR_EQ);
        return;
    }
    if (c == '"' || c == '\'') {
        scan_quoted(s, lexer);
        SET(T_ATTR_STRING);
        return;
    }
    if (c == '#') {
        eat(s, lexer);
        if (lexer->lookahead == '(') {
            eat(s, lexer);
            push(s);
            s->mode = PEXPR;
            s->paren = 0;
            SET(T_EXPR_OPEN);
            return;
        }
        scan_attr_name(s, lexer);
        SET(T_ATTR_NAME);
        return;
    }
    if (c == 'c' || c == 's') {
        char w[8];
        unsigned n = 0;
        while (!lexer->eof(lexer) && n < 8 &&
               lexer->lookahead >= 'a' && lexer->lookahead <= 'z') {
            w[n++] = (char)lexer->lookahead;
            eat(s, lexer);
        }
        if (n == 5 && lexer->lookahead == ':' &&
            (memcmp(w, "class", 5) == 0 || memcmp(w, "style", 5) == 0)) {
            eat(s, lexer);
            SET(T_ATTR_PREFIX);
            return;
        }
        scan_attr_name(s, lexer);
        SET(T_ATTR_NAME);
        return;
    }
    scan_attr_name(s, lexer);
    SET(T_ATTR_NAME);
}

// ---------------------------------------------------------------- markup

static void lex_markup(Scanner *s, TSLexer *lexer) {
    int32_t c = lexer->lookahead;

    if (is_ws(c)) {
        while (!lexer->eof(lexer) && is_ws(lexer->lookahead)) eat(s, lexer);
        SET(T_WS);
        return;
    }

    if (c == '#') {
        bool clean = line_clean(s);
        eat(s, lexer);
        int32_t n = lexer->lookahead;
        if (n == '(') {
            eat(s, lexer);
            push(s);
            s->mode = PEXPR;
            s->paren = 0;
            SET(T_EXPR_OPEN);
            return;
        }
        if (n == '!' && clean) {
            eat(s, lexer);
            char w[8];
            unsigned len = 0;
            while (!lexer->eof(lexer) && len < 8 &&
                   ((lexer->lookahead >= 'a' && lexer->lookahead <= 'z') ||
                    lexer->lookahead == ':')) {
                w[len++] = (char)lexer->lookahead;
                eat(s, lexer);
            }
            if (len == 7 && memcmp(w, "python:", 7) == 0) {
                push(s);
                s->mode = PYBLOCK;
                s->indent = s->col - 9; // column of '#'
                SET(T_BLOCK_MARK);
                return;
            }
            if (len == 4 && memcmp(w, "raw:", 4) == 0) {
                push(s);
                s->mode = RAWBLOCK;
                s->indent = s->col - 6;
                SET(T_BLOCK_MARK);
                return;
            }
            scan_to_eol(s, lexer);
            SET(T_TPL_COMMENT);
            return;
        }
        // '#'-as-text / '#!' not first on line: fall through to the text run
    }

    if (c == '<') {
        eat(s, lexer);
        int32_t n = lexer->lookahead;
        if (n == '!') {
            eat(s, lexer);
            if (lexer->lookahead == '-') {
                eat(s, lexer);
                if (lexer->lookahead == '-') {
                    eat(s, lexer);
                    int dashes = 0; // <!-- ... -->
                    while (!lexer->eof(lexer)) {
                        int32_t ch = lexer->lookahead;
                        if (ch == '-') { dashes++; eat(s, lexer); continue; }
                        if (ch == '>' && dashes >= 2) { eat(s, lexer); break; }
                        dashes = 0;
                        eat(s, lexer);
                    }
                    SET(T_HTML_COMMENT);
                    return;
                }
            }
            // '<!' without '--': text run
        } else if (n == '/') {
            eat(s, lexer);
            s->mode = TAG;
            s->flags |= F_EXP | F_CLOS;
            SET(T_TAG_OPEN);
            return;
        } else if (is_ident_start(n) || n == '>') {
            s->tagdepth++;
            s->mode = TAG;
            s->flags |= F_EXP;
            s->flags &= ~F_CLOS;
            SET(T_TAG_OPEN);
            return;
        }
        // other '<': text run
    }

    if (c == '&') {
        eat(s, lexer);
        if (scan_entity_tail(s, lexer)) {
            SET(T_ENTITY);
            return;
        }
        // bare '&': text run
    }

    // plain text run: stop before anything that may open a construct
    for (;;) {
        if (lexer->eof(lexer)) break;
        int32_t ch = lexer->lookahead;
        if (ch == '<') {
            lexer->mark_end(lexer);
            eat(s, lexer);
            int32_t n = lexer->lookahead;
            if (is_ident_start(n) || n == '/' || n == '>' || n == '!') {
                SET(T_HTML_TEXT);
                return;
            }
            continue;
        }
        if (ch == '#') {
            bool clean = line_clean(s);
            lexer->mark_end(lexer);
            eat(s, lexer);
            int32_t n = lexer->lookahead;
            if (n == '(' || (n == '!' && clean)) {
                SET(T_HTML_TEXT);
                return;
            }
            continue;
        }
        if (ch == '&') {
            lexer->mark_end(lexer);
            eat(s, lexer);
            if (scan_entity_tail(s, lexer)) {
                SET(T_HTML_TEXT);
                return;
            }
            continue;
        }
        eat(s, lexer);
    }
    lexer->mark_end(lexer);
    SET(T_HTML_TEXT);
}

// -------------------------------------------------------------------- raw

static void lex_raw(Scanner *s, TSLexer *lexer) {
    if (lexer->lookahead == '\n') {
        eat(s, lexer);
        SET(T_WS);
        return;
    }
    scan_to_eol(s, lexer);
    SET(T_RAW_TEXT);
}

// ---------------------------------------------------------------- fstring

static void lex_fstring_text(Scanner *s, TSLexer *lexer, uint32_t flags,
                             bool spec) {
    int32_t q = (flags & F_DOUBLE) ? '"' : '\'';
    bool triple = (flags & F_TRIPLE) != 0;
    int32_t c = lexer->lookahead;

    if (!spec && c == q) {
        if (!triple) {
            eat(s, lexer);
            SET(T_PY_STRING);
            pop(s);
            return;
        }
        // possible ''' close
        unsigned ate = 1;
        eat(s, lexer);
        if (lexer->lookahead == q) {
            ate++;
            eat(s, lexer);
            if (lexer->lookahead == q) {
                ate++;
                eat(s, lexer);
            }
        }
        SET(T_PY_STRING);
        if (ate == 3) pop(s); // else: literal quote char(s) inside triple string
        return;
    }
    if (!spec && (c == '{' || c == '}')) {
        eat(s, lexer);
        if (lexer->lookahead == c) {
            eat(s, lexer); // '{{' or '}}' literal
            SET(T_PY_STRING);
            return;
        }
        if (c == '{') {
            push(s);
            s->mode = FEXPR;
            s->paren = 0;
            SET(T_FSTR_BRACE);
            return;
        }
        SET(T_PY_STRING); // stray '}'
        return;
    }
    if (spec && c == '{') {
        eat(s, lexer);
        push(s);
        s->mode = FEXPR;
        s->paren = 0;
        SET(T_FSTR_BRACE);
        return;
    }
    if (spec && c == '}') {
        eat(s, lexer);
        pop(s); // FSPEC replaced FEXPR in place; back to FSTR
        SET(T_FSTR_BRACE);
        return;
    }
    if (c == '\n' && !triple) {
        if (spec) pop(s);
        pop(s); // unterminated single-line string: bail out
        eat(s, lexer);
        SET(T_WS);
        return;
    }
    while (!lexer->eof(lexer)) {
        int32_t ch = lexer->lookahead;
        if (ch == '\\') {
            eat(s, lexer);
            if (!lexer->eof(lexer)) eat(s, lexer);
            continue;
        }
        if (ch == '{' || ch == '}' || (ch == '\n' && !triple) || ch == q) break;
        eat(s, lexer);
    }
    SET(T_PY_STRING);
}

static void lex_fstring(Scanner *s, TSLexer *lexer) {
    if (s->mode == FSPEC) {
        // the enclosing FSTR entry is on the stack top; read its quote flags
        uint32_t e = s->depth > 0 ? s->stack[s->depth - 1] : 0;
        lex_fstring_text(s, lexer, (e >> 16) & 0xFFF, true);
    } else {
        lex_fstring_text(s, lexer, s->indent, false);
    }
}

// ----------------------------------------------------------------- python

static void lex_python(Scanner *s, TSLexer *lexer) {
    int32_t c = lexer->lookahead;

    if (is_ws(c)) {
        // In indentation-scoped blocks whitespace must not cross a newline:
        // the run ends right after the first '\n' (scanWsLine).
        bool stop_after_nl = s->mode == PYBLOCK || s->mode == RAWBLOCK;
        while (!lexer->eof(lexer) && is_ws(lexer->lookahead)) {
            int32_t ch = lexer->lookahead;
            eat(s, lexer);
            if (stop_after_nl && ch == '\n') break;
        }
        SET(T_WS);
        return;
    }

    if (s->mode == HEADER && line_start(s) && c == '-') {
        eat(s, lexer);
        if (lexer->lookahead == '-') {
            eat(s, lexer);
            if (lexer->lookahead == '-') {
                eat(s, lexer);
                while (!lexer->eof(lexer) &&
                       (lexer->lookahead == ' ' || lexer->lookahead == '\t'))
                    eat(s, lexer);
                if (lexer->eof(lexer) || lexer->lookahead == '\n') {
                    SET(T_HEADER_DELIM);
                    if (s->flags & F_HDR) s->mode = BODY;
                    else s->flags |= F_HDR;
                    return;
                }
            }
        }
        SET(T_PY_OP);
        return;
    }

    if (c == '#' && s->mode != FEXPR) {
        scan_to_eol(s, lexer);
        SET(T_PY_COMMENT);
        return;
    }

    if (is_digit(c)) {
        while (!lexer->eof(lexer) &&
               (is_word_char(lexer->lookahead) || lexer->lookahead == '.'))
            eat(s, lexer);
        SET(T_PY_NUMBER);
        return;
    }

    if (is_ident_start(c)) {
        // word buffer for keyword detection; also probes string prefixes
        char w[64];
        unsigned n = 0, np = 0;
        bool has_f = false;
        while (!lexer->eof(lexer) && np < 3 && is_str_prefix(lexer->lookahead)) {
            int32_t ch = lexer->lookahead;
            if (ch == 'f' || ch == 'F' || ch == 't' || ch == 'T') has_f = true;
            if (n < sizeof(w)) w[n] = (char)ch;
            n++;
            np++;
            eat(s, lexer);
        }
        if (!lexer->eof(lexer) &&
            (lexer->lookahead == '"' || lexer->lookahead == '\'')) {
            int32_t q = lexer->lookahead;
            bool fstr = has_f && np >= 1 && np <= 2;
            bool triple = false;
            eat(s, lexer);
            if (lexer->lookahead == q) {
                eat(s, lexer);
                if (lexer->lookahead == q) {
                    triple = true;
                    eat(s, lexer);
                } else {
                    // prefix + '' : already-complete empty string
                    SET(T_PY_STRING);
                    return;
                }
            }
            if (fstr) {
                push(s);
                s->mode = FSTR;
                s->indent = (q == '"' ? F_DOUBLE : 0) | (triple ? F_TRIPLE : 0);
                s->paren = s->tagdepth = 0;
                SET(T_PY_STRING);
                return;
            }
            scan_quoted_tail(s, lexer, q, triple);
            SET(T_PY_STRING);
            return;
        }
        while (!lexer->eof(lexer) && is_word_char(lexer->lookahead)) {
            if (n < sizeof(w)) w[n] = (char)lexer->lookahead;
            n++;
            eat(s, lexer);
        }
        SET(n <= sizeof(w) && is_keyword(w, n) ? T_PY_KEYWORD : T_PY_NAME);
        return;
    }

    if (c == '<' && s->mode != FEXPR) {
        eat(s, lexer);
        int32_t n = lexer->lookahead;
        if (is_ident_start(n) || n == '>') {
            push(s);
            s->mode = TAG;
            s->flags |= F_EXP;
            s->flags &= ~F_CLOS;
            s->tagdepth = 1;
            SET(T_TAG_OPEN);
            return;
        }
        SET(T_PY_OP);
        return;
    }

    if (c == '(' || c == '[' || c == '{') {
        if (s->mode == PEXPR || s->mode == FEXPR) s->paren++;
        eat(s, lexer);
        SET(T_PY_OP);
        return;
    }
    if (s->mode == FEXPR && s->paren == 0) {
        if (c == '}') {
            eat(s, lexer);
            pop(s);
            SET(T_FSTR_BRACE);
            return;
        }
        if (c == ':') {
            eat(s, lexer);
            s->mode = FSPEC;
            SET(T_FSTR_BRACE);
            return;
        }
        if (c == '!') {
            eat(s, lexer);
            SET(lexer->lookahead != '=' ? T_FSTR_BRACE : T_PY_OP);
            return;
        }
    }
    if (c == ')' || c == ']' || c == '}') {
        eat(s, lexer);
        if (s->mode == FEXPR) {
            if (s->paren > 0) s->paren--;
            SET(T_PY_OP);
        } else if (s->mode == PEXPR) {
            if (s->paren > 0) {
                s->paren--;
                SET(T_PY_OP);
            } else if (c == ')') {
                pop(s);
                SET(T_EXPR_CLOSE);
            } else SET(T_PY_OP);
        } else SET(T_PY_OP);
        return;
    }

    eat(s, lexer);
    SET(T_PY_OP);
}

// -------------------------------------------------------------- entry point

static void step(Scanner *s, TSLexer *lexer) {
    // indentation-scoped blocks end on the first non-blank dedented line
    if ((s->mode == PYBLOCK || s->mode == RAWBLOCK) && line_start(s)) {
        uint32_t ind = 0;
        while (!lexer->eof(lexer)) {
            int32_t c = lexer->lookahead;
            if (c == ' ') { ind++; eat(s, lexer); }
            else if (c == '\t') { ind += 8 - ind % 8; eat(s, lexer); }
            else break;
        }
        if (lexer->eof(lexer) || lexer->lookahead == '\n') {
            if (!lexer->eof(lexer)) eat(s, lexer); // blank line
            SET(T_WS);
            return;
        }
        while ((s->mode == PYBLOCK || s->mode == RAWBLOCK) && ind <= s->indent)
            pop(s);
        if (ind == 0) goto lex; // nothing consumed: lex the line normally
        if (s->mode == RAWBLOCK) {
            // a continuing raw line is RAW_TEXT including its indentation
            scan_to_eol(s, lexer);
            SET(T_RAW_TEXT);
            return;
        }
        SET(T_WS); // the consumed indent is whitespace in the new mode too
        return;
    }

lex:

    switch (s->mode) {
        case MARKUP: lex_markup(s, lexer); return;
        case TAG: lex_tag(s, lexer); return;
        case RAWBLOCK: lex_raw(s, lexer); return;
        case FSTR: case FSPEC: lex_fstring(s, lexer); return;
        default: lex_python(s, lexer); return; // BODY, HEADER, PEXPR, PYBLOCK, FEXPR
    }
}

// --------------------------------------------------------------- scanner API

void *tree_sitter_astrea_external_scanner_create(void) {
    Scanner *s = (Scanner *)calloc(1, sizeof(Scanner));
    s->mode = BODY;
    s->flags = F_PNL | F_LCL;
    return s;
}

void tree_sitter_astrea_external_scanner_destroy(void *p) { free(p); }

unsigned tree_sitter_astrea_external_scanner_serialize(void *p, char *buf) {
    Scanner *s = (Scanner *)p;
    unsigned i = 0;
    buf[i++] = (char)s->mode;
    buf[i++] = (char)(s->indent & 0xFF);
    buf[i++] = (char)((s->indent >> 8) & 0xFF);
    buf[i++] = (char)s->paren;
    buf[i++] = (char)s->tagdepth;
    buf[i++] = (char)s->flags;
    buf[i++] = (char)(s->col & 0xFF);
    buf[i++] = (char)((s->col >> 8) & 0xFF);
    buf[i++] = (char)s->depth;
    for (uint32_t k = 0; k < s->depth; k++) {
        uint32_t e = s->stack[k];
        buf[i++] = (char)(e & 0xFF);
        buf[i++] = (char)((e >> 8) & 0xFF);
        buf[i++] = (char)((e >> 16) & 0xFF);
        buf[i++] = (char)((e >> 24) & 0xFF);
    }
    return i;
}

void tree_sitter_astrea_external_scanner_deserialize(void *p, const char *buf,
                                                     unsigned n) {
    Scanner *s = (Scanner *)p;
    s->depth = 0;
    s->mode = BODY;
    s->indent = s->paren = s->tagdepth = s->col = 0;
    s->flags = F_PNL | F_LCL;
    if (n == 0) return;
    unsigned i = 0;
    s->mode = (uint8_t)buf[i++];
    s->indent = (uint8_t)buf[i++] | ((uint8_t)buf[i++] << 8);
    s->paren = (uint8_t)buf[i++];
    s->tagdepth = (uint8_t)buf[i++];
    s->flags = (uint8_t)buf[i++];
    s->col = (uint8_t)buf[i++] | ((uint8_t)buf[i++] << 8);
    s->depth = (uint8_t)buf[i++];
    if (s->depth > MAX_STACK) s->depth = MAX_STACK;
    for (uint32_t k = 0; k < s->depth && i + 4 <= n; k++) {
        s->stack[k] = (uint8_t)buf[i] | ((uint8_t)buf[i + 1] << 8) |
                      ((uint8_t)buf[i + 2] << 16) | ((uint8_t)buf[i + 3] << 24);
        i += 4;
    }
}

bool tree_sitter_astrea_external_scanner_scan(void *p, TSLexer *lexer,
                                              const bool *valid_symbols) {
    Scanner *s = (Scanner *)p;
    if (lexer->eof(lexer)) return false;

    // At offset 0 the file may open with a `---` header (like the Java
    // reset()). Detected once, only on the very first call.
    if (!(s->flags & F_1ST)) {
        s->flags |= F_1ST;
        if (lexer->lookahead == '-') {
            eat(s, lexer);
            if (lexer->lookahead == '-') {
                eat(s, lexer);
                if (lexer->lookahead == '-') {
                    eat(s, lexer);
                    while (!lexer->eof(lexer) &&
                           (lexer->lookahead == ' ' || lexer->lookahead == '\t'))
                        eat(s, lexer);
                    if (lexer->eof(lexer) || lexer->lookahead == '\n') {
                        s->mode = HEADER;
                        s->flags |= F_HDR;
                        SET(T_HEADER_DELIM);
                        return true;
                    }
                }
            }
            SET(T_PY_OP);
            return true;
        }
    }

    step(s, lexer);
    return true;
}
