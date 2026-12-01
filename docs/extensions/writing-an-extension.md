# Writing an extension

An extension is a folder with an `extension.toml` and, when it needs logic, Luau scripts. It can add commands to the command palette, key bindings, menu items, status bar items, settings, views in the sidebar or the bottom panel, themes, icon themes, file associations and language servers, and its scripts can read and change the editor and draw marks in it. This guide takes you from nothing to a packaged extension. The reference for the manifest and the `vireo` API is [crates/extensions/README.md](../../crates/extensions/README.md); this page links to it instead of repeating it.

## Quick start

Open the command palette and run **Extensions: New Extension…**. Type a name, pick a template (`command`, `theme`, `view` or `language`) and choose the folder to create it in. Vireo writes the extension, adds its folder to the workspace, opens `init.luau` and starts developing it: the extension runs from where it is, and saving any of its files reloads it.

The same from a terminal:

```sh
vireo ext new acme.hello --template command
```

You get:

```
hello/
  extension.toml   the manifest
  init.luau        the script
  README.md        shown on the extension's page in Vireo
  vireo.d.luau     types of the vireo API, for autocomplete
  extension.schema.json   the schema of the manifest, for completion
```

Edit the message in `init.luau`, save, and run **Hello: Say Hello** from the palette. The new text appears at once. A mistake in the script is reported with its file and line in a notification and in the Problems panel.

A name without a dot, such as `Word Count`, gets the id `local.word-count`. Use `<author>.<name>` for something you share.

## The folder

```
extension.toml
init.luau          the entry script (`main`), optional
lib/util.luau      loaded with require("lib/util")
themes/dusk.toml   a color theme (see "Themes" in the README of Vireo)
README.md          the extension's page
```

Everything a script can do goes through the global `vireo` table; nothing else of Vireo or of the computer is reachable. Scripts run in their own sandboxed VM on their own thread, so a slow script never blocks the editor, and each call has a time budget.

## The manifest

A minimal manifest:

```toml
id = "acme.hello"
name = "Hello"
version = "0.1.0"
api = "1"
main = "init.luau"

[[commands]]
id = "acme.hello.hello"
title = "Say Hello"
```

`api` is the extension API the extension is written for. Every key, the contributions that exist before the script starts (key bindings, menus, status bar items, settings) and the activation events that decide when the script starts are in [Manifest](../../crates/extensions/README.md#manifest). The script stays idle until one of its events happens, so an extension costs nothing before it is used. Errors in the manifest name the line.

In Vireo, `extension.toml` has completion, documentation on hover and validation as you type, wherever the extension lives, once the [taplo](https://taplo.tamasfe.dev) language server is installed. The schema behind it is `extension.schema.json`, written beside the manifest of a new extension and named on its first line, `#:schema ./extension.schema.json`, so other editors that read that line can use it too. It is not part of a package.

## The API

[Luau API](../../crates/extensions/README.md#luau-api) lists every function with what it does. `vireo.d.luau`, written into each new extension, has the same as types. Point luau-lsp at it for completion and checking:

```sh
luau-lsp lsp --definitions=vireo.d.luau
```

## Views

An extension can add a view to the sidebar, with a button on the view rail, or to the bottom panel, as a tab beside Problems and Terminal (`location = "panel"` in the `[[views]]` entry). A script does not draw it: it describes it, as a tree of sections, lists, fields and buttons, and Vireo draws that with its own widgets, so the view follows the theme and the zoom and never holds up the window. To start from a working one, create the extension with the `view` template:

```sh
vireo ext new acme.tasks --template view
```

It declares a `[[views]]` entry in the manifest and registers a render function in `init.luau`; pressing a row checks it, and the number left is the count on the rail button. Save, and the view redraws. The elements, the events, lazy rows for big trees, rows that can be selected several at a time and dragged, buttons in the header of the view, `vireo.storage` for what the extension remembers between runs and `vireo.views.set_badge` for the count are in [Views](../../crates/extensions/README.md#views) and [Storage](../../crates/extensions/README.md#storage). A key binding may name one of Vireo's own commands, see [Commands of Vireo](../../crates/extensions/README.md#commands-of-vireo). `examples/extensions/session-files` is a larger one. The extension's page lists its views.

## Languages

An extension can add a language, with no script at all: the files it takes, how they are commented and bracketed, and a tree-sitter grammar and queries for colors, folds, an outline and indentation. The grammar is a WebAssembly module, so nothing is compiled on the machine of whoever installs the extension. To start from a working shell:

```sh
vireo ext new acme.kdl --template language
```

It writes a manifest with a `[[languages]]` entry, a README that walks through the steps below, and query files to fill in. Without a grammar a language is only named: its files get the name in the status bar, comment toggling and a language server, but no colors.

**1. Build the grammar.** Every tree-sitter grammar lives in a repository with a `grammar.js`. In its folder, with the [tree-sitter CLI](https://tree-sitter.github.io/tree-sitter/creating-parsers/1-getting-started.html) of version 0.27, which fetches the toolchain it needs the first time:

```sh
tree-sitter build --wasm -o kdl.wasm
```

Or let Vireo run it, put the module where the manifest says and check the extension, from the extension's folder: `vireo ext build-grammar ../tree-sitter-kdl`.

Put `kdl.wasm` in the extension folder, and name it in the manifest with the file type:

```toml
[[languages]]
name = "KDL"
extensions = ["kdl"]

[languages.grammar]
wasm = "grammar/kdl.wasm"
```

Check the licence of the grammar and keep it beside the module. Vireo reads and compiles the module when the first file of the language is parsed, off the thread that draws, which takes between 5 and 65 ms, the more for the bigger grammars; a language that is not opened costs nothing.

**2. Write queries.** `tree-sitter parse some-file.kdl` prints the nodes of a file; each query matches nodes and names them with a capture. Start with colors:

```scheme
(node name: (identifier) @tag)
(prop key: (identifier) @property)
(string) @string
(number) @number
(single_line_comment) @comment
```

and point the manifest at it:

```toml
[languages.queries]
highlights = "queries/highlights.scm"
```

`folds`, `indents`, `injections` and `outline` work the same way; [Languages](../../crates/extensions/README.md#languages) lists what each one's captures mean. The outline gives the breadcrumbs and `@` in Go To something to show for a language that has no language server.

**3. See it.** Load the folder with "Extensions: Develop Extension from Folder...", open a file and edit a query: each save reloads the extension and colors the open files again. A query that does not compile, or a capture no theme reads, is marked at its file and line in the Problems panel, and `vireo ext check` prints the same.

A language that Vireo has can be extended the same way: name it, and add queries after its own.

```toml
[[languages]]
name = "TOML"

[languages.queries]
highlights = "queries/extra.scm"   # patterns here win over the ones TOML already has
```

## Pages and web pages

A view is small and lives beside the editor. When an extension has more to show or to do, it can open a **page**, a tab of the editor area, that is described with the same elements and also with tables, markdown, code, images, charts, tabs, splits and forms. A page can be split like any tab, comes back with the session and costs nothing until it is opened:

```toml
[[pages]]
id = "acme.pulse.dashboard"
title = "Project Pulse"
icon = "activity"
```

```lua
vireo.pages.register("acme.pulse.dashboard", function(page)
	return vireo.ui.stack{ padding = 16,
		vireo.ui.stat{ label = "Files", value = "128" },
		vireo.ui.chart{ type = "bar", values = { 4, 8, 6, 9 } } }
end)
```

The palette lists **Project Pulse** (as `<extension name>: <title>`), and `vireo.pages.open` opens it from a command or a button. When the elements are not enough, a page can be a **web page** of the extension's own, shown by the web view: it needs the `webview` permission, is served only from the extension's folder, follows the theme through CSS variables and talks to the script with `vireo.postMessage` and `vireo.onmessage`. And an extension can be the editor of a file type: a `[[editors]]` entry binds `*.board.json` to a page, which reads and writes the file through `page.document`, with the unsaved mark, Ctrl+S and **File: Open With…** coming from Vireo. The details are in [Pages](../../crates/extensions/README.md#pages), [Web pages](../../crates/extensions/README.md#web-pages) and [Custom editors](../../crates/extensions/README.md#custom-editors).

### Cookbook: a board for `*.board.json`

`examples/extensions/kanban` turns a JSON file into a board of columns and cards. The file is the document: the script reads it with `vireo.json.decode(page.document:text())`, changes the table and writes it back with `page.document:set_text(vireo.json.encode(board, true))`, so every change is an edit of the file that shows the unsaved mark and is written by Ctrl+S. Lists that share a `group` take cards from one another, and `on_move` hears which cards moved, to which list, before or after which card, while Vireo draws the line where they would land:

```lua
ui.list{ key = column.id, group = "cards", multiple = true,
	on_move = function(keys, target, place, from)
		move_cards(state, from, column, keys, target, place == "after")
		commit(page, state)
	end,
	rows = rows }
```

`examples/extensions/project-pulse` is a dashboard page: it reads the project with `vireo.workspace.find_files` and `read_file`, and shows stats, a sortable table of the largest files, a chart of the languages and the notes left in the code, with a progress badge while it reads.

## Language features

An extension can add what a language server adds, for the languages and files it names: completion, hover, go to definition, references, symbols, quick fixes, formatting, inlay hints, code lenses, signature help, ghost-text suggestions and folding, written as `vireo.languages.register_*` providers; and problems, with `vireo.diagnostics`. What they answer is merged with the language server's, in the same popup, list and panel. Providers run on the extension's own thread with a deadline for every question, so they cannot slow typing down. [Language features](../../crates/extensions/README.md#language-features) has an example for each, the performance contract and the `[[snippets]]` contribution.

```lua
vireo.languages.register_hover("markdown", function(ctx)
	local line = ctx.doc.line(ctx.position.line)
	if line:find("TODO", 1, true) then
		return "**TODO** marks work that is not done."
	end
end)
```

## Working with the project

An extension can do more than answer commands. With the right permissions it can change files and watch them, start terminals and run tasks, read the git history, mark files in the explorer, show progress, keep timers and offer tests to the Testing view, and it can call functions another extension exports. What each needs and does:

| You want to | Use | Permission |
| --- | --- | --- |
| write, rename or delete files, or change many files at once with a preview | [`vireo.workspace.write_file` and `apply_edit`](../../crates/extensions/README.md#changing-files-permission-fileswrite) | `files:write` |
| hear that files changed | [`vireo.workspace.watch`](../../crates/extensions/README.md#watching-files) | none |
| start a terminal and read what it prints | [`vireo.terminals.open`](../../crates/extensions/README.md#terminals-and-tasks-permission-process) | `process` |
| add a task to the task list, or run one | `[[tasks]]` and [`vireo.tasks.run`](../../crates/extensions/README.md#terminals-and-tasks-permission-process) | `process` |
| read the status, log, diff or blame of the repository | [`vireo.git`](../../crates/extensions/README.md#git-read-only) | none |
| mark files in the explorer | [`vireo.explorer.decorate`](../../crates/extensions/README.md#marks-in-the-explorer) | none |
| show work that goes on | [`vireo.window.progress`](../../crates/extensions/README.md#progress) | none |
| run something later or repeatedly | [`vireo.set_timeout` and `set_interval`](../../crates/extensions/README.md#timers) | none |
| list and run the tests of a tool Vireo does not know | `[[test_providers]]` and [`vireo.testing.register`](../../crates/extensions/README.md#test-providers) | none |
| use what another extension offers | `dependencies` and [`vireo.extensions`](../../crates/extensions/README.md#calls-between-extensions) | none |

Everything here waits without holding anything up: the work runs on other threads and a callback, or `vireo.await` inside `vireo.async`, hears the answer. An extension that does not use a feature costs nothing for it.

## Debugging

A language Vireo cannot debug yet may have a debug adapter, a program that speaks the Debug Adapter Protocol. An extension adds one with a `[[debuggers]]` entry:

```toml
permissions = ["process"]               # starting the adapter is starting a program

[[debuggers]]
type = "dart"                           # what launch.json calls it: "adapter": "dart"
label = "Dart"
languages = ["Dart"]
program = "dart"                        # a name on the PATH, or a path inside the extension
args = ["debug_adapter"]
```

That is all it takes to be debugged: a configuration with `"adapter": "dart"` starts the program and the debug view treats the session like any other. The rest makes it pleasant. With no configuration in launch.json, F5 on a file in one of the `languages` starts the debugger with its first configuration, and F5 with no file open offers it when the folder has files in one of them. `[[debuggers.attributes]]` tell launch.json what the adapter accepts, with a type, a default and a description each, so the keys are completed and checked. `[[debuggers.configurations]]` are the starting points that *Add Launch Configuration* lists. In the script, `vireo.debug.register_config_provider` fills in what a configuration leaves out just before the session starts (and may ask the person with `vireo.window.pick`), `vireo.debug.on` hears when the session starts, stops (with the file, line and column where it did) and ends, `vireo.debug.stack` and `vireo.debug.variables` read what the stopped program holds, `vireo.debug.custom_request` sends the adapter a request of its own and `vireo.debug.start` starts a session. A debugger that runs a program of its own needs the `process` permission; one that reaches an adapter that runs already (`address = "127.0.0.1:4711"`) needs none. The reference is [Debuggers](../../crates/extensions/README.md#debuggers) and [Debugging](../../crates/extensions/README.md#debugging); the cookbook below walks through a complete one.

## The development loop

1. **Extensions: Develop Extension from Folder…** loads a folder in place. It appears under *In development* in the Extensions view and is remembered until you choose *Stop Developing* on it.
2. Save a file. Vireo waits a moment for the saves to settle and reloads the extension: scripts start over, themes and file associations are read again.
3. If something is wrong, a notification names the extension and says where, with a *Go to Line* button, and the Problems panel lists the same with the line. The line is also underlined in the open file, `extension.toml` or script, as a problem from "extension". Fix it, save, and the entries and the underlines go away.

A folder under development runs as soon as it loads, so a mistake in `main` shows without having to run a command.

To check a folder without Vireo running, for example in a script or on a build server:

```sh
vireo ext check [folder]
```

It prints `file:line: error: message` for the manifest, for every Luau file, and for a command that is declared but never registered or registered but never declared. It exits with 1 when there are errors. Warnings, such as a missing README, do not change the exit code.

## Packaging

```sh
vireo ext pack [folder] [--out file]
```

checks the extension and writes `<id>-<version>.vireoext`: a zip with `extension.toml` at its root. Hidden files, `target`, `node_modules`, symbolic links and other packages are left out.

To install it, open the Extensions view (the blocks icon on the rail) and choose *Install from File…*, or *Install from Folder…* for an unpacked extension. Vireo unpacks it beside the extensions folder, checks it the way `vireo ext check` does and only then moves it into place. Installing an extension with an id that is installed already updates it.

To share it with others, publish it to a registry: `vireo ext keygen` makes a signing key and `vireo ext publish` packs, signs and lists a release in a folder that any web server can host. People then find it in the Browse tab and get its updates. See [Publishing an extension](publishing.md); the `categories`, `keywords`, `homepage` and `repository` keys of the manifest are what the listing is made from.

## Permissions

An extension names what it needs in `permissions` in its manifest:

```toml
permissions = ["network"]
```

Without a permission the API behind it does not exist, so a script cannot reach for more than it declared. Installing an extension that asks for permissions shows them in plain words and waits for your answer; the extension's page lists them afterwards. The permissions (`network`, `process`, `files:write` and `files:outside-project`) and what each allows are in [Permissions](../../crates/extensions/README.md#permissions).

## Switching and removing

Each extension in the Extensions view has buttons to disable, reload and open its folder, and a menu with *Uninstall…*. Disabling is remembered between runs and applies at once, as do reloading and uninstalling: Vireo does not need a restart, and the key bindings, menu items, status bar items, settings and marks of an extension that is switched off go with it. An extension's page, which opens when you click its row, shows its README, what it contributes, its permissions and what it has cost so far: how long its script took to start, how many times it was called and how long that took, and the memory it holds.

*Extensions: Show Running Extensions*, also a button in the header of the Extensions view, opens the monitor: every extension in one table with what started it and how long that took, how often its script ran, the time and memory that cost, what it holds on to (providers, views, pages, web pages, timers, terminals, file watches) and the last minute of its call time as a small chart. Click a column to sort and a row to open it: it lists the latest errors and has **Profile for 10 s**, which counts the extension's calls by function, so a handler that does too much stands out. When three calls of one extension take 200 ms or more within a minute, a quiet warning appears in the status bar; it opens the monitor.

## Performance

- Keep `main` short: register commands and handlers and return. Work belongs in handlers, which run when something happens.
- Prefer `onCommand:` and `onLanguage:` activation to `onStartup`.
- The page of your extension shows what it costs; look at it after using the extension for a while. The monitor (*Extensions: Show Running Extensions*) shows the same for all of them, with a profile by function.

## Cookbook

### A language tool for a file type

`examples/extensions/env-guard` is a complete tool for `.env` files in about 700 lines of Luau: diagnostics with quick fixes, a formatter, completion, hover, go to definition and references, outline and folding, inlay hints that show what `${VARIABLES}` resolve to, code lenses that count their uses, ghost-text defaults and snippets. Read it in this order:

1. `extension.toml`: `activation = ["onLanguage:Dotenv"]` starts it only when a `.env` file is opened, and `[[snippets]]` ships the snippets.
2. `init.luau`: one `register_*` call per feature. Each provider is a function that gets `ctx` and returns what Vireo asked for, or nothing.
3. `parse.luau`: read the document once per question into plain tables; every provider is then a few lines. Columns are bytes inside the file and characters in the API, so the file converts at the edges (`col` and `byte`).
4. `lint.luau`: a diagnostic is a range, a message and, when the fix is mechanical, the edits that make it. They appear in the lightbulb with no provider of their own.
5. The lint is the one thing that runs on its own: `vireo.on("change", check)`. Vireo reports a change 300 ms after typing pauses, with at most one waiting.

To make your own, create an extension, list the language in `activation`, and register one provider at a time; the page of the extension in the Extensions view lists the features it provides and what it costs.


### A release helper

`examples/extensions/release-helper` prepares a release with most of the workspace API in about 300 lines of Luau. Its manifest asks for `process` (the checks run as a task) and `files:write` (the version changes), declares a `Run checks` task, a view, a status bar item and two settings. The interesting parts of `init.luau`:

- **One edit, many files, confirmed.** It finds the line of the version in each file that has one (`find_version`) and hands every change to `vireo.workspace.apply_edit` with `preview = true`. Vireo shows each changed line and applies the lot as one undo step per open editor only when you say so; the callback gets `nil` when you decline, so declining costs nothing to handle.

  ```lua
  local result = vireo.await(vireo.workspace.apply_edit, { title = "Bump to 1.5.0", preview = true, files = files })
  ```

- **A task that reports back.** `vireo.await(vireo.tasks.run, "Run checks")` runs the declared task in the terminal panel, with its output read for problems like any task, and returns how it ended, so the next step can depend on it.
- **Git as data.** `vireo.git.tags`, `log` with `since` and `status` give the commits since the last tag and the changed files; none of them runs on the script's thread.
- **Marks that cost nothing to draw.** `vireo.explorer.decorate` hands Vireo the whole set of badges, which it looks up per row; the script sets them again when the working tree changes, a second after the files stop changing (`vireo.workspace.watch` and `vireo.set_timeout`).
- **Honest progress.** `vireo.window.progress` with `cancellable` shows work in the status bar and stops waiting when the person cancels.

It starts the first time its view is shown or a command runs; nothing of it runs before that.

### A language pack

`examples/extensions/kdl-language` adds [KDL](https://kdl.dev), which Vireo does not ship, with a short manifest, a 72 KB grammar and four short query files, with no script. It shows each part of a language:

- **The grammar** is `grammar/kdl.wasm`, built from [tree-sitter-kdl](https://github.com/amaanq/tree-sitter-kdl) with `tree-sitter build --wasm`. Its licence is beside it.
- **`highlights.scm`** colors node names as tags, and as keywords when the node opens a block; `key=value` keys as properties, `(type)` annotations as types, and gives the `/-` that comments out a node the color of a comment.
- **`folds.scm`** folds blocks, multi-line strings and block comments; `//` lines on consecutive lines fold as one.
- **`outline.scm`** lists the nodes that have a block. A node is named by its text up to the block (`@name` with `@body`), so `route "/health" method="GET"` and `route "/users/:id"` are told apart in the breadcrumbs and in `@`.
- **`indents.scm`** says a block's lines are one level deeper than the line that opens it and that a closing brace goes back.
- **`first_line`** takes a file whose first line is `/- kdl-version 2` as KDL whatever its name.

Edit a query with the folder loaded for development and the open file is colored again on save.

### A debugger

`examples/extensions/dart-debugger` debugs Dart with `dart debug_adapter`, the adapter that ships with the Dart SDK, in a 120-line manifest and sixty lines of Luau. Nothing in Vireo knows about Dart debugging: the session, breakpoints, stepping, variables and the console are the debug view's own. Read it in this order:

1. `[[debuggers]]` names the adapter and how to start it, and `permissions` asks for `process`.
2. `[[debuggers.attributes]]` lists what `"adapter": "dart"` accepts. Type `"adapter": "dart"` in `.vireo/launch.json` and the keys are completed with their descriptions; `vmServiceUri` is asked for when `"request": "attach"`.
3. `[[debuggers.configurations]]` are the entries *Add Launch Configuration* offers.
4. `register_config_provider` lets a configuration leave `program` out: the provider takes the open file, or asks which program of `bin/` to run, and finds the package it belongs to by reading up the tree. Returning `false` gives the session up.
5. `vireo.debug.on` puts what the session is doing in the status bar, and `vireo.debug.custom_request` calls `callService`, a request only this adapter has.

To debug another language, change the program, the arguments and the attributes: the Luau is for what a configuration cannot say by itself.

### Widgets between the lines

`examples/extensions/inline-previews` puts views in the text itself: the picture a Markdown, HTML or CSS line names under that line, a swatch for each color on the line of the cursor, and a chart of every column of numbers under the header of a CSV file. A widget is a decoration whose `above` or `below` is an element of `vireo.ui` instead of rows of text, so it can hold anything a view can: images, charts, tables, buttons and fields. Read it in this order:

1. `picture_items` finds the picture of a line and builds `{ line = n, key = "picture-n", height = 6, below = ui.stack{ ... } }`. `key` keeps a widget the same one while its line moves, and `height` keeps rows for it until it is drawn, so the text under it does not jump.
2. `publish` sets the decorations of the file. Setting replaces the widgets of the file: those whose key comes back keep their place, the others are gone.
3. The handlers do the work and nothing else: `change` (once typing pauses), `active_editor` and `setting` read the file again; `selection` only moves the swatches, from what was worked out before.
4. When a widget has to change by itself, give `below` a function instead of an element. It is called when the widget first comes on screen and after what the person does in it, never while it is out of sight, and `view:refresh()` asks for another call:

```lua
{ line = 12, key = "thread", below = function(view)
	return ui.stack{
		ui.text("**ada** Why not a `while` here?"),
		ui.input{ placeholder = "Reply", on_submit = function(text)
			add_reply(12, text)
			view:refresh()
		end },
	}
end }
```

A field in a widget takes the keyboard when it is clicked, and Escape gives it back to the editor. [Widgets between lines](../../crates/extensions/README.md#widgets-between-lines) lists what widgets do with folding, wrapping, zoom and scrolling.

## Examples

[examples/extensions](../../examples/extensions) has a command extension (`word-count`), a larger one that uses key bindings, a menu item, a status bar item, settings and decorations (`margin-notes`), a sidebar view with a tree, a search field and pins that survive a restart (`session-files`), an extension that edits files, runs tasks and reads git to prepare a release (`release-helper`), a board that opens `*.board.json` files as a page with drag and drop (`kanban`), a dashboard page (`project-pulse`), pictures, color swatches and charts between the lines of the text (`inline-previews`), a language tool for `.env` files with a dozen providers (`env-guard`), a debugger for Dart that wraps the adapter of the Dart SDK (`dart-debugger`), a language Vireo does not ship, from a grammar built to WebAssembly (`kdl-language`), a dark theme (`dusk-theme`) and a light theme (`harbor-light`). Copy one and change it.
