; Less: variables, mixins and their guards, after the shared colors.

(js_comment) @comment

(variable) @variable
(value_value) @variable
(escaped_string "~" @operator)
(escaped_string (string_value) @string)
(merge_identifier) @operator
(when_condition "when" @keyword)
(plugin_statement "@plugin" @keyword)
":extend" @keyword
"@@" @variable
(interpolation "@{" @punctuation.special)
(interpolation "}" @punctuation.special)
(interpolation (plain_value) @variable)
(detached_ruleset (property_name) @variable)

; A mixin is named like a class and is called like a function.
(mixin_definition "." @function)
(mixin_definition (class_name) @function)
(function_name (class_name) @function)
(function_name (id_name) @function)
(function_name "." @function)
(function_name "#" @function)
(parameter (variable) @variable)
