(class_declaration name: (_) @name) @item.class
(protocol_declaration name: (type_identifier) @name) @item.interface
(function_declaration name: (simple_identifier) @name) @item.function
(protocol_function_declaration name: (simple_identifier) @name) @item.method
(init_declaration "init" @name) @item.constructor
(typealias_declaration name: (type_identifier) @name) @item.type-parameter
