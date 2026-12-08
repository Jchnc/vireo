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

; Constraints and referential actions are keywords as well, not types.
[
  (keyword_restrict)
  (keyword_unbounded)
  (keyword_unique)
  (keyword_cascade)
  (keyword_delayed)
  (keyword_ignore)
  (keyword_nothing)
  (keyword_check)
  (keyword_option)
  (keyword_local)
  (keyword_cascaded)
  (keyword_wait)
  (keyword_nowait)
  (keyword_maxvalue)
  (keyword_minvalue)
] @keyword

; An index is named after what it covers, and a reference names the column it points to.
(create_index column: (identifier) @type)
(index_fields (field column: (identifier) @property))
(column_definition (identifier) @property)
(function_language (identifier) @constant)
