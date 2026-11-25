; Highlights for `.http` and `.rest` files, written against the vendored
; tree-sitter-http grammar: requests, their headers, `@name = value`
; variables and `{{name}}` references.

(comment) @comment

(request_separator) @comment
(request_separator (value) @type)

(method) @keyword
(http_version) @constant
(target_url) @string

(header_entity) @property
(header (value) @string)

(variable_declaration "@" @punctuation)
(variable_declaration (identifier) @variable)
(variable_declaration "=" @operator)
(variable_declaration (value) @string)

; `# @name login` names a request.
(comment "@" @attribute (identifier) @attribute)

(variable "{{" @punctuation)
(variable "}}" @punctuation)
(variable (identifier) @variable)

(external_body "<" @operator)
(external_body (path) @string)
(res_redirect) @operator
(pre_request_script) @comment
(res_handler_script) @comment
