; Sass in the indented syntax. It has its own grammar: the nodes differ from those of CSS.

(comment) @comment
(single_line_comment) @comment

(tag_name) @tag
(universal_selector) @tag
(nesting_selector) @operator
(suffix) @type
(class_name) @type
(class_selector "." @type)
(id_name) @constant
(id_selector "#" @constant)
(placeholder_name) @type
(placeholder_selector "%" @type)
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
  "=="
  "!="
  "="
] @operator

[
  "and"
  "or"
  "not"
  "only"
] @keyword

(at_keyword) @keyword
[
  "@media"
  "@import"
  "@use"
  "@extend"
  "@function"
  "@return"
  "@if"
  "@else"
  "@each"
  "@content"
  "in"
] @keyword
(shorthand_mixin) @keyword
(shorthand_include) @keyword
(important) @keyword
(default) @keyword
(keyword_query) @keyword
(from) @keyword
(to) @keyword

(property_name) @property
(feature_name) @property
(variable_name) @variable
(variable_value) @variable
(variable) @variable
((property_name) @variable
  (#match? @variable "^--"))
((plain_value) @variable
  (#match? @variable "^--"))

(mixin_statement (name) @function)
(function_statement (name) @function)
(include_statement (mixin_name) @function)
(module) @type
(function_name) @function

(integer_value) @number
(float_value) @number
(unit) @number
(color_value) @constant
(string_value) @string

(interpolation ["#{" "}"] @punctuation.special)

[
  ","
  ":"
] @punctuation.delimiter

[
  "("
  ")"
  "["
  "]"
] @punctuation.bracket
