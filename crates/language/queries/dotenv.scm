; Highlights for .env files, written against the tree-sitter-properties
; grammar, whose `KEY=value` lines and `#` comments are the dotenv syntax.
; Placed after the bundled query, so the key pattern below wins.

(key) @constant

; An `export` prefix reads as a keyword, not as a key with a value.
((key) @keyword
  (#eq? @keyword "export"))
