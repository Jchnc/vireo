; Additions to the PHP grammar's bundled highlights, listed after it so they win.

; The names of declarations and of what they extend or implement.
(class_declaration name: (name) @type)
(interface_declaration name: (name) @type)
(trait_declaration name: (name) @type)
(enum_declaration name: (name) @type)
(base_clause (name) @type)
(base_clause (qualified_name (name) @type))
(class_interface_clause (name) @type)
(class_interface_clause (qualified_name (name) @type))
(use_declaration (name) @type)
(use_declaration (qualified_name (name) @type))

; Attributes: `#[Route("/")]`.
(attribute (name) @attribute)
(attribute (qualified_name (name) @attribute))
(attribute_group) @attribute

; A variable is its `$` and its name in one color.
(variable_name "$" @variable)
(property_element (variable_name "$" @property))
((variable_name
   .
   "$" @keyword
   .
   (name) @_name)
  (#eq? @_name "this"))

; `true`, `false` and `null` are written in any case.
(boolean) @constant
(null) @constant

; The members of an enum and of a class that are constants.
(enum_case name: (name) @constant)
(class_constant_access_expression (_) . (name) @constant)
(const_element (name) @constant)

; A name after `$` that is written in capitals is still a variable: `$_SERVER`, `$MAX`.
((variable_name (name) @variable)
  (#not-eq? @variable "this"))

; The operators, which the grammar's queries leave out, and the brackets and delimiters.
[
  "="
  "+"
  "-"
  "*"
  "/"
  "%"
  "**"
  "."
  ".="
  "+="
  "-="
  "*="
  "/="
  "%="
  "**="
  "??"
  "??="
  "&&"
  "||"
  "!"
  "=="
  "==="
  "!="
  "!=="
  "<>"
  "<"
  ">"
  "<="
  ">="
  "<=>"
  "->"
  "?->"
  "=>"
  "|"
  "&"
  "^"
  "~"
  "<<"
  ">>"
  "++"
  "--"
  "?"
  "..."
] @operator

[
  "("
  ")"
  "["
  "]"
  "{"
  "}"
] @punctuation.bracket

[
  ","
  ";"
  "::"
] @punctuation.delimiter
