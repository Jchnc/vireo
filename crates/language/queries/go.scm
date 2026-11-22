; The bundled Go query lists its generic identifier rule last, so its specific
; rules only win when the generic one is ignored. Restate them after it.

(call_expression
  function: (identifier) @function)

(call_expression
  function: (selector_expression
    field: (field_identifier) @function))

(function_declaration
  name: (identifier) @function)

(method_declaration
  name: (field_identifier) @function)
