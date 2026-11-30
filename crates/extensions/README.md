# vireo-extensions

Extension manifests and the Luau host. An extension is a folder with an `extension.toml` and, when it needs logic, Luau scripts. This crate is headless: it parses manifests, runs scripts and hands the interface a stream of `Request`s. Nothing here depends on the UI.

## Manifest

```toml
id = "acme.word-count"         # required; lowercase [a-z0-9-] segments separated by '.'
name = "Word Count"            # required display name
version = "1.0.0"              # required; major.minor.patch with an optional -pre suffix
description = "..."            # optional
authors = ["..."]              # optional
main = "init.luau"             # optional entry script, inside the extension folder
activation = ["onStartup", "onCommand:acme.word-count.count", "onLanguage:Rust", "onSave"]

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

[[views]]
id = "acme.word-count.stats"   # must start with the extension id and a dot
title = "Statistics"           # the title of the view, and the tip of its icon on the view rail
icon = "chart-bar"             # optional Lucide icon name; a puzzle piece when missing
```

Unknown keys are errors. Errors name the file and, when it can be found, the line. Paths use `/`, are relative and may not leave the extension folder (symlinks included).

`activation` lists the events that start the script. When it is missing or empty, every declared command is an `onCommand` event and every declared view an `onView` event. An extension starts at most once and stays running until `deactivate_all`.

| Event | Starts the extension when |
| --- | --- |
| `onStartup` | the host calls `activate_on_startup` |
| `onCommand:<id>` | the command runs |
| `onLanguage:<name>` | a file in that language (case-insensitive) is opened or saved |
| `onSave` | any file is saved |
| `onView:<id>` | the view is shown for the first time |

## Host

```rust
let (extensions, errors) = vireo_extensions::load_dir(&extensions_dir);
let host = Host::new(|request| forward_to_ui(request)); // runs on extension threads
host.register(&extensions);
host.activate_on_startup();
host.run_command("acme.word-count.count", context)?;
host.emit(Event::Saved { file, language });
```

Every activated extension owns a Luau VM on a thread named `ext-<id>`, fed by a queue of jobs, so a slow script never blocks the caller or another extension. Methods return quickly; script failures arrive as `Request::ScriptError` and leave the extension usable. `Host` stops and joins all threads on drop.

## Luau API

Scripts see a global `vireo` table and nothing else from the host.

```lua
vireo.extension = { id = "...", name = "...", version = "..." }

vireo.commands.register(id, function(ctx) end)
-- ctx = { file, language, selection, text }; file, language and text may be nil.
-- `text` is the whole document and is nil above 1 MiB.
-- Registering an id the manifest does not declare, or registering twice, raises an error.

vireo.on("save" | "open", function(event) end)   -- event = { file, language }

vireo.window.show_message(text, level?)          -- level: "info" (default) | "warning" | "error"
vireo.window.set_status(key, text_or_nil)        -- nil removes the item

vireo.editor.insert(text)                        -- at the cursor
vireo.editor.replace_selection(text)
vireo.workspace.open(path)

vireo.log(...)                                   -- tracing at info level, prefixed "[<id>] "
print(...)                                       -- same as vireo.log
require("lib/util")                              -- <ext>/lib/util.luau or <ext>/lib/util/init.luau
```

`require` takes relative names with `/` separators, runs the module once and caches its result. Names that are absolute, contain `..`, `\` or `:`, or that resolve (through a symlink) outside the extension folder are errors, as are cycles.

Scripts run in Luau's sandbox: the standard libraries are read-only, `io`, `debug`, `package`, `loadstring` and the file `require` of stock Luau are absent, and `os` only offers `time`, `clock`, `date` and `difftime`. Globals a script defines are private to its extension. The `vireo` table is read-only.

## Views

An extension can add its own views to the sidebar, each with a button on the view rail. It does not draw them: it describes them, in Luau, as a tree of a few elements, and Vireo draws that tree with the widgets of its own views. A view therefore follows the theme and the zoom, scrolls, folds, takes the keyboard and opens its menus exactly like the ones Vireo ships, and a script can never hold up the window: the script runs on its own thread, Vireo draws what it last described, and a view whose script is slow shows a quiet placeholder until it has something to show.

A view needs three things: a `[[views]]` entry in `extension.toml`, a render function registered for it, and the elements the function returns.

```lua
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

```lua
vireo.on("save", function() view:refresh() end)
```

`view` is the table `render` is called with. It has `view.id`, `view:refresh()`, and `view:render(tree)`, which hands over a tree directly instead of returning it, for a script that has one ready outside `render`:

```lua
vireo.on("save", function(event)
	view:render(ui.text("Last saved: " .. event.file))
end)
```

### Elements

Every element is made by a helper of `vireo.ui`, which takes one table and returns it. Fields a script leaves out take their default. What an element holds goes in its array part, or in the field named below, whichever reads better. A string among the elements is a paragraph, and `false` leaves a place empty, so `show_hint and ui.text("...")` works. An element without a `key` is keyed by its position; give a `key` to every element that can come and go.

| Helper | Is for |
| --- | --- |
| `ui.section` | a titled group that can fold away |
| `ui.list` and `ui.row` | rows, flat or nested as a tree |
| `ui.text` | a paragraph |
| `ui.button` | something to press |
| `ui.input` | a text field, or a search field |
| `ui.toggle` | an on/off switch |
| `ui.select` | a choice of one among a few values |
| `ui.progress` | a bar that fills |
| `ui.empty` | what to say when there is nothing to show |
| `ui.divider` | a thin line between two groups |

A view returns one element or a table of them, top to bottom. Icons are Lucide names such as `"file"` or `"folder-open"`, any icon of [lucide.dev](https://lucide.dev/icons); a name that is not one draws nothing.

#### ui.section

```lua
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

```lua
ui.list{
	key = "files",
	selected = "src/main.rs",            -- the key of the row that starts selected
	on_select = function(key) end,       -- the selection moved onto the row with this key
	rows = {                             -- or the array part: ui.list{ row_a, row_b }
		ui.row{
			key = "src/main.rs",             -- unique in the list, at any depth
			label = "main.rs",
			description = "src",             -- smaller, muted, cut off first
			icon = "file",
			badge = "2",                     -- a short word or number in a pill
			tone = "warning",                -- "plain" "muted" "accent" "success" "warning" "danger"
			on_click = function(key) end,    -- clicked, or Enter pressed on it
			actions = { { icon = "pin", tooltip = "Pin", on_click = function(key) end } },
			menu = {                         -- a right click; "-" is a separator
				{ label = "Open", icon = "file", on_click = function(key) end },
				"-",
				{ label = "Forget", icon = "x", danger = true, on_click = function(key) end },
			},
			children = { ui.row{ ... } },    -- makes the row a branch
			open = true,                     -- a branch starts open
		},
	},
}
```

A list is virtualized: ten thousand rows cost what the rows in sight cost. Every function of a row receives the row's `key`, so one function can serve every row. Selecting, opening and closing are done by Vireo with the keys of its other trees: Up and Down move, Right opens a branch or steps into it, Left closes it or steps out, Enter and Space do what a click does.

`children` is a table of rows, or a function that returns one. A function is called **only when the row is opened**, and the row shows a spinner until its rows arrive, so a huge tree can be read as it is explored:

```lua
ui.row{ key = path, label = name, children = function() return rows_of(path) end }
```

An open lazy row is read again each time the view is drawn, so what `children` returns follows the data; a row that is closed forgets its children.

#### ui.text

```lua
ui.text("Plain words.")
ui.text{ content = "Saved **3** files to `out/`.", markdown = true, tone = "muted" }
```

With `markdown = true` the text may use `**bold**`, `_italic_` and `` `code` ``, and nothing else; a marker with no partner stays as written. Text wraps.

#### ui.button

```lua
ui.button{ label = "Scan", icon = "refresh-cw", style = "primary", disabled = scanning, on_click = scan }
```

`style` is `"primary"` (the one thing to do), `"secondary"` (the default) or `"ghost"`.

#### ui.input

```lua
ui.input{
	key = "filter", search = true, placeholder = "Filter files",
	value = filter,                              -- optional
	on_change = function(text) filter = text end,
	on_submit = function(text) run(text) end,    -- Enter
}
```

Without `value` the field keeps what the person types and the script only hears about it. With `value` the script owns the text: set it and the field shows it. Vireo never overwrites a field while the person's latest typing is still on its way to the script, so a field does not jump back while it is typed in.

#### ui.toggle

```lua
ui.toggle{ key = "grouped", label = "Group by language", value = grouped, on_change = function(on) grouped = on end }
```

#### ui.select

```lua
ui.select{
	key = "mode", placeholder = "Mode", value = mode,
	options = { "fast", "careful", { value = "x", label = "Experimental" } },
	on_change = function(value) mode = value end,
}
```

#### ui.progress

```lua
ui.progress{ value = 0.4, label = "Indexing" }    -- 0 to 1
ui.progress{ label = "Waiting for the server" }    -- no value: a quiet loading note
```

#### ui.empty

```lua
ui.empty{
	icon = "inbox", title = "Nothing here yet", hint = "Open a file to start.",
	action = { label = "Open file", icon = "file", on_click = open },
}
```

#### ui.divider

```lua
ui.divider()
```

### What a script cannot do

An element is a plain table: no styles, colors, sizes or custom drawing, so every view has Vireo's own look. A render may hold at most 200,000 elements nested at most 32 deep, and text is cut at 64 KiB; give rows lazy `children` instead of building a whole tree. A mistake in a tree (an element that is not from `vireo.ui`, two rows with one key, a `label` that is not a string) does not raise a notification: the view says what is wrong, in the script's own words, with a button to try again.

### From the host

A host sends `Host::view_event(view_id, ViewEvent::Show, seq)` when a view comes on screen, which starts the extension if need be, then `ViewEvent::Run`, with a handler id from the tree, whenever the person uses an element, and `ViewEvent::Expand` when a lazy row is opened or closed. Updates arrive as `Request::ViewUpdate`: an `Arc<ViewTree>` (the same `Arc` while nothing changed) or the message of a failure, with the `seq` of the latest event they reflect.

## Limits

| Limit | Value |
| --- | --- |
| Time per entry into Lua (main chunk, one command, one event handler) | 2 s, wall clock |
| Memory per VM | 64 MiB |
| `ctx.text` | omitted above 1 MiB |
| Script or module file | 4 MiB |

Both limits can be changed with `Host::with_limits`. When the time budget runs out the VM raises an error that `pcall` cannot swallow for long: every later check fails too. A native call that never returns to the VM, such as a pathological `string.find`, is not interrupted. Hitting the memory limit raises an out-of-memory error and the heap is collected afterwards. Either way the host sends `Request::ScriptError` and the extension handles the next job normally.
