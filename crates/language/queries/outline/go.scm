(type_spec name: (type_identifier) @name type: (struct_type)) @item.struct
(type_spec name: (type_identifier) @name type: (interface_type)) @item.interface
(type_spec name: (type_identifier) @name) @item.class
(function_declaration name: (identifier) @name) @item.function
(method_declaration name: (field_identifier) @name) @item.method
(field_declaration name: (field_identifier) @name) @item.field
(source_file (const_declaration (const_spec name: (identifier) @name) @item.constant))
(source_file (var_declaration (var_spec name: (identifier) @name) @item.variable))
