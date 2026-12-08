(namespace_definition name: (namespace_name) @name) @item.namespace
(class_declaration name: (name) @name) @item.class
(interface_declaration name: (name) @name) @item.interface
(trait_declaration name: (name) @name) @item.interface
(enum_declaration name: (name) @name) @item.enum
(enum_case name: (name) @name) @item.enum-member
(function_definition name: (name) @name) @item.function
(method_declaration name: (name) @name) @item.method
(const_element (name) @name) @item.constant
(property_element name: (variable_name) @name) @item.property
