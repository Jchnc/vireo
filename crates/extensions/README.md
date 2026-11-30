# vireo-extensions

Extension manifests and the Luau host. An extension is a folder with an `extension.toml` and, when it needs logic, Luau scripts. This crate is headless: it parses manifests, runs scripts, checks, packs and installs extension folders, and hands the interface a stream of `Request`s. Nothing here depends on the UI. For a walk through writing one, see [Writing an extension](../../docs/extensions/writing-an-extension.md); this page is the reference.

## Manifest

```toml
id = "acme.word-count"         # required; lowercase [a-z0-9-] segments separated by '.'
name = "Word Count"            # required display name
version = "1.0.0"              # required; major.minor.patch with an optional -pre suffix
description = "..."            # optional
authors = ["..."]              # optional
main = "init.luau"             # optional entry script, inside the extension folder
activation = ["onStartup", "onCommand:acme.word-count.count", "onLanguage:Rust", "onSave"]
permissions = ["network"]      # optional; what the extension asks to be allowed, shown before it is installed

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

`activation` lists the events that start the script. When it is missing or empty, every declared command is an `onCommand` event. An extension starts at most once and stays running until `deactivate_all`.

| Event | Starts the extension when |
| --- | --- |
| `onStartup` | the host calls `activate_on_startup` |
| `onCommand:<id>` | the command runs |
| `onLanguage:<name>` | a file in that language (case-insensitive) is opened or saved |
| `onSave` | any file is saved |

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

Every activated extension owns a Luau VM on a thread named `ext-<id>`, fed by a queue of jobs, so a slow script never blocks the caller or another extension. Methods return quickly; script failures arrive as `Request::ScriptError` and leave the extension usable. `Host::deactivate` stops one extension; `Host` stops and joins all threads on drop. `Host::profile` tells what a running extension has cost: how long its main script took, how many entries into the script there were since and how long they took, and the memory it holds.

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

## Limits

| Limit | Value |
| --- | --- |
| Time per entry into Lua (main chunk, one command, one event handler) | 2 s, wall clock |
| Memory per VM | 64 MiB |
| `ctx.text` | omitted above 1 MiB |
| Script or module file | 4 MiB |

Both limits can be changed with `Host::with_limits`. When the time budget runs out the VM raises an error that `pcall` cannot swallow for long: every later check fails too. A native call that never returns to the VM, such as a pathological `string.find`, is not interrupted. Hitting the memory limit raises an out-of-memory error and the heap is collected afterwards. Either way the host sends `Request::ScriptError` and the extension handles the next job normally.
