// Tree-sitter grammar for the Astrea template language.
//
// The language is context-sensitive (markup, python expressions, blocks and
// f-strings nest arbitrarily, indentation-scoped blocks), so all real lexing
// lives in the external scanner (src/scanner.c), which is a port of the
// PyCharm plugin's hand-written AstreaLexer. The grammar itself is a flat
// token stream; highlighting is done via queries on token node names.

module.exports = grammar({
  name: "astrea",

  extras: (_) => [],

  externals: ($) => [
    $.ws,
    $.header_delim,
    $.py_comment,
    $.py_string,
    $.py_number,
    $.py_keyword,
    $.py_name,
    $.py_op,
    $.fstr_brace,
    $.tag_open,
    $.tag_close,
    $.tag_name,
    $.attr_eq,
    $.attr_string,
    $.attr_prefix,
    $.attr_name,
    $.expr_open,
    $.expr_close,
    $.block_mark,
    $.tpl_comment,
    $.html_comment,
    $.html_text,
    $.entity,
    $.raw_text,
    $.bad_character,
  ],

  rules: {
    source_file: ($) => repeat($._token),

    _token: ($) =>
      choice(
        $.ws,
        $.header_delim,
        $.py_comment,
        $.py_string,
        $.py_number,
        $.py_keyword,
        $.py_name,
        $.py_op,
        $.fstr_brace,
        $.tag_open,
        $.tag_close,
        $.tag_name,
        $.attr_eq,
        $.attr_string,
        $.attr_prefix,
        $.attr_name,
        $.expr_open,
        $.expr_close,
        $.block_mark,
        $.tpl_comment,
        $.html_comment,
        $.html_text,
        $.entity,
        $.raw_text,
        $.bad_character,
      ),
  },
});
