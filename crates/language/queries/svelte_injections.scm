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
((svelte_raw_text) @injection.content
  (#set! injection.language "typescript")
  (#set! injection.combined))
