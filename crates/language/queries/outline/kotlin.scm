(class_declaration name: (identifier) @name) @item.class
(object_declaration name: (identifier) @name) @item.class
(companion_object) @item.class
(enum_entry (identifier) @name) @item.enum-member
(type_alias type: (identifier) @name) @item.struct
(class_body (function_declaration name: (identifier) @name) @item.method)
(function_declaration name: (identifier) @name) @item.function
(class_body (property_declaration (variable_declaration (identifier) @name)) @item.property)
(source_file (property_declaration (variable_declaration (identifier) @name)) @item.variable)
