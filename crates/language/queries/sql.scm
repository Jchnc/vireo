; Additions to the SQL grammar's bundled highlights, listed after it so they win.

; The grammar files a few words under attributes and types that read as what they are.
[
  (keyword_desc)
  (keyword_asc)
  (keyword_default)
] @keyword

[
  (keyword_null)
  (keyword_true)
  (keyword_false)
] @constant

(column_definition name: (identifier) @property)
(column (identifier) @property)
(assignment left: (field name: (identifier) @property))
