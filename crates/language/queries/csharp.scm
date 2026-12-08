; Additions to the C# grammar's bundled highlights, listed after it so they win.

; The name a call goes by: `Run()`, `Run<T>()` and `value.Run<T>()`.
(invocation_expression function: (identifier) @function)
(invocation_expression function: (generic_name (identifier) @function))
(invocation_expression
  function: (member_access_expression name: (generic_name (identifier) @function)))
(invocation_expression
  function: (member_access_expression name: (identifier) @function))

; What a member access reads or writes, and what a capital letter makes a type or a namespace
; in `Math.PI` and `Console.WriteLine`.
(member_access_expression name: (identifier) @property)
(invocation_expression
  function: (member_access_expression name: (identifier) @function))
(member_access_expression
  expression: (identifier) @type
  (#match? @type "^[A-Z]"))

; Declarations of members.
(property_declaration name: (identifier) @property)
(field_declaration
  (variable_declaration
    (variable_declarator name: (identifier) @property)))
(event_field_declaration
  (variable_declaration
    (variable_declarator name: (identifier) @property)))
(delegate_declaration name: (identifier) @type)
(struct_declaration name: (identifier) @type)
(record_declaration name: (identifier) @type)

; Namespaces, wherever they are named: the parts of a qualified name before its last one, and
; all of them where the name is that of a namespace.
(using_directive (identifier) @module)
(file_scoped_namespace_declaration name: (identifier) @module)
(qualified_name qualifier: (identifier) @module)
(qualified_name qualifier: (qualified_name name: (identifier) @module))
(qualified_name qualifier: (qualified_name qualifier: (identifier) @module))
(qualified_name
  qualifier: (qualified_name qualifier: (qualified_name name: (identifier) @module)))
(qualified_name
  qualifier: (qualified_name qualifier: (qualified_name qualifier: (identifier) @module)))
(using_directive (qualified_name name: (identifier) @module))
(namespace_declaration name: (qualified_name name: (identifier) @module))
(file_scoped_namespace_declaration name: (qualified_name name: (identifier) @module))

; Attributes, with the target of the list: `[assembly: Foo]`.
(attribute_target_specifier) @attribute

; Preprocessor lines.
[
  "#region"
  "#endregion"
  "#if"
  "#elif"
  "#else"
  "#endif"
  "#define"
  "#undef"
  "#pragma"
  "#nullable"
  "#line"
  "#error"
  "#warning"
] @keyword

; The type parameters of a declaration and the constraints that name them.
(type_parameter (identifier) @type)
(type_parameter_constraints_clause (identifier) @type)

; The members of an enum are constants, and the parameter of `x => x` is a variable.
(enum_member_declaration name: (identifier) @constant)
(implicit_parameter) @variable

; The words of a pattern: `is not null`, `is A or B`.
(negated_pattern "not" @keyword)
(or_pattern "or" @keyword)
(and_pattern "and" @keyword)
