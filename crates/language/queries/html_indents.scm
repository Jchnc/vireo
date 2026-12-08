; The lines inside an element that is closed are indented a level deeper than its tags, and
; its closing tag goes back to the level of the opening one. An element that has no closing
; tag, such as `<br>` or `<input>`, holds nothing.

(element
  (start_tag)
  (end_tag)) @indent

(script_element
  (start_tag)
  (end_tag)) @indent

(style_element
  (start_tag)
  (end_tag)) @indent

(end_tag) @outdent
