; The rules, mixins, functions and variables of a Sass file in the indented syntax.

(rule_set
  (selectors) @name
  (block) @body) @item.class

(media_statement
  "@media" @name
  (block) @body) @item.namespace

(mixin_statement
  (name) @name) @item.method

(function_statement
  (name) @name) @item.function

((declaration
  (variable_name) @name) @item.variable)

((declaration
  (property_name) @name) @item.variable
  (#match? @name "^--"))
