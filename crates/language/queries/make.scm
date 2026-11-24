; Additions to the bundled Make query, which only colors the targets it
; knows by name: every target reads as one, and the special `.PHONY` kind
; keeps the color of a builtin.

((targets (word) @function)
  (#not-match? @function "^[.]"))
