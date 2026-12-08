; The rules, mixins and variables of a Less file.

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

(mixin_definition
  "." @name
  (block) @body) @item.method

((declaration
  (property_name) @name) @item.variable
  (#match? @name "^(--|@)"))

(detached_ruleset
  (property_name) @name) @item.variable
