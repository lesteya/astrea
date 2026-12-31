; Highlighting for .astrea files, mirroring the PyCharm plugin's
; AstreaSyntaxHighlighter color mapping.
;
; Token nodes are produced by the external scanner (a port of AstreaLexer),
; the file being a flat token stream.

(header_delim) @keyword.special

(py_keyword) @keyword
(fstr_brace) @keyword
(py_name) @variable
(py_number) @number
(py_string) @string
(py_comment) @comment
(py_op) @operator

(tag_name) @tag
(tag_open) @punctuation.bracket
(tag_close) @punctuation.bracket
(attr_name) @attribute
(attr_prefix) @constant
(attr_eq) @operator
(attr_string) @string

; TEMPLATE_MARK: #( ... ) and #!python: / #!raw: markers
(expr_open) @keyword
(expr_close) @keyword
(block_mark) @keyword

(tpl_comment) @comment
(html_comment) @comment
(entity) @string.escape
(raw_text) @string
