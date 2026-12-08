(mod_item name: (identifier) @name) @item.module
(struct_item name: (type_identifier) @name) @item.struct
(union_item name: (type_identifier) @name) @item.struct
(enum_item name: (type_identifier) @name) @item.enum
(enum_variant name: (identifier) @name) @item.enum-member
(trait_item name: (type_identifier) @name) @item.interface
(type_item name: (type_identifier) @name) @item.struct
(impl_item trait: (_) @name body: (declaration_list) @body) @item.class
(impl_item type: (_) @name body: (declaration_list) @body) @item.class
(impl_item body: (declaration_list (function_item name: (identifier) @name) @item.method))
(trait_item body: (declaration_list (function_item name: (identifier) @name) @item.method))
(trait_item body: (declaration_list (function_signature_item name: (identifier) @name) @item.method))
(function_item name: (identifier) @name) @item.function
(const_item name: (identifier) @name) @item.constant
(static_item name: (identifier) @name) @item.constant
(macro_definition name: (identifier) @name) @item.function
(field_declaration name: (field_identifier) @name) @item.field
