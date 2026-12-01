; Highlights for KDL documents. Written for Vireo; the capture names are the
; ones its themes know (keyword, tag, property, type, string, number, constant,
; comment, operator, punctuation, attribute).

; A node is named by its first word: a section, or a setting inside one.
(node name: (identifier) @tag)

; The name of a node that has children is a heading, so it gets the keyword's weight.
(node
  name: (identifier) @keyword
  children: (node_children))

; `key=value`
(prop key: (identifier) @property)
"=" @operator

; `(type)` before a node or a value
(type "(" @punctuation.bracket ")" @punctuation.bracket)
(type name: (identifier) @type)
((type name: (identifier) @type.builtin)
  (#any-of? @type.builtin
    "i8" "i16" "i32" "i64" "i128" "isize"
    "u8" "u16" "u32" "u64" "u128" "usize"
    "f32" "f64" "decimal64" "decimal128"
    "date-time" "time" "date" "duration"
    "ipv4" "ipv6" "url" "uuid" "regex" "base64"))

; Values
(string) @string
(string_fragment) @string
(escape) @string.escape
(escaped_whitespace) @string.escape
(number) @number
(keyword_number) @number
(boolean) @constant
[ "null" "#null" ] @constant

; Structure
[ "{" "}" ] @punctuation.bracket
";" @punctuation.delimiter

; The `/-` in front of a node, an argument or a block comments it out.
(node_comment) @comment
(node_field_comment) @comment
(node_children_comment) @comment

; `/- kdl-version 2` at the top of a file
(version) @attribute

[
  (single_line_comment)
  (multi_line_comment)
] @comment
