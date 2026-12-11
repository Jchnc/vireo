# Extensions

An extension is a folder with an `extension.toml` and, when it needs logic, a script in [Luau](https://luau.org). It adds commands, key bindings, menu items, status bar items, settings, views, pages, themes, languages, language tools, tasks, tests and debuggers to Vireo. Its script runs in a sandbox on a thread of its own, so a slow or broken extension cannot freeze the editor, and it costs nothing until something it listens for happens.

Vireo's API is its own. It has few concepts, every function has an example, and the types for your editor come with each new extension.

## What an extension can add

Everything in the first group is declared in the manifest and needs no script.

| Add | With | Script |
| --- | --- | --- |
| a color theme, an icon theme | `[[themes]]`, `[[icon_themes]]` | none |
| a language: file types, comments, brackets, colors, folds, outline | `[[languages]]` with a WebAssembly grammar and queries | none |
| snippets, a language server, a task | `[[snippets]]`, `[[language_servers]]`, `[[tasks]]` | none; `process` for the server and the task |
| commands, key bindings, menu items, status bar items, settings | `[[commands]]`, `[[keybindings]]`, `[[menus]]`, `[[status_items]]`, `[[settings]]` | to run them |
| a view in the sidebar or the panel | `[[views]]` | to describe it |
| a page in an editor tab, or the editor of a file type | `[[pages]]`, `[[editors]]` | to describe it |
| completion, hover, diagnostics, formatting, code actions and more | `vireo.languages` providers, `vireo.diagnostics` | yes |
| marks in the editor and the explorer, widgets between lines | `vireo.decorations`, `vireo.explorer` | yes |
| tests in the Testing view, a debug adapter | `[[test_providers]]`, `[[debuggers]]` | optional |

[What you can build](what-you-can-build.md) has concrete ideas, from a one-line command to a Kanban board, and the APIs each one uses.

## Quick start

This takes five minutes and ends with an extension you can pack and share.

**1. Create it.** Open the command palette, run **Extensions: New Extension…**, type `acme.hello`, pick the `command` template and choose a folder. Vireo writes the extension, adds its folder to the workspace, opens `init.luau` and starts developing it: it runs from where it is, and saving any of its files reloads it. From a terminal:

```sh
vireo ext new acme.hello --template command
```

```text
hello/
  extension.toml          the manifest
  init.luau               the script
  README.md               shown on the extension's page in Vireo
  vireo.d.luau            types of the vireo API, for completion
  extension.schema.json   the schema of the manifest, for completion
```

**2. Write the command.** The manifest declares what exists, the script says what it does:

```toml
id = "acme.hello"
name = "Hello"
version = "0.1.0"
api = "1"
main = "init.luau"

[[commands]]
id = "acme.hello.shout"
title = "Shout the Selection"

[[keybindings]]
key = "alt-s"
command = "acme.hello.shout"
when = "editor"
```

```luau
vireo.commands.register("acme.hello.shout", function(ctx)
	if ctx.selection == "" then
		vireo.window.show_message("Select some text first.", "warning")
		return
	end
	vireo.editor.replace_selection(string.upper(ctx.selection))
end)
```

Save both files, select some text and press Alt+S, or run **Hello: Shout the Selection** from the palette. The new behavior is there as soon as you save, and a mistake is reported with its file and line in a notification, in the Problems panel and as an underline in the file.

**3. Show something.** A status bar item the script keeps up to date:

```toml
[[status_items]]
id = "lines"
icon = "text"
text = "Lines"
tooltip = "Lines in this file"
```

```luau
local function show()
	local count = vireo.editor.line_count()
	vireo.window.set_status("lines", if count then `{count} lines` else nil)
end

vireo.on("active_editor", show)
vireo.on("change", show)
```

For the item to be there before anyone runs the command, add `activation = ["onStartup"]` to the manifest. Without it, Vireo starts the extension when the command runs: lazy is the default, and it is the right choice unless the extension has to listen from the start.

**4. Check, pack and share.**

```sh
vireo ext check          # the manifest, the files it names and every script, with file:line
vireo ext pack           # acme.hello-0.1.0.vireoext, which anyone installs from the Extensions view
```

To publish it to a registry, see [Publishing](publishing.md).

## The documentation

| Page | Read it to |
| --- | --- |
| [Guide](guide.md) | learn the concepts: manifest, activation, permissions, the async model, performance, the development loop, testing |
| [Cookbook](cookbook.md) | build nine extensions, from a word counter to a debugger, each introducing one more part of the API |
| [What you can build](what-you-can-build.md) | find an idea, and the APIs it needs |
| [Extension API 1](api-1.md) | see the whole surface in one page, and what a version promises |
| [Reference](../../crates/extensions/README.md) | look up a manifest key or a function; every function has an example |
| [Publishing](publishing.md) | sign and host a registry so that others can install and update your extension |
| [Examples](../../examples/extensions) | read twelve complete extensions, each with a README |
| [Registry format](../../crates/gallery/README.md) | the `index.json` a registry serves |
