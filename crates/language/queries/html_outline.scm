; The parts of a page that give it its shape: the document, its landmarks, its scripts and
; styles, and its headings.

((element
  (start_tag
    (tag_name) @name)) @item.module
  (#match? @name "^(html|head|body|header|nav|main|section|article|aside|footer|form|table|dialog)$"))

(script_element
  (start_tag
    (tag_name) @name)) @item.module

(style_element
  (start_tag
    (tag_name) @name)) @item.module

((element
  (start_tag
    (tag_name) @_heading)
  (text) @name) @item.string
  (#match? @_heading "^h[1-6]$"))
