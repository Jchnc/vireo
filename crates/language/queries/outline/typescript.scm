(class_declaration name: (type_identifier) @name) @item.class
(abstract_class_declaration name: (type_identifier) @name) @item.class
(interface_declaration name: (type_identifier) @name) @item.interface
(enum_declaration name: (identifier) @name) @item.enum
(enum_body (property_identifier) @name @item.enum-member)
(type_alias_declaration name: (type_identifier) @name) @item.struct
(internal_module name: (_) @name) @item.namespace
(class_body (method_definition name: (_) @name) @item.method)
(class_body (public_field_definition name: (_) @name) @item.field)
(interface_body (method_signature name: (_) @name) @item.method)
(interface_body (property_signature name: (_) @name) @item.property)
(function_declaration name: (identifier) @name) @item.function
(generator_function_declaration name: (identifier) @name) @item.function
(program (lexical_declaration (variable_declarator name: (identifier) @name value: [(arrow_function) (function_expression)])) @item.function)
(program (export_statement (lexical_declaration (variable_declarator name: (identifier) @name value: [(arrow_function) (function_expression)])) @item.function))
(program (lexical_declaration (variable_declarator name: (identifier) @name)) @item.constant)
(program (export_statement (lexical_declaration (variable_declarator name: (identifier) @name)) @item.constant))
(program (variable_declaration (variable_declarator name: (identifier) @name)) @item.variable)
