//! The files of the `language` template.

pub(crate) const MANIFEST: &str = r##"id = "{id}"
name = "{title}"
version = "0.1.0"
api = "1"
description = "{title} files."

[[languages]]
name = "{title}"
extensions = ["{folder}"]
line_comment = "# "

# Colors, folds and an outline come from a grammar built to WebAssembly and the queries
# written against it, see README.md. Once grammar/{folder}.wasm exists, take out the `#`:
#
# [languages.grammar]
# wasm = "grammar/{folder}.wasm"
#
# [languages.queries]
# highlights = "queries/highlights.scm"
# folds = "queries/folds.scm"
# outline = "queries/outline.scm"
"##;

pub(crate) const HIGHLIGHTS: &str = r#"; Colors: each pattern names a node of the grammar and what it is.
; `tree-sitter parse <file>` prints the nodes of a file.
;
; (comment) @comment
; (string) @string
; (number) @number
; (identifier) @variable
; "if" @keyword
;
; The classes the themes color are keyword, string, comment, function, type,
; constant, number, variable, property, operator, punctuation, attribute and tag.
"#;

pub(crate) const FOLDS: &str = r"; What folds: nodes that span lines.
;
; (block) @fold
; (comment) @fold.comment
";

pub(crate) const OUTLINE: &str = r"; The items breadcrumbs and the symbol picker list. @item is the whole item,
; @name its name; @item.function, @item.class and others give it an icon.
;
; (function_definition name: (identifier) @name) @item.function
";

pub(crate) const README: &str = r#"# {title}

{title} files for Vireo: their file type, comments and brackets, and, once
there is a grammar, colors, folds and an outline.

## Adding a grammar

A language gets its colors, folds and outline from a tree-sitter grammar built
to WebAssembly, so nothing is compiled on the machine of whoever installs the
extension.

1. Get the grammar: the repository of a `tree-sitter-<language>` project.
2. Build it, in its folder, with the tree-sitter CLI (it fetches the toolchain
   it needs the first time):

   ```sh
   tree-sitter build --wasm -o {folder}.wasm
   ```

   Or, once step 3 is done, from this folder: `vireo ext build-grammar
   <the grammar's folder>` builds it into the file named there and checks the
   extension.

3. Put the file in `grammar/` and take the `#` off the `[languages.grammar]`
   lines of `extension.toml`.
4. Write queries in `queries/`. `tree-sitter parse <file>` prints the nodes of
   a file; each query file says what its captures do.
5. Take the `#` off the `[languages.queries]` lines you have a file for.

## Developing

Open the command palette and run "Extensions: Develop Extension from Folder...",
then choose this folder. Saving a query reloads it and colors the open files
again; a mistake in one is marked at its file and line in the Problems panel.

From a terminal:

```sh
vireo ext check    # loads the grammar, compiles each query and names the mistakes
vireo ext pack     # builds {id}-0.1.0.vireoext
```
"#;
