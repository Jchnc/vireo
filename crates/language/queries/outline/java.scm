(class_declaration name: (identifier) @name) @item.class
(interface_declaration name: (identifier) @name) @item.interface
(enum_declaration name: (identifier) @name) @item.enum
(record_declaration name: (identifier) @name) @item.struct
(annotation_type_declaration name: (identifier) @name) @item.interface
(enum_constant name: (identifier) @name) @item.enum-member
(method_declaration name: (identifier) @name) @item.method
(constructor_declaration name: (identifier) @name) @item.constructor
(field_declaration declarator: (variable_declarator name: (identifier) @name)) @item.field
