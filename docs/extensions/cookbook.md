# Cookbook

Nine extensions, from a command of ten lines to a debugger, each introducing one more part of the API. They are in order: every recipe assumes the ones before it. The code here is the idea in miniature; each recipe names the complete starter in [examples/extensions](../../examples/extensions), which you can install from the *Starters* registry in the Browse tab, or copy and change.

| # | Recipe | You learn |
| --- | --- | --- |
| 1 | [Word Count](#1-word-count) | commands, the editor, notifications |
| 2 | [Margin Notes](#2-margin-notes) | decorations, status bar items, settings, key bindings, events |
| 3 | [Session Files](#3-session-files) | views, lists, storage |
| 4 | [Env Guard](#4-env-guard) | providers, diagnostics, quick fixes |
| 5 | [Project Pulse and Kanban](#5-project-pulse-and-kanban) | pages, tables, charts, custom editors, drag and drop |
| 6 | [Release Helper](#6-release-helper) | multi-file edits, tasks, git, progress, explorer marks |
| 7 | [Inline Previews](#7-inline-previews) | widgets between the lines of a document |
| 8 | [KDL Language](#8-kdl-language) | a language from a grammar, with no script |
| 9 | [Dart Debugger](#9-dart-debugger) | a debug adapter and its configurations |

A theme needs even less: a `[[themes]]` entry that points to a TOML file, as in [Dusk Theme](../../examples/extensions/dusk-theme) and [Harbor Light](../../examples/extensions/harbor-light). Save the file while the extension is in development and the theme applies at once.

## 1. Word Count

Starter: [word-count](../../examples/extensions/word-count). A command that counts the words of the selection, or of the file.

```toml
id = "acme.word-count"
name = "Word Count"
version = "1.0.0"
api = "1"
main = "init.luau"

[[commands]]
id = "acme.word-count.count"
title = "Count Words"
```

```luau
local function count_words(text: string): number
	local words = 0
	for _ in string.gmatch(text, "%S+") do
		words += 1
	end
	return words
end

vireo.commands.register("acme.word-count.count", function(ctx)
	local selected = ctx.selection ~= ""
	local words = count_words(if selected then ctx.selection else (ctx.text or ""))
	local scope = if selected then "the selection" else "this file"
	vireo.window.show_message(`{words} words in {scope}.`)
end)
```

The manifest declares the command, the script gives it a body. `ctx` carries the file, the language, the selection and the text, so a command rarely needs to read the editor itself. The extension does not run until the command does.

## 2. Margin Notes

Starter: [margin-notes](../../examples/extensions/margin-notes). Marks `TODO` and `FIXME` lines, counts them in the status bar and jumps between them.

```toml
id = "acme.notes"
name = "Notes"
version = "1.0.0"
main = "init.luau"
activation = ["onStartup"]

[[commands]]
id = "acme.notes.next"
title = "Go to Next Note"

[[keybindings]]
key = "alt-n"
command = "acme.notes.next"
when = "editor"

[[status_items]]
id = "count"
icon = "list-todo"
text = "Notes"
tooltip = "Notes in this file"

[[settings]]
key = "style"
type = "enum"
options = ["icon", "highlight"]
```

```luau
local notes: { number } = {}

local function refresh()
	notes = {}
	local marks = {}
	for number = 1, vireo.editor.line_count() or 0 do
		local line = vireo.editor.line(number) or ""
		if line:find("TODO", 1, true) then
			table.insert(notes, number)
			if vireo.settings.get("style") == "highlight" then
				table.insert(marks, { line = number, highlight = true, tone = "info" })
			else
				table.insert(marks, { line = number, icon = "list-todo", tone = "info" })
			end
		end
	end
	vireo.decorations.set(nil, marks)
	vireo.window.set_status("count", `{#notes} notes`)
end

vireo.commands.register("acme.notes.next", function()
	local here = vireo.editor.cursor()
	for _, number in notes do
		if here and number > here.line then
			vireo.editor.select({ from = { line = number, col = 1 } })
			return
		end
	end
	vireo.window.show_message("No more notes below.")
end)

vireo.on("active_editor", refresh)
vireo.on("change", refresh)
vireo.on("setting", refresh)
```

Four ideas carry over to everything else:

- **Declare first.** The key binding, status item and setting exist before the script runs; the script only changes the status text.
- **Events are hints.** `change` arrives 300 ms after typing pauses, and the handler reads the current state from `vireo.editor` instead of being handed a copy.
- **Decorations are set as a whole.** `vireo.decorations.set` replaces the extension's marks in that file; Vireo stores and draws them, so nothing runs while you scroll.
- **Settings are typed.** People change them in the Settings editor, and `vireo.settings.get` returns the value, or the default.

## 3. Session Files

Starter: [session-files](../../examples/extensions/session-files). A sidebar view of the files opened in this session, with pins that survive a restart.

```toml
id = "acme.recent"
name = "Recent"
version = "1.0.0"
main = "init.luau"
activation = ["onStartup"]   # it has to hear every file that opens

[[views]]
id = "acme.recent.main"
title = "Recent"
icon = "history"
```

```luau
local ui = vireo.ui
local opened: { string } = {}
local current

local function toggle_pin(path: string)
	local pins: { string } = vireo.storage.get("pinned", "workspace") or {}
	local at = table.find(pins, path)
	if at then
		table.remove(pins, at)
	else
		table.insert(pins, path)
	end
	vireo.storage.set("pinned", pins, "workspace")
	current:set_badge(#pins)
end

vireo.views.register("acme.recent.main", function(view)
	current = view
	if #opened == 0 then
		return ui.empty{ icon = "history", title = "No files yet", hint = "Files you open are listed here." }
	end
	local rows = {}
	for _, path in opened do
		table.insert(rows, ui.row{
			key = path,
			label = path:match("[^/\\]+$") or path,
			description = path,
			icon = "file",
			on_click = function() vireo.workspace.open(path) end,
			actions = { { icon = "pin", tooltip = "Pin", on_click = function() toggle_pin(path) end } },
		})
	end
	return ui.section{ title = "This session", count = #rows, ui.list{ key = "files", rows = rows } }
end)

vireo.on("open", function(event)
	if event.file and not table.find(opened, event.file) then
		table.insert(opened, event.file)
		if current then current:refresh() end
	end
end)
```

A view is **described, not drawn**. `render` returns a tree and Vireo compares it with the last one, redrawing only what differs, so give rows a stable `key` (a path, an id) and never their position. The render function runs again after anything done in the view, and whenever the script calls `view:refresh()`. Lists are virtualized: ten thousand rows cost what the rows in sight cost. `vireo.storage` keeps values between runs, for the person or, with `"workspace"`, for the open folder. The complete starter adds a filter field, grouping by language, a context menu, multi-select and drag to reorder pins.

## 4. Env Guard

Starter: [env-guard](../../examples/extensions/env-guard). A language tool for `.env` files, written entirely as providers: diagnostics with quick fixes, a formatter, completion, hover, go to definition and references, outline and folding, inlay hints, code lenses, ghost-text suggestions and snippets.

```toml
id = "acme.dotenv"
name = "Dotenv"
version = "1.0.0"
main = "init.luau"
activation = ["onLanguage:Dotenv"]
```

```luau
local lint = vireo.diagnostics.create("dotenv")

local function key_of(line: string): string?
	return line:match("^([%w_]+)%s*=")
end

local function check()
	local path, count = vireo.editor.path(), vireo.editor.line_count()
	if not path or not count then return end
	local first: { [string]: number } = {}
	local items = {}
	for number = 1, count do
		local line = vireo.editor.line(number) or ""
		local key = key_of(line)
		if key and first[key] then
			table.insert(items, {
				from = { line = number, col = 1 }, to = { line = number, col = #key + 1 },
				message = `{key} is already set on line {first[key]}`,
				severity = "warning",
				fixes = { { title = "Remove this line", edits = { {
					from = { line = number, col = 1 }, to = { line = number + 1, col = 1 }, text = "",
				} } } },
			})
		elseif key then
			first[key] = number
		end
	end
	lint.set(path, items)
end

vireo.on("open", check)
vireo.on("change", check)

vireo.languages.register_hover({ patterns = { ".env*" } }, function(ctx)
	local key = key_of(ctx.doc.line(ctx.position.line) or "")
	if key then return `\`{key}\` is read by the app at startup.` end
end)
```

A provider is a function Vireo calls with a question and a deadline: it gets `ctx.doc`, the document **as it was when the question was asked**, and returns the answer, calls `reply` later, or waits with `vireo.await`. What it answers is merged with the language server's, in the same popup, list and panel. Read in this order:

1. `extension.toml`: `onLanguage:Dotenv` starts the script only when a `.env` file is opened; `[[snippets]]` ships the snippets.
2. `init.luau`: one `register_*` call per feature.
3. `parse.luau`: reads the document once per question into plain tables, so every provider is a few lines. Columns are bytes inside the file and characters in the API, so the file converts at the edges.
4. `lint.luau`: a diagnostic is a range, a message and, when the fix is mechanical, the edits that make it. Fixes appear in the lightbulb with no provider of their own.

The lint is the one thing that runs on its own, from `change`. Everything else is asked when its answer is needed, and dropped when typing makes it stale. See [The performance contract](../../crates/extensions/README.md#the-performance-contract).

## 5. Project Pulse and Kanban

Starters: [project-pulse](../../examples/extensions/project-pulse) and [kanban](../../examples/extensions/kanban). A **page** is the same kind of tree as a view, in a tab of the editor area, with tables, charts, tabs, splits and forms. It can be split like any tab, comes back with the session, and costs nothing until it is opened.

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
local ui = vireo.ui
local sizes: { [string]: number } = {}
local scanning = false
local current

local function scan()
	scanning = true
	sizes = {}
	vireo.workspace.find_files("src/**/*.rs", function(paths)
		for _, path in paths or {} do
			vireo.workspace.read_file(path, function(text)
				sizes[path] = if text then select(2, text:gsub("\n", "")) else 0
				if current then current:refresh() end
			end)
		end
		scanning = false
	end)
end

vireo.pages.register("acme.pulse.dashboard", function(page)
	current = page
	local rows, total = {}, 0
	for path, lines in sizes do
		total += lines
		table.insert(rows, { key = path, name = path:match("[^/\\]+$"), lines = lines })
	end
	return ui.stack{ padding = 16,
		ui.stat{ label = "Files", value = tostring(#rows) },
		ui.stat{ label = "Lines", value = tostring(total) },
		ui.table{ key = "files", columns = { "name", { key = "lines", title = "Lines", sortable = true } },
			rows = rows, sort = { column = "lines", descending = true },
			on_click = function(key) vireo.workspace.open(key) end },
		ui.button{ label = "Scan again", icon = "refresh-cw", disabled = scanning, on_click = scan },
	}
end)

vireo.commands.register("acme.pulse.open", function()
	vireo.pages.open("acme.pulse.dashboard")
	scan()
end)
```

The scan reads files with callbacks that run off the extension's thread and hands each result to `page:refresh()`, so the page fills in while it reads. Project Pulse adds a chart of the languages, tabs, a list of the notes left in the code and a progress badge.

**Kanban** goes further and becomes the **editor of a file type**. An `[[editors]]` entry binds `*.board.json` to a page, and the page reads and writes the file through `page.document`: every change is an edit of the file that shows the unsaved mark and is written by Ctrl+S, and Undo steps back through them.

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
title = "Board"
patterns = ["*.board.json"]
page = "acme.board.main"
default = true
```

```luau
local ui = vireo.ui

local function commit(page, board)
	page.document:set_text(vireo.json.encode(board, true))
end

-- Lists that share a `group` take cards from one another. `on_move` hears which cards moved,
-- to which list, and before or after which card, while Vireo draws the line where they land.
local function column_list(page, board, column)
	local rows = {}
	for _, card in column.cards do
		table.insert(rows, ui.row{ key = card.id, label = card.title })
	end
	return ui.list{ key = column.id, group = "cards", multiple = true, rows = rows,
		on_move = function(keys, target, place, from)
			local moved = {}
			for _, source in board.columns do
				if source.id == from then
					local kept = {}
					for _, card in source.cards do
						table.insert(if table.find(keys, card.id) then moved else kept, card)
					end
					source.cards = kept
				end
			end
			local at = #column.cards + 1
			for index, card in column.cards do
				if card.id == target then at = if place == "after" then index + 1 else index end
			end
			for offset, card in moved do
				table.insert(column.cards, at + offset - 1, card)
			end
			commit(page, board)
		end }
end

vireo.pages.register("acme.board.main", function(page)
	local board = vireo.json.decode(page.document and page.document:text() or "{}")
	if not board or not board.columns then
		return ui.empty{ title = "Not a board", hint = "The file needs a `columns` list." }
	end
	local columns = {}
	for _, column in board.columns do
		table.insert(columns, ui.stack{ ui.text(`**{column.title}**`), column_list(page, board, column) })
	end
	return ui.columns{ gap = 16, table.unpack(columns) }
end)
```

The page is drawn again after every `set_text`, so the board always shows the document, not a copy. Open **File: Open With…** to get the text editor back. Both pages are described in [Pages](../../crates/extensions/README.md#pages) and [Custom editors](../../crates/extensions/README.md#custom-editors); when elements are not enough, a page can be a [web page](../../crates/extensions/README.md#web-pages) of the extension's own, with the `webview` permission.

## 6. Release Helper

Starter: [release-helper](../../examples/extensions/release-helper). Prepares a release with most of the workspace API: bumps the version in every file, runs the checks, and tells what changed since the last tag.

```toml
id = "acme.release"
name = "Release"
version = "1.0.0"
main = "init.luau"
permissions = ["process", "files:write"]   # the checks run as a task; the version is written

[[commands]]
id = "acme.release.bump"
title = "Bump Version…"

[[tasks]]
name = "Run checks"
command = "cargo"
args = ["test", "--workspace"]
```

```luau
-- The line, and the columns, of `version = "x.y.z"` in a TOML file.
local function find_version(text: string): (number?, number?, number?)
	local prefix = 'version = "'
	local number = 0
	for content in text:gmatch("([^\n]*)\n?") do
		number += 1
		if content:sub(1, #prefix) == prefix then
			local close = content:find('"', #prefix + 1, true)
			if close then return number, #prefix + 1, close end
		end
	end
	return nil, nil, nil
end

vireo.commands.register("acme.release.bump", function()
	vireo.async(function()
		local text, err = vireo.await(vireo.workspace.read_file, "Cargo.toml")
		if not text then
			vireo.window.show_message(err or "Cargo.toml is missing.", "error")
			return
		end
		local line, from, to = find_version(text)
		if not line then return end

		-- One edit across files, shown line by line; the result is nil when the person declines.
		local result = vireo.await(vireo.workspace.apply_edit, {
			title = "Bump to 1.5.0",
			preview = true,
			files = { { path = "Cargo.toml", edits = { {
				from = { line = line, col = from }, to = { line = line, col = to }, text = "1.5.0",
			} } } },
		})
		if not result then return end

		-- A task reports back how it ended, so the next step can depend on it.
		local outcome = vireo.await(vireo.tasks.run, "Run checks")
		if outcome and outcome.outcome == "succeeded" then
			vireo.window.show_message("Checks pass. Ready to tag.")
		end
	end)
end)
```

This is the shape of most automation: `vireo.async` makes a chain of questions read top to bottom, each `vireo.await` waits without holding anything up, and a declined preview or a dismissed question is a `nil` to return on. The starter also uses:

- **`vireo.git`** for `tags`, `log` with `since` and `status`: the commits since the last tag and the changed files, none of it on the script's thread.
- **`vireo.explorer.decorate`**, which hands Vireo the whole set of badges to look up per row, set again a second after files stop changing (`vireo.workspace.watch` and `vireo.set_timeout`).
- **`vireo.window.progress`** with `cancellable`, which shows work in the status bar and stops waiting when the person cancels.

It starts the first time its view is shown or a command runs, and nothing of it runs before.

## 7. Inline Previews

Starter: [inline-previews](../../examples/extensions/inline-previews). Shows the picture a Markdown, HTML or CSS line names under that line, a swatch for each color on the line of the cursor, and a chart of the numeric columns of a CSV file.

A **widget** is a decoration whose `above` or `below` is an element of `vireo.ui` instead of rows of text, so it holds anything a view can: images, charts, tables, buttons and fields. It takes room in the editor, moves with its line, folds away with it and follows the zoom.

```luau
local ui = vireo.ui

local function publish(images: { [number]: string })
	local items = {}
	for line, source in images do
		table.insert(items, {
			line = line,
			key = `picture-{line}`,   -- the same widget while its line moves
			height = 6,               -- rows kept for it until it is drawn, so the text does not jump
			below = ui.stack{ ui.image{ src = source, width = 160 } },
		})
	end
	vireo.decorations.set(nil, items)
end
```

Setting replaces the widgets of the file: those whose key comes back keep their place, the others are gone. Give the handlers one job each: `change` (once typing pauses), `active_editor` and `setting` read the file and `publish`; `selection` only moves the swatches, from what was worked out before.

When a widget has to change by itself, give `below` a function instead of an element. It is called when the widget first comes on screen and after what the person does in it, never while it is out of sight, and `view:refresh()` asks for another call:

```luau
local ui = vireo.ui
local replies: { string } = {}

vireo.decorations.set(nil, {
	{ line = 12, key = "thread", below = function(view)
		local nodes = {}
		for _, reply in replies do
			table.insert(nodes, ui.text(reply))
		end
		table.insert(nodes, ui.input{ placeholder = "Reply", on_submit = function(text)
			table.insert(replies, `**you** {text}`)
			view:refresh()
		end })
		return ui.stack{ gap = 4, table.unpack(nodes) }
	end },
})
```

A field in a widget takes the keyboard when it is clicked, and Escape gives it back to the editor. [Widgets between lines](../../crates/extensions/README.md#widgets-between-lines) lists what widgets do with folding, wrapping, zoom and scrolling.

## 8. KDL Language

Starter: [kdl-language](../../examples/extensions/kdl-language). Adds [KDL](https://kdl.dev), which Vireo does not ship, with a short manifest, a 72 KB grammar and four query files. There is no script. A language gets colors, folds, an outline, indentation and typing rules, and is there before the extension ever runs.

```sh
vireo ext new acme.kdl --template language
```

writes a manifest with a `[[languages]]` entry, a README that walks through these steps, and query files to fill in.

**1. Build the grammar.** Every tree-sitter grammar lives in a repository with a `grammar.js`. In its folder, with the [tree-sitter CLI](https://tree-sitter.github.io/tree-sitter/creating-parsers/1-getting-started.html) 0.27, which fetches the toolchain it needs the first time:

```sh
tree-sitter build --wasm -o kdl.wasm
```

or let Vireo run it, put the module where the manifest says and check the extension, from the extension's folder: `vireo ext build-grammar ../tree-sitter-kdl`. The grammar is a WebAssembly module, so nothing is compiled on the machine of whoever installs the extension. Keep its licence beside it. Vireo reads and compiles the module when the first file of the language is parsed, off the thread that draws, in 5 to 65 ms; a language that is not opened costs nothing.

```toml
id = "acme.kdl"
name = "KDL"
version = "1.0.0"

[[languages]]
name = "KDL"
extensions = ["kdl"]
line_comment = "// "
block_comment = ["/*", "*/"]
brackets = [["{", "}"], ["(", ")"]]
word_chars = ["-"]

[languages.grammar]
wasm = "grammar/kdl.wasm"

[languages.queries]
highlights = "queries/highlights.scm"
folds = "queries/folds.scm"
outline = "queries/outline.scm"
indents = "queries/indents.scm"
```

**2. Write queries.** `tree-sitter parse some-file.kdl` prints the nodes of a file; each query matches nodes and names them with a capture, and the name decides what it does:

```scheme
(node name: (identifier) @tag)
(prop key: (identifier) @property)
(string) @string
(number) @number
(single_line_comment) @comment
```

`folds`, `indents`, `injections` and `outline` work the same way; [Languages](../../crates/extensions/README.md#languages) lists what each one's captures mean. The outline names a node by its text up to the block, so `route "/health" method="GET"` and `route "/users/:id"` are told apart in the breadcrumbs and in `@` of Go To.

**3. See it.** Load the folder with *Extensions: Develop Extension from Folder…*, open a file and edit a query: each save reloads the extension and colors the open files again. A query that does not compile, or a capture no theme reads, is marked at its file and line in the Problems panel, and `vireo ext check` prints the same.

A language Vireo already has is extended the same way: name it, and add queries after its own, whose patterns win. Give it a `[languages.grammar]` of its own as well and the extension replaces the built-in grammar and queries instead; see [Built-in extensions](guide.md#built-in-extensions).

```toml
id = "acme.toml-extra"
name = "TOML Extra"
version = "1.0.0"

[[languages]]
name = "TOML"

[languages.queries]
highlights = "queries/extra.scm"
```

## 9. Dart Debugger

Starter: [dart-debugger](../../examples/extensions/dart-debugger). Debugs Dart with `dart debug_adapter`, the adapter that ships with the Dart SDK, in a manifest and about a hundred lines of Luau. Nothing in Vireo knows about Dart debugging: breakpoints, stepping, variables and the console are the debug view's own, and the session is like any other.

```toml
id = "acme.dart-debug"
name = "Dart Debugger"
version = "1.0.0"
main = "init.luau"
permissions = ["process"]             # starting the adapter is starting a program

[[debuggers]]
type = "dart"                         # what launch.json names: "adapter": "dart"
label = "Dart"
languages = ["Dart"]
program = "dart"                      # a name on the PATH, or a path inside the extension
args = ["debug_adapter"]

[[debuggers.attributes]]              # what launch.json accepts, completed and checked
name = "toolArgs"
type = "array"
description = "Arguments for the `dart` tool."
request = "launch"

[[debuggers.configurations]]          # what "Add Launch Configuration" offers
label = "Dart: launch a program"
description = "Runs a Dart file and stops at its breakpoints."

[debuggers.configurations.body]
name = "Debug Dart program"
program = "${workspaceFolder}/bin/main.dart"
```

That is all it takes to be debugged: a configuration with `"adapter": "dart"` starts the program. With no configuration, F5 on a file in one of the `languages` starts the first one. The script is for what a configuration cannot say by itself:

```luau
-- Runs just before a session starts, and may wait for answers.
vireo.debug.register_config_provider("dart", function(config, ctx)
	if config.program then return end
	local file = vireo.editor.path()
	if not file or not file:match("%.dart$") then
		vireo.window.show_message("Open the Dart file to debug.", "warning")
		return false   -- give the session up
	end
	config.program = file
end)

vireo.debug.on("stopped", function(event)
	vireo.window.set_status("debug", `Dart: paused ({event.reason})`)
end)
vireo.debug.on("terminated", function()
	vireo.window.set_status("debug", nil)
end)

-- A request only this adapter has, which Vireo's debug view never sends.
vireo.commands.register("acme.dart-debug.vm-info", function()
	vireo.debug.custom_request("callService", { method = "getVM" }, function(body, err)
		vireo.window.show_message(err or vireo.json.encode(body))
	end)
end)
```

To debug another language, change the program, the arguments and the attributes. A debugger that runs a program needs `process`; one that reaches an adapter that runs already (`address = "127.0.0.1:4711"`) needs none, unless the adapter is on another computer, which needs `network`. See [Debuggers](../../crates/extensions/README.md#debuggers) and [Debugging](../../crates/extensions/README.md#debugging).
