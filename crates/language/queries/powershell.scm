; Additions to the PowerShell grammar's bundled highlights, listed after it so they win.

; `$true`, `$false` and `$null` are values, and the variables that PowerShell fills in are its own.
((variable) @constant
  (#match? @constant "^\\$(true|false|null)$"))
((variable) @keyword
  (#match? @keyword "^\\$(_|this|args|input|PSItem|PSScriptRoot|PSCommandPath|MyInvocation|Error|LASTEXITCODE|PSBoundParameters|Matches|Host|Profile|PID|PWD|HOME)$"))

; The switches and named arguments of a command: `-Path`, `-Recurse`.
(command_parameter) @attribute

; Attributes between brackets: `[CmdletBinding()]`, `[Parameter(Mandatory)]`.
(attribute_name (type_spec (type_name (type_identifier) @attribute)))

; Names of the things that are declared.
(function_statement (function_name) @function)
(class_statement (simple_name) @type)
(enum_statement (simple_name) @type)
(enum_member (simple_name) @constant)
(class_method_definition (simple_name) @function)

; Members and static members.
(member_access (member_name) @property)
(invokation_expression (member_name) @function)

(comment) @comment

; The keys of a hash table and the named arguments of an attribute.
(hash_entry (key_expression (simple_name) @property))
(attribute_argument (simple_name) @property)

; Assignments, the pipeline and the sign of an increment.
(assignement_operator) @operator
[
  "|"
  "++"
  "--"
] @operator

; The grammar reads a range such as `1..$count` as the name of a command, which is not one.
((command_name) @none
  (#match? @none "^[0-9$][^ ]*\.\."))
