; Additions to the Dart grammar's bundled highlights, listed after it so they win.

; The code of a `$name` or `${expression}` in a string is code, not text.
(template_substitution) @embedded
(template_substitution (identifier_dollar_escaped) @variable)
(template_substitution (identifier) @variable)
(template_substitution
  (member_expression
    object: (identifier) @variable
    property: (identifier) @property))

; A for-in loop and its collection.
(for_statement (identifier) @variable)
