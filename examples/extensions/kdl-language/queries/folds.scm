; What folds: a node with a block, a multi-line string and a block comment.
(node_children) @fold
(multi_line_string) @fold
(multi_line_comment) @fold.comment

; Several `//` lines in a row fold as one comment.
(single_line_comment) @fold.comment
