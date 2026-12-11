# Extension reference

The reference for **extension API 1**: every manifest key and every function of the `vireo` table, with an example for each. It is the source of `types/vireo.d.luau`, and tests keep the types, the manifest schema and the examples in step with it. To learn the ideas first, read the [guide](../../docs/extensions/guide.md); to see what to build, the [cookbook](../../docs/extensions/cookbook.md) and [What you can build](../../docs/extensions/what-you-can-build.md); for the whole surface on one page, [Extension API 1](../../docs/extensions/api-1.md).

This is also the documentation of the `vireo-extensions` crate, which is headless: it parses manifests, runs scripts, checks, packs and installs extension folders, and hands the interface a stream of `Request`s. Nothing here depends on the UI.

## Contents

- [Manifest](#manifest): [key bindings](#key-bindings), [menu items](#menu-items), [status bar items](#status-bar-items), [settings](#settings), [views](#sidebar-and-panel-views), [languages](#languages), [tasks](#tasks), [debuggers](#debuggers), [permissions](#permissions)
- [Command line](#command-line)
- [Luau API](#luau-api): [editor](#reading-the-editor), [decorations](#decorations), [window](#window), [workspace](#workspace), [storage](#storage), [callbacks and await](#callbacks-and-await), [network](#network-permission-network), [programs](#programs-permission-process), [timers](#timers), [files](#changing-files-permission-fileswrite), [terminals and tasks](#terminals-and-tasks-permission-process), [git](#git-read-only), [tests](#test-providers), [debugging](#debugging), [calls between extensions](#calls-between-extensions)
- [Language features](#language-features): [selectors](#selectors), [the performance contract](#the-performance-contract) and one section for each provider
- [Views](#views): [elements](#elements), [tables, text and pictures](#tables-text-and-pictures), [layout](#layout), [forms](#forms)
- [Pages](#pages), [web pages](#web-pages), [custom editors](#custom-editors)
- [Limits](#limits), [running extensions](#running-extensions), [embedding the host](#embedding-the-host)

## Conventions

- Positions count from 1: `{ line = 1, col = 1 }`, with `col` in characters. A range is `{ from = pos, to = pos }`.
- A function that has to wait takes a callback last and calls it with `(value, err)`; see [Callbacks and await](#callbacks-and-await).
- A `luau signature` block shows the shape of a call, with `?` for what may be left out. Every other `luau` block is an example that type-checks against `vireo.d.luau` and runs as written; a name it uses without defining (`render`, `files`) stands for code around it.
- A manifest snippet shows one contribution at a time, as part of an extension `acme.word-count` that declares the command `acme.word-count.count`. One that starts with its own `id` is a whole manifest.
- A name in code font with its namespace, such as `vireo.window.show_message`, is a function of the API; inside a section about a namespace the short name stands for it.

## Manifest

```toml
id = "acme.word-count"         # required; lowercase [a-z0-9-] segments separated by '.'
name = "Word Count"            # required display name
version = "1.0.0"              # required; major.minor.patch with an optional -pre suffix
api = "1"                      # the extension API it is written for; "1" when left out
description = "..."            # optional
authors = ["..."]              # optional
categories = ["Tools"]         # optional: how a registry files it, such as "Themes" or "Languages"
keywords = ["count", "text"]   # optional: words a search of a registry finds it by
homepage = "https://..."       # optional
repository = "https://..."     # optional
main = "init.luau"             # optional entry script, inside the extension folder
activation = ["onStartup", "onCommand:acme.word-count.count", "onLanguage:Rust", "onSave"]
permissions = ["network", "files:outside-project", "process", "files:write", "webview"]   # optional, see Permissions
dependencies = ["acme.other"]  # optional: extensions this one calls, started before it

[[themes]]                     # path to a Vireo theme, relative, must exist, .toml
path = "themes/dusk.toml"

[[icon_themes]]                # path to an icon theme for files and folders, relative, must exist, .json
path = "icons/dusk.json"

[[languages]]                  # a language: a new one, or more for one that exists, see Languages
name = "KDL"                   # required; a name that exists extends that language
extensions = ["kdl"]           # without the dot
file_names = []                # exact names such as "Justfile"
line_comment = "// "           # also: aliases, interpreters, first_line, block_comment, brackets, quotes,
                               # indent_after, word_chars, language_server, [languages.grammar], [languages.queries]

[[snippets]]                   # a file of snippets for one language, see Language features
language = "Markdown"
path = "snippets/markdown.toml"  # relative, must exist, .toml

[[language_servers]]              # starts a program, so it needs the `process` permission
language = "Python"
name = "ruff"
command = "ruff"
args = ["server"]

[[commands]]
id = "acme.word-count.count"   # must start with the extension id and a dot
title = "Count Words"          # palette label: "<extension name>: <title>"

[[views]]
id = "acme.word-count.stats"   # must start with the extension id and a dot
title = "Statistics"           # the title of the view, and the tip of its icon on the view rail
location = "sidebar"           # "sidebar" (the default) or "panel"
icon = "chart-bar"             # optional Lucide icon name; a puzzle piece when missing
tools = [                      # optional buttons in the header, up to 8
	{ icon = "refresh-cw", tooltip = "Refresh", command = "acme.word-count.count" },
]

[[pages]]
id = "acme.word-count.report"  # must start with the extension id and a dot
title = "Report"               # the title of the tab
icon = "chart-column"          # optional Lucide icon name
webview = "web/report.html"    # optional: a web page of the extension's own, see Web pages

[[editors]]
id = "acme.word-count.editor"
title = "Word Report"          # what Open With calls it
patterns = ["*.words.json"]    # names of the files it opens, not paths
page = "acme.word-count.report"  # the page that shows the file
default = true                 # opening such a file shows it here instead of in the text editor

[[tasks]]                      # needs the "process" permission
name = "Check docs"            # listed as "<extension name>: Check docs"
command = "mdbook"
args = ["test"]
cwd = "docs"
env = { RUST_LOG = "info" }
group = "test"                 # "build" or "test"; optional
default = false                # the task its group runs without asking
problem_matcher = "auto"       # rustc, cargo, tsc, eslint, gcc, python, generic, auto or none

[[test_providers]]
id = "acme.word-count.suite"   # must start with the extension id and a dot
name = "Word count tests"      # what its tests are grouped under
debug = false                  # true when the provider handles requests to debug

[[debuggers]]                  # a debug adapter; see Debuggers
type = "wordy"                 # what launch.json names it by
label = "Wordy"                # shown to people
languages = ["Markdown"]       # the languages it debugs
program = "adapter/wordy-dap"  # started from the extension folder, or found on the PATH; needs "process"
args = ["--stdio"]
```

`permissions` names what the extension asks to be allowed to do; each is one of `network` (send and receive data over the network), `files:outside-project` (read files outside the open folders), `process` (run programs), `files:write` (change files in the open folders) and `webview` (show web pages of its own in a tab) and `clipboard:read` (read the clipboard). The APIs behind a permission do not exist for an extension that did not ask for it. Installing an extension that asks for any lists them in plain words before anything is installed.

Unknown keys are errors. Errors name the file and, when it can be found, the line. Paths use `/`, are relative and may not leave the extension folder (symlinks included).

**`api`** is the major version of this reference. Vireo refuses an extension that names another one (`the extension needs api 2, but this Vireo supports api 1; update Vireo`). A minor part (`"1.2"`) is accepted and ignored; new functions are added to a version without breaking it.

**`activation`** lists the events that start the script. When it is missing or empty, every declared command is an `onCommand` event, every declared view an `onView` event and every declared page an `onPage` event. An extension starts at most once and stays running until `deactivate_all`.

| Event | Starts the extension when |
| --- | --- |
| `onStartup` | the host calls `activate_on_startup`, after the first frame |
| `onCommand:<id>` | the command runs: from the palette, a key, a menu or the status bar |
| `onLanguage:<name>` | a file in that language (case-insensitive) is opened or saved |
| `onSave` | any file is saved |
| `onView:<id>` | the view is shown for the first time |
| `onPage:<id>` | the page is opened for the first time, including a file opened in an editor that shows it |
| `onTests` | the Testing view first lists tests; the default for an extension with `[[test_providers]]` |
| `onDebug:<type>` | a debugging session of that debugger type starts; the default for each `[[debuggers]]` |

What the manifest declares below is known without running the script, so key bindings, menus and status bar items exist before the extension starts. Running one starts it.

### Key bindings

```toml
[[keybindings]]
key = "alt-n"                      # modifiers ctrl, alt, shift, cmd, win; "ctrl-k ctrl-w" is a chord
command = "acme.word-count.count"  # a command the extension declares, or one of Vireo's
when = "editor && language:Rust"   # optional
```

`when` joins terms with `&&`; API version 1 has two: `editor` (a text editor has the focus) and `language:<name>` (the file is in that language, ignoring case; it implies `editor`). People can rebind or remove these keys in their own `keybindings.json`.

### Commands of Vireo

A key binding, a status bar item and a view tool may name a command of Vireo itself where they name one of the extension's, and `vireo.commands.run` runs one. These ids do not change, whatever the command is called in the palette. A binding to one is that command's own binding, so people can remove or replace it in their `keybindings.json` like any other, and an extension cannot declare a command with one of these ids. The commands that run tasks, tests, Git operations, a terminal or a debug session (`vireo.tasks.*`, `vireo.testing.*`, `vireo.git.*`, `vireo.terminal.*`, `vireo.debug.start`) need the `process` permission, and the ones that save files (`vireo.file.save`, `vireo.file.save-as`, `vireo.file.save-all`, `vireo.file.toggle-auto-save`) need `files:write`; an extension without it is refused when it runs one. A menu item may name one too and is titled as the command is in the palette; one of these runs on the active editor, whatever file the menu is about.

```toml
[[keybindings]]
key = "ctrl-alt-s"
command = "vireo.file.save-all"
when = "editor"
```

| Id | In the palette |
| --- | --- |
| `vireo.file.new` | File: New File |
| `vireo.file.open` | File: Open File… |
| `vireo.file.open-folder` | File: Open Folder… |
| `vireo.file.save` | File: Save |
| `vireo.file.save-as` | File: Save As… |
| `vireo.file.save-all` | File: Save All |
| `vireo.file.toggle-auto-save` | File: Toggle Auto Save |
| `vireo.file.close-folder` | File: Close Folder |
| `vireo.window.new` | Window: New Window |
| `vireo.window.close` | Window: Close Window |
| `vireo.go.back` | Go Back |
| `vireo.go.forward` | Go Forward |
| `vireo.go.to-file` | Go to File… |
| `vireo.go.to-line` | Go to Line… |
| `vireo.go.to-symbol` | Go to Symbol in Editor… |
| `vireo.go.to-definition` | Go to Definition |
| `vireo.go.next-problem` | Go to Next Problem |
| `vireo.go.previous-problem` | Go to Previous Problem |
| `vireo.go.next-change` | Go to Next Change |
| `vireo.go.previous-change` | Go to Previous Change |
| `vireo.editor.find` | Find… |
| `vireo.editor.replace` | Replace… |
| `vireo.editor.undo` | Editor: Undo |
| `vireo.editor.redo` | Editor: Redo |
| `vireo.editor.select-all` | Editor: Select All |
| `vireo.editor.toggle-line-comment` | Editor: Toggle Line Comment |
| `vireo.editor.toggle-block-comment` | Editor: Toggle Block Comment |
| `vireo.editor.expand-selection` | Editor: Expand Selection |
| `vireo.editor.shrink-selection` | Editor: Shrink Selection |
| `vireo.editor.join-lines` | Editor: Join Lines |
| `vireo.editor.sort-lines-ascending` | Editor: Sort Lines Ascending |
| `vireo.editor.sort-lines-descending` | Editor: Sort Lines Descending |
| `vireo.editor.duplicate-lines` | Editor: Duplicate Lines |
| `vireo.editor.delete-lines` | Editor: Delete Lines |
| `vireo.editor.move-lines-up` | Editor: Move Lines Up |
| `vireo.editor.move-lines-down` | Editor: Move Lines Down |
| `vireo.editor.add-cursor-above` | Editor: Add Cursor Above |
| `vireo.editor.add-cursor-below` | Editor: Add Cursor Below |
| `vireo.editor.format-document` | Format Document |
| `vireo.editor.format-selection` | Format Selection |
| `vireo.editor.rename-symbol` | Rename Symbol |
| `vireo.editor.find-references` | Find All References |
| `vireo.editor.quick-fix` | Quick Fix… |
| `vireo.editor.show-hover` | Editor: Show Hover |
| `vireo.editor.trigger-suggestions` | Editor: Trigger Suggestions |
| `vireo.editor.fold` | Fold |
| `vireo.editor.unfold` | Unfold |
| `vireo.editor.toggle-fold` | Toggle Fold |
| `vireo.editor.fold-all` | Fold All |
| `vireo.editor.unfold-all` | Unfold All |
| `vireo.tabs.close` | Tabs: Close Tab |
| `vireo.tabs.close-others` | Tabs: Close Other Tabs |
| `vireo.tabs.close-all` | Tabs: Close All Tabs |
| `vireo.tabs.next` | Tabs: Next Tab |
| `vireo.tabs.previous` | Tabs: Previous Tab |
| `vireo.tabs.reopen-closed` | Tabs: Reopen Closed Tab |
| `vireo.view.toggle-sidebar` | View: Toggle Sidebar |
| `vireo.view.toggle-terminal` | View: Toggle Terminal |
| `vireo.view.toggle-problems` | View: Toggle Problems |
| `vireo.view.toggle-maximized-panel` | View: Toggle Maximized Panel |
| `vireo.view.close-panel` | View: Close Panel |
| `vireo.view.show-explorer` | View: Show Explorer |
| `vireo.view.show-search` | View: Search in Folder |
| `vireo.view.show-source-control` | View: Source Control |
| `vireo.view.zoom-in` | View: Zoom In |
| `vireo.view.zoom-out` | View: Zoom Out |
| `vireo.view.reset-zoom` | View: Reset Zoom |
| `vireo.view.toggle-word-wrap` | View: Toggle Word Wrap |
| `vireo.view.toggle-minimap` | View: Toggle Minimap |
| `vireo.view.split-right` | View: Split Editor Right |
| `vireo.view.split-down` | View: Split Editor Down |
| `vireo.view.focus-editor` | View: Focus Active Editor |
| `vireo.view.focus-terminal` | View: Focus Terminal |
| `vireo.terminal.new` | Terminal: New Terminal |
| `vireo.git.fetch` | Git: Fetch |
| `vireo.git.pull` | Git: Pull |
| `vireo.git.push` | Git: Push |
| `vireo.git.sync` | Git: Sync |
| `vireo.git.checkout` | Git: Checkout to… |
| `vireo.tasks.run` | Tasks: Run Task… |
| `vireo.tasks.run-build` | Tasks: Run Build Task |
| `vireo.tasks.run-test` | Tasks: Run Test Task |
| `vireo.debug.start` | Debug: Start Debugging |
| `vireo.debug.stop` | Debug: Stop Debugging |
| `vireo.debug.step-over` | Debug: Step Over |
| `vireo.debug.step-into` | Debug: Step Into |
| `vireo.debug.step-out` | Debug: Step Out |
| `vireo.debug.toggle-breakpoint` | Debug: Toggle Breakpoint |
| `vireo.testing.run-all` | Testing: Run All Tests |
| `vireo.extensions.show-running` | Extensions: Show Running Extensions |
| `vireo.bookmarks.toggle` | Bookmarks: Toggle Bookmark |
| `vireo.bookmarks.next` | Bookmarks: Next Bookmark |
| `vireo.bookmarks.previous` | Bookmarks: Previous Bookmark |
| `vireo.preferences.settings` | Preferences: Settings |
| `vireo.preferences.keyboard-shortcuts` | Preferences: Keyboard Shortcuts |

### Menu items

```toml
[[menus]]
place = "editor"                   # "editor", "explorer-file", "explorer-folder" or "tab"
command = "acme.word-count.count"
when = "language:Markdown"         # optional; the language of the file the menu is about
```

The item is titled as the command is: with the extension's own title for one it declares, and as the palette says for one of Vireo's. A command run from the explorer gets the file or folder in `ctx.file`; from the editor or a tab, the active file as usual.

### Status bar items

```toml
[[status_items]]
id = "count"                       # update it from the script with set_status("count", ...)
text = "Words"                     # shown until the script sets another
icon = "type"                      # optional Lucide icon, see Icons
tooltip = "Words in this file"     # optional
command = "acme.word-count.count"  # optional; run when the item is clicked; may be one of Vireo's
when = "language:Markdown"         # optional
```

### Settings

```toml
[[settings]]
key = "goal"                       # lowercase letters, digits and '_'
type = "number"                    # "bool", "number", "string" or "enum"
default = 500                      # bool: false, number: 0, string: "", enum: the first option
min = 0                            # number only, optional; so is max
max = 100000
title = "Daily goal"               # optional; the key spelled out when left out
description = "Words to write each day."

[[settings]]
key = "unit"
type = "enum"
options = ["words", "characters"]  # required for enum
```

Settings appear in Vireo's Settings under *Extensions*, in a group named after the extension, and are kept in `settings.json` as `"extensions": { "acme_word-count": { "goal": 500 } }` (the id's dots written as underscores). A number is whole when its default, `min` and `max` are written without a fraction. Only your own `settings.json` sets them: a folder's `.vireo/settings.json` that names one has it left out with a warning. Read them with `vireo.settings.get`; a value that does not fit the declaration reads as the default.

### Sidebar and panel views

```toml
[[views]]
id = "acme.word-count.stats"   # must start with the extension id and a dot
title = "Statistics"           # the title of the view, and the tip of its icon on the view rail
location = "panel"             # "sidebar" (the default) or "panel"
icon = "chart-bar"             # optional Lucide icon name of the rail button; a puzzle piece when missing
tools = [                      # optional buttons in the header, up to 8
	{ icon = "refresh-cw", tooltip = "Refresh", command = "acme.word-count.count" },
]
```

A view with `location = "sidebar"` is drawn in the sidebar, with a button on the view rail that people can move and put away like Vireo's own. One with `location = "panel"` is a tab of the bottom panel, after Problems, Terminal and Debug Console: it has no icon, its badge is the count after its title, and when the panel is too narrow for every tab it goes behind the chevron with the others. The panel remembers which tab it showed. Either way the script registers what the view shows with `vireo.views.register`, see [Views](#views), and the extension starts the first time the view is shown. The palette lists `View: Show <title>` for each view, which shows it and moves the focus into it. The `tools` are the small icon buttons of the view's header, beside its title; each runs a command, one of the extension's or one of Vireo's, see [Header tools and badges](#header-tools-and-badges).

### Languages

A `[[languages]]` entry adds a language or adds to one that exists. Everything in it is optional except the `name`, and a language needs no script: it is there before the extension ever runs.

```toml
permissions = ["process"]      # needed by the language server at the end, which starts a program

[[languages]]
name = "KDL"                   # the name; one that exists (or its alias) is extended, any other is new
aliases = ["kdl2"]             # other names, such as the word after a Markdown code fence
extensions = ["kdl"]           # without the dot
file_names = ["niri.cfg"]      # exact names, one `*` stands for any run of characters: "Dockerfile.*"
interpreters = []              # programs a #! line names: "node" for #!/usr/bin/env node
first_line = '^/-\s*kdl-version'   # a regular expression for the first line of the file
line_comment = "// "           # as the Toggle Comment command writes it
block_comment = ["/*", "*/"]
brackets = [["{", "}"], ["(", ")"]]   # pairs that close as you type, show their partner and indent after the opener
quotes = ["\""]                # characters that close themselves
indent_after = [":"]           # characters besides the openers after which Enter indents
word_chars = ["-"]              # characters that are part of a word besides letters, digits and `_`
language_server = "kdl-ls"     # the name of the [[language_servers]] entry of this extension that serves the language

[languages.grammar]            # the parser, built to WebAssembly
wasm = "grammar/kdl.wasm"      # relative to the extension folder
symbol = "kdl"                 # only for a module that holds several grammars

[languages.queries]            # tree-sitter queries, relative to the extension folder
highlights = "queries/highlights.scm"
injections = "queries/injections.scm"
folds = "queries/folds.scm"
indents = "queries/indents.scm"
outline = "queries/outline.scm"

[[language_servers]]
language = "KDL"
name = "kdl-ls"
command = "kdl-ls"
```

**Which language a file is.** The file name is tried first, then the extension, the program of a `#!` line, and last `first_line`. Everything an extension adds is tried before what Vireo has, so an extension can claim `.h` for another language. Names are compared ignoring case.

**Grammar.** The grammar is a tree-sitter grammar built to a WebAssembly module, so nothing is compiled on the machine of whoever installs the extension. Build one in the folder of the grammar with the tree-sitter CLI (`tree-sitter build --wasm -o kdl.wasm`, which fetches its own toolchain) and keep it with the extension; build it with a CLI of the version Vireo reads, and `vireo ext check` says when it is not. The module is read and compiled the first time a file of the language is parsed, off the thread that draws, and once however many files use it. A WebAssembly grammar parses more slowly than a built-in one (1.3 to 1.9 times as long for a whole file, 1.1 to 3.5 times for the reparse after a keystroke, which stays under 3 ms for a file of 100 KB) and takes 5 to 65 ms to compile, the more the bigger the grammar; a language no one opens costs nothing. A language with no `grammar` is only named: its files get the language in the status bar, the comment markers and the language server, but no colors.

**Extending a language Vireo has.** With the name of one that exists, `[[languages]]` adds its extensions, file names and queries to the ones it has, and sets what it states: the comment markers and the typing rules replace the language's. Queries are added after the existing patterns, and where two patterns match the same text the later one wins, so an extension can recolor a built-in language by adding patterns:

```toml
[[languages]]
name = "Rust"

[languages.queries]
highlights = "queries/rust-extra.scm"   # for example: (macro_invocation macro: (identifier) @attribute)
```

No grammar is needed: the language's own is used. Several extensions may extend one language; they are added in the order the extensions are listed.

**Replacing a language Vireo has.** Vireo's own languages are extensions too (see [Built-in extensions](../../docs/extensions/guide.md#built-in-extensions)), and an installed extension wins over them. When the `[[languages]]` entry names a built-in language and has a `[languages.grammar]`, its grammar and its queries take the place of the built-in ones, which are written against another grammar; the language keeps its name, its file extensions, its comment markers and whatever else the entry does not set. The page of the built-in extension says which of the two is in use. When the built-in extension is switched off, the entry is a language of its own.

**Queries** are tree-sitter queries ([syntax](https://tree-sitter.github.io/tree-sitter/using-parsers/queries/index.html)) in `.scm` files, written against the nodes of the grammar. What a capture is named decides what it does:

| Query | Captures | Used for |
| --- | --- | --- |
| `highlights` | a class of the theme: `@keyword`, `@string`, `@comment`, `@function`, `@type`, `@constant`, `@number`, `@variable`, `@property`, `@operator`, `@punctuation`, `@attribute`, `@tag`, and for markup and finer distinctions `@heading`, `@link`, `@link_url`, `@emphasis`, `@strong`, `@code`, `@quote`, `@string_escape`, `@regex` and `@comment_doc`, which a theme that does not style them paints as the class that colored such text before. A name with more parts (`@string.escape`, `@function.builtin`) is colored like the longest start of it that is listed; `@none` and `@embedded` clear the color of what is around; `(#set! highlight.match "^(.*?) then")` narrows a capture to the text the first group of the expression matches in the node, for a word the grammar does not make a node of | colors |
| `injections` | `@injection.content` is the text of another language and `@injection.language` the node whose text names it; `(#set! injection.language "name")` fixes it; `(#set! injection.match "regex")` injects only what the first group of the expression matches in the node, for a node that holds text of more than one kind | colors of regions written in another language, such as the code in a Markdown fence |
| `folds` | `@fold` is a node that spans lines; `@fold.comment`, `@fold.imports` and `@fold.region` say what the folded lines are. One-line captures of comments or imports on consecutive lines fold together | the fold arrows and the fold commands; without the query, nodes that span lines fold |
| `indents` | `@indent` is a node whose inner lines are one level deeper than the line it starts on; `@outdent` is a node, such as a closing brace, that takes its line back to that level | the indentation of the new line when Enter is pressed |
| `outline` | `@item` is a whole item and `@item.<kind>` gives it an icon (`module`, `namespace`, `package`, `file`, `class`, `struct`, `enum`, `enum-member`, `interface`, `function`, `method`, `constructor`, `property`, `field`, `variable`, `constant`, `string`, `number`, `boolean`, `array`, `object`, `key`, `null`, `event`, `operator`, `type-parameter`); `@name` is its name, and several are joined with spaces; with `@body`, the name is the text from `@name` up to the start of `@body`, which makes a signature or a header the name | the breadcrumbs and `@` in Go To, for a file no language server serves; items nest by where they are in the file |

A query that does not compile leaves what it drives off and nothing else: the language keeps its grammar and its other queries. A folder under development is checked after each save and each mistake is marked at its file and line in the Problems panel; `vireo ext check` prints them the same way, and also names the captures nothing reads. For an installed extension, the first file of the language that needs a grammar or a query that does not load shows one notice that names the extension, the file and the line, and the extension's row and page list it as a failure until it is loaded again.

There is no `locals` query. A language server or a provider of the script (`vireo.languages.register_*`, see [Language features](#language-features)) answers what depends on scope, and `highlights` colors by the shape of the syntax. Nor is there a `formatter` key: a formatter is a provider, `vireo.languages.register_formatter("KDL", provider)` in the script, with the name of the language as its selector, and `activation = ["onLanguage:KDL"]` starts the script when a file of the language is opened. Snippets are a `[[snippets]]` entry with the name of the language.

A language a person picks for a document (the status bar, or "Editor: Change Language Mode…") stays for it when extensions are loaded again, as long as the language exists; plain text, picked by hand, stays plain text.

**Typing.** `brackets` are pairs of ASCII characters: typing the opening one writes both, a backspace between an empty pair deletes both, the bracket beside the cursor is shown with its partner, and Enter after the opener indents. `quotes` close themselves unless they follow a word character. `word_chars` adds characters to what a word is, for moving and deleting by words, double-clicking, selecting the next occurrence, growing a selection, changing the case of a word, the word hover and go to definition look up, the word completion replaces and the other occurrences that are highlighted under the cursor: with `["-"]`, `requests-per-minute` is one word. A key left out keeps Vireo's default for it, so `brackets = [["<", ">"]]` alone changes the brackets and nothing else.

`examples/extensions/kdl-language` is a complete language pack for a language Vireo does not have.

### Tasks

A `[[tasks]]` entry adds a task to `Tasks: Run Task…`, listed as `<extension name>: <name>` beside the tasks found in the project, and runs it in a terminal of the panel with its output read for problems, exactly as the project's own tasks in `.vireo/tasks.json` do (see its template for what `cwd`, `group`, `default` and `problem_matcher` mean). `${workspaceFolder}` stands for the project's folder in `command`, `args`, `cwd` and `env`. A `cwd` must be inside the project: a task whose `cwd` leaves it (`..`, or a path of another place) is left out of the list. A task runs programs, so the extension must list the `process` permission or its manifest is refused. It needs no script: the task is there before the extension ever runs, and `vireo.tasks.run` starts it from one.

### Debuggers

A `[[debuggers]]` entry adds a debug adapter, a program that speaks the [Debug Adapter Protocol](https://microsoft.github.io/debug-adapter-protocol/). Launch configurations name it by its `type` as the `adapter` of an entry of `.vireo/launch.json`, and from there it is debugged like any adapter of Vireo's own: breakpoints, stepping, variables, the call stack, the debug console and the Run and Debug list work the same, and none of them knows that the adapter came from an extension.

```toml
permissions = ["process"]           # starting the adapter is starting a program

[[debuggers]]
type = "dart"                       # lowercase letters, digits and "-"; not one of Vireo's own adapters
label = "Dart"                      # shown to people
languages = ["Dart"]                # the languages whose programs it debugs
program = "dart"                    # an executable: a path inside the extension folder, or a name on the PATH
args = ["debug_adapter"]            # {port} is the port to listen on, ${extensionFolder} this folder
connection = "stdio"                # "stdio" (the default), "tcp" or "server"
# address = "127.0.0.1:4711"        # an adapter that runs already: nothing is started
env = { DART_SUPPRESS_ANALYTICS = "true" }

[debuggers.windows]                 # optional: what differs on "windows", "linux" or "macos"
program = "bin/dart.exe"            # replaces the program; `args` replaces the arguments; `env` adds

[[debuggers.attributes]]            # what launch.json takes besides name, type, request, program, args, cwd, env
name = "toolArgs"
type = "array"                      # "string" (the default), "number", "boolean", "array" or "object"
description = "Arguments for the `dart` tool."
default = []                        # optional; completion inserts it
required = false                    # optional
choices = []                        # optional: the values a string may have
request = "launch"                  # optional: "launch" or "attach"; both when left out

[[debuggers.configurations]]        # what "Add Launch Configuration" offers, and launch.json completes
label = "Dart: launch a program"
description = "Runs a Dart file and stops at its breakpoints."
[debuggers.configurations.body]     # the entry as launch.json writes it; `adapter` is filled in
name = "Debug Dart program"
program = "${workspaceFolder}/bin/main.dart"
```

A debugger that starts a program needs the `process` permission, or the manifest is refused. `address` reaches an adapter that runs already: on this computer (`localhost`, `127.0.0.1`, `[::1]`) it needs no permission, and on another it needs `network`, since the launch configuration and the debuggee's data are sent there. With `connection = "stdio"` the adapter is spoken to over its standard input and output; with `"tcp"` Vireo picks a free port, writes it where `{port}` stands in the arguments and connects once the adapter listens, and what the process prints is taken for what the program prints; `"server"` is `"tcp"` for an adapter that reports the program's output itself, so what the process prints is its own and goes to the log.

launch.json is completed and checked by a JSON Schema that Vireo writes from `attributes` and `configurations` of every extension that is switched on, so a new `type` is offered under `adapter` with its label, its attributes are completed with their descriptions and defaults, and a missing `required` one is reported (with the JSON language server installed). The entries of `configurations` are listed by `Debug: Add Launch Configuration` after the ones of Vireo's own. What the entry holds that is not a key of Vireo's own (`program`, `args`, `cwd`, `env`, `stopOnEntry`, `port`, `host`, `pid`) is handed to the adapter in its `launch` or `attach` request as it is written, with `${workspaceFolder}` replaced.

An adapter asks Vireo to run the program being debugged in a terminal (`runInTerminal`), and a debugger needs `process` for that, as for starting its adapter: without it, the request fails and the debug console says so. An adapter that is reached by an `address` on another computer is more than the extension can vouch for, so each program it asks to run is shown first, with its command line, and runs only when the person says so; an `address` on this computer needs neither `network` nor the question. Stopping trust in a folder also ends the debug session that was started from it, and a Go program is built into a folder of your own, not the temporary folder that everyone shares.

With nothing chosen to run and no entry in launch.json, F5 on a file whose language is one of the debugger's `languages` starts the debugger with its first configuration that launches a program, the way the play buttons of Vireo's own languages debug a file. A `program` of that configuration that names a file that is not there is left out, so the configuration provider below can fill it in. The language is the one Vireo names for the file, or, for a language it does not highlight, the one it knows from the extension of the file (Dart, Swift, Ruby and a few others). With no file open at all, F5 looks at the files of the folders that are open: when some are in a language of a debugger, it offers the debugger in a list ("Debug with Dart") instead of saying there is nothing to debug, and the one picked starts with its first configuration.

The extension starts when a session of its debugger begins (`onDebug:<type>`). Its script may fill the configuration in first, see [Debugging](#debugging).

### Permissions

`permissions` lists what the extension asks to be allowed to do. The API behind a permission does not exist without it: `vireo.http` is `nil` unless `"network"` is listed.

| Permission | Allows |
| --- | --- |
| `network` | `vireo.http`: requests to servers on the network |
| `files:outside-project` | `vireo.workspace` reading, and with `files:write` changing, files outside the open folders |
| `process` | `vireo.process`: starting programs; `vireo.terminals` and `vireo.tasks`, which run them; `[[tasks]]`; `[[language_servers]]`; `[[debuggers]]` that start an adapter |
| `files:write` | `vireo.workspace.write_file`, `create_dir`, `rename`, `delete` and `apply_edit`: changing files in the open folders |
| `webview` | `vireo.webview` and the `webview` of a page: web pages of the extension's own. They load only the extension's folder, and the network too when `network` is listed. A tab of a page closes when its extension is switched off or removed, and so does a web page that had the network when the extension no longer lists `network` after it was changed |
| `clipboard:read` | `vireo.clipboard.read`: what is on the clipboard, which is often a password; writing to it needs no permission |

`Manifest::permissions` and `Permission::describe` give the list and a sentence for each, for the screen that asks before an extension is installed.

A script that uses what a permission it did not declare fails, as any script that calls `nil` does, but its error also says which permission it needs and that it goes in `permissions` of `extension.toml`. An extension written before `process`, `files:write`, `webview` or `clipboard:read` existed meets this the first time it runs on a Vireo that has them: update its manifest and reload it, and Vireo asks the person again, listing what the update asks for, when it is installed over the old one.

## Command line

```sh
vireo ext new <name> [--template command|theme|view|page|language] [--dir <folder>]
vireo ext check [<folder>]
vireo ext pack [<folder>] [--out <file>]
vireo ext build-grammar <grammar-folder> [<extension-folder>] [--language <name>]
```

- **`new`** writes an extension: its manifest, a script, a theme or a language, a README, `vireo.d.luau` (the Luau types of the API below) and `extension.schema.json` (the JSON Schema of the manifest, named on the manifest's first line, `#:schema ./extension.schema.json`, so that editors complete, document and check it). Vireo does the same for every file named `extension.toml` with the [taplo](https://taplo.tamasfe.dev) language server installed, whether or not the line is there. A name without a `.` gets the id `local.<name>`.
- **`check`** validates the manifest, the files it names and the syntax of every `.luau` file, printing `file:line: error: message` and exiting with 1 on errors. It also reports a command that is declared and never registered, or registered and never declared, and for each language it loads the grammar and compiles every query, so that a module that is not a tree-sitter grammar, a node a query names that the grammar lacks and a capture nothing reads are reported at their file and line.
- **`pack`** runs the same checks and writes `<id>-<version>.vireoext`, a zip with `extension.toml` at its root.
- **`build-grammar`** builds a language's grammar: it runs `tree-sitter build --wasm` in the folder of the grammar (the repository with its `grammar.js`), writes the module to the file the extension's `[languages.grammar] wasm` names, creating the folder, and then runs `check`, so a grammar and queries that do not fit are reported at once. An extension with several grammars needs `--language`. It needs the tree-sitter command line tool, version 0.27 (`npm install -g tree-sitter-cli` or `cargo install tree-sitter-cli --locked`); without it the command says how to get it and changes nothing.

Registries have their own commands, `keygen`, `publish`, `yank`, `rotate-key` and `registry check`: see [Publishing](../../docs/extensions/publishing.md). In Rust, the crate offers `check`, `pack`, `prepare` (unpack a folder or a package beside the extensions folder and check it) followed by `Prepared::commit`, and `uninstall`. `json_schema` generates the schema from the manifest types, and a unit test fails when the committed `extension.schema.json` is stale; another fails when `types/vireo.d.luau` and this reference list different functions.

## Luau API

Scripts see a global `vireo` table and nothing else from the host.

### Basics

```luau
print(vireo.extension.id, vireo.extension.name, vireo.extension.version)
vireo.log("started")             -- as print: written to the log, prefixed with "[<id>] "
local util = require("lib/util") -- <extension>/lib/util.luau or <extension>/lib/util/init.luau
```

`require` takes relative names with `/` separators, runs the module once and caches its result. Names that are absolute, contain `..`, `\` or `:`, or that resolve (through a symlink) outside the extension folder are errors, as are cycles.

### Commands

```luau signature
vireo.commands.register(id, function(ctx) end)
```
Registers the handler of a command the manifest declares; an undeclared or twice registered id raises an error. `ctx` is `{ file, language, selection, text }`; `file`, `language` and `text` may be nil, and `text` (the whole document) is nil above 1 MiB.

```luau
vireo.commands.register("acme.shout", function(ctx)
	vireo.editor.replace_selection(string.upper(ctx.selection))
end)
```

```luau signature
vireo.commands.run(id)
```
Runs a command: the id of a command of Vireo ([Commands of Vireo](#commands-of-vireo)), its title as that list gives it, or the id of an extension's. Other palette entries cannot be run this way. A command of Vireo that starts programs needs the `process` permission and one that saves files needs `files:write`, as the same work does through the API; the others need none.

```luau
vireo.commands.run("vireo.go.to-line")
```

### Events

```luau signature
vireo.on(event, function(e) end)
```

| Event | When | `e` |
| --- | --- | --- |
| `"open"` | a file was opened | `{ file, language }` |
| `"save"` | a file was saved | `{ file, language }` |
| `"change"` | the text changed and typing paused (300 ms) | `{ file, language }` |
| `"active_editor"` | another editor became the active one, or none is open | `{ file, language }`, `file` may be nil |
| `"selection"` | the cursor or selection moved (at most every 120 ms) | `{ file, language }` |
| `"folders"` | a folder was opened, added or removed | `{}`; read `vireo.workspace.folders()` |
| `"setting"` | a setting changed | `{ key, value }` |

Handlers read the current state with `vireo.editor`; an event is a hint to look, not a copy of what changed.

```luau
vireo.on("change", function()
	vireo.window.set_status("lines", `{vireo.editor.line_count()} lines`)
end)
```

### Reading the editor

All of these read the active editor and return nil when there is none. They are answered from a snapshot, so they never wait.

```luau
vireo.editor.path()           -- "C:\\work\\main.rs"
vireo.editor.language()       -- "Rust"
vireo.editor.text()           -- the whole document; an error above 8 MiB, read it with line()
vireo.editor.line_count()     -- 12; a document that ends with a line break has an empty last line
vireo.editor.line(n)          -- line n without its line break, or nil past the end
vireo.editor.cursor()         -- { line = 3, col = 7 }: where the primary cursor is
vireo.editor.selection()      -- { from = pos, to = pos } of the primary selection, from before to
vireo.editor.selections()     -- every selection, the primary one first
vireo.editor.selected_text()  -- the text of the primary selection
```

### Changing the editor

```luau signature
vireo.editor.insert(text)             -- at every cursor
vireo.editor.replace_selection(text)
```

```luau signature
vireo.editor.edit(edits, callback?)
```
Applies edits as **one undo step**. Each edit is `{ from = pos, to = pos?, text = "..." }`; leave out `to` to insert. Positions refer to the document as `vireo.editor` last read it, must lie inside it, and edits must not overlap, or an error is raised. If the document changed in between, nothing is applied and `callback(nil, "the document changed since it was read")` is called; on success `callback(true)`.

```luau
-- Number the lines of the selection.
local range = vireo.editor.selection()
local edits = {}
for line = range.from.line, range.to.line do
	table.insert(edits, { from = { line = line, col = 1 }, text = `{line}. ` })
end
vireo.editor.edit(edits)
```

```luau signature
vireo.editor.select(range)   -- { from = pos, to = pos? }: select and show it; no `to` is a cursor
```

### Decorations

Decorations are marks an extension draws in an editor. They belong to the extension: setting replaces its marks in that file, clearing takes them away, and they follow the text as it is edited until the extension sets them again. They are stored by Vireo and drawn without calling the script.

```luau signature
vireo.decorations.set(path_or_nil, items)   -- nil: the active file
vireo.decorations.clear(path_or_nil)        -- nil: every file
```

Each item has one of seven kinds and an optional `tone`:

| Item | Draws |
| --- | --- |
| `{ line = 3, highlight = true }` | a tint behind the line |
| `{ line = 3, after = "text" }` | text after the end of the line (200 characters at most, cut to fit) |
| `{ line = 3, icon = "bug" }` | a Lucide icon in the gutter |
| `{ from = pos, to = pos, underline = true }` | a wavy line under the characters, on one line |
| `{ line = 3, above = rows }` | rows of text between line 2 and line 3 |
| `{ line = 3, below = rows }` | rows of text between line 3 and line 4 |
| `{ line = 3, below = element }` | a widget between line 3 and line 4, see [Widgets between lines](#widgets-between-lines) |

`tone` is `"accent"` (the default), `"info"`, `"success"`, `"warning"`, `"error"` or `"muted"` (the default of `after`); the theme chooses the colors. At most 20 000 items per call.

```luau
vireo.decorations.set(nil, {
	{ line = 3, icon = "bug", tone = "error" },
	{ line = 3, after = "  unused", tone = "muted" },
})
```

#### Rows between lines

`above` and `below` put whole rows of text between the lines of the document, such as the result of a test under its function or a note over a declaration. The rows take room in the editor, so the text below them moves down, but they are no part of the text: the cursor skips them, they have no line number, and they fold, scroll and wrap along with their line. They are drawn small and muted, lined up with the code of their line. A block on a folded line is not shown.

`rows` is a text for one row, or a list of rows (32 at most). A row is a text, or a list of pieces (12 at most) written side by side. A piece is a text, or `{ text, tone, command, args }`: a piece with a `command`, a command of the extension, can be clicked and runs it with `args` as `ctx.args`. The `tone` of a piece defaults to `"muted"`.

```luau
vireo.decorations.set(nil, {
	{ line = 12, above = {
		{ { text = "3 passed", tone = "success" }, "  ·  ", { text = "Run again", command = "acme.run", args = { name = "parse" } } },
	} },
	{ line = 40, below = "this branch is never taken" },
})
```

#### Widgets between lines

A widget puts a view between the lines of a document: anything `vireo.ui` can build, such as the result of a test with a button to run it again, a picture under the path it shows, a chart of the numbers below it or a thread of comments with a field to reply in. Give `above` or `below` an element, or a function that returns one, in place of rows of text:

```luau
local ui = vireo.ui

vireo.decorations.set(nil, {
	{ line = 12, key = "result", below = ui.stack{
		horizontal = true, gap = 8,
		ui.badge{ label = "3 passed", tone = "success" },
		ui.text("in 0.4 s"),
		ui.button{ label = "Run again", icon = "rotate-cw", style = "ghost", on_click = function()
			vireo.commands.run("acme.run-test")
		end },
	} },
})
```

An element is drawn at once and is what the widget shows until the script sets another. A function is called with the `view` table of [Views](#views) when the widget first comes on screen, and again after everything that could change it (what the person did in it, `view:refresh()`); it is never called for a widget that is out of sight, so a hundred of them cost a hundred small tables and nothing else.

| Field | Is for |
| --- | --- |
| `key` | a name for the widget, so that it stays the same one while its line moves; by default its line and side. Two widgets of a file need different keys |
| `height` | how many rows to keep for it until it has been drawn, from 1 to 60; by default Vireo guesses from what it holds |

Setting decorations replaces the widgets of the file as well: a widget whose key is set again keeps its fields, its focus and its place; one that is not set again is gone.

Widgets behave as the text around them does. They take the rows they need, which the editor measures when they come on screen, they are lined up with the code of their line and are at most 760 pixels wide, and they scroll, fold away with their line, wrap again when the window is resized and grow with the text of the editor, whether it is zoomed with the window (Ctrl+= and Ctrl+-) or with Ctrl and the wheel. A click goes to the widget and not to the text behind it; the wheel scrolls the editor. A field takes the keyboard when it is clicked, and Escape in it gives the keyboard back to the editor. Tab at the end of a line that has a widget moves into its first control; Tab and Shift+Tab then go through the controls, and past the last one, or before the first, back to the editor. What is typed in a field is the field's: Ctrl+C copies its text and Enter submits it, and neither touches the document. The context menu of a widget copies what it says.

Keep them small: a few lines of text, badges, buttons, a table of a few rows, an image or a spark chart. A file has at most 1 000 widgets.

```luau
-- A thread of comments under a line, with a field to answer in.
local function thread(line, comments)
	local replies = {}
	for _, comment in ipairs(comments) do
		table.insert(replies, ui.text("**" .. comment.author .. "** " .. comment.text))
	end
	return {
		line = line, key = "thread-" .. line, below = function(view)
			return ui.stack{
				gap = 4,
				ui.stack(replies),
				ui.input{ placeholder = "Reply", on_submit = function(text)
					table.insert(comments, { author = "you", text = text })
					view:refresh()
				end },
			}
		end,
	}
end
```

### Window

```luau signature
vireo.window.show_message(text, options?, callback?)
```
Shows a notification. `options` is a level (`"info"`, the default, `"warning"` or `"error"`) or `{ level = "warning", actions = { "Open", "Later" } }`; up to four actions become buttons. With a callback, it is called with the number of the button pressed, or with `nil` when the notification went without one: closed, or faded after a few seconds when it has no buttons.

```luau
vireo.window.show_message("Build finished.", { actions = { "Open log" } }, function(choice)
	if choice == 1 then vireo.workspace.open("build.log") end -- nil: it was dismissed
end)
```

```luau signature
vireo.window.set_status(key, status)
```
Sets a status bar item: `key` is the `id` of one the manifest declares, or a name of the script's own. `status` is text, a table `{ text, icon, tooltip }`, or nil to hide the item.

```luau
vireo.window.set_status("count", { text = "42 words", tooltip = "In this file" })
```

```luau signature
vireo.window.pick(items, options?, callback)
```
Asks the person to choose. `items` are strings or `{ label, detail }`; `options` is `{ placeholder }`. The callback gets the number of the choice, or nil when dismissed.

```luau
vireo.window.pick({ "Words", { label = "Lines", detail = "per file" } }, function(index) end)
```

```luau signature
vireo.window.input(options?, callback)
```
Asks for a line of text. `options` is `{ prompt, placeholder, value }`. The callback gets the text, or nil when dismissed.

```luau
vireo.window.input({ prompt = "Daily goal", value = "500" }, function(text) end)
```

### Clipboard

```luau signature
vireo.clipboard.read(callback)   -- callback(text): nil when the clipboard holds no text
vireo.clipboard.write(text)
```

`read` exists only for an extension that lists the `clipboard:read` permission, since what was copied is often a password or a token. `write` needs none.

### Workspace

```luau signature
vireo.workspace.folders()        -- { "C:\\work\\app", ... }: the open folders, the project first
vireo.workspace.open(path)       -- open a file; a relative path is relative to the project; only inside the open folders without `files:outside-project`
```

```luau signature
vireo.workspace.read_file(path, callback)   -- callback(text, err)
vireo.workspace.find_files(glob, callback)  -- callback(paths, err)
```
`read_file` reads a UTF-8 text file of up to 8 MiB; a relative path is relative to the first folder. It only reads inside the open folders unless the extension has the `files:outside-project` permission. `open` follows the same rule, since the text of the file it opens is what `vireo.editor.text` answers, and it raises an error for a path it may not reach. `find_files` matches a glob such as `src/**/*.rs` against paths relative to each folder, skipping hidden files and what `.gitignore` excludes, and returns at most 5 000 absolute paths. Both run off the extension's thread.

**Folders on another machine** (an SSH or SFTP project) work the same way: `folders()` lists them with the paths Vireo uses for them, which `read_file`, `find_files`, `open` and the `file` of the events understand and no other program does. Their files are read through the folder's own connection, so a read waits for the network and may fail with its error. A path in such a folder can only be read inside it (`..` is refused, and so is a path that a link on the machine leads out of the folder by, which the machine is asked to resolve), and `files:outside-project` does not reach other machines. On a remote folder `find_files` skips hidden files and what the `.gitignore` files exclude, each applying below the folder it is in and the nearest winning, as on a local one. It lists every folder of a level at once, and every `.gitignore` those listings show, so a tree costs a few round trips for each level of depth; a big one still takes longer than a local one and stops, like any search, after 5 seconds or 5 000 files. `vireo.process` always runs on this computer, in the first folder that is on it.

```luau
vireo.workspace.read_file("Cargo.toml", function(text, err)
	if text then vireo.window.show_message(#text .. " bytes") end
end)
```

**Where each part runs when the folder is on another machine** (names of `vireo`, as in `vireo.git`). The rule is that what reads or changes the files of the folder goes through its connection, and what is a program of the extension's own, or of this computer, stays here.

| API | SSH connection | SFTP connection (files only) |
| --- | --- | --- |
| `read_file`, `find_files`, `open`, events with a `file` | through the connection | the same |
| `files:write` (`write_file`, `rename`, `delete`), `apply_edit` | through the connection; the preview is the same | the same |
| `watch` | found by looking at the open files and the shown folders, so later | the same, by polling |
| `git` | runs `git` on the host, in the folder | `err` says that source control needs a program on the host |
| `tasks.run` | runs on the host, in the folder | the callback gets `nil` and `err`, `<host> only transfers files, so tasks cannot run there.`; without a callback a notice says it |
| `terminals.open` | the shell or program runs on the host | a notice says nothing can run there and `on_exit` is called without a code |
| `process.run` | on this computer, in the first folder that is on it, and in the home folder when there is none; a `cwd` on the host is an error | the same |
| `http` | from this computer | the same |
| language providers, decorations, views, pages | on this computer, on the text Vireo has read | the same |
| custom editors: a page's `document` | read and saved through the connection | the same |
| `explorer.decorate`, `vireo.storage` | paths as Vireo names them; stored on this computer for the folder | the same |

Check `err` of `tasks.run` and `git` in an extension that is meant to work there, and say it in your own words: a task that could not start is not a task that failed.

### Settings

```luau signature
vireo.settings.get(key)   -- the value people set, or the default; an error for a key that is not declared
```

React to changes with `vireo.on("setting", ...)`.

### Storage

```luau signature
vireo.storage.get(key, scope?)          -- the value, or nil
vireo.storage.set(key, value, scope?)   -- nil removes the key
```

What an extension remembers between runs. `scope` is `"global"` (the default: kept for the person, whatever folder is open) or `"workspace"` (kept for the open workspace). Values are anything JSON can hold: text, numbers, booleans, and tables that are lists or have text keys. Functions, tables that hold themselves and keys that are neither numbers from 1 nor text are errors, in the script's words.

Neither call waits for the disk: a store is read once, the first time it is used, and `set` changes it in memory and has a thread of its own write the file a moment after the last change, whole and in a way a crash cannot half do. Each scope of an extension holds at most 1 MiB, and a key is at most 128 bytes; a `set` that would go over is refused and the old value stays. `"workspace"` without an open folder is an error on `set` and nil on `get`.

```luau
local pins = vireo.storage.get("pinned", "workspace") or {}
table.insert(pins, "src/main.rs")
vireo.storage.set("pinned", pins, "workspace")
```

A workspace is the file it is saved in, when it is saved to one: its folders can come and go and the values stay. Otherwise it is its folder, or, with several folders, the set of them in any order, so adding a folder to an unsaved workspace starts a store of its own, and so does saving the workspace to a file. A window with nothing open has no workspace.

The files are in `extension-data/<extension id>/` in Vireo's configuration folder. Uninstalling an extension deletes that folder with it, so an extension that is installed later under the same id starts with nothing.

### JSON

```luau signature
vireo.json.decode(text)          -- value, or nil and a message
vireo.json.encode(value, pretty?) -- text
```

For the many files that are JSON, and for the documents of [custom editors](#custom-editors). `decode` turns objects into tables with text keys, arrays into lists and numbers into numbers; JSON's `null` is nil, so a key that holds it is absent. A mistake in the text is not an error: `decode` answers `nil, "message with the place"`. `encode` writes a table that is a list, or empty, as an array and any other as an object, with its keys in order so that the same value is always the same text; `pretty` indents it by two spaces. It raises an error for values JSON cannot hold: functions, and numbers that are not finite.

```luau
local board, err = vireo.json.decode(page.document:text())
board.title = "Launch plan"
page.document:set_text(vireo.json.encode(board, true))
```

### Callbacks and `await`

Every function that has to wait for the interface, the disk or the network takes a **callback as its last argument** and calls it later, on the extension's thread, with `(value, err)`: `value` is nil when the person dismissed a question, and `err` is a message when something failed.

To write a chain of questions in order, run it inside `vireo.async` and call `vireo.await(fn, ...)`, which passes the callback for you and returns what the callback receives:

```luau
vireo.async(function()
	local index = vireo.await(vireo.window.pick, { "Words", "Lines" })
	if not index then return end
	local text = vireo.await(vireo.window.input, { prompt = "Goal" })
	vireo.window.show_message(`{index}: {text}`)
end)
```

An error inside `vireo.async` is reported like any other script error. `vireo.await` outside `vireo.async` is an error.

### Network (permission `network`)

```luau signature
vireo.http.get(url, options?, callback)
vireo.http.post(url, body, options?, callback)
```
`options` is `{ headers = { ["Accept"] = "application/json" }, timeout = 10 }` (seconds, at most 120, default 30). The callback gets `{ status, body, headers }` (header names in lower case) or `nil, err`; a response with an error status is still a response. Bodies are cut at 8 MiB. Cookies are not kept.

```luau
vireo.http.get("https://example.com/api", { timeout = 5 }, function(response, err)
	if response and response.status == 200 then print(response.body) end
end)
```

### Programs (permission `process`)

```luau signature
vireo.process.run(command, args, options?, callback)
```
Starts a program, without a shell, on this computer, in the first open folder that is on it. With only folders of other machines open there is none, and the program starts in the person's home folder, not wherever Vireo was started. `options` is `{ cwd, stdin, timeout }`: a relative `cwd` is taken from that same folder, and one inside a folder of another machine is an error, since the program does not run there. The callback gets `{ code, stdout, stderr }` (output cut at 8 MiB each) or `nil, err` when it could not start or outlived the timeout, in which case it is killed.

```luau
vireo.process.run("git", { "rev-parse", "--short", "HEAD" }, function(result)
	if result and result.code == 0 then vireo.window.set_status("rev", result.stdout) end
end)
```

### Timers

```luau signature
vireo.set_timeout(ms, handler)    -- returns a number
vireo.set_interval(ms, handler)   -- returns a number
vireo.cancel_timer(id)
```
`set_timeout` calls `handler` once after `ms` milliseconds, `set_interval` every `ms` milliseconds (at least 50), both on the extension's thread like any other handler, each call with its own time budget. `cancel_timer` stops either; a timer that already fired is not affected. An extension has at most 256 timers at once, and none can be set for longer than a day. One thread keeps the clock for an extension, started when the script sets its first timer, and it sleeps until the next is due: a timer costs nothing while it waits. If a run of an interval is still queued when the next is due, that one is skipped, so a script that is busy is not flooded.

```luau
local ticks = 0
local timer
timer = vireo.set_interval(1000, function()
	ticks += 1
	vireo.window.set_status("clock", `{ticks}s`)
	if ticks == 60 then vireo.cancel_timer(timer) end
end)
```

### Changing files (permission `files:write`)

```luau signature
vireo.workspace.write_file(path, text, callback)   -- callback(ok, err)
vireo.workspace.create_dir(path, callback)
vireo.workspace.rename(from, to, callback)
vireo.workspace.delete(path, callback)
```
These exist only for an extension that lists `files:write`. Paths are as for `read_file`: relative ones start at the first folder, and files outside the open folders also need `files:outside-project`. A path on a network share (`\\host\share`, or any other way Windows can name one, such as `\\.\UNC\host\share`) is refused before anything looks at it. Changes go through the file system of the folder that holds the path, so a folder on another machine is changed over its own connection. `write_file` writes the text as it is, with the folders above the file made as needed, replacing what is there; the file is written whole or not at all. `rename` refuses to replace a file and `delete` takes a folder with everything in it for good; neither touches an open folder or one that holds an open folder. An open editor that has no unsaved changes follows what is written to its file, as with any other program.

```luau
vireo.async(function()
	local ok, err = vireo.await(vireo.workspace.write_file, "docs/CHANGES.md", "# Changes\n")
	if not ok then vireo.window.show_message(err, "error") end
end)
```

```luau signature
vireo.workspace.apply_edit(edit, callback)   -- callback(result, err)
```
Changes several files as one edit. `edit` is `{ title = "...", preview = true, files = { { path = "Cargo.toml", edits = { ... } } } }`, each edit as for `vireo.editor.edit` (`from`, `to` and `text`, positions counted from 1) but in the positions of the file as it is on disk. A file that is open in an editor changes there, as **one undo step** of that editor, and stays unsaved; one that is not open is written through its folder's file system. With `preview = true` the person sees every change first, file by file and line by line, and may decline. The callback gets `{ applied = <files changed>, skipped = { { path, reason } } }`, or nil when the person declined. A file is skipped, and the rest still changed, when it has unsaved changes (the positions would not mean what the script read), is not text, or the edits do not fit it (a position outside the file, or edits that overlap), or, for an extension without `files:outside-project`, when it does not lie inside an open folder once links are followed: this is looked at again just before the file is read and just before it is written. An edit holds at most 1 000 files and 50 000 changes.

```luau
vireo.workspace.apply_edit({
	title = "Bump the version to 1.2.0",
	preview = true,
	files = {
		{ path = "Cargo.toml", edits = { { from = { line = 3, col = 12 }, to = { line = 3, col = 17 }, text = "1.2.0" } } },
	},
}, function(result)
	if result then vireo.window.show_message(`Changed {result.applied} files`) end
end)
```

### Watching files

```luau signature
local handle = vireo.workspace.watch(globs, function(changes) end)
handle:stop()
```
Calls the handler when files of the open folders are created, changed or deleted by anything: Vireo, another program, a checkout. `globs` is a glob or a table of them, matched against paths from each folder as `find_files` does. The handler gets a list of `{ path, kind }` with `path` absolute and `kind` one of `"created"`, `"changed"` and `"deleted"`; one call covers a burst of changes, which Vireo gathers for a moment, with one change for each path (a file that appears and goes within a burst is not told at all). Matching is done on the extension's own thread, and an extension that does not watch is never woken. On a folder of another machine changes are found by looking at the files that are open and the folders that are shown, so they arrive later and only for those.

```luau
vireo.workspace.watch({ "**/*.toml", "src/**/*.rs" }, function(changes)
	for _, change in changes do print(change.kind, change.path) end
end)
```

### Terminals and tasks (permission `process`)

```luau signature
local terminal = vireo.terminals.open(options)
terminal:send(text)
terminal:close()
```
Starts a terminal in the bottom panel. `options` is `{ name, command, args, cwd, env, show, on_output, on_exit }`: `name` is the tab's, `command` a program, or a command line for the shell, and left out it is the shell itself; `args` are added after it, quoted for the shell; `cwd` is relative to the first folder, which is where it starts by default; `env` adds environment variables; `show = false` leaves the panel as it is. `on_output(lines)` hears what the program prints, in batches and without escape sequences, as the screen shows it, and `on_exit(code)` when it ends, with its exit code when known. `send` types text, a line break pressing Enter, and `close` ends the program and closes the tab. A terminal on a folder of another machine runs there.

```luau
local build = vireo.terminals.open{
	name = "Docs", command = "mdbook", args = { "serve" },
	on_output = function(lines)
		for _, line in lines do
			if line:find("Serving on") then vireo.window.set_status("docs", "serving") end
		end
	end,
	on_exit = function() vireo.window.set_status("docs", nil) end,
}
```

```luau signature
vireo.tasks.run(name, callback)   -- callback(result, err)
```
Runs a task and tells how it ended. `name` is one the extension declares in `[[tasks]]` (as `"Run checks"`, without the extension's name) or the label of any task of the project as the task list shows it (`"cargo: build"`). It runs in the terminal panel with its output read for problems, as when the person runs it. `result` is `{ outcome = "succeeded" | "failed" | "stopped", code = <exit code or nil> }`; `err` says why there is no result: that there is no such task, or that the task could not start, as on a folder of a host that only transfers files.

```luau
vireo.async(function()
	local result = vireo.await(vireo.tasks.run, "cargo: test")
	if result and result.outcome == "failed" then vireo.window.show_message("The tests fail.", "error") end
end)
```

### Progress

```luau signature
local progress = vireo.window.progress(options)
progress:update(fields)
progress:done()
```
Shows work that goes on as a notice in the status bar, with a spinner. `options` is `{ title, cancellable, on_cancel }`. `update` takes `{ detail, fraction, title }`: what it is on, how far it is from 0 to 1 (without one the notice only says that work goes on), and a new title. A `cancellable` notice shows that a click cancels it, and calls `on_cancel` then; the script ends its work and calls `done`, which takes the notice away. A notice is also taken away when its extension is stopped or reloaded.

```luau
local progress = vireo.window.progress{ title = "Releasing", cancellable = true, on_cancel = function() cancelled = true end }
progress:update{ detail = "Bumping versions", fraction = 0.25 }
progress:done()
```

### Git (read-only)

```luau signature
vireo.git.status(callback)            -- callback(status, err)
vireo.git.branch(callback)            -- callback(name, err)
vireo.git.log(options, callback)      -- callback(commits, err)
vireo.git.tags(callback)              -- callback(names, err)
vireo.git.diff(path, callback)        -- callback(diff, err)
vireo.git.blame(path, line, callback) -- callback(commit, err)
```
Questions about the repository of the first folder, or of the file given. They run off the extension's thread, change nothing, and work for a folder on another machine whose git runs there. `err` says when there is no repository.

`status` gives `{ root, branch, detached, ahead, behind, changes }`, `changes` being `{ path, kind, staged, from }` with `kind` one of `"added"`, `"modified"`, `"deleted"`, `"renamed"`, `"untracked"`, `"typechange"` and `"conflicted"` (a file changed both staged and unstaged is listed twice). `branch` is the branch's short name, or the abbreviated commit when `HEAD` is detached. `log` takes `{ limit, since, path }` (`limit` 50 by default and at most 500; `since` is a tag, branch or commit, which lists what came after it; `path` lists the commits that changed a file instead) and gives `{ id, short_id, author, time, subject }`, newest first (a file's history has `date`, as git words it, in place of `time`). `tags` gives up to 200 names, newest first. `diff` compares a file on disk with `HEAD` and gives `{ path, hunks }`, each hunk `{ kind, old_line, old_count, new_line, new_count, removed, added }` with the lines themselves. `blame` gives `{ id, short_id, author, time, summary }` for the commit that last changed the line (from 1), or nil for a line that is not committed yet.

```luau
vireo.git.log({ since = "v1.2.0" }, function(commits)
	vireo.window.show_message(`{#commits} commits since v1.2.0`)
end)
```

### Marks in the explorer

```luau signature
vireo.explorer.decorate(marks)
vireo.explorer.clear()
```
Puts a badge and a color on files and folders in the explorer. `marks` is a table of `{ path, badge, tone, tooltip }`: `path` absolute or relative to the first folder, `badge` up to three characters drawn after the name (without one only the name is tinted), `tone` as for decorations, `tooltip` shown when the pointer rests on the badge (a mark without a `badge` only tints the name, and takes the place of the git letter when it has one). Setting replaces the extension's marks, so keep one table and set it again when things change; Vireo keeps the marks and looks them up as it draws a row, without asking the script, so the explorer scrolls as fast as ever. A mark wins over the color the explorer gives a file for its git status. At most 50 000 marks.

```luau
vireo.explorer.decorate({
	{ path = "Cargo.toml", badge = "v", tone = "info", tooltip = "Version 1.2.0" },
	{ path = "crates/core", tone = "warning" },
})
```

### Test providers

A provider adds tests of a tool Vireo does not know to the Testing view. Declare it in `extension.toml` and register it from the script:

```toml
id = "acme.lua-tests"
name = "Lua Tests"
version = "1.0.0"
main = "init.luau"

[[test_providers]]
id = "acme.lua-tests.suite"   # starts with the extension id and a dot
name = "Lua tests"            # what its tests are grouped under
debug = false                 # true when `run` handles requests to debug
```

```luau signature
vireo.testing.register(id, { discover = function(provider) end, run = function(provider, request) end, stop = function(provider, run) end })
```
`discover` lists the tests with `provider:set(tests)`, a table of nodes `{ id, name, file, line }` (a relative `file` starts at the first folder, and a `file` of a node or of a result that is outside the open folders is not used as the place of the test or of the failure unless the extension has `files:outside-project`); a node with `children` is a group and has no `id`. `run` runs the tests `request.ids` names (`request.all` is true when it is all of them) and tells how each went with `request:report(results)`, a result or a table of them as `{ id, status, took, message, file, line }` where `status` is `"running"`, `"passed"`, `"failed"` or `"skipped"`, `took` is milliseconds and `file` and `line` place a failure. A listing and a run end when their function returns, and run as `vireo.async` runs a function, so they can wait with `vireo.await` for programs and files; an error ends them and is shown in the Testing view or as a notice. `request.debug` is set when the person chose Debug (the Debug button shows for providers with `debug = true`). `stop` is told when the person stops a run. `request:output(text)` prints text for the person to read, such as what the tool wrote: the Output button of the Testing view opens it in a terminal that is read-only, and what is printed later shows there as it comes (the last run's, 1 MiB at most). Results reach the view as they are reported, so a long run fills in. The extension starts when the Testing view first lists tests (`onTests`, the default for an extension with providers). The tests are listed in the section of the folder that holds their `file`, when that is an absolute path; a test without a file, with a relative one (which starts at the first folder) or with one in no open folder is in the first folder's, and a window of remote folders lists them in theirs.

```luau
vireo.testing.register("acme.lua-tests.suite", {
	discover = function(provider)
		local files = vireo.await(vireo.workspace.find_files, "tests/**/*_test.lua")
		local tests = {}
		for _, path in files do
			table.insert(tests, { id = path, name = path:match("[^/\\]+$"), file = path })
		end
		provider:set(tests)
	end,
	run = function(provider, request)
		for _, id in request.ids do
			local result = vireo.await(vireo.process.run, "lua", { id })
			request:report{ id = id, status = result.code == 0 and "passed" or "failed", message = result.stderr }
		end
	end,
})
```

### Debugging

A script takes part in debugging with the debuggers its own manifest declares, see [Debuggers](#debuggers). The adapter does the debugging; the script fills configurations in, listens and may talk to the adapter.

```luau signature
vireo.debug.register_config_provider(type, function(config, ctx) end)
```
Fills in a configuration of the debugger `type` just before its session starts, so a configuration can leave out what only the situation knows, such as the file to run. `config` is the entry of launch.json as a table (`${workspaceFolder}` is replaced already); `ctx.type` is the debugger and `ctx.folder` the project. The function runs as `vireo.async` runs a function, so it may wait for a pick or a program with `vireo.await`. Change the table, or return another one; return `false` to give the session up, as when a pick was dismissed. A function that ends in an error shows its message instead of starting the session. Only one provider is registered for a type.

```luau
vireo.debug.register_config_provider("dart", function(config, ctx)
	if config.program then return end
	local file = vireo.editor.path()
	if not file or not file:match("%.dart$") then
		vireo.window.show_message("Open a Dart file to debug.", "warning")
		return false
	end
	config.program = file
end)
```

```luau signature
vireo.debug.on(event, function(e) end)
```
Hears about the sessions of the extension's own debuggers; nothing is delivered for the sessions of other adapters. `event` is `"started"` (`e.type`, `e.name`, `e.request` is `"launch"` or `"attach"`), `"stopped"` (`e.reason` as the adapter says it, `e.description`, `e.thread`, and where the program is: `e.file`, `e.line` and `e.column` counted from 1, left out when the code is not a file; it comes once the stack was read, a moment after the program stopped), `"terminated"` and `"event"`, an event of the adapter that Vireo has no use for itself, such as one of the adapter's own (`e.name`, `e.body`).

```luau signature
vireo.debug.stack(function(frames, err) end)
```
Reads the call stack of the stopped program: `frames` lists the frames of the thread that stopped, the top one first, each `{ id, name, file, line, column }` (`file`, `line` and `column` are nil for code that is not a file). The callback gets an error while the session is running or is not one of the extension's debuggers. It reads what Vireo has read already, so it costs no request to the adapter.

```luau
vireo.debug.stack(function(frames)
	if frames then vireo.window.show_message(frames[1].name .. " at line " .. tostring(frames[1].line)) end
end)
```

```luau signature
vireo.debug.variables(function(scopes, err) end)
```
Reads the variables of the frame the person looks at: `scopes` lists the scopes that are cheap to read, such as the locals, each `{ name, variables = { { name, value, type } } }`; the children of a variable are not read, and a scope the adapter says is expensive is left out. The callback gets an error while the session is running.

```luau
vireo.debug.variables(function(scopes)
	for _, scope in scopes or {} do
		for _, variable in scope.variables do print(scope.name, variable.name, variable.value) end
	end
end)
```

```luau signature
vireo.debug.custom_request(command, arguments, function(body, err) end)
```
Sends the adapter of the running session a request that is not part of Vireo's own use of the protocol and calls back with its answer. The session must be one of the extension's debuggers; otherwise the callback gets an error. `arguments` may be left out.

```luau
vireo.debug.start({ type = "dart", name = "Debug this file", program = vireo.editor.path() }, function(ok, err) end)
```
Starts a session with a configuration of one of the extension's debuggers, as the Run and Debug list would. The callback is told once the session started or why it did not.

### Calls between extensions

An extension offers functions to others, and one that needs them lists it under `dependencies`:

```toml
id = "acme.status"
name = "Status"
version = "1.0.0"
main = "init.luau"
dependencies = ["acme.word-count"]   # started before this extension, and the only ones it may call
```

```luau signature
vireo.extensions.export(functions)
```
Offers a table of functions. They run on the exporting extension's own thread, under its time budget, and may wait with `vireo.await` as a command does; what they return is what the caller gets.

```luau
-- in acme.word-count
vireo.extensions.export({
	count = function(text) return select(2, text:gsub("%S+", "")) end,
})
```

```luau signature
local other = vireo.extensions.get(id)
other.name(arguments..., callback)
```
Returns a table for the extension `id`, which must be among the `dependencies`, or nil when it is not installed, switched off or failed to start. Every name in the table is a function that calls the export of that name: the arguments, with a callback last that gets `(result, err)`. The two extensions have a VM each, so the call is queued for the other thread, and arguments and results cross as data: text, numbers, booleans and tables of those, never functions. An error in the function, a name that is not exported, and the exporter stopping before it answers all reach the callback as `err`.

```luau
local counter = vireo.extensions.get("acme.word-count")
if counter then
	counter.count("one two three", function(words) vireo.window.set_status("words", `{words}`) end)
end
```

An extension cannot set the badge or tools of another's view, since `vireo.views` only names the views of its own manifest. To let others do it, export a function that does:

```luau
vireo.extensions.export({ set_badge = function(count) vireo.views.set_badge("acme.inbox.main", count) end })
```

### Icons

An `icon` is the name of a Lucide icon in kebab case, such as `list-todo`, `bug` or `triangle-alert`: any icon of the [Lucide](https://lucide.dev/icons) catalog. A name that is not one draws nothing.

### Sandbox

Scripts run in Luau's sandbox: the standard libraries are read-only, `io`, `debug`, `package`, `loadstring` and the file `require` of stock Luau are absent, and `os` only offers `time`, `clock`, `date` and `difftime`. Globals a script defines are private to its extension. The `vireo` table is read-only. An error raised by an API function reaches `pcall` as an error object: use `tostring(err)` to read it.

## Language features

An extension can be a language tool: a linter, a framework helper, a smart snippet engine, a source of inline suggestions. It registers **providers** with `vireo.languages.register_*`, each for the documents a **selector** names, and Vireo asks them while the document is edited. What they answer shows in the same places and the same way as what a language server answers, merged with it: completion items in one list, hover text in one popup, quick fixes in one lightbulb, diagnostics in one Problems panel.

```luau
vireo.languages.register_hover("markdown", function(ctx)
	local word = ctx.doc.line(ctx.position.line):sub(ctx.position.col, ctx.position.col + 3)
	if word == "TODO" then
		return "**TODO** marks work that is not done."
	end
end)
```

The extension must be running to be asked: list `onLanguage:markdown` in `activation` for a provider of one language, or `onStartup` for providers of file patterns.

### Selectors

The first argument of every `register_*` says which documents the provider is for.

```luau
vireo.languages.register_hover("markdown", provider)                        -- one language
vireo.languages.register_hover({ "toml", "yaml" }, provider)                -- several
vireo.languages.register_hover({ patterns = { ".env*", "**/config/*.ini" } }, provider)
vireo.languages.register_hover({ languages = { "json" }, patterns = { "tsconfig*.json" } }, provider)
vireo.languages.register_hover("*", provider)                               -- every language
```

A language is a name as Vireo shows it, compared ignoring case. A pattern is a glob: without a `/` it is matched against the file name, with one against the whole path (written with `/` on every system). A document is selected when its language or one of the patterns matches.

### What a provider is called with and may answer

A provider is `function(ctx, reply)`. `ctx` always has `ctx.doc`, the document **as it was when the question was asked**: `doc.path`, `doc.language`, `doc.version`, `doc.text()`, `doc.line(n)` (from 1, no line break; nil past the end) and `doc.line_count()`. It also has what the kind needs: `ctx.position` (a `{ line, col }` from 1, `col` counting characters), `ctx.range` (`{ from, to }`), and for completion `ctx.trigger` and `ctx.word`. Positions the provider returns count the same way.

A provider answers in one of three ways, whichever suits it:

```luau
-- 1. Return the answer. Returning nothing, with nothing started, is "nothing to offer".
vireo.languages.register_hover("markdown", function(ctx) return "text" end)

-- 2. Call reply later, as callbacks do everywhere in the API.
vireo.languages.register_hover("markdown", function(ctx, reply)
	vireo.clipboard.read(function(text) reply("clipboard: " .. text) end)
end)

-- 3. Wait with vireo.await: the provider runs as if inside vireo.async, and what it returns is
--    the answer.
vireo.languages.register_hover("markdown", function(ctx)
	local text = vireo.await(vireo.clipboard.read)
	return "clipboard: " .. text
end)
```

What is returned is checked before Vireo uses it. A mistake names the entry and the field (`completion item 3: unknown kind "func"; expected "function", "method", ...`); it is recorded with the extension, where its row and its page show it, and the question is answered with nothing. It does not raise a notification: providers are asked all the time.

### The performance contract

Providers run on the extension's own thread, never on the interface's, under these rules:

- **A deadline for every question**, counted from the moment it was asked, so a slow provider is never waited for. Completion 150 ms, hover and signature help 300 ms, code actions, inlay hints, code lenses and folding 500 ms, definitions, references and symbols 1 s, formatting 2 s, inline completion 3 s. A provider that does asynchronous work may ask for more with `{ timeout_ms = 2000 }` as its last argument, from 50 ms to 10 s. The script is stopped when its time runs out, and the extension keeps working.
- **Stale questions are dropped.** A question is cancelled when the text changed or another replaced it. One that waited in the queue behind other work past its deadline, or after it was cancelled, is dropped without running.
- **Language servers are never held back.** Once a language server has answered, providers get 30 ms more; what they say after is left out. Without a server, a provider has its own deadline.
- **Nothing runs on every keystroke** unless the provider asked for it: completion is asked when a word starts and at its `triggers`; hover when the pointer rests; code actions when the cursor rests and when the list is opened; inlay hints, code lenses, symbols and folding when edits settle (250 ms); inline completion after a pause in typing (`delay_ms`, 250 ms by default), only for providers that registered for `typing`. A document no provider is registered for costs nothing.
- **At most 5 000 entries** of any answer are used, and text is cut at 64 KiB.

### Completion

```luau signature
vireo.languages.register_completion(selector, provider, { triggers = { "@" } })
```

Called while typing a word and after each of `triggers`. `ctx.word` is the word that ends at the cursor, `ctx.trigger` the character that asked, if one did. Returns a list of items, or `{ items = ..., incomplete = true }` when the list is only some of the matches (Vireo asks again as typing goes on). An item is a string, or:

| Field | Meaning |
| --- | --- |
| `label` | what the list shows (required) |
| `kind` | `"function"`, `"method"`, `"constructor"`, `"class"`, `"struct"`, `"enum"`, `"interface"`, `"type"`, `"module"`, `"namespace"`, `"field"`, `"property"`, `"variable"`, `"constant"`, `"enum_member"`, `"keyword"`, `"snippet"` or `"text"` |
| `detail` | a short note after the label |
| `docs` | Markdown for the panel beside the list |
| `insert`, `snippet` | what is written, and whether it has placeholders (`$1`, `${1:default}`, `${1\|a,b\|}`, `$0`) |
| `replace` | the range replaced; the word before the cursor when left out |
| `edits` | edits elsewhere made along with it, such as an import |
| `sort`, `filter` | what the list is ordered by and what typing is matched against; the label when left out |
| `preselect` | select it first when it matches |

```luau
vireo.languages.register_completion("markdown", function(ctx)
	return {
		{ label = "callout", kind = "snippet", detail = "A highlighted note",
		  insert = "> **${1|Note,Tip|}**: ${2:text}$0", snippet = true },
	}
end, { triggers = { ">" } })
```

### Hover

```luau signature
vireo.languages.register_hover(selector, provider)
```

Called when the pointer rests on a word. Returns Markdown: a string, or a list of strings. It follows what the language server says, under a divider.

```luau
vireo.languages.register_hover({ patterns = { ".env*" } }, function(ctx)
	local name = ctx.doc.line(ctx.position.line):match("^([%w_]+)=")
	if name then return "`" .. name .. "` is read by the app at startup." end
end)
```

### Definition and references

```luau signature
vireo.languages.register_definition(selector, provider)
vireo.languages.register_references(selector, provider)
```

Called by Go to Definition (F12) and Find References. Each returns a list of locations, `{ path = "...", from = pos, to = pos }`; `path` is the document itself when left out, and may be in another file, absolute or relative to the open folder. A location outside the open folders needs `files:outside-project`, as reading that file would, and one on a network share or with `..` in its path is left out. One definition is gone to at once, several are listed to pick from; what a language server says goes first.

```luau
vireo.languages.register_definition("markdown", function(ctx)
	local target = ctx.doc.line(ctx.position.line):match("%[%[(.-)%]%]")
	if target then
		return { { path = target .. ".md", from = { line = 1, col = 1 } } }
	end
end)
```

### Document symbols

```luau signature
vireo.languages.register_symbols(selector, provider)
```

Returns the outline of the document, which breadcrumbs, Go to Symbol in Editor and the outline list: `{ name, kind, from, to, name_range, children }`, where `from` and `to` span the whole symbol and `name_range` is where going to it lands. `kind` is `"file"`, `"module"`, `"namespace"`, `"package"`, `"class"`, `"method"`, `"property"`, `"field"`, `"constructor"`, `"enum"`, `"interface"`, `"function"`, `"variable"`, `"constant"`, `"string"`, `"number"`, `"boolean"`, `"array"`, `"object"`, `"key"`, `"null"`, `"enum_member"`, `"struct"`, `"event"`, `"operator"` or `"type_parameter"`.

```luau
vireo.languages.register_symbols("markdown", function(ctx)
	local symbols = {}
	for number = 1, ctx.doc.line_count() do
		local title = ctx.doc.line(number):match("^#+%s+(.*)")
		if title then
			table.insert(symbols, { name = title, kind = "string", from = { line = number, col = 1 } })
		end
	end
	return symbols
end)
```

### Code actions

```luau signature
vireo.languages.register_code_actions(selector, provider)
```

Called when the cursor rests (it lights the lightbulb) and when Ctrl+. or the bulb opens the list. `ctx.range` is the selection. Returns actions: `{ title, kind, edits, files, command, args, preferred }`. `kind` is `"quickfix"` (the default), `"refactor"` or `"source"`. `edits` are made together as one undo step, in the text the question was asked about; if it changed meanwhile, nothing is made. `files` changes other files, `{ path, edits }` for each, with the edits in the positions of the file as it is on disk: it needs the `files:write` permission, the person sees every change in a preview before anything is made, an open file with unsaved changes is left out and said so, and the document the action was asked for is changed with `edits`, not here. Open files change in their editors, one undo step each. `command` is a command of the extension that runs after the edits and gets `args` as `ctx.args`. An action needs `edits`, `files` or a `command`.

```luau
vireo.languages.register_code_actions("markdown", function(ctx)
	local line = ctx.doc.line(ctx.range.from.line)
	if line:find("%s+$") then
		return { { title = "Remove trailing spaces", preferred = true,
			edits = { { from = { line = ctx.range.from.line, col = #line:gsub("%s+$", "") + 1 },
				to = { line = ctx.range.from.line, col = #line + 1 }, text = "" } } } }
	end
end)
```

### Diagnostics

```luau
local lint = vireo.diagnostics.create("markdown-lint")
lint.set(path, items)    -- replaces what the collection reports for the file
lint.clear(path_or_nil)  -- nil: every file
```

A collection is a named set of problems. They are underlined in the editors that have the file open, listed in the Problems panel with those of language servers and tasks, and counted in the status bar. An item is `{ from, to, message, severity, source, code, fixes }`: `severity` is `"error"` (the default), `"warning"`, `"info"` or `"hint"`; `source` names the check (the collection's name when left out); `fixes` are `{ title, edits }` and appear in the lightbulb and Ctrl+. for the lines they are on. Positions are of the text the script read: when `path` is the active editor, Vireo knows which version that was and moves the diagnostics through the edits made since.

Lint when the text settles, not on every keystroke. `change` fires 300 ms after typing pauses, with at most one waiting:

```luau
local lint = vireo.diagnostics.create("markdown-lint")

local function check()
	local path, count = vireo.editor.path(), vireo.editor.line_count()
	if not path or not count or vireo.editor.language() ~= "Markdown" then return end
	local items = {}
	for number = 1, count do
		local line = vireo.editor.line(number) or ""
		local at = line:find("%s+$")
		if at then
			table.insert(items, {
				from = { line = number, col = at }, to = { line = number, col = #line + 1 },
				message = "Trailing spaces", severity = "warning",
				fixes = { { title = "Remove them", edits = { { from = { line = number, col = at },
					to = { line = number, col = #line + 1 }, text = "" } } } },
			})
		end
	end
	lint.set(path, items)
end

vireo.on("open", check)
vireo.on("change", check)
vireo.on("save", check)
```

What an extension reports is removed when it is switched off or reloaded.

### Formatting

```luau signature
vireo.languages.register_formatter(selector, provider)
vireo.languages.register_range_formatter(selector, provider)
```

Used by Format Document, format on save and, with a range formatter, Format Selection and format on paste. `ctx.options` is `{ tab_size, insert_spaces }`. Return the edits to make, or the whole document as it should be: Vireo works out the smallest edits from it, so cursors and marks stay where they were. Everything is applied as one undo step. `ctx.range` is the range to format for a range formatter; without one, a document formatter's answer is used for the lines of the selection that it changes.

Which formatter formats a file follows the setting `format.formatter`: `auto` picks Vireo's own formatter where there is one, then the language server, then an extension's; `extension` picks the extension's over the others. Set it for one language in a `"[language]"` block.

```luau
vireo.languages.register_formatter("toml", function(ctx)
	local lines = {}
	for number = 1, ctx.doc.line_count() do
		lines[number] = ctx.doc.line(number):gsub("%s*=%s*", " = ")
	end
	return table.concat(lines, "\n")
end)
```

### Inlay hints

```luau signature
vireo.languages.register_inlay_hints(selector, provider)
```

Text shown inside the code, for the lines in `ctx.range`. Returns `{ at = pos, label, kind, pad_left, pad_right }`; `kind` is `"type"`, `"parameter"` or `"other"`. They follow the hints of the language server and the setting `editor.inlay_hints`.

```luau
vireo.languages.register_inlay_hints({ patterns = { "*.css" } }, function(ctx)
	local hints = {}
	for number = ctx.range.from.line, ctx.range.to.line do
		local line = ctx.doc.line(number) or ""
		for column, hex in line:gmatch("()#(%x%x%x%x%x%x)") do
			table.insert(hints, { at = { line = number, col = column }, label = "rgb", kind = "other", pad_right = true })
		end
	end
	return hints
end)
```

### Code lenses

```luau signature
vireo.languages.register_code_lens(selector, provider)
```

Clickable text in a row of its own above the line of a declaration, small and muted, lined up with the code, with a dot between the titles of one line. Returns `{ line, title, command, args }`; several titles on one line are written side by side. A click runs `command`, a command of the extension, with `args` as `ctx.args`. A title without a command is only text. The row is a block row like those of [Rows between lines](#rows-between-lines), so the code below it moves down when the lenses arrive; the line at the top of the view stays where it is, and lenses stay on their lines as the text is edited until the provider answers again.

```luau
vireo.commands.register("acme.lens.run", function(ctx)
	vireo.window.show_message("Run " .. ctx.args.name)
end)

vireo.languages.register_code_lens("markdown", function(ctx)
	local lenses = {}
	for number = 1, ctx.doc.line_count() do
		local name = ctx.doc.line(number):match("^## (.*)")
		if name then
			table.insert(lenses, { line = number, title = "Run", command = "acme.lens.run", args = { name = name } })
		end
	end
	return lenses
end)
```

### Signature help

```luau signature
vireo.languages.register_signature_help(selector, provider)
```

Asked after `(` and `,`, and after each of the `triggers` it names, such as `{ triggers = { "<" } }`. Returns the signature of the call around the cursor: a string, or `{ label, parameters, active }` where `parameters` lists the parts of `label` and `active` (from 1) is the one being typed, which is drawn bold.

```luau
vireo.languages.register_signature_help("markdown", function(ctx)
	return { label = "link(text, target)", parameters = { "text", "target" }, active = 1 }
end)
```

### Inline completion

```luau signature
vireo.languages.register_inline_completion(selector, provider, { trigger = "typing", delay_ms = 250 })
```

Ghost text at the cursor: Tab writes it, Escape or any edit or move takes it away. Return text, or `{ text }`. The first line of a suggestion is shown after the cursor and the others in rows below the line of the cursor, dimmed and in full (twelve rows at most, the last saying how many lines are left out), so all of it can be read before Tab writes it; a suggestion that starts with a line break is shown entirely in the rows below. By default it is asked after a pause in typing (`delay_ms`); with `trigger = "manual"` only when the key is pressed (Alt+\, Editor: Show Inline Suggestion). `ctx.automatic` tells which. Nothing is asked while the completion list is open or with several cursors. A provider that fetches suggestions from a service should use `vireo.await` and ask for a longer `timeout_ms`.

```luau
vireo.languages.register_inline_completion("markdown", function(ctx)
	local line = ctx.doc.line(ctx.position.line)
	if line:sub(1, ctx.position.col - 1) == "- [" then
		return " ] "
	end
end, { delay_ms = 150 })
```

### Folding

```luau signature
vireo.languages.register_folding(selector, provider)
```

Returns `{ from = line, to = line }` pairs: the first line stays visible when the rest folds. They join the ranges of the language server.

```luau
vireo.languages.register_folding("markdown", function(ctx)
	local folds, start = {}, nil
	for number = 1, ctx.doc.line_count() do
		local fence = ctx.doc.line(number):find("^```")
		if fence and not start then start = number
		elseif fence then table.insert(folds, { from = start, to = number }); start = nil end
	end
	return folds
end)
```

### Snippets

An extension can ship snippets for a language, offered in completion as items of kind snippet. They are declared in the manifest and written in a TOML file of their own:

```toml
[[snippets]]
language = "Markdown"
path = "snippets/markdown.toml"
```

```toml snippets
[[snippet]]
name = "Callout"                # shown beside the prefix when there is no description
prefix = "callout"              # what is typed to get it: one word, or a list of them
description = "A highlighted note"
body = """
> **${1|Note,Tip,Warning|}**: ${2:text}
$0"""                           # a text, or a list of lines
```

The body is written as snippets are everywhere in Vireo: `$1` and `${1:default}` are the places the cursor visits with Tab, `${1|a,b|}` offers a choice, `$0` is where it ends, and variables such as `$TM_FILENAME`, `$TM_SELECTED_TEXT`, `$CLIPBOARD` and `$LINE_COMMENT` stand for what they name. Mistakes in the file, with their line, stop the extension from loading and are shown by `vireo ext check`.

## Views

An extension can add its own views to the sidebar, each with a button on the view rail, or to the bottom panel, each a tab. It does not draw them: it describes them, in Luau, as a tree of a few elements, and Vireo draws that tree with the widgets of its own views. A view therefore follows the theme and the zoom, scrolls, folds, takes the keyboard and opens its menus exactly like the ones Vireo ships, and a script can never hold up the window: the script runs on its own thread, Vireo draws what it last described, and a view whose script is slow shows a quiet placeholder until it has something to show.

A view needs three things: a `[[views]]` entry in `extension.toml`, a render function registered for it, and the elements the function returns.

```luau
local ui = vireo.ui
local clicks = 0

vireo.views.register("acme.clicker.main", function(view)
	return {
		ui.section{ title = "Clicks", count = clicks,
			ui.button{ label = "Click me", style = "primary", on_click = function()
				clicks += 1
			end },
		},
	}
end)
```

`vireo.views.register(id, render)` names a view declared in the manifest; an id that is not declared, or that is registered twice, is an error. The extension starts the first time the view is shown (`onView:<id>`, which is the default activation), and Vireo calls `render(view)` then.

**Describing is not drawing.** `render` returns the tree and Vireo compares it with the one it has. If nothing differs it does nothing; if a few rows differ only those are measured and drawn again, and the scroll position stays. Rows are matched by their `key`, so give rows a stable key (a path, an id), never their position.

**When `render` runs again.** After any function of the view has run (a click, a typed letter, a switch), and when the script calls `view:refresh()`, for instance from an editor event:

```luau
vireo.on("save", function() view:refresh() end)
```

`view` is the table `render` is called with. It has `view.id`, `view:refresh()`, `view:set_badge(count)` and `view:render(tree)`, which hands over a tree directly instead of returning it, for a script that has one ready outside `render`:

```luau
vireo.on("save", function(event)
	view:render(ui.text("Last saved: " .. event.file))
end)
```

`view:set_badge(n)` puts a count on the view's icon on the rail, and `view:set_badge(nil)` takes it away. It is shown even while the view is not, for an extension that is already running:

```luau
view:set_badge(#unread)
```

### Header tools and badges

The header of a view holds its title, and beside it a few icon buttons, which are the tools of the view. The manifest declares tools that run a command; a script can set others in their place, which run its own functions. A view in the sidebar shows them where Vireo's own views show theirs, and a view in the panel before the buttons that maximize and close it; the ones that do not fit go behind a `…` menu.

```luau signature
vireo.views.set_tools(id, tools)
```
Sets the tools of the view `id`, a table of up to 8 of `{ icon, tooltip, on_click, disabled }`. Give `on_click` to run a function, or `command` to run a command, one of the extension's or one of Vireo's; `disabled` dims the button. `nil` puts back the tools the manifest declares. A function runs like that of a button in the view, so the view is drawn again after it. `view:set_tools(tools)` does the same for the view it is called on.

```luau
vireo.views.set_tools("acme.clicker.main", {
	{ icon = "refresh-cw", tooltip = "Refresh", on_click = function() scan() end },
	{ icon = "trash-2", tooltip = "Clear", command = "acme.clicker.clear", disabled = #items == 0 },
})
```

```luau signature
vireo.views.set_badge(id, count)
```
Puts `count` on the icon of the view `id` on the rail, or after the title of its tab in the panel; `nil` takes it away. It needs no render function and no view on screen, so an extension that starts with `onStartup` can show what is waiting before anyone opens the view:

```luau
vireo.views.set_badge("acme.inbox.main", #unread)
```

### Elements

Every element is made by a helper of `vireo.ui`, which takes one table and returns it. Fields a script leaves out take their default. What an element holds goes in its array part, or in the field named below, whichever reads better. A string among the elements is a paragraph, and `false` leaves a place empty, so `show_hint and ui.text("...")` works. An element without a `key` is keyed by its position; give a `key` to every element that can come and go.

| Helper | Is for |
| --- | --- |
| `ui.section` | a titled group that can fold away |
| `ui.list` and `ui.row` | rows, flat or nested as a tree |
| `ui.text` | a paragraph |
| `ui.button` | something to press |
| `ui.link` | an action in a line of its own, drawn as a link |
| `ui.input` | a text field, or a search field |
| `ui.toggle` | an on/off switch |
| `ui.select` | a choice of one among a few values |
| `ui.progress` | a bar that fills |
| `ui.empty` | what to say when there is nothing to show |
| `ui.divider` | a thin line between two groups |
| `ui.table` | rows and columns that scroll, sort and select |
| `ui.markdown` | markdown, drawn as the preview draws it |
| `ui.code` | a block of highlighted code |
| `ui.image` | a PNG, JPEG or SVG |
| `ui.chart` | a line, area, bar or spark chart |
| `ui.tabs` | pill tabs, each with something to show |
| `ui.stack`, `ui.columns`, `ui.split` | laying elements out: in a line, side by side, in two panes |
| `ui.field` and `ui.form` | a control with a label and a message; fields laid out as a form |
| `ui.badge`, `ui.kbd`, `ui.span` | small things for a line of text |
| `ui.stat` | a number that matters, with a label |

```luau
vireo.ui.section(props)   vireo.ui.list(props)     vireo.ui.row(props)
vireo.ui.text(props)      vireo.ui.button(props)   vireo.ui.link(props)
vireo.ui.input(props)     vireo.ui.toggle(props)   vireo.ui.select(props)
vireo.ui.progress(props)  vireo.ui.empty(props)    vireo.ui.divider()
vireo.ui.table(props)     vireo.ui.markdown(props) vireo.ui.code(props)
vireo.ui.image(props)     vireo.ui.chart(props)    vireo.ui.tabs(props)
vireo.ui.stack(props)     vireo.ui.columns(props)  vireo.ui.split(props)
vireo.ui.field(props)     vireo.ui.form(props)     vireo.ui.badge(props)
vireo.ui.kbd(keys)        vireo.ui.span(props)     vireo.ui.stat(props)
```

A view returns one element or a table of them, top to bottom. Icons are Lucide names such as `"file"` or `"folder-open"`, any icon of [lucide.dev](https://lucide.dev/icons); a name that is not one draws nothing.

#### ui.section

```luau
ui.section{
	key = "pinned", title = "Pinned", icon = "pin", count = 3,
	collapsed = false,   -- starts folded; what the person did wins afterwards
	foldable = true,     -- false: a plain heading
	actions = { { icon = "list-x", tooltip = "Forget all", on_click = forget_all } },
	children = { ui.list{ ... } },   -- or the array part
}
```

The header shows the title, the count at its end, and the `actions` as buttons while the pointer is on it. Clicking the header folds the section.

#### ui.list and ui.row

```luau
ui.list{
	key = "files",
	selected = "src/main.rs",            -- the key of the row that starts selected
	multiple = true,                     -- Ctrl and Shift select several rows
	on_select = function(key, keys) end, -- the selection changed; the cursor is on the row `key`
	on_move = function(keys, target, place) end,  -- rows were dragged; place is "before" or "after"
	rows = {                             -- or the array part: ui.list{ row_a, row_b }
		ui.row{
			key = "src/main.rs",             -- unique in the list, at any depth
			label = "main.rs",
			description = "src",             -- smaller, muted, cut off first
			icon = "file",
			badge = "2",                     -- a short word or number in a pill
			tone = "warning",                -- "plain" "accent" "info" "success" "warning" "error" "muted"
			on_click = function(key, keys) end,  -- clicked, or Enter pressed on it
			actions = { { icon = "pin", tooltip = "Pin", on_click = function(key, keys) end } },
			menu = {                         -- a right click, or Shift+F10 or the Menu key; "-" is a separator
				{ label = "Open", icon = "file", on_click = function(key, keys) end },
				"-",
				{ label = "Forget", icon = "x", danger = true, on_click = function(key, keys) end },
			},
			children = { ui.row{ ... } },    -- makes the row a branch
			open = true,                     -- a branch starts open
		},
	},
}
```

A list is virtualized: ten thousand rows cost what the rows in sight cost. Every function of a row receives the row's `key`, so one function can serve every row. Selecting, opening and closing are done by Vireo with the keys of its other trees: Up and Down move, Right opens a branch or steps into it, Left closes it or steps out, Enter and Space do what a click does.

**Several rows.** A list with `multiple = true` selects several rows the way the explorer does: Ctrl+click adds a row or takes it out, Shift+click and Shift+Up or Down select everything from where the selection started, and Ctrl+A selects the whole list. The second argument of every function of a row is `keys`, the keys of all the rows selected with it, in the order of the list: a menu entry or a button on a selected row acts on all of them, and on any other row, which becomes the selection first, on that row alone. In a list without `multiple`, `keys` holds the one key. A Ctrl or Shift click only changes the selection, it is not a click on the row, and so does not run `on_click`.

```luau
menu = { { label = "Forget", danger = true, on_click = function(key, keys)
	for _, each in keys do forget(each) end
end } }
```

**The context menu** of a row opens with a right click, and with Shift+F10 or the Menu key on the row the cursor is on, under that row, with its first entry selected.

**The keyboard** means the same in every list and table of a view: in the view's own list, in a list inside a column, a split or a tab, in a branch that opens, and in a table. Up and Down move the cursor, Home and End go to the first and last row, Right and Left open and close a branch, or step into its first child and out to its parent, Enter and Space run what a click does, Shift with Up or Down extends the selection of a list that has `multiple`, and Ctrl+A selects all of it. The cursor moves within the list or table it is in; a view whose first thing is a table or a list in a column starts it on the first row of that.

**Moving rows.** A list with an `on_move` function can be reordered by dragging: rows, and all the rows selected with the one picked up, are dropped on a row of the list, and a line in the accent color shows where they would land, above that row or below it. The function is called with their keys, the key of the row they were dropped on, `"before"` or `"after"` as the line said, and the key of the list they came from. It is the script that reorders its data and describes the list again; nothing moves until it does.

```luau
on_move = function(keys, target, place, from)
	order = reorder(order, keys, target, place == "after")
end
```

**Moving rows between lists.** Lists that give the same `group` take rows from one another, as the columns of a board do. The function of the list the rows are dropped in is called, with the key of the list they came from last; the `from` of a list that is not in a group is its own key. An empty list that can be dropped on shows a dashed place for it, and then `target` is `nil` and `place` is `"after"`.

```luau
ui.list{ key = "doing", group = "cards", on_move = function(keys, target, place, from)
	move_cards(from, "doing", keys, target, place == "after")
end, rows = cards_of("doing") }
```

`children` is a table of rows, or a function that returns one. A function is called **only when the row is opened**, and the row shows a spinner until its rows arrive, so a huge tree can be read as it is explored:

```luau
ui.row{ key = path, label = name, children = function() return rows_of(path) end }
```

An open lazy row is read again each time the view is drawn, so what `children` returns follows the data; a row that is closed forgets its children.

#### ui.text

```luau
ui.text("Plain words.")
ui.text{ content = "Saved **3** files to `out/`.", markdown = true, tone = "muted" }
```

With `markdown = true` the text may use `**bold**`, `_italic_` and `` `code` ``, and nothing else; a marker with no partner stays as written. Text wraps. For anything bigger, use [`ui.markdown`](#uimarkdown).

**Links and other things in a line.** Give the words and the elements as the array part of the text, in the order they are read: strings, `ui.link`, `ui.badge`, `ui.kbd` and `ui.span`. They flow and wrap together like words.

```luau
ui.text{ "Run ", ui.link{ label = "the build", on_click = build }, " or press ", ui.kbd("Ctrl+Shift+B"),
	", then look for ", ui.badge{ label = "3 errors", tone = "error" }, ".", tone = "muted" }
ui.text{ "This is ", ui.span{ "important", bold = true, tone = "warning" }, " and so is ", ui.span{ "this", code = true } }
```

`ui.span{ "words", bold = true, italic = true, code = true, tone = "warning" }` styles a stretch of words; `tone` is any of the tones of [`ui.row`](#uilist-and-uirow).

#### ui.button

```luau
ui.button{ label = "Scan", icon = "refresh-cw", style = "primary", disabled = scanning, on_click = scan }
```

`style` is `"primary"` (the one thing to do), `"secondary"` (the default) or `"ghost"`.

#### ui.link

```luau
ui.link{ label = "Open the log", icon = "scroll-text", disabled = not has_log, on_click = open_log }
```

An action in a line of its own, drawn as a link with the accent color: for what leads somewhere, where a button says what to do. To run a command of Vireo, call `vireo.commands.run` in `on_click`.

#### ui.input

```luau
ui.input{
	key = "filter", search = true, placeholder = "Filter files",
	value = filter,                              -- optional
	on_change = function(text) filter = text end,
	on_submit = function(text) run(text) end,    -- Enter
}
```

Without `value` the field keeps what the person types and the script only hears about it. With `value` the script owns the text: set it and the field shows it. Vireo never overwrites a field while the person's latest typing is still on its way to the script, so a field does not jump back while it is typed in.

#### ui.toggle

```luau
ui.toggle{ key = "grouped", label = "Group by language", value = grouped, on_change = function(on) grouped = on end }
```

#### ui.select

```luau
ui.select{
	key = "mode", placeholder = "Mode", value = mode,
	options = { "fast", "careful", { value = "x", label = "Experimental" } },
	on_change = function(value) mode = value end,
}
```

#### ui.progress

```luau
ui.progress{ value = 0.4, label = "Indexing" }    -- 0 to 1
ui.progress{ label = "Waiting for the server" }    -- no value: a quiet loading note
```

#### ui.empty

```luau
ui.empty{
	icon = "inbox", title = "Nothing here yet", hint = "Open a file to start.",
	action = { label = "Open file", icon = "file", on_click = open },
}
```

#### ui.divider

```luau
ui.divider()
```

### Tables, text and pictures

#### ui.table

```luau
ui.table{
	key = "files",
	columns = {
		"name",                                   -- a column is a key, or a table
		{ key = "size", title = "Size", width = 90, align = "end", sortable = true },
		{ key = "modified", title = "Modified", sortable = true },
	},
	rows = {
		{ key = "a", name = "main.rs", size = 4096, modified = "today" },
		{ key = "b", name = { text = "lib.rs", icon = "file-code", tone = "accent" }, size = 1024 },
	},
	sort = { column = "size", descending = true },   -- how it starts; the person's choice wins
	height = "fit",           -- "fit" (the default), "fill" or a number of pixels
	multiple = true,
	empty = "No files match.",
	on_select = function(key, keys) end,
	on_click = function(key, keys) end,
	on_sort = function(column, descending) end,
	menu = { { label = "Open", on_click = function(key, keys) end } },
}
```

A row is a table with a `key`, unique in the table, and a value for each column under the column's key. A value is text, a number (shown whole, or with at most two decimals), a switch (shown as Yes or No), or a table `{ text, tone, icon, badge = true, value }`: `badge` draws the text in a pill, and `value` is the number the cell sorts by when its text is not the number. A row's own `tone` tints all its text. A column without a `width` shares the room that is left.

A table is virtualized: ten thousand rows cost what the rows in sight cost, and sorting is done by Vireo from the words or numbers of the cells, without calling the script. A column with `sortable = true` sorts when its heading is clicked: ascending, descending, then as the script has it; `on_sort` hears it with the key of the column and whether it is descending. `height = "fit"` is as tall as the rows, up to about a dozen, and scrolls beyond that; `"fill"` takes all the room of the pane it is in.

Selecting works as in a [list](#uilist-and-uirow) with the pointer: a click selects, Ctrl and Shift select several in a table with `multiple`, and `menu` opens on a right click. The functions get the key of the row and the keys of all that are selected with it.

#### ui.markdown

```luau
ui.markdown{ content = "# Notes\n\nSee [the guide](docs/guide.md) or [run it](command:acme.notes.run).\n" }
ui.markdown("A paragraph with a [link](https://example.com).")
```

Markdown as the markdown preview draws it: headings, lists, tables, task lists, quotes and alerts, code blocks with their colors, images that are files of the project. A link to a web address opens in the browser, `command:<id>` runs a command of the extension or of Vireo, and a path opens that file of the project in a tab. With `on_link = function(url) end` set, every link goes to that function and Vireo follows none itself; without it, any link that Vireo does not follow is ignored. A `command:` link can run only a command of the extension that owns the view, or a command of Vireo that the extension may run.

#### ui.code

```luau
ui.code{ content = "fn main() {\n    println!(\"hi\");\n}", language = "Rust" }
ui.code{ content = snippet, language = "Rust", line_numbers = true, first_line = 42 }
```

A block of code, highlighted with the colors of the editor and read-only. `language` is a name Vireo knows, such as `"Rust"` or `"Python"`; without one the code is plain. `line_numbers = true` numbers the lines in a muted column that is not part of what is selected or copied, from 1 or from `first_line`, which also numbers the lines by itself: use it for an excerpt of a file.

#### ui.image

```luau
ui.image{ src = "assets/logo.svg", width = 96, alt = "The logo" }   -- a file of the extension folder
ui.image{ src = "project:docs/screenshot.png" }                      -- a file of the project
ui.image{ svg = [[<svg viewBox="0 0 10 10"><circle cx="5" cy="5" r="4"/></svg>]] }
ui.image{ data = png_in_base64 }                                     -- PNG or JPEG bytes as base64
```

Give exactly one of `src`, `svg` and `data`. A `src` is a relative path with `/` separators that stays inside its folder, links included. An image that cannot be read shows its `alt`. `width` and `height` are in pixels at a zoom of one; the image is never wider than the room it has. A click on an image toggles between that and its own size, which scrolls sideways when it is wider than the room, so a screenshot can be read; `zoom = false` leaves the click out for an image that is only decoration.

#### ui.chart

```luau
ui.chart{ type = "line", values = { 3, 5, 4, 8, 9, 7 }, labels = { "Mon", "Tue", "Wed", "Thu", "Fri", "Sat" } }
ui.chart{
	type = "bar", height = 180, unit = "%",
	labels = { "Rust", "Luau", "Docs" },
	series = {
		{ name = "Before", values = { 40, 20, 10 }, tone = "muted" },
		{ name = "After", values = { 62, 35, 18 } },
	},
}
ui.chart{ type = "spark", values = recent_counts }
```

`type` is `"line"` (the default), `"area"`, `"bar"` or `"spark"`, which has no axes and is the size of a word. Give `values` for one series, or `series` for several, each with a `name`, its `values` and a `tone` (the accent, then the others in turn, when it is left out). `min` and `max` fix the vertical axis, `unit` follows its numbers, `height` is in pixels. Everything is drawn in the colors of the theme with no animation, up to 10,000 points a series.

#### ui.stat

```luau
ui.stat{ label = "Open issues", value = "42", delta = "-6 this week", tone = "success", spark = { 50, 49, 47, 48, 44, 42 } }
```

A number that matters: a quiet label, the value large, a `delta` tinted by `tone`, a `hint` under it and a `spark` beside it.

#### ui.badge and ui.kbd

```luau
ui.badge{ label = "beta", tone = "warning", icon = "flask-conical" }
ui.kbd("Ctrl+Shift+P")
```

A badge is a short word or number in a pill, tinted by `tone`. `ui.kbd` draws the keys as keys: written as people read them, joined by `+`, with chords separated by spaces. Both stand alone or inside a [paragraph](#uitext).

### Layout

Elements go top to bottom. These put them somewhere else. Each takes its elements as its array part, or as `children`.

#### ui.stack

```luau
ui.stack{ horizontal = true, gap = 8, wrap = true, align = "center", padding = 12,
	ui.button{ label = "Run" }, ui.badge{ label = "3" }, ui.text("Ready") }
```

A line of elements: one under the other, or with `horizontal = true` side by side. `gap` and `padding` are in pixels from 0 to 64 (a gap of 8 by default); `wrap` lets a horizontal stack continue below; `align` is `"start"`, `"center"` or `"end"` across the line, `"center"` for a horizontal stack, as a toolbar is, and `"start"` for a column. Each element of a horizontal stack takes the room it needs.

#### ui.columns

```luau
ui.columns{ gap = 16, weights = { 2, 1, 1 }, board_column("todo"), board_column("doing"), board_column("done") }
```

Elements side by side that share the width, each as wide as its `weight` says compared with the others (1 when left out). Put several things in a column with a `ui.stack`.

#### ui.split

```luau
ui.split{ direction = "horizontal", size = 260, min = 160, ui.stack{ files }, ui.stack{ editor } }
ui.split{ direction = "vertical", share = 0.3, top, bottom }
```

Two panes with a divider the person drags (a double click puts it back). `direction` is `"horizontal"` for panes side by side, the default, or `"vertical"`. The first pane starts at `size` pixels, or at `share` of the whole (a number between 0 and 1), and neither pane is smaller than `min` pixels. Give the two panes as the array part, or as `first` and `second`.

#### ui.tabs

```luau
ui.tabs{ key = "main", selected = current, on_change = function(key) current = key end, tabs = {
	{ key = "files", label = "Files", icon = "files", badge = 12, content = files_view() },
	{ key = "log", label = "Log", content = { ui.text("..."), log_list } },
} }
```

Pill tabs, as Vireo's own. A tab has a `key`, a `label`, an optional `icon` and `badge`, and its `content`: an element or a table of them. Every tab is described each time; build only what is cheap, or what the tab needs once it is selected. Without `selected` the person's last choice is kept; with it the script owns the choice, and `on_change` hears the key of the tab clicked.

#### Pages that fill their tab

A [page](#pages) whose tree is just one `ui.split`, `ui.columns`, `ui.stack` or `ui.tabs` fills its tab, and each pane of it scrolls by itself, so tools, dashboards with a fixed header and editors with side panels need no sizes. Any other page scrolls as a whole, as a view does.

### Forms

#### ui.field and ui.form

```luau
ui.form{
	ui.field{ label = "Name", required = true, error = name_error, hint = "Shown in the tab.",
		ui.input{ key = "name", value = name, on_change = function(text) name = text end } },
	ui.field{ label = "Kind", ui.select{ key = "kind", options = { "board", "list" }, value = kind } },
	actions = { ui.button{ label = "Create", style = "primary", on_click = create } },
}
```

A `ui.field` puts a label above any control (an input, a select, a toggle or anything else), with a `hint` quietly under it; the `error` takes the hint's place in the color of errors with an icon, and `required` marks the label. A `ui.form` lays fields out with comfortable gaps and a limited width, and puts its `actions`, which are buttons, at the end. Checking the values is the script's: describe the form again with the messages.

### What a script cannot do

An element is a plain table: no styles, colors, sizes or custom drawing, so every view has Vireo's own look. A render may hold at most 200,000 elements nested at most 32 deep, and text is cut at 64 KiB; give rows lazy `children` instead of building a whole tree. A mistake in a tree (an element that is not from `vireo.ui`, two rows with one key, a `label` that is not a string) does not raise a notification: the view says what is wrong, in the script's own words, with a button to try again.

## Pages

A page is a tab of the editor area that an extension fills: a dashboard, a board, a tool. It is described with the same elements as a view, drawn by the same code and updated the same way (the script runs on its own thread, Vireo draws what it last described and compares trees, so nothing moves that did not change), and it has everything a tab has: it can be split, dragged, pinned, and it comes back with the session. A view lives in the sidebar or the panel and is for glancing; a page has the room for the work.

```toml
id = "acme.pulse"
name = "Project Pulse"
version = "1.0.0"
main = "init.luau"

[[pages]]
id = "acme.pulse.dashboard"
title = "Project Pulse"
icon = "activity"
```

```luau
vireo.pages.register("acme.pulse.dashboard", function(page)
	return ui.columns{
		ui.stat{ label = "Files", value = tostring(#files) },
		ui.chart{ type = "bar", values = counts },
	}
end)
```

```luau signature
vireo.pages.register(id, render, options?)
```
Says what a page declared in `extension.toml` shows. `render(page)` is called when the tab is first drawn and after anything done in it, as for a view; `page` is the same table a view's render function receives, with `page.id`, `page:refresh()`, `page:render(tree)` and the members below. `options` is `{ on_close }`, see below.

```luau signature
vireo.pages.open(id, options?)
```
Opens the page in a tab, or brings its tab forward. The palette lists each declared page as `<extension name>: <title>`, so people can open it without a command; `open` is for a command, a button or an event of your own. `options` is `{ title, icon, instance, render, on_close }`:

- `title` and `icon` replace those of the manifest for this tab.
- `instance` makes the tab one of several of the page, such as one for each file or name: the tabs share the render function and are told apart by this text, which `page.instance` returns.
- `render` makes a page the manifest does not declare. Its id starts with the extension's, and it is not restored with the session.
- `on_close(page)` runs when a tab of the page is closed, whether the person closed it or the script did with `page:close()`: it is the place to stop what the page started, or to remember that it is closed. It is the same function for every tab of the page, and `page.instance` tells which; a page opened again without `on_close` keeps the one it had. A tab that was restored and has not been drawn yet has nothing to tell. The page's `document` is gone by then.

```luau
vireo.commands.register("acme.pulse.open", function()
	vireo.pages.open("acme.pulse.dashboard")
end)

for _, folder in vireo.workspace.folders() do
	vireo.pages.open("acme.pulse.folder", { instance = folder, title = folder, render = render_folder })
end
```

What `page` has besides what a view's table has:

| Member | Is |
| --- | --- |
| `page.instance` | the instance of this tab, or nil |
| `page:set_title(text)`, `page:set_icon(name)` | change the tab |
| `page:close()` | close the tab |
| `page.document` | the file the page edits, see [Custom editors](#custom-editors); nil for a page that is not an editor |

Pages declared in the manifest are restored where they were when Vireo starts again, the extension starting when its page is first drawn, as for a view; until it has drawn, the tab shows a quiet placeholder.

**Performance.** A page costs nothing before it is opened. After that it costs what a view does: the script's time is on its own thread under the usual limits, and the window only ever sees finished trees, compared against the last one.

## Web pages

When the elements are not enough, a page can be a web page of the extension's own, shown in a tab by the web view of Vireo's browser. It needs the `webview` permission, and the web view starts only when such a tab is opened.

```toml
id = "acme.graph"
name = "Graph"
version = "1.0.0"
main = "init.luau"
permissions = ["webview"]

[[pages]]
id = "acme.graph.view"
title = "Graph"
webview = "web/index.html"
```

```luau
vireo.webview.register("acme.graph.view", {
	on_message = function(message, panel)
		if message.type == "ready" then
			panel:post({ type = "data", nodes = nodes })
		end
	end,
})
```

```luau signature
vireo.webview.register(id, handlers)
```
Says who hears a web page declared in the manifest. `handlers` is `{ on_message, on_document, on_close }`, all optional: `on_message(message, panel)` runs when the page posts a message, with the message as a value and the `panel`, the table a page's script receives (see [Pages](#pages)) with `panel:post(message)` besides; `on_document(panel)` runs when the document of an editor changed by something else; `on_close(panel)` runs when its tab is closed.

```luau signature
vireo.webview.open(options)
```
Opens a web page that the manifest does not declare, or a declared one with other content. `options` is `{ id, title, icon, instance, html, file, on_message, on_document, on_close }`: give `html`, a document as text, or `file`, an HTML file of the extension folder, and the same functions as `register`.

```luau
vireo.webview.open{ id = "acme.graph.preview", title = "Preview", html = "<h1>Hello</h1>",
	on_message = function(message, panel) vireo.log(message.type) end }
```

**In the page.** Vireo adds two things to every document of a panel before its own scripts run:

```js
vireo.postMessage({ type: "ready" });          // to the extension's on_message
vireo.onmessage = (message) => { /* ... */ };  // from panel:post; what came earlier waits for it
window.addEventListener("vireotheme", () => {}); // the theme changed
```

and the theme as CSS variables on `:root`, which follow the interface when it changes theme: `--vireo-background`, `--vireo-surface`, `--vireo-elevated`, `--vireo-border`, `--vireo-border-focused`, `--vireo-text`, `--vireo-text-muted`, `--vireo-text-disabled`, `--vireo-accent`, `--vireo-accent-text`, `--vireo-hover`, `--vireo-active`, `--vireo-selection`, `--vireo-error`, `--vireo-warning`, `--vireo-success`, `--vireo-info`, `--vireo-editor-background`, `--vireo-editor-text`, `--vireo-font`, `--vireo-mono-font` and `--vireo-radius`. The page is given a background, a text color and a font from them, and links, selection, buttons, inputs, selects and text areas that look like the rest of Vireo, all with the least weight in the cascade, so a page that styles itself wins. Messages are JSON: whatever `vireo.json` can encode, and whatever `JSON.stringify` can.

**On each system.** The page is shown by the system's own web view (WebView2 on Windows, WKWebView on macOS, WebKitGTK 4.1 on Linux), and the extension sees no difference except where it looks: the files of the folder are served from `https://<id>.vireo-ext.invalid/` on Windows and from `vireo-ext://<id>.vireo-ext.invalid/` elsewhere, so a page should use relative addresses, which work everywhere. The page's own scripts, styles and `fetch` of its own files work the same, and so do the rules of what it may load (its own folder, and the network with the permission).

**Developer tools.** For an extension that is loaded as under development (Extensions: Develop Extension from Folder), the command Extensions: Open Developer Tools of the Web Page opens the tools of the web view for the page that shows: its DOM, console and network. An installed extension has none: the command says so instead.

**After a restart.** A tab of a declared page (`webview = "..."` in the manifest) comes back as it was, with the extension's file. A tab of a page that a script opened with `html` has no file to come back with: Vireo keeps the tab, its place and its title, and leaves it empty. The extension gives it its page by opening the same `id` (and `instance`) again when it starts, which fills that tab instead of making a new one, and does not take the keys from the tab the person was in. An extension that wants its panel back keeps in `vireo.storage` that it was open, and opens it again on activation:

```luau
local function open_preview()
	vireo.storage.set("preview", true, "workspace")
	vireo.webview.open{ id = "acme.graph.preview", title = "Preview", html = render(),
		on_message = on_preview_message }
end

vireo.commands.register("acme.graph.preview", open_preview)

if vireo.storage.get("preview", "workspace") then open_preview() end   -- on activation
```

A tab that nothing fills shows that it waits for the extension, and can be closed. A script that wants a closed panel to stay closed clears the flag in `on_close`:

```luau
vireo.webview.open{ id = "acme.graph.preview", title = "Preview", html = render(),
	on_message = on_preview_message,
	on_close = function() vireo.storage.set("preview", false, "workspace") end }
```

**What a page may load.** Files are served from the extension's folder at `https://<host>.vireo-ext.invalid/`, where the host is the extension id with each `.` written as `-` and each `-` as `--`, so two ids never share a host. Nothing else is served: `..`, absolute paths, drive letters, network shares and links that leave the folder are not found. The page runs under a strict content security policy: its own files, `data:` and `blob:` for what it loads, inline styles and scripts, and no frames, plugins or forms. The network is not reachable unless the extension also asked for `network`; then the page may load from, and be taken to, web addresses and `data:` pages. Without `network`, a page cannot be taken to a `data:` page or to any address but its own files and `about:blank`, and it has no `RTCPeerConnection`. Links that open a new window open in the system browser, and only with `network` and only when they are `http` or `https` addresses. The page gets no camera, microphone, location or other permission, and cannot start programs.

## Custom editors

An extension can open the files of a type in a page of its own instead of the text editor: a board for `*.board.json`, a table for `*.csv`, a preview for a drawing format. A `[[editors]]` entry binds names to a page, and the page reads and writes the file through its `document`.

```toml
id = "acme.board"
name = "Board"
version = "1.0.0"
main = "init.luau"

[[pages]]
id = "acme.board.main"
title = "Board"

[[editors]]
id = "acme.board.editor"
title = "Kanban Board"
patterns = ["*.board.json"]
page = "acme.board.main"
default = true
```

`patterns` match the name of the file, ignoring case, not its path. With `default = true` opening such a file, from the explorer, a search or a link, shows this page instead of the text editor; without it the text editor opens as always. Either way **File: Open With…** lists the text editor and every editor of the file's type, and opens the file in the one chosen. There is a tab for each file: the page's render function is called for each with `page.instance` the path of the file.

```luau
vireo.pages.register("acme.board.main", function(page)
	local document = page.document
	local board = vireo.json.decode(document:text())
	return {
		ui.text("**" .. board.title .. "**"),
		ui.button{ label = "Add a card", on_click = function()
			table.insert(board.cards, { title = "New" })
			document:set_text(vireo.json.encode(board, true))
		end },
	}
end)
```

`page.document` is the file as the page sees it. What it reads and what it sets is kept apart from the file on disk until it is saved, which is what the tab's unsaved mark is.

| Member | Does |
| --- | --- |
| `document.path` | the path of the file |
| `document:text()` | what the document holds now, with what the page set and has not saved |
| `document:dirty()` | whether that differs from the file |
| `document:set_text(text)` | changes the document; the tab shows the unsaved mark, and the page is drawn again. Up to 8 MiB |
| `document:save()` | writes the file; the page is drawn again |
| `document:revert()` | throws the changes away and reads the file again |

Ctrl+S in the tab saves it, and closing a tab with changes asks, as for a file. 

**History.** Ctrl+Z and Ctrl+Y (or Ctrl+Shift+Z) in a tab of elements step back and forward through what `set_text` changed, up to 200 steps. Changes that follow each other within half a second, as typing does, are one step, a change after stepping back ends the steps forward, and a field that takes the keys itself, such as a text field, keeps its own undo. A step sets the text and draws the page again, as `revert` does; a web page hears `on_document`. A web page has the keys itself: it keeps its own history, and calls `set_text` with the result.

**Files changed by others.** A file of the folder that another program changes, a checkout or a formatter, is noticed. A tab without unsaved changes follows it silently: the text is read again, the history starts over and the page is drawn again. A tab with unsaved changes asks, in a toast that blocks nothing, whether to Reload, which takes the file's text and drops the changes, or Keep Mine, which leaves the page's text as it is, so that saving writes it. Vireo asks once for each text the file has. Writing the file from the tab itself is not a change by another program. Only files in the folders of the window are watched; a file outside them is read again by `revert`.

**Restoring tabs.** The files of the tabs that were open when Vireo closed are read on a thread of their own, so a large file or a slow disk does not hold up the window: the tabs are there at once and their pages start when the text has been read. A file that cannot be read any more closes its tab, and says why. A page that is a [web page](#web-pages) edits a document the same way: its `panel.document` has the same members, and `on_document` hears of a revert.

## Limits

| Limit | Value |
| --- | --- |
| Time per entry into Lua (main chunk, one command, one event handler, one callback) | 2 s, wall clock |
| Memory per VM | 64 MiB |
| `vireo.storage` | 1 MiB per scope, keys up to 128 bytes |
| `ctx.text` | omitted above 1 MiB |
| Time for a language provider's answer | 150 ms to 3 s by kind, up to 10 s on request, see Language features |
| Entries in an answer of a provider | 5 000, text cut at 64 KiB |
| Script or module file | 4 MiB |
| Requests in flight (files, network, programs, git), all extensions together | 16, and 8 for one extension |
| Values in one conversion to JSON (`vireo.json.encode`, `vireo.storage`, arguments and results of calls, `args` of lenses and rows), a table counted once for each place that holds it | 500 000 |
| Calls of one extension to others that wait to run | 1 000, holding 16 MiB of arguments |
| Diagnostics of one extension | 2 000 files, 50 000 items, 64 collections |
| Series of a chart | 32, with 10 000 points each and 10 000 labels |
| Timers | 256 per extension, none shorter than 50 ms when repeating, none longer than a day |
| One `apply_edit` | 1 000 files, 50 000 changes |
| Marks on files | 50 000 per call |
| Widgets between lines | 1 000 per file |
| A slow call | 200 ms: calls that take this long are counted, and three within a minute put a warning in the status bar |

The first two can be changed with `Host::with_limits`. When the time budget runs out the VM raises an error that `pcall` cannot swallow for long: every later check fails too. A native call that never returns to the VM, such as a pathological `string.find`, is not interrupted. Hitting the memory limit raises an out-of-memory error and the heap is collected afterwards. Either way the host sends `Request::ScriptError` and the extension handles the next job normally.

Waiting costs nothing: a script that has finished its handler is asleep until the next job, and the work behind `read_file`, `find_files`, `http` and `process` happens on other threads.

## Running extensions

`Extensions: Show Running Extensions`, and the button in the header of the Extensions view, open a page that lists every extension and what it does while it runs: how it stands (running, waiting for what starts it, switched off or failed), what started it and how long that took, how many times its script was entered, the time that took in all and the longest, the memory of its VM, what it holds on to (language providers, views, pages, web pages, timers, terminals, file watches) and the last minute of its call time as a small chart, one bar for each second. The columns can be sorted. A row opens to the errors the extension raised lately and to a profile: "Profile for 10 s" counts the calls of that extension by function for ten seconds (a command, an event handler, a provider of one kind, a view) and tells how many there were and how long each took. Restart, Disable and Open details are on the row. The page reads counters that each extension's own thread keeps once a second and draws only what changed; opening it starts nothing.

A call that takes 200 ms or more is slow. It is not stopped, only counted, and the call limit of 2 s stays what ends a script that runs away. When three calls of one extension are slow within a minute Vireo puts a quiet warning in the status bar, `<extension> is slow`, which opens the monitor; looking at the page takes it away until the extension is slow again. `Limits::slow_call` and `Limits::slow_limit` set both numbers. `Request::SlowExtension` carries the warning to the interface, once for each time it starts.

Slow calls run on the extension's own thread, so they never freeze the editor, but a language provider that answers late loses its answer, and a command that spins keeps the extension from its other work. The usual causes are work on the whole document in a handler of `change`, a loop that reads files one by one where `vireo.workspace.find_files` and a single read would do, and a provider that builds what it could cache.

## Embedding the host

For the interface that hosts extensions, not for authors.

```rust
let (extensions, errors) = vireo_extensions::load_dir(&extensions_dir);
let host = Host::new(|request| forward_to_ui(request)); // runs on extension threads
host.register(&extensions);
host.activate_on_startup();
host.run_command("acme.word-count.count", context)?;
host.emit(Event::Saved { file, language });
```

Every activated extension owns a Luau VM on a thread named `ext-<id>`, fed by a queue of jobs, so a slow script never blocks the caller or another extension. Methods return quickly; script failures arrive as `Request::ScriptError` and leave the extension usable. `Host::deactivate(id)` stops one extension, interrupting a script that is running, and `deactivate_all` stops them all; `Host` stops and joins all threads on drop.

The interface tells the host what scripts may read, and answers their questions:

| Call | Purpose |
| --- | --- |
| `set_editor(Option<EditorSnapshot>)` | the active editor; the text is a shared rope, so this is cheap. Call it before emitting the event that reports the change |
| `set_folders(Vec<Folder>)` | the open folders, the first being the project; a `Folder` is its path and the `vireo_fs::Fs` its files are read through, which for a folder on another machine is that machine's |
| `set_workspace_file(Option<PathBuf>)` | the file the open workspace is saved in; what `vireo.storage` keeps for the workspace follows it |
| `set_settings(id, values)` | what people set for an extension's settings; changed keys reach the script as `setting` events |
| `answer(&Token, Result<Value, String>)` | the answer to a `Request` that carries a `Token` (a notification with actions, `Pick`, `Input`, `ReadClipboard`, `Edit` with a callback) |
| `set_storage_dir(PathBuf)` | where `vireo.storage` keeps its files, one folder per extension; without it nothing is kept between runs |
| `view_event(view_id, ViewEvent, seq)` | what people do with a view: `Show` when it comes on screen (which starts the extension if need be), `Run` with a handler id from the tree when they use an element, `Expand` when a lazy row opens or closes. `seq` numbers the events; the update that reflects one carries it back |
| `emit(Event)` | `Opened`, `Saved`, `Changed`, `ActiveEditorChanged`, `SelectionChanged` |
| `files_changed(Vec<PathChange>)` | what changed in the open folders, once for a burst; woken only for the extensions that watch |
| `terminal_event(id, terminal, TerminalEvent)` | what a terminal a script started printed, or that it ended |
| `cancel_progress(id, notice)` | the person cancelled a progress notice |
| `test_request(provider, TestRequest)` | asks a test provider to list its tests, run some or stop a run; it answers with `TestsListed`, `TestResults` and `TestJobEnded` |
| `profile(id)`, `profiles()` | what a running extension has cost: activation time, calls, total and longest call time, memory |
| `activity(id)`, `activities()` | everything the monitor of running extensions shows: that cost, what started the extension, what it holds, its last minute, the calls that were slow and its latest errors |
| `begin_capture(id)`, `end_capture(id)` | counts the calls of a running extension by the function that was entered (a command, an event handler, a provider, a view) and returns them, the costliest first |
| `resolve_debug_config(type, config)` | lets the script of the extension that declares a debugger fill in a configuration before its session starts; resolves to the configuration, or to nothing when the script gave the session up |
| `debug_event(id, DebugEvent)` | tells the extension what happened in a session of one of its debuggers |

Views arrive as `Request::ViewUpdate`: an `Arc<ViewTree>` (the same `Arc` while nothing changed) or the message of a failure. `Request::ViewBadge` sets or clears the count on a view's icon.

`Changed` and `SelectionChanged` fire often: the sender should wait for a pause or a beat, and the host queues at most one of each per extension. An extension that did not subscribe to an event is never woken for it.
