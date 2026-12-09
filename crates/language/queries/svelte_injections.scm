; The script of a component is TypeScript, which reads JavaScript as well. A style is CSS, or
; what `lang` says.

((script_element
  (raw_text) @injection.content)
  (#set! injection.language "typescript")
  (#set! injection.combined))

((style_element
  (start_tag) @_tag
  (raw_text) @injection.content)
  (#not-match? @_tag "lang\s*=")
  (#set! injection.language "css")
  (#set! injection.combined))

(style_element
  (start_tag
    (attribute
      (attribute_name) @_attribute
      (quoted_attribute_value (attribute_value) @injection.language)))
  (raw_text) @injection.content
  (#eq? @_attribute "lang"))

; The expressions of the template.
([
  (attribute_name (svelte_raw_text) @injection.content)
  (catch_start (svelte_raw_text) @injection.content)
  (const_tag (svelte_raw_text) @injection.content)
  (debug_tag (svelte_raw_text) @injection.content)
  (each_start identifier: (svelte_raw_text) @injection.content)
  (else_if_start condition: (svelte_raw_text) @injection.content)
  (expression (svelte_raw_text) @injection.content)
  (html_tag (svelte_raw_text) @injection.content)
  (if_start condition: (svelte_raw_text) @injection.content)
  (key_start (svelte_raw_text) @injection.content)
  (render_tag (svelte_raw_text) @injection.content)
  (snippet_start (svelte_raw_text) @injection.content)
  (then_start (svelte_raw_text) @injection.content)
]
  (#set! injection.language "typescript")
  (#set! injection.combined))

; The head of an await block is the promise, and after `then` or `catch` what it is bound to.
((await_start
  (svelte_raw_text) @injection.content)
  (#set! injection.language "typescript")
  (#set! injection.match "^(.*?)(?:[[:space:]]+(?:then|catch)(?:[[:space:]].*)?)?$")
  (#set! injection.combined))

((await_start
  (svelte_raw_text) @injection.content)
  (#set! injection.language "typescript")
  (#set! injection.match "^.*?[[:space:]](?:then|catch)[[:space:]]+(.*?)[[:space:]]*$")
  (#set! injection.combined))

; What an each block binds, `item, i (item.id)`, is the item, the index and the key, which
; are not one expression: the key would call the index.
((each_start
  parameter: (svelte_raw_text) @injection.content)
  (#set! injection.language "typescript")
  (#set! injection.match "^(.*?)(?:[[:space:]]*,[[:space:]]*[[:word:]]+)?(?:[[:space:]]*[(].*[)])?[[:space:]]*$")
  (#set! injection.combined))

((each_start
  parameter: (svelte_raw_text) @injection.content)
  (#set! injection.language "typescript")
  (#set! injection.match "^.*?,[[:space:]]*([[:word:]]+)[[:space:]]*(?:[(].*[)])?[[:space:]]*$")
  (#set! injection.combined))

((each_start
  parameter: (svelte_raw_text) @injection.content)
  (#set! injection.language "typescript")
  (#set! injection.match "^.*?([(].*[)])[[:space:]]*$")
  (#set! injection.combined))
