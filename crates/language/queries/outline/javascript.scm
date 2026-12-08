(class_declaration name: (identifier) @name) @item.class
(class_body (method_definition name: (_) @name) @item.method)
(class_body (field_definition property: (_) @name) @item.field)
(function_declaration name: (identifier) @name) @item.function
(generator_function_declaration name: (identifier) @name) @item.function
(program (lexical_declaration (variable_declarator name: (identifier) @name value: [(arrow_function) (function_expression)])) @item.function)
(program (export_statement (lexical_declaration (variable_declarator name: (identifier) @name value: [(arrow_function) (function_expression)])) @item.function))
(program (lexical_declaration (variable_declarator name: (identifier) @name)) @item.constant)
(program (export_statement (lexical_declaration (variable_declarator name: (identifier) @name)) @item.constant))
(program (variable_declaration (variable_declarator name: (identifier) @name)) @item.variable)
