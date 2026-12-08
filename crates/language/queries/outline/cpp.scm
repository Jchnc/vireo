(namespace_definition name: (_) @name) @item.namespace
(class_specifier name: (_) @name body: (_)) @item.class
(struct_specifier name: (_) @name body: (_)) @item.struct
(union_specifier name: (_) @name body: (_)) @item.struct
(enum_specifier name: (_) @name body: (_)) @item.enum
(enumerator name: (identifier) @name) @item.enum-member
(field_declaration declarator: (field_identifier) @name) @item.field
(field_declaration_list (function_definition declarator: (function_declarator declarator: (_) @name)) @item.method)
(function_definition declarator: (function_declarator declarator: (qualified_identifier) @name)) @item.method
(function_definition declarator: (function_declarator declarator: (identifier) @name)) @item.function
(function_definition declarator: (pointer_declarator declarator: (function_declarator declarator: (identifier) @name))) @item.function
(function_definition declarator: (reference_declarator (function_declarator declarator: (identifier) @name))) @item.function
(type_definition declarator: (type_identifier) @name) @item.struct
(alias_declaration name: (type_identifier) @name) @item.struct
(preproc_def name: (identifier) @name) @item.constant
(preproc_function_def name: (identifier) @name) @item.function
