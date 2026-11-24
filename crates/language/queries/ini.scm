; Additions to the bundled INI query, which leaves values plain. A value
; node starts at the white space after the `=`, so the patterns allow it.

(setting_value) @string

((setting_value) @number
  (#match? @number "^[[:space:]]*-?[0-9]+([.][0-9]+)?[[:space:]]*$"))

((setting_value) @boolean
  (#match? @boolean "^[[:space:]]*(true|false|yes|no|on|off)[[:space:]]*$"))
