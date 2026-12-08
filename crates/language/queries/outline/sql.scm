(create_table (object_reference name: (identifier) @name)) @item.struct
(create_view (object_reference name: (identifier) @name)) @item.struct
(create_materialized_view (object_reference name: (identifier) @name)) @item.struct
(create_function (object_reference name: (identifier) @name)) @item.function
(create_procedure (object_reference name: (identifier) @name)) @item.function
(create_trigger (object_reference name: (identifier) @name)) @item.event
(create_type (object_reference name: (identifier) @name)) @item.enum
(create_index (identifier) @name) @item.key
(create_schema (identifier) @name) @item.namespace
(create_sequence (object_reference name: (identifier) @name)) @item.variable
