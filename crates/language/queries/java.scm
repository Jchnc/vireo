; Additions to the Java grammar's bundled highlights, listed after it so they win.

; Names the bundled query leaves as plain identifiers.
(formal_parameter
  name: (identifier) @variable.parameter)

(spread_parameter
  (variable_declarator
    name: (identifier) @variable.parameter))

(field_access
  field: (identifier) @property)

(field_declaration
  declarator: (variable_declarator
    name: (identifier) @property))

(enum_constant
  name: (identifier) @constant)

(method_declaration
  name: (identifier) @function)

(record_declaration
  name: (identifier) @type)

(annotation_type_declaration
  name: (identifier) @type)

(type_parameter
  (type_identifier) @type)

; Operators are listed by the node they appear in: a bare "-" or "/" token
; also occurs inside comments and annotations.
(binary_expression
  operator: _ @operator)

(assignment_expression
  operator: _ @operator)

(unary_expression
  operator: _ @operator)

(update_expression
  ["++" "--"] @operator)

(ternary_expression
  ["?" ":"] @operator)

(lambda_expression
  "->" @operator)

(instanceof_expression
  "instanceof" @keyword)

(variable_declarator
  "=" @operator)

; Brackets and delimiters.
["(" ")" "[" "]" "{" "}"] @punctuation.bracket

[";" "." "," "::"] @punctuation.delimiter
