; Highlights for the Luau grammar (tree-sitter-luau). Its bundled query is not used:
; it names a `type` node that never has children and spells its captures for other
; editors. Later patterns win over earlier ones for the same text.

; Comments. A `--!` line sets a mode of the checker (`--!strict`, `--!nocheck`).
(comment) @comment

((comment) @attribute
  (#match? @attribute "^--!"))

(hash_bang_line) @comment

; Names. The grammar calls every name an identifier; the place of one in a
; declaration, a type or a call says what it is.
((identifier) @constant
  (#match? @constant "^[A-Z][A-Z0-9_]+$"))

((identifier) @variable.builtin
  (#eq? @variable.builtin "self"))

; The standard libraries and the API Vireo gives extensions are namespaces.
((identifier) @module.builtin
  (#any-of? @module.builtin
    "vireo" "string" "table" "math" "os" "utf8" "bit32" "buffer" "coroutine" "debug" "vector"))

(vararg_expression) @variable.builtin

; Types. An identifier among the parts of a type is a type; the places that
; hold a type next to a name are listed one by one.
(builtin_type) @type.builtin

(type_definition
  name: (identifier) @type)

(type_definition
  (identifier) @type)

(generic_type
  (identifier) @type)

(generic_pack
  (identifier) @type)

(generic_type_list
  (identifier) @type)

(union_type
  (identifier) @type)

(intersection_type
  (identifier) @type)

(optional_type
  (identifier) @type)

(tuple_type
  (identifier) @type)

(variadic_type
  (identifier) @type)

(function_type
  (identifier) @type)

(object_type
  (identifier) @type)

(object_field_type
  (identifier) @type)

(field_type
  (identifier) @type)

(cast_expression
  "::"
  (identifier) @type)

(variable_list
  (identifier) @type)

(variable_list
  name: (identifier) @variable)

((variable_list
  name: (identifier) @constant)
  (#match? @constant "^[A-Z][A-Z0-9_]+$"))

(parameter
  .
  (identifier)
  .
  (identifier) @type)

(function_declaration
  (parameters)
  .
  (identifier) @type)

(function_definition
  (parameters)
  .
  (identifier) @type)

; The names that sit among types: `(a: number) -> boolean` and `{ field: T }`.
(function_type
  (identifier) @variable.parameter
  .
  ":")

(object_type
  (identifier) @property
  .
  ":")

; Functions and members.
(parameter
  .
  (identifier) @variable.parameter)

(dot_index_expression
  field: (identifier) @property)

(field
  name: (identifier) @property)

(function_declaration
  name: (identifier) @function)

(function_declaration
  name: (dot_index_expression
    field: (identifier) @function))

(function_declaration
  name: (method_index_expression
    method: (identifier) @function))

(function_call
  name: (identifier) @function)

(function_call
  name: (dot_index_expression
    field: (identifier) @function))

(function_call
  name: (method_index_expression
    method: (identifier) @function))

; Literals.
(number) @number

(string) @string

(escape_sequence) @escape

(interpolation) @embedded

(interpolation
  ["{" "}"] @punctuation.bracket)

(nil) @constant

[(true) (false)] @boolean

; Keywords.
[
  "local"
  "const"
  "type"
  "export"
  "function"
  "end"
  "do"
  "while"
  "repeat"
  "until"
  "for"
  "in"
  "if"
  "then"
  "elseif"
  "else"
  "return"
  "typeof"
] @keyword

[(break_statement) (continue_statement)] @keyword

; The `read` and `write` of a field of an object type.
(access_modifier) @keyword

; What is written before a function: `@native`, or `@[native, checked]`.
(function_attribute) @attribute

(function_attribute
  (identifier) @attribute)

["and" "or" "not"] @keyword

; Operators and punctuation.
[
  "+" "-" "*" "/" "%" "^" "//" ".." "#"
  "==" "~=" "<" "<=" ">" ">="
  "=" "+=" "-=" "*=" "/=" "%=" "^=" "//=" "..="
  "&" "|" "?" "::"
] @operator

[";" ":" "," "." "->"] @punctuation.delimiter

["(" ")" "[" "]" "{" "}"] @punctuation.bracket

(generic_type
  ["<" ">"] @punctuation.bracket)

(generic_type_list
  ["<" ">"] @punctuation.bracket)
