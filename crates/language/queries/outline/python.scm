(class_definition name: (identifier) @name) @item.class
(class_definition body: (block (function_definition name: (identifier) @name) @item.method))
(class_definition body: (block (decorated_definition (function_definition name: (identifier) @name) @item.method)))
(function_definition name: (identifier) @name) @item.function
(module (expression_statement (assignment left: (identifier) @name)) @item.variable)
