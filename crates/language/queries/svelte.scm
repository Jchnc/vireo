; Blocks and tags of the template, after the grammar's own queries: `{:else if}` is a single
; token that the grammar's query does not list, `{@const}` is a keyword of the template like
; `{@html}` and `{@render}`, not a type, and a snippet has a name to be seen in its definition.

"else if" @keyword.conditional

(expression_tag "const" @keyword)

(snippet_name) @function

; The head of `{#await promise then value}` is one piece of text to the grammar, and `then` or
; `catch` in it a word between two expressions; the injections leave the word out, and it is
; colored here.
((await_start
  (svelte_raw_text) @keyword.coroutine)
  (#set! highlight.match "^.*?[[:space:]](then|catch)(?:[[:space:]]|$)"))
