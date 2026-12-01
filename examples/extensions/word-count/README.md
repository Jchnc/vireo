# Word Count

Adds **Word Count: Count Words** to the command palette. It counts the words in the selection, or in the whole file when nothing is selected, and shows the result as a notification.

`init.luau` is the smallest complete extension that does something: it registers the command that `extension.toml` declares and reads the selection and the text from `ctx`. It starts the first time the command runs and costs nothing before.
