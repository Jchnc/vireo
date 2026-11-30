# Writing an extension

An extension is a folder with an `extension.toml` and, when it needs logic, Luau scripts. It can add commands to the command palette, key bindings, menu items, status bar items, settings, views in the sidebar or the bottom panel, themes, icon themes, file associations and language servers, and its scripts can read and change the editor and draw marks in it. This guide takes you from nothing to a packaged extension. The reference for the manifest and the `vireo` API is [crates/extensions/README.md](../../crates/extensions/README.md); this page links to it instead of repeating it.

## Quick start

Open the command palette and run **Extensions: New Extension…**. Type a name, pick a template (`command`, `theme` or `view`) and choose the folder to create it in. Vireo writes the extension, adds its folder to the workspace, opens `init.luau` and starts developing it: the extension runs from where it is, and saving any of its files reloads it.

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

## Permissions

An extension names what it needs in `permissions` in its manifest:

```toml
permissions = ["network"]
```

Without a permission the API behind it does not exist, so a script cannot reach for more than it declared. Installing an extension that asks for permissions shows them in plain words and waits for your answer; the extension's page lists them afterwards. The permissions and what each allows are in [Permissions](../../crates/extensions/README.md#permissions).

## Switching and removing

Each extension in the Extensions view has buttons to disable, reload and open its folder, and a menu with *Uninstall…*. Disabling is remembered between runs and applies at once, as do reloading and uninstalling: Vireo does not need a restart, and the key bindings, menu items, status bar items, settings and marks of an extension that is switched off go with it. An extension's page, which opens when you click its row, shows its README, what it contributes, its permissions and what it has cost so far: how long its script took to start, how many times it was called and how long that took, and the memory it holds.

## Performance

- Keep `main` short: register commands and handlers and return. Work belongs in handlers, which run when something happens.
- Prefer `onCommand:` and `onLanguage:` activation to `onStartup`.
- The page of your extension shows what it costs; look at it after using the extension for a while.

## Examples

[examples/extensions](../../examples/extensions) has a command extension (`word-count`), a larger one that uses key bindings, a menu item, a status bar item, settings and decorations (`margin-notes`), a sidebar view with a tree, a search field and pins that survive a restart (`session-files`), a board that opens `*.board.json` files as a page with drag and drop (`kanban`), a dashboard page (`project-pulse`), a dark theme (`dusk-theme`) and a light theme (`harbor-light`). Copy one and change it.
