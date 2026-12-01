; Lines inside a block are indented one level deeper than the line that opens it.
(node_children) @indent

; A closing brace goes back to the level of the line that opened its block.
"}" @outdent
