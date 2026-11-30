# Margin Notes

Marks the lines that start a note (`TODO`, `FIXME`, `HACK`) in the margin of the
editor, counts the notes of the file in the status bar and jumps between them.

- **Margin Notes: Go to Next Note** (Alt+N) selects the next note.
- **Margin Notes: List Notes in File** (Alt+Shift+N, the editor menu, or a click
  on the status bar item) lists them in a picker.

The words that start a note, how a line is marked (icon, tint or underline) and
how many notes are marked per file are settings of the extension.

It is a small tour of the extension API: key bindings, a menu item, a status
bar item, settings and decorations, all in `init.luau`.
