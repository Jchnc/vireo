; The outline lists the nodes that have a block. The name of an item is its
; text up to the block: `output "eDP-1" scale=1.5 {` is listed as
; `output "eDP-1" scale=1.5`.
(node
  name: (identifier) @name
  children: (node_children) @body) @item.module
