; Highlights for the Kotlin grammar (tree-sitter-kotlin-ng), which bundles none.
; Later patterns win over earlier ones for the same text.

[(line_comment) (block_comment) (shebang)] @comment

; Names. The grammar calls every name an identifier, so the places a name is
; declared or used say what it is.
(class_declaration
  name: (identifier) @type)

(object_declaration
  name: (identifier) @type)

(companion_object
  name: (identifier) @type)

(type_alias
  type: (identifier) @type)

(type_parameter
  (identifier) @type)

(user_type
  (identifier) @type)

(enum_entry
  (identifier) @constant)

(function_declaration
  name: (identifier) @function)

(call_expression
  .
  (identifier) @function)

(navigation_expression
  (identifier) @property .)

(call_expression
  .
  (navigation_expression
    (identifier) @function .))

(parameter
  (identifier) @variable.parameter)

(class_parameter
  (identifier) @variable.parameter)

(lambda_parameters
  (variable_declaration
    (identifier) @variable.parameter))

(variable_declaration
  (identifier) @variable)

(value_argument
  (identifier) @property
  "=")

(package_header
  (qualified_identifier
    (identifier) @namespace))

(import
  (qualified_identifier
    (identifier) @namespace))

((identifier) @constant
  (#match? @constant "^(true|false|null)$"))

((identifier) @constant
  (#match? @constant "^[A-Z][A-Z0-9_]+$"))

; Keywords, soft ones included: the grammar only makes them tokens where they
; are keywords.
[
  "abstract" "actual" "annotation" "as" "as?" "by" "catch" "class" "companion"
  "const" "constructor" "crossinline" "data" "delegate" "do" "dynamic" "else"
  "enum" "expect" "external" "field" "file" "final" "finally" "for" "fun" "get"
  "if" "import" "in" "infix" "init" "inline" "inner" "interface" "internal"
  "is" "lateinit" "noinline" "object" "open" "operator" "out" "override"
  "package" "param" "private" "property" "protected" "public" "receiver"
  "return" "return@" "sealed" "set" "setparam" "super" "super@" "suspend"
  "tailrec" "this" "this@" "throw" "try" "typealias" "val" "value" "var"
  "vararg" "when" "where" "while" "!in" "!is"
] @keyword

; Literals.
[(string_literal) (multiline_string_literal) (character_literal)] @string

(escape_sequence) @string.escape

[(number_literal) (float_literal)] @number

(interpolation
  (identifier) @variable)

; Annotations, with their arguments, and labels.
[(annotation) (file_annotation)] @attribute

; The type inside an annotation names the annotation, not a type.
(annotation
  [(user_type (identifier) @attribute)
   (constructor_invocation (user_type (identifier) @attribute))])

(label) @label

; Operators are listed by the node they appear in, as the bare tokens also
; occur in comments, strings and annotations.
(binary_expression
  operator: _ @operator)

(assignment
  operator: _ @operator)

(unary_expression
  operator: _ @operator)

(range_expression
  [".." "..<"] @operator)

(lambda_literal
  "->" @operator)

(when_entry
  "->" @operator)

(function_type
  "->" @operator)

(as_expression
  "as" @keyword)

; Brackets and delimiters.
["(" ")" "[" "]" "{" "}"] @punctuation.bracket

["," ";" "." "?." "::" ":"] @punctuation.delimiter
