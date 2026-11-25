; Overrides of the bundled XML query: attribute names read as attributes, as
; they do in HTML, the quotes of a value belong to the string, and a CDATA
; section keeps the colour of a string instead of the markup heading its
; delimiters would get.

(Attribute (Name) @attribute)

(AttValue ["\"" "'"] @string)

(CDSect (CData) @string)
(CDSect (CDStart) @punctuation.delimiter)
