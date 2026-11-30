# Word Count

Adds **Word Count: Count Words** to the command palette. It counts the words in
the selection, or in the whole file when nothing is selected, and shows the
result as a notification.

The script, `init.luau`, is a complete example of a command: it registers the
command declared in `extension.toml` and reads the editor state from `ctx`.
