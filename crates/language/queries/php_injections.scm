; The text around `<?php ... ?>` is HTML.
((text) @injection.content
  (#set! injection.language "html"))

; A heredoc or nowdoc is written in the language its closing word names: `SQL`, `HTML`.
(heredoc
  (heredoc_body (string_content) @injection.content)
  (heredoc_end) @injection.language)

(nowdoc
  (nowdoc_body (nowdoc_string) @injection.content)
  (heredoc_end) @injection.language)
