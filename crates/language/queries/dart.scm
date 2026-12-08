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

; A name that starts with a capital letter is a class, in a call as in `Uri.parse(...)`; one
; written in capitals only is a constant.
((identifier) @type
  (#match? @type "^_?[A-Z][A-Za-z0-9_]*[a-z][A-Za-z0-9_]*$"))
(annotation name: (identifier) @attribute)
