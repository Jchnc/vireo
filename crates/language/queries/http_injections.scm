; A body is the language its type says.

((json_body) @injection.content
  (#set! injection.language "json"))

((xml_body) @injection.content
  (#set! injection.language "html"))

; The grammar reads a body that fits one line as plain text.
((raw_body) @injection.content
  (#match? @injection.content "^[[:space:]]*([{]|\\x5b)")
  (#set! injection.language "json"))
