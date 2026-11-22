; Additions to the Rust grammar's bundled highlights, listed after it so they win.

[(integer_literal) (float_literal)] @number

(shorthand_field_identifier) @property

(macro_invocation
  macro: (scoped_identifier
    name: (identifier) @function.macro))

; The bundled all-caps rule carries a stray quote and never matches.
((identifier) @constant
  (#match? @constant "^[A-Z][A-Z0-9_]+$"))

(lifetime "'" @attribute)

; Operators are listed by the node they appear in: a bare "/" or "!" token
; also occurs inside doc comments and macro invocations.
(binary_expression operator: _ @operator)
(compound_assignment_expr operator: _ @operator)
(assignment_expression "=" @operator)
(let_declaration "=" @operator)
(unary_expression ["!" "-"] @operator)
(range_expression [".." "..="] @operator)
(try_expression "?" @operator)
["=>" "->"] @operator
