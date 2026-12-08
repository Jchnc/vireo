; The rules, mixins, functions and variables of an SCSS file.

(rule_set
  (selectors) @name
  (block) @body) @item.class

(media_statement
  "@media" @name
  (block) @body) @item.namespace

(supports_statement
  "@supports" @name
  (block) @body) @item.namespace

(keyframes_statement
  (keyframes_name) @name) @item.function

(at_rule
  (at_keyword) @name
  (block) @body) @item.namespace

(mixin_statement
  (identifier) @name) @item.method

(function_statement
  (identifier) @name) @item.function

((declaration
  (property_name) @name) @item.variable
  (#match? @name "^(--|[$])"))
