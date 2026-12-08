; The colors of the languages that are written on top of CSS: stylesheets, SCSS and Less.
; They share these nodes; each of them adds its own in its query.

(comment) @comment

; Selectors: tags and ids stand out, the dot of a class is part of the class.
(tag_name) @tag
(universal_selector) @tag
(nesting_selector) @operator
(class_name) @type
(class_selector "." @type)
(id_name) @constant
(id_selector "#" @constant)
(namespace_name) @type
(pseudo_class_selector (class_name) @attribute)
(pseudo_element_selector (tag_name) @attribute)
(attribute_name) @attribute
(attribute_selector (plain_value) @string)

[
  "~"
  ">"
  "+"
  "-"
  "*"
  "/"
  "="
  "^="
  "|="
  "~="
  "$="
  "*="
] @operator

; The words that join the queries of a rule.
[
  "and"
  "or"
  "not"
  "only"
] @keyword

; At-rules.
(at_keyword) @keyword
[
  "@media"
  "@import"
  "@charset"
  "@namespace"
  "@supports"
  "@keyframes"
] @keyword
(keyframes_name) @type
(from) @keyword
(to) @keyword
(important) @keyword
(keyword_query) @keyword
(feature_name) @property

; Declarations: a property and what is set to it.
(property_name) @property
((property_name) @variable
  (#match? @variable "^(--|[$@][^{])"))
((plain_value) @variable
  (#match? @variable "^--"))

; Numbers read as one with their unit.
(integer_value) @number
(float_value) @number
(unit) @number
(color_value) @constant
(string_value) @string
(function_name) @function

; What `url()` holds is a path, not a keyword.
(call_expression
  (function_name) @_name
  (arguments (plain_value) @string)
  (#eq? @_name "url"))

[
  ","
  ";"
  ":"
] @punctuation.delimiter

[
  "{"
  "}"
  "("
  ")"
  "["
  "]"
] @punctuation.bracket
