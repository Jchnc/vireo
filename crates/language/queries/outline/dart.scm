(class_declaration name: (identifier) @name) @item.class
(mixin_declaration (identifier) @name) @item.class
(extension_declaration name: (identifier) @name) @item.class
(enum_declaration name: (identifier) @name) @item.enum
(function_declaration signature: (function_signature name: (identifier) @name)) @item.function
(method_declaration
  signature: (method_signature (function_signature name: (identifier) @name))) @item.method
(declaration (constructor_signature name: (identifier) @name)) @item.constructor
