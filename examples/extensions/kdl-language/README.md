# KDL Language

[KDL](https://kdl.dev) documents in Vireo: colors, folds, an outline of the
sections, and indentation after a block opens. Vireo does not ship KDL; this
extension adds it the way any extension adds a language, with a grammar built to
WebAssembly, and no code to run.

Open `samples/server.kdl` to see what it does.

- **Colors.** Node names (as keywords when the node opens a block),
  properties, `(type)` annotations, strings with their escapes, numbers,
  `#true` and `#null`, and comments, including a `/-` that comments out a node,
  an argument or a block.
- **Folds.** Blocks, multi-line strings, block comments, and runs of `//` lines.
- **Outline.** The nodes that have a block, nested as they are in the file, in
  the breadcrumbs above the editor and under `@` in Go To. A node is named by
  its text up to the block: `route "/health" method="GET"`.
- **Typing.** `{` and `(` close as you type, and Enter after a block opens
  indents the new line one level. A word takes in the dashes of a name, so
  double-clicking `requests-per-minute` selects all of it.

## How it is made

```
extension.toml            [[languages]]: the name, the file type, the comment
                          markers, the brackets, the grammar and the queries
grammar/kdl.wasm          the grammar, 72 KB
grammar/LICENSE           the grammar's licence
queries/highlights.scm    what each kind of node is colored as
queries/folds.scm         what folds
queries/indents.scm       how deep the lines inside a block are
queries/outline.scm       what the outline lists, and how it names it
snippets/kdl.toml         snippets, see below
samples/server.kdl        a file to try it on
```

The queries are written for Vireo and are free to copy. The grammar is
[tree-sitter-kdl](https://github.com/amaanq/tree-sitter-kdl) 2.0.0 by Amaan
Qureshi and Andrew Hlynskyi, MIT licensed, built with `tree-sitter` 0.27:

```sh
cd tree-sitter-kdl
tree-sitter build --wasm -o kdl.wasm
```

The module is read and compiled the first time a `.kdl` file is parsed, off the
thread that draws, and once however many files are open; until then the
extension costs nothing.

## Developing it

Load the folder with "Extensions: Develop Extension from Folder...", open a
`.kdl` file and edit `queries/highlights.scm`: saving it colors the open file
again. A query that does not compile is marked at its file and line in the
Problems panel, and `vireo ext check` prints the same.

## Snippets

`snippets/kdl.toml` holds snippets for KDL (`node`, `arg`, `prop`, `typed`,
`slash`, `version`), offered in completion in KDL files. The manifest names the
file in a `[[snippets]]` entry:

```toml
[[snippets]]
language = "KDL"
path = "snippets/kdl.toml"
```
