; Single-file components: markup with a template, a script and styles. The grammar knows the
; directives and the `{{ }}` of the template; the script and the style are another language.

(tag_name) @tag
(erroneous_end_tag_name) @tag
(doctype) @constant
(comment) @comment

[
  "<"
  ">"
  "</"
  "/>"
] @punctuation.bracket

(attribute_name) @attribute
(attribute (quoted_attribute_value) @string)
(attribute (attribute_value) @string)
"=" @operator

; `v-if`, `v-for`, `v-model` and the like.
(directive_name) @keyword

; `:class`, `@click` and `#default`: the sign and the name read as one attribute.
(directive_attribute
  [
    ":"
    "@"
    "#"
    "."
  ] @attribute)
(directive_attribute (directive_value) @attribute)
(directive_modifier) @attribute
(dynamic_directive_inner_value) @variable

; `:[name]="value"`: the brackets around the name of a dynamic argument.
(dynamic_directive_value
  [
    "["
    "]"
  ] @punctuation.bracket)

; The quotes around the expression of a directive, which is colored as code of its own.
(directive_attribute
  (quoted_attribute_value
    [
      "\""
      "'"
    ] @punctuation.delimiter))

; `{{ expression }}`.
(interpolation
  [
    "{{"
    "}}"
  ] @punctuation.special)

; What the script and the style hold is colored as the language they are written in; when none
; is known for it, it keeps the color of the text.
(raw_text) @none
