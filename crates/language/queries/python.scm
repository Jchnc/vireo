; Additions to the Python grammar's bundled highlights, listed after it so they win.

(class_definition
  name: (identifier) @type)

(class_definition
  superclasses: (argument_list
    (identifier) @type))

(decorator "@" @attribute)
(decorator (identifier) @attribute)
(decorator (attribute) @attribute)
