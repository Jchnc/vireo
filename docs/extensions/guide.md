# Guide

The concepts behind every extension: what is in the folder, when it runs, what it may do, how it waits, what it costs and how to work on it. Each section says the idea once and links to the [reference](../../crates/extensions/README.md) for the details.

## Contents

- [Words used in these docs](#words-used-in-these-docs)
- [The folder](#the-folder)
- [The manifest](#the-manifest)
- [Activation](#activation)
- [The script](#the-script)
- [Waiting for answers](#waiting-for-answers)
- [Surfaces](#surfaces)
- [Permissions](#permissions)
- [Performance](#performance)
- [The development loop](#the-development-loop)
- [Testing an extension](#testing-an-extension)
- [Packaging and sharing](#packaging-and-sharing)
- [Built-in extensions](#built-in-extensions)
- [How people manage extensions](#how-people-manage-extensions)

## Words used in these docs

| Word | Means |
| --- | --- |
| **extension** | A folder with an `extension.toml`, and usually a script. The unit that is installed, switched off and updated. |
| **contribution** | What the manifest declares so that Vireo knows it without running anything: commands, key bindings, menu items, status bar items, settings, views, pages, themes, languages, tasks. |
| **command** | A named action. It is in the command palette as `<extension name>: <title>`, and a key, a menu item or a button can run it. |
| **view** | A small interface in the sidebar, or a tab of the bottom **panel**, that the script describes as a tree of elements. |
| **page** | The same kind of interface as a view, in a tab of the editor area, with room for the work. A **web page** is a page that is an HTML document of the extension's own. |
| **provider** | A function that answers a question about a document: completion, hover, formatting, code actions and the like. Vireo asks it, with a deadline. |
| **permission** | What the manifest must list for an extension to use the network, run programs, change files or show web pages. Without it the API does not exist. |
| **the person** | Whoever uses the extension, as opposed to its author. |

Positions in documents count from 1, with columns in characters. Examples in these docs are type-checked against `vireo.d.luau` and their manifests are parsed by Vireo, so they run as written.

## The folder

```text
extension.toml        the manifest: required
init.luau             the entry script, named by `main`: optional
lib/util.luau         loaded with require("lib/util")
themes/dusk.toml      a color theme
README.md             shown on the extension's page in Vireo
```

Everything a script can do goes through the global `vireo` table. Nothing else of Vireo or of the computer is reachable. Paths in the manifest use `/`, are relative and may not leave the folder.

## The manifest

`extension.toml` has an id, a name, a version, the API it is written for, and then everything the extension adds:

```toml
id = "acme.hello"                # <author>.<name>: lowercase letters, digits and hyphens
name = "Hello"
version = "0.1.0"
api = "1"                        # the extension API; Vireo refuses one it does not support
main = "init.luau"

[[commands]]
id = "acme.hello.hello"          # starts with the extension id and a dot
title = "Say Hello"
```

Two ideas run through the manifest:

- **Declared, not discovered.** Commands, key bindings, menus, status bar items, settings, views, pages, themes and languages are known without running the script. A key binding works the moment Vireo starts, and the script starts only when the binding is used.
- **Unknown keys are errors.** A typo fails with the file and line instead of being ignored. `vireo ext new` writes `extension.schema.json` beside the manifest, so an editor with the [taplo](https://taplo.tamasfe.dev) language server completes keys and shows their documentation as you type; Vireo does this for every `extension.toml` once taplo is installed.

Every key is in [Manifest](../../crates/extensions/README.md#manifest).

## Activation

An extension starts at most once and stays running. `activation` lists what starts it:

| Event | Starts the extension when |
| --- | --- |
| `onStartup` | Vireo has drawn its first frame |
| `onCommand:<id>` | the command runs: palette, key, menu or status bar |
| `onLanguage:<name>` | a file in that language is opened or saved |
| `onSave` | any file is saved |
| `onView:<id>` / `onPage:<id>` | the view is shown, or the page opened, for the first time |
| `onTests` / `onDebug:<type>` | the Testing view lists tests, or a session of the debugger starts |

With no `activation`, each declared command, view and page is its own event, which is right for most extensions. Reach for `onStartup` only when the extension must hear things before anyone uses it, such as every file that opens. [Session Files](../../examples/extensions/session-files) does, and says why in its manifest.

## The script

The script runs in its own sandboxed [Luau](https://luau.org) VM on its own thread. The sandbox has the standard libraries, read-only; `os` offers only `time`, `clock`, `date` and `difftime`; `io`, `debug` and the file-loading `require` of stock Luau are absent. `require("lib/util")` loads a module of the folder. Globals a script defines are private to its extension, and the `vireo` table is read-only.

The main chunk should register and return: commands with `vireo.commands.register`, handlers with `vireo.on`, providers with `vireo.languages.register_*`, renderers with `vireo.views.register` and `vireo.pages.register`. The work happens in those functions, when something calls them.

```luau
vireo.commands.register("acme.hello.hello", function(ctx)
	local who = if ctx.language then ctx.language .. " developer" else "stranger"
	vireo.window.show_message(`Hello, {who}.`)
end)
```

Every `vireo` function is documented in the [Luau API](../../crates/extensions/README.md#luau-api) with an example. `vireo.d.luau`, written into each new extension, has the same as types; point [luau-lsp](https://github.com/JohnnyMorganz/luau-lsp) at it for completion and checking:

```sh
luau-lsp lsp --definitions=vireo.d.luau
```

Vireo does this itself in an extension folder when luau-lsp is on the `PATH`.

## Waiting for answers

Reading the editor is instant: scripts read a snapshot. Everything that has to wait for the interface, the disk, the network or a program takes a **callback as its last argument** and calls it later, on the extension's thread, with `(value, err)`. `value` is nil when the person dismissed a question, and `err` is a message when something failed.

```luau
vireo.workspace.read_file("Cargo.toml", function(text, err)
	if err then
		vireo.window.show_message(err, "error")
		return
	end
	vireo.window.show_message(`{#text} bytes`)
end)
```

A chain of questions reads better inside `vireo.async`, where `vireo.await(fn, ...)` passes the callback for you and returns what it receives:

```luau
vireo.async(function()
	local index = vireo.await(vireo.window.pick, { "Words", "Lines" })
	if not index then return end
	local text = vireo.await(vireo.window.input, { prompt = "Goal" })
	vireo.window.show_message(`{index}: {text}`)
end)
```

Waiting costs nothing. A script that has finished its handler is asleep until the next job, and the work behind files, the network, programs and git happens on other threads. [Callbacks and await](../../crates/extensions/README.md#callbacks-and-await) has the rules.

## Surfaces

An extension reaches people through a few surfaces. Pick the smallest one that does the job.

| To | Use | Costs a script when |
| --- | --- | --- |
| run an action | a **command**, with a key binding, menu item or status bar item | it runs |
| show something about the text | **decorations**: a tint, text after a line, a gutter icon, an underline, rows or a widget between lines | it sets them; Vireo draws them |
| answer questions about code | **providers** and `vireo.diagnostics`, merged with the language server's | Vireo asks, with a deadline |
| show a small interface beside the editor | a **view** in the sidebar or panel | it is on screen |
| show a larger interface | a **page** in an editor tab, or a **web page** | it is open |
| be the editor of a file type | an **editor** entry that binds a pattern to a page | the file is open |
| add a language, theme or icon theme | declarative: no script | never |

Views, pages and widgets are **described, not drawn**: the script returns a tree of elements from `vireo.ui`, and Vireo draws it with the widgets of its own interface. The result follows the theme and the zoom, scrolls and takes the keyboard like Vireo's own views, and a slow script can never hold up the window, because Vireo draws what it last described. The elements are in [Views](../../crates/extensions/README.md#views).

The [cookbook](cookbook.md) builds one extension of each kind, and [What you can build](what-you-can-build.md) lists ideas by surface.

## Permissions

Without a permission, the API behind it does not exist. An extension names what it needs in the manifest:

```toml
id = "acme.fetch"
name = "Fetch"
version = "1.0.0"
permissions = ["network"]
```

| Permission | Allows |
| --- | --- |
| `network` | `vireo.http`; web pages may load web addresses |
| `process` | `vireo.process`, `vireo.terminals`, `vireo.tasks`, `[[tasks]]`, `[[language_servers]]` and `[[debuggers]]` that start a program |
| `files:write` | changing files in the open folders: `write_file`, `create_dir`, `rename`, `delete`, `apply_edit` |
| `files:outside-project` | reading, and with `files:write` changing, files outside the open folders |
| `webview` | web pages of the extension's own |

Installing an extension that asks for permissions lists them in plain words and waits for an answer; the extension's page lists them afterwards. An update that asks for more shows exactly the new ones. A script that uses a permission it did not declare fails with an error that names the permission.

Reading inside the open folders, the git history, timers, decorations, providers, views, pages and storage need no permission: they cannot reach beyond the project. Ask for the least you need, because people read the list. See [Permissions](../../crates/extensions/README.md#permissions).

## Performance

Vireo's promise is that no extension can slow typing, drawing or startup. The design makes it hard to break and cheap to keep:

- **Nothing before the first frame.** Manifests are read on a background thread, and a script starts only when an activation event happens.
- **Scripts never run on the interface thread.** Each extension has its own thread, its own VM and a budget of 2 seconds for each entry into the script and 64 MiB of memory. A script that runs away is stopped and the extension keeps working.
- **Questions have deadlines.** A provider is asked with a deadline of 150 ms to 3 s, depending on the kind, and what comes late is dropped. A language server is never held back for one. A question made stale by typing is cancelled before it runs.
- **Frequent events are debounced.** `change` fires 300 ms after typing pauses and `selection` at most every 120 ms. An extension that did not subscribe is never woken for them.
- **Drawing uses what was last described.** Decorations, marks in the explorer, views and pages are stored by Vireo and drawn without calling the script.

What stays with the author:

- Keep the main chunk short: register and return.
- Prefer `onCommand:` and `onLanguage:` to `onStartup`.
- In a handler of `change`, do work proportional to the change, or to the visible lines, not to the whole file. Read the document once and work on plain tables.
- Set decorations, marks and views as a whole, from state you keep, instead of one at a time.
- Look at the extension's page in the Extensions view after using it for a while: it shows the time to start, the calls, their total and longest time, and the memory. *Extensions: Show Running Extensions* shows every extension in one table and **Profile for 10 s** counts calls by function. When three calls of one extension take 200 ms or more within a minute, a quiet warning appears in the status bar.

The numbers are in [Limits](../../crates/extensions/README.md#limits) and [The performance contract](../../crates/extensions/README.md#the-performance-contract).

## The development loop

1. Run **Extensions: New Extension…** (or `vireo ext new acme.hello --template command`) to start from a template, or **Extensions: Develop Extension from Folder…** to load a folder you have. The extension runs from where it is, appears under *In development* in the Extensions view and is remembered until you choose *Stop Developing*.
2. Save any of its files. Vireo waits a moment for the saves to settle and reloads the extension: scripts start over, themes, languages and file associations are read again. A folder in development runs as soon as it loads, so a mistake in the main chunk shows without running a command. A folder in development inside a project stops when Vireo no longer trusts the project, and stays stopped until you add it as a folder in development again.
3. A mistake is reported with its file and line in a notification (with a *Go to Line* button), in the Problems panel and as an underline in the open file. Fix it, save, and they go away.
4. A web page of the extension has developer tools for an extension in development: *Extensions: Open Developer Tools of the Web Page*.

`print` and `vireo.log` write to the log, prefixed with the extension id.

## Testing an extension

There is no test runner for extension scripts; three tools cover what goes wrong.

**`vireo ext check [folder]`** validates the manifest, every file it names, the syntax of every `.luau` file, and that each declared command is registered and each registered command is declared. For a language it loads the grammar and compiles every query. It prints `file:line: error: message`, exits with 1 on errors, and does not run the script. Put it in CI. Warnings, such as a missing README, do not change the exit code.

**Type checking.** The definitions that come with the extension check a script against the whole API, in CI as well:

```sh
luau-lsp analyze --definitions vireo.d.luau init.luau
```

Module names in `require` count from the extension folder, which luau-lsp does not follow, so it reports each module as unknown; ignore those findings.

**Real files.** Keep sample files in the folder, as [KDL Language](../../examples/extensions/kdl-language) keeps `samples/server.kdl`, open them in a development window and edit. Put logic that does not touch `vireo` in modules under `lib/`, so a plain Luau runner can load and test it.

## Packaging and sharing

```sh
vireo ext pack [folder] [--out file]
```

runs the same checks and writes `<id>-<version>.vireoext`, a zip with `extension.toml` at its root. Hidden files, `target`, `node_modules`, symbolic links and other packages are left out. To install one, open the Extensions view and choose *Install from File…*, or drop the file on the window; *Install from Folder…* installs an unpacked extension. Vireo unpacks it beside the extensions folder, checks it the way `vireo ext check` does and only then moves it into place. Installing an id that is installed already updates it.

To share an extension, publish it to a registry, a folder of static files that any web server hosts: `vireo ext keygen` makes a signing key and `vireo ext publish` packs, signs and lists a release. People find it in the Browse tab and get its updates. The `categories`, `keywords`, `homepage` and `repository` keys of the manifest are what the listing is made from. See [Publishing](publishing.md).

## Built-in extensions

What Vireo comes with is listed as extensions, so that it is seen and managed the way what you install is. The Extensions view has a **Built-in** section after the installed extensions, folded until you open it or search (the filter finds them by what they hold, so `kotlin` finds Java and Kotlin, and `@builtin` as the first word lists only them). Each has a page that says what it holds: the languages with their files, names in code fences, grammars, queries and language servers, or the themes with whether they are dark or light, and which of them is in use. They are not folders: they need no installation and no permission, run no script and cost nothing at startup, since the grammars stay compiled into Vireo. Their version is Vireo's.

| Id | Holds |
| --- | --- |
| `vireo.rust`, `vireo.python`, `vireo.go`, `vireo.shell`, `vireo.toml`, `vireo.yaml`, `vireo.xml`, `vireo.markdown`, `vireo.docker`, `vireo.make`, `vireo.http` | the language of that name |
| `vireo.javascript` | JavaScript, TypeScript and TSX |
| `vireo.java` | Java and Kotlin |
| `vireo.cpp` | C and C++ |
| `vireo.web` | HTML and CSS |
| `vireo.json` | JSON and JSON with Comments |
| `vireo.lua` | Lua and Luau |
| `vireo.config` | `.env`, INI, properties, ignore files, `.gitattributes` and `CODEOWNERS` |
| `vireo.themes`, `vireo.github-theme`, `vireo.high-contrast`, `vireo.catppuccin`, `vireo.one`, `vireo.dracula` | Vireo Dark and Light; GitHub Dark and Light; High Contrast Dark and Light; Catppuccin Latte, Frappé, Macchiato and Mocha; One Dark and One Light; Dracula |
| `vireo.file-icons`, `vireo.file-icons-minimal`, `vireo.file-icons-vivid` | the three icon themes |

**Switching one off.** Disable and Enable are on its row and its page, apply at once and are remembered with the choices about installed extensions, in the `disabled` list of `extensions.json` in the configuration folder, where an id can also be added by hand. A language that is off is gone from the language picker, and its files open as plain text, with no colors, folds, outline, language server or typing rules of its own, unless another extension provides the language. Open files take the change without being closed. A theme that is off leaves the theme picker; if it was showing, Vireo shows the default for the appearance of the system and says so. An icon theme that is off leaves its picker, and Vireo's default icons show if it was chosen; choosing it again once it is back on is not needed, since the setting still names it. Vireo Dark, Vireo Light and the Vireo icon theme are what Vireo falls back to, so they cannot be switched off. Formatting, debugging and testing are features of Vireo itself, not of these extensions, and stay on.

**Replacing one with an extension.** An installed extension that contributes a language of the same name, or one of its aliases, wins over the built-in one. With a grammar of its own it replaces the grammar and the queries (the built-in queries are written for the built-in grammar, so they could not apply) and keeps what else the language has, such as its file extensions and comment markers; without one it adds its extensions, file names and queries to the built-in ones. The built-in extension's page says which of the two is in use, and its row says who replaced it. Several extensions may extend one language; the first grammar in the order they are listed is the one that is used. Switch the built-in extension off when you want the extension's language to stand alone, with only what the extension declares.

```toml
[[languages]]
name = "Rust"
extensions = ["rsx"]

[languages.grammar]
wasm = "grammar/rust.wasm"

[languages.queries]
highlights = "queries/highlights.scm"
```

Extension ids that are those of a built-in extension are refused, since the choice of switching one off is kept by id.

## How people manage extensions

Each extension in the Extensions view has buttons to disable, reload and open its folder, and a menu with *Uninstall…*, which deletes the extension's folder and what it stored. Everything applies at once and is remembered, with no restart: the key bindings, menu items, status bar items, settings, marks and decorations of an extension that is switched off go with it. Clicking a row opens the extension's page: its README, what it contributes, its permissions and what it has cost so far. A name that is easy to find and a README that says what the extension does in its first lines are the best documentation you can ship.
