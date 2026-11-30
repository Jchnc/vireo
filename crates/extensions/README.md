# vireo-extensions

Extension manifests and the Luau host. An extension is a folder with an `extension.toml` and, when it needs logic, Luau scripts. This crate is headless: it parses manifests, runs scripts, checks, packs and installs extension folders, and hands the interface a stream of `Request`s. Nothing here depends on the UI. For a walk through writing one, see [Writing an extension](../../docs/extensions/writing-an-extension.md); this page is the reference.

This file is the reference for **extension API version 1**. Start from `examples/extensions/margin-notes`: it uses key bindings, a menu item, a status bar item, settings and decorations in about 120 lines.

## Manifest

```toml
id = "acme.word-count"         # required; lowercase [a-z0-9-] segments separated by '.'
name = "Word Count"            # required display name
version = "1.0.0"              # required; major.minor.patch with an optional -pre suffix
api = "1"                      # the extension API it is written for; "1" when left out
description = "..."            # optional
authors = ["..."]              # optional
main = "init.luau"             # optional entry script, inside the extension folder
activation = ["onStartup", "onCommand:acme.word-count.count", "onLanguage:Rust", "onSave"]
permissions = ["network", "files:outside-project", "process"]   # optional, see Permissions

[[themes]]                     # path to a Vireo theme, relative, must exist, .toml
path = "themes/dusk.toml"

[[icon_themes]]                # path to an icon theme for files and folders, relative, must exist, .json
path = "icons/dusk.json"

[[languages]]                  # file associations for languages Vireo already highlights
name = "Rust"
extensions = ["rsx"]           # without the dot
file_names = []                # exact names such as "Justfile"
line_comment = "//"            # optional override

[[language_servers]]
language = "Python"
name = "ruff"
command = "ruff"
args = ["server"]

[[commands]]
id = "acme.word-count.count"   # must start with the extension id and a dot
title = "Count Words"          # palette label: "<extension name>: <title>"
```

`permissions` names what the extension asks to be allowed to do; each is one of `network` (send and receive data over the network), `files:outside-project` (read files outside the open folders) and `process` (run programs). The APIs behind a permission do not exist for an extension that did not ask for it. Installing an extension that asks for any lists them in plain words before anything is installed.

Unknown keys are errors. Errors name the file and, when it can be found, the line. Paths use `/`, are relative and may not leave the extension folder (symlinks included).

**`api`** is the major version of this reference. Vireo refuses an extension that names another one (`the extension needs api 2, but this Vireo supports api 1; update Vireo`). A minor part (`"1.2"`) is accepted and ignored; new functions are added to a version without breaking it.

**`activation`** lists the events that start the script. When it is missing or empty, every declared command is an `onCommand` event. An extension starts at most once and stays running until `deactivate_all`.

| Event | Starts the extension when |
| --- | --- |
| `onStartup` | the host calls `activate_on_startup`, after the first frame |
| `onCommand:<id>` | the command runs: from the palette, a key, a menu or the status bar |
| `onLanguage:<name>` | a file in that language (case-insensitive) is opened or saved |
| `onSave` | any file is saved |

What the manifest declares below is known without running the script, so key bindings, menus and status bar items exist before the extension starts. Running one starts it.

### Key bindings

```toml
[[keybindings]]
key = "alt-n"                      # modifiers ctrl, alt, shift, cmd, win; "ctrl-k ctrl-w" is a chord
command = "acme.word-count.count"  # a command the extension declares
when = "editor && language:Rust"   # optional
```

`when` joins terms with `&&`; API version 1 has two: `editor` (a text editor has the focus) and `language:<name>` (the file is in that language, ignoring case; it implies `editor`). People can rebind or remove these keys in their own `keybindings.json`.

### Menu items

```toml
[[menus]]
place = "editor"                   # "editor", "explorer-file", "explorer-folder" or "tab"
command = "acme.word-count.count"
when = "language:Markdown"         # optional; the language of the file the menu is about
```

The item is titled as the command is. A command run from the explorer gets the file or folder in `ctx.file`; from the editor or a tab, the active file as usual.

### Status bar items

```toml
[[status_items]]
id = "count"                       # update it from the script with set_status("count", ...)
text = "Words"                     # shown until the script sets another
icon = "type"                      # optional Lucide icon, see Icons
tooltip = "Words in this file"     # optional
command = "acme.word-count.count"  # optional; run when the item is clicked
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

Settings appear in Vireo's Settings under *Extensions*, in a group named after the extension, and are kept in `settings.json` as `"extensions": { "acme_word-count": { "goal": 500 } }` (the id's dots written as underscores). A number is whole when its default, `min` and `max` are written without a fraction. Read them with `vireo.settings.get`; a value that does not fit the declaration reads as the default.

### Permissions

`permissions` lists what the extension asks to be allowed to do. The API behind a permission does not exist without it: `vireo.http` is `nil` unless `"network"` is listed.

| Permission | Allows |
| --- | --- |
| `network` | `vireo.http`: requests to servers on the network |
| `files:outside-project` | `vireo.workspace.read_file` on files outside the open folders |
| `process` | `vireo.process`: starting programs |

`Manifest::permissions` and `Permission::describe` give the list and a sentence for each, for the screen that asks before an extension is installed.

## Command line

```sh
vireo ext new <name> [--template command|theme] [--dir <folder>]
vireo ext check [<folder>]
vireo ext pack [<folder>] [--out <file>]
```

`new` writes an extension: its manifest, a script or theme, a README and `vireo.d.luau`, the Luau types of the API below. A name without a `.` gets the id `local.<name>`. `check` validates the manifest, the files it names and the syntax of every `.luau` file, printing `file:line: error: message` and exiting with 1 on errors; it also reports a command that is declared and never registered, or registered and never declared. `pack` runs the same checks and writes `<id>-<version>.vireoext`, a zip with `extension.toml` at its root. In Rust: `check`, `pack`, `prepare` (unpack a folder or a package beside the extensions folder and check it) followed by `Prepared::commit`, and `uninstall`.

`types/vireo.d.luau` follows the API below one member per line; a unit test fails when the two list different functions.

## Host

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
| `set_folders(Vec<PathBuf>)` | the open folders, the first being the project |
| `set_settings(id, values)` | what people set for an extension's settings; changed keys reach the script as `setting` events |
| `answer(&Token, Result<Value, String>)` | the answer to a `Request` that carries a `Token` (a notification with actions, `Pick`, `Input`, `ReadClipboard`, `Edit` with a callback) |
| `emit(Event)` | `Opened`, `Saved`, `Changed`, `ActiveEditorChanged`, `SelectionChanged` |
| `profile(id)`, `profiles()` | what a running extension has cost: activation time, calls, total and longest call time, memory |

`Changed` and `SelectionChanged` fire often: the sender should wait for a pause or a beat, and the host queues at most one of each per extension. An extension that did not subscribe to an event is never woken for it.

## Luau API

Scripts see a global `vireo` table and nothing else from the host. Positions count from 1: `{ line = 1, col = 1 }`, with `col` in characters. A range is `{ from = pos, to = pos }`.

### Basics

```lua
vireo.extension            -- { id = "...", name = "...", version = "..." }
print(...)  vireo.log(...) -- the log, prefixed with "[<id>] "
require("lib/util")        -- <ext>/lib/util.luau or <ext>/lib/util/init.luau
```

`require` takes relative names with `/` separators, runs the module once and caches its result. Names that are absolute, contain `..`, `\` or `:`, or that resolve (through a symlink) outside the extension folder are errors, as are cycles.

### Commands

```lua
vireo.commands.register(id, function(ctx) end)
```
Registers the handler of a command the manifest declares; an undeclared or twice registered id raises an error. `ctx` is `{ file, language, selection, text }`; `file`, `language` and `text` may be nil, and `text` (the whole document) is nil above 1 MiB.

```lua
vireo.commands.register("acme.shout", function(ctx)
	vireo.editor.replace_selection(string.upper(ctx.selection))
end)
```

```lua
vireo.commands.run(id)
```
Runs any command: the palette label of a built-in one, or the id of an extension's.

```lua
vireo.commands.run("Go to Line")
```

### Events

```lua
vireo.on(event, function(e) end)
```

| Event | When | `e` |
| --- | --- | --- |
| `"open"` | a file was opened | `{ file, language }` |
| `"save"` | a file was saved | `{ file, language }` |
| `"change"` | the text changed and typing paused (300 ms) | `{ file, language }` |
| `"active_editor"` | another editor became the active one, or none is open | `{ file, language }`, `file` may be nil |
| `"selection"` | the cursor or selection moved (at most every 120 ms) | `{ file, language }` |
| `"setting"` | a setting changed | `{ key, value }` |

Handlers read the current state with `vireo.editor`; an event is a hint to look, not a copy of what changed.

```lua
vireo.on("change", function()
	vireo.window.set_status("lines", `{vireo.editor.line_count()} lines`)
end)
```

### Reading the editor

All of these read the active editor and return nil when there is none. They are answered from a snapshot, so they never wait.

```lua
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

```lua
vireo.editor.insert(text)             -- at every cursor
vireo.editor.replace_selection(text)
```

```lua
vireo.editor.edit(edits, callback?)
```
Applies edits as **one undo step**. Each edit is `{ from = pos, to = pos?, text = "..." }`; leave out `to` to insert. Positions refer to the document as `vireo.editor` last read it, must lie inside it, and edits must not overlap, or an error is raised. If the document changed in between, nothing is applied and `callback(nil, "the document changed since it was read")` is called; on success `callback(true)`.

```lua
-- Number the lines of the selection.
local range = vireo.editor.selection()
local edits = {}
for line = range.from.line, range.to.line do
	table.insert(edits, { from = { line = line, col = 1 }, text = `{line}. ` })
end
vireo.editor.edit(edits)
```

```lua
vireo.editor.select(range)   -- { from = pos, to = pos? }: select and show it; no `to` is a cursor
```

### Decorations

Decorations are marks an extension draws in an editor. They belong to the extension: setting replaces its marks in that file, clearing takes them away, and they follow the text as it is edited until the extension sets them again. They are stored by Vireo and drawn without calling the script.

```lua
vireo.decorations.set(path_or_nil, items)   -- nil: the active file
vireo.decorations.clear(path_or_nil)        -- nil: every file
```

Each item has one of four kinds and an optional `tone`:

| Item | Draws |
| --- | --- |
| `{ line = 3, highlight = true }` | a tint behind the line |
| `{ line = 3, after = "text" }` | text after the end of the line (200 characters at most, cut to fit) |
| `{ line = 3, icon = "bug" }` | a Lucide icon in the gutter |
| `{ from = pos, to = pos, underline = true }` | a wavy line under the characters, on one line |

`tone` is `"accent"` (the default), `"info"`, `"success"`, `"warning"`, `"error"` or `"muted"` (the default of `after`); the theme chooses the colors. At most 20 000 items per call.

```lua
vireo.decorations.set(nil, {
	{ line = 3, icon = "bug", tone = "error" },
	{ line = 3, after = "  unused", tone = "muted" },
})
```

### Window

```lua
vireo.window.show_message(text, options?, callback?)
```
Shows a notification. `options` is a level (`"info"`, the default, `"warning"` or `"error"`) or `{ level = "warning", actions = { "Open", "Later" } }`; up to four actions become buttons. With a callback, it is called with the number of the button pressed. A message dismissed without a choice never calls it.

```lua
vireo.window.show_message("Build finished.", { actions = { "Open log" } }, function(choice)
	if choice == 1 then vireo.workspace.open("build.log") end
end)
```

```lua
vireo.window.set_status(key, status)
```
Sets a status bar item: `key` is the `id` of one the manifest declares, or a name of the script's own. `status` is text, a table `{ text, icon, tooltip }`, or nil to hide the item.

```lua
vireo.window.set_status("count", { text = "42 words", tooltip = "In this file" })
```

```lua
vireo.window.pick(items, options?, callback)
```
Asks the person to choose. `items` are strings or `{ label, detail }`; `options` is `{ placeholder }`. The callback gets the number of the choice, or nil when dismissed.

```lua
vireo.window.pick({ "Words", { label = "Lines", detail = "per file" } }, function(index) end)
```

```lua
vireo.window.input(options?, callback)
```
Asks for a line of text. `options` is `{ prompt, placeholder, value }`. The callback gets the text, or nil when dismissed.

```lua
vireo.window.input({ prompt = "Daily goal", value = "500" }, function(text) end)
```

### Clipboard

```lua
vireo.clipboard.read(callback)   -- callback(text): nil when the clipboard holds no text
vireo.clipboard.write(text)
```

### Workspace

```lua
vireo.workspace.folders()        -- { "C:\\work\\app", ... }: the open folders, the project first
vireo.workspace.open(path)       -- open a file; a relative path is relative to the project
```

```lua
vireo.workspace.read_file(path, callback)   -- callback(text, err)
vireo.workspace.find_files(glob, callback)  -- callback(paths, err)
```
`read_file` reads a UTF-8 text file of up to 8 MiB; a relative path is relative to the first folder. It only reads inside the open folders unless the extension has the `files:outside-project` permission. `find_files` matches a glob such as `src/**/*.rs` against paths relative to each folder, skipping hidden files and what `.gitignore` excludes, and returns at most 5 000 absolute paths. Both run off the extension's thread.

```lua
vireo.workspace.read_file("Cargo.toml", function(text, err)
	if text then vireo.window.show_message(#text .. " bytes") end
end)
```

### Settings

```lua
vireo.settings.get(key)   -- the value people set, or the default; an error for a key that is not declared
```

React to changes with `vireo.on("setting", ...)`.

### Callbacks and `await`

Every function that has to wait for the interface, the disk or the network takes a **callback as its last argument** and calls it later, on the extension's thread, with `(value, err)`: `value` is nil when the person dismissed a question, and `err` is a message when something failed.

To write a chain of questions in order, run it inside `vireo.async` and call `vireo.await(fn, ...)`, which passes the callback for you and returns what the callback receives:

```lua
vireo.async(function()
	local index = vireo.await(vireo.window.pick, { "Words", "Lines" })
	if not index then return end
	local text = vireo.await(vireo.window.input, { prompt = "Goal" })
	vireo.window.show_message(`{index}: {text}`)
end)
```

An error inside `vireo.async` is reported like any other script error. `vireo.await` outside `vireo.async` is an error.

### Network (permission `network`)

```lua
vireo.http.get(url, options?, callback)
vireo.http.post(url, body, options?, callback)
```
`options` is `{ headers = { ["Accept"] = "application/json" }, timeout = 10 }` (seconds, at most 120, default 30). The callback gets `{ status, body, headers }` (header names in lower case) or `nil, err`; a response with an error status is still a response. Bodies are cut at 8 MiB. Cookies are not kept.

```lua
vireo.http.get("https://example.com/api", { timeout = 5 }, function(response, err)
	if response and response.status == 200 then print(response.body) end
end)
```

### Programs (permission `process`)

```lua
vireo.process.run(command, args, options?, callback)
```
Starts a program, without a shell, in the project folder. `options` is `{ cwd, stdin, timeout }`. The callback gets `{ code, stdout, stderr }` (output cut at 8 MiB each) or `nil, err` when it could not start or outlived the timeout, in which case it is killed.

```lua
vireo.process.run("git", { "rev-parse", "--short", "HEAD" }, function(result)
	if result and result.code == 0 then vireo.window.set_status("rev", result.stdout) end
end)
```

### Icons

An `icon` is the name of a Lucide icon in kebab case, such as `list-todo`, `bug` or `triangle-alert`: any icon Vireo itself draws (they are listed in `crates/ui/src/assets.rs`). A name Vireo does not have draws nothing.

### Sandbox

Scripts run in Luau's sandbox: the standard libraries are read-only, `io`, `debug`, `package`, `loadstring` and the file `require` of stock Luau are absent, and `os` only offers `time`, `clock`, `date` and `difftime`. Globals a script defines are private to its extension. The `vireo` table is read-only. An error raised by an API function reaches `pcall` as an error object: use `tostring(err)` to read it.

## Limits

| Limit | Value |
| --- | --- |
| Time per entry into Lua (main chunk, one command, one event handler, one callback) | 2 s, wall clock |
| Memory per VM | 64 MiB |
| `ctx.text` | omitted above 1 MiB |
| Script or module file | 4 MiB |
| Requests in flight (files, network, programs), all extensions together | 16 |

The first two can be changed with `Host::with_limits`. When the time budget runs out the VM raises an error that `pcall` cannot swallow for long: every later check fails too. A native call that never returns to the VM, such as a pathological `string.find`, is not interrupted. Hitting the memory limit raises an out-of-memory error and the heap is collected afterwards. Either way the host sends `Request::ScriptError` and the extension handles the next job normally.

Waiting costs nothing: a script that has finished its handler is asleep until the next job, and the work behind `read_file`, `find_files`, `http` and `process` happens on other threads.
