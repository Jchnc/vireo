; Highlights for TOML, written against the tree-sitter-toml-ng grammar.

(comment) @comment

(string) @string
(escape_sequence) @escape

[(integer) (float)] @number

(boolean) @constant

[
  (offset_date_time)
  (local_date_time)
  (local_date)
  (local_time)
] @constant

; Table headers name a section, so they read as types; keys of pairs as properties.
(table [(bare_key) (quoted_key)] @type)
(table (dotted_key (bare_key) @type))
(table_array_element [(bare_key) (quoted_key)] @type)
(table_array_element (dotted_key (bare_key) @type))

(pair [(bare_key) (quoted_key)] @property)
(pair (dotted_key (bare_key) @property))

"=" @operator

"." @punctuation.delimiter
"," @punctuation.delimiter

[ "[" "]" "[[" "]]" "{" "}" ] @punctuation.bracket
