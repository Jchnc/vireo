; The Ruby grammar's own highlights are written for a highlighter that tells local variables
; from method calls; this one cannot, so a name is a call only where it is plainly one.

(identifier) @variable

[
  "alias"
  "and"
  "begin"
  "break"
  "case"
  "class"
  "def"
  "do"
  "else"
  "elsif"
  "end"
  "ensure"
  "for"
  "if"
  "in"
  "module"
  "next"
  "not"
  "or"
  "redo"
  "rescue"
  "retry"
  "return"
  "then"
  "undef"
  "unless"
  "until"
  "when"
  "while"
  "yield"
  "defined?"
  "BEGIN"
  "END"
] @keyword

; Words that set the visibility of what follows them in a class body.
((identifier) @keyword
  (#match? @keyword "^(private|protected|public|private_class_method|public_class_method|module_function)$"))

(constant) @type

((constant) @constant
  (#match? @constant "^[A-Z][A-Z0-9_]+$"))

; Calls.
(call method: [(identifier) (constant)] @function)
(call receiver: (constant) @type)
(method name: [(identifier) (constant) (setter)] @function)
(singleton_method name: [(identifier) (constant)] @function)
(alias (identifier) @function)
(setter (identifier) @function)

; Names of the things that are declared.
(class name: (constant) @type)
(class name: (scope_resolution name: (constant) @type))
(module name: (constant) @type)
(module name: (scope_resolution name: (constant) @type))
(superclass (constant) @type)
(superclass (scope_resolution name: (constant) @type))
(scope_resolution scope: (constant) @type)
(scope_resolution name: (constant) @type)

; Variables of the object, of the class and of the program.
[
  (instance_variable)
  (class_variable)
] @property
(global_variable) @variable

[
  (self)
  (super)
] @keyword

(block_parameter (identifier) @variable)
(block_parameters (identifier) @variable)
(destructured_parameter (identifier) @variable)
(hash_splat_parameter (identifier) @variable)
(lambda_parameters (identifier) @variable)
(method_parameters (identifier) @variable)
(splat_parameter (identifier) @variable)
(keyword_parameter name: (identifier) @variable)
(optional_parameter name: (identifier) @variable)

; Literals.
[
  (string)
  (bare_string)
  (subshell)
  (heredoc_body)
  (heredoc_beginning)
] @string

[
  (simple_symbol)
  (delimited_symbol)
  (bare_symbol)
] @constant
(hash_key_symbol) @property

(regex) @regex
(escape_sequence) @string_escape

[
  (integer)
  (float)
  (complex)
  (rational)
] @number

[
  (nil)
  (true)
  (false)
  (file)
  (line)
  (encoding)
] @constant

; Code inside a string stays code.
(interpolation) @embedded
(interpolation
  "#{" @punctuation.special
  "}" @punctuation.special)

(comment) @comment

[
  "="
  "=>"
  "->"
  "+"
  "-"
  "*"
  "/"
  "%"
  "**"
  "=="
  "!="
  "<"
  ">"
  "<="
  ">="
  "<=>"
  "&&"
  "||"
  "!"
  "&"
  "|"
  "^"
  "~"
  ".."
  "..."
  "+="
  "-="
  "*="
  "/="
  "||="
  "&&="
  "<<"
  ">>"
  "=~"
  "!~"
  "?"
  "&."
] @operator

(regex "/" @regex)

[
  ","
  ";"
  "."
  "::"
  ":"
] @punctuation.delimiter

[
  "("
  ")"
  "["
  "]"
  "{"
  "}"
  "%w("
  "%i("
] @punctuation.bracket
