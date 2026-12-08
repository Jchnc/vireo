; Lines inside a construct are indented one level deeper than the line that opens it.
[
  (module)
  (class)
  (singleton_class)
  (method)
  (singleton_method)
  (do_block)
  (block)
  (begin)
  (if)
  (unless)
  (while)
  (until)
  (for)
  (case)
  (case_match)
  (when)
  (in_clause)
  (else)
  (elsif)
  (rescue)
  (ensure)
  (argument_list)
  (array)
  (hash)
  (parenthesized_statements)
] @indent

; The word that ends a construct goes back to the level of the line that opened it.
"end" @outdent
[
  ")"
  "]"
  "}"
] @outdent
