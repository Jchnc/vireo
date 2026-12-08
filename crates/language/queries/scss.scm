; SCSS: variables, maps, mixins, functions and control flow, after the shared colors.

(js_comment) @comment

(variable) @variable
(placeholder) @type
(flag) @keyword
(map_pair (plain_value) @property)
(namespace_name) @type
(as_clause (namespace_name) @type)

[
  "@at-root"
  "@debug"
  "@error"
  "@extend"
  "@forward"
  "@include"
  "@mixin"
  "@use"
  "@warn"
  "@function"
  "@return"
  "@if"
  "@else"
  "@each"
  "@for"
  "@while"
  "@container"
  "@scope"
] @keyword

[
  "as"
  "with"
  "show"
  "hide"
  "using"
  "if"
  "from"
  "through"
  "to"
  "in"
] @keyword

(mixin_statement (identifier) @function)
(function_statement (identifier) @function)
(include_statement (identifier) @function)
(parameter (variable) @variable)
(argument (variable) @variable)
(arguments (variable) @variable)

; `#{...}` splices a value into a name or a selector.
(interpolation ["#{" "}"] @punctuation.special)
