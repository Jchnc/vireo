; The rules of a stylesheet and the at-rules that group them: what the breadcrumbs and the
; symbol pickers list.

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
