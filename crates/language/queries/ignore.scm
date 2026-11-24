; Highlights for the ignore files of Git and of tools that copy its syntax
; (`.gitignore`, `.dockerignore`, `.prettierignore`), written against the
; tree-sitter-properties grammar. A pattern is a line without `=`, so it
; parses as a lone key; a `!` starts a comment there but a negated pattern
; here, and only `#` is a comment.

((comment) @comment
  (#match? @comment "^#"))

((comment) @keyword
  (#match? @keyword "^!"))

(key) @string

(value) @string

; The `[ab]` of a pattern.
(key (index) @punctuation.bracket)
