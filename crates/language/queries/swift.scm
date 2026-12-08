; Additions to the Swift grammar's bundled highlights, listed after it so they win.

(import_declaration (identifier) @module)
(init_declaration "init" @keyword)
(deinit_declaration "deinit" @keyword)

; The `_` of a pattern is no text, and the cases of an enum are its constants.
(wildcard_pattern) @variable
(enum_entry (simple_identifier) @constant)
