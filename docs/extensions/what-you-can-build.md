# What you can build

Ideas for extensions, grouped by what they touch and ordered from an afternoon to a project. Each lists the parts of the API it needs and the starter that shows the technique. None of them needs more than the permissions named.

Levels: **basic** is a manifest and a script of a few dozen lines, **intermediate** adds state or an interface, **advanced** combines several parts of the API. Every extension below runs only when something it listens for happens, and none runs on the typing path.

## Commands and text

Actions the person runs, from the palette, a key, a menu or the status bar.

- **Case converter** (basic). Upper, lower, snake and camel case for the selection. [`vireo.commands`](../../crates/extensions/README.md#commands), [`vireo.editor.replace_selection`](../../crates/extensions/README.md#changing-the-editor). Starter: [Word Count](../../examples/extensions/word-count).
- **Insert the date or a UUID** (basic). [`vireo.editor.insert`](../../crates/extensions/README.md#changing-the-editor) writes at every cursor.
- **Sort and number lines** (intermediate). One undo step for any number of edits with [`vireo.editor.edit`](../../crates/extensions/README.md#changing-the-editor).
- **Quick open from a list** (basic). Ask which template, snippet or file with [`vireo.window.pick`](../../crates/extensions/README.md#window) and [`input`](../../crates/extensions/README.md#window), then insert it or open it with [`vireo.workspace.open`](../../crates/extensions/README.md#workspace).
- **Paste as something else** (intermediate). Read the clipboard with [`vireo.clipboard`](../../crates/extensions/README.md#clipboard) (it asks for the `clipboard:read` permission), turn JSON into a table or a list into Markdown, and insert.

## Feedback in the editor

Marks Vireo stores and draws, so nothing runs while you scroll.

- **Notes in the margin** (intermediate). Icons in the gutter for `TODO` and `FIXME`, a count in the status bar, a key to jump to the next. [`vireo.decorations`](../../crates/extensions/README.md#decorations), [status bar items](../../crates/extensions/README.md#status-bar-items), [settings](../../crates/extensions/README.md#settings), [key bindings](../../crates/extensions/README.md#key-bindings). Starter: [Margin Notes](../../examples/extensions/margin-notes).
- **Line age, ownership or coverage** (advanced). Text after a line from [`vireo.git.blame`](../../crates/extensions/README.md#git-read-only) or from a coverage report read with [`vireo.workspace.read_file`](../../crates/extensions/README.md#workspace).
- **Test results under their functions** (advanced). Rows of text above a line, with a clickable piece that runs the test again: [Rows between lines](../../crates/extensions/README.md#rows-between-lines).
- **Pictures, swatches and charts between the lines** (advanced). Elements of `vireo.ui` as widgets: [Widgets between lines](../../crates/extensions/README.md#widgets-between-lines). Starter: [Inline Previews](../../examples/extensions/inline-previews).
- **A review thread under a line** (advanced). A widget with a field to reply in, kept with [`vireo.storage`](../../crates/extensions/README.md#storage).

## Language tools

What a language server does, for the languages and files you name, merged with the real server's answers. Every question has a deadline and is dropped when typing makes it stale.

- **A linter for a config format** (intermediate). [`vireo.diagnostics`](../../crates/extensions/README.md#diagnostics) with quick fixes. Starter: [Env Guard](../../examples/extensions/env-guard).
- **A formatter** (intermediate). [`register_formatter`](../../crates/extensions/README.md#formatting); Vireo works out the smallest edits from the text you return, so cursors and marks stay put.
- **Snippets** (basic, no script). A `[[snippets]]` entry and a TOML file: [Snippets](../../crates/extensions/README.md#snippets).
- **Completion for a framework** (intermediate). [`register_completion`](../../crates/extensions/README.md#completion) with kinds, details, documentation and placeholders.
- **Hover documentation, go to definition, outline** (intermediate). [Hover](../../crates/extensions/README.md#hover), [definition and references](../../crates/extensions/README.md#definition-and-references), [symbols](../../crates/extensions/README.md#document-symbols).
- **Inline suggestions from a model or a service** (advanced). [`register_inline_completion`](../../crates/extensions/README.md#inline-completion) with [`vireo.http`](../../crates/extensions/README.md#network-permission-network), which needs `network`.
- **A language server for a language Vireo has** (basic, no script). A `[[language_servers]]` entry names the program to start: [Manifest](../../crates/extensions/README.md#manifest). Needs `process`.

## Languages and themes

Declarative: no script, nothing running.

- **A color theme or an icon theme** (basic). A `[[themes]]` or `[[icon_themes]]` entry. Starters: [Dusk Theme](../../examples/extensions/dusk-theme), [Harbor Light](../../examples/extensions/harbor-light).
- **A file type Vireo does not know** (basic). A name, extensions, comment markers and brackets; files get the name in the status bar and comment toggling: [Languages](../../crates/extensions/README.md#languages).
- **A full language** (intermediate). A WebAssembly grammar and queries give colors, folds, an outline and indentation. Starter: [KDL Language](../../examples/extensions/kdl-language).
- **Better colors for a language Vireo has** (basic). Add queries to its own; your patterns win.

## Views and pages

Interfaces described as trees of elements and drawn by Vireo with its own widgets, so they follow the theme and the zoom.

- **A list in the sidebar** (intermediate): recent files, bookmarks, a to-do list, a scratch notes tree. [`vireo.views`](../../crates/extensions/README.md#views) with [`ui.list`](../../crates/extensions/README.md#uilist-and-uirow). Starter: [Session Files](../../examples/extensions/session-files).
- **A panel tab** (intermediate): a log, a build output, a result list, as a `[[views]]` entry with `location = "panel"`.
- **A dashboard in an editor tab** (intermediate): stats, tables that sort, charts. [Pages](../../crates/extensions/README.md#pages), [`ui.table`](../../crates/extensions/README.md#uitable), [`ui.chart`](../../crates/extensions/README.md#uichart). Starter: [Project Pulse](../../examples/extensions/project-pulse).
- **The editor of a file type** (advanced): a board for `*.board.json`, a table for CSV, a form for a config file, with the unsaved mark, Ctrl+S, undo and File: Open With…. [Custom editors](../../crates/extensions/README.md#custom-editors). Starter: [Kanban](../../examples/extensions/kanban).
- **An interface that is a web page** (advanced): a graph, a canvas, a Markdown preview with your own renderer, in a web view that follows the theme and talks to the script. [Web pages](../../crates/extensions/README.md#web-pages); needs `webview`.

## Project automation

Reading and changing the project, with permissions where the API reaches beyond the screen.

- **Run a tool and show what it says** (intermediate). A `[[tasks]]` entry runs in the terminal panel with its output read for problems: [Tasks](../../crates/extensions/README.md#tasks). Needs `process`.
- **A command that starts a terminal** (intermediate). [`vireo.terminals.open`](../../crates/extensions/README.md#terminals-and-tasks-permission-process) with `on_output` to react to what the program prints. Needs `process`.
- **Rename a symbol across files, a codemod** (advanced). [`vireo.workspace.apply_edit`](../../crates/extensions/README.md#changing-files-permission-fileswrite) with `preview = true`: every changed line is shown first and applies as one undo step. Needs `files:write`.
- **A release helper** (advanced). Bump versions, run the checks, list the commits since the tag, mark the files in the explorer. Starter: [Release Helper](../../examples/extensions/release-helper). Needs `process` and `files:write`.
- **Generated files kept in step** (intermediate). [`vireo.workspace.watch`](../../crates/extensions/README.md#watching-files) wakes the script when matching files change; [`write_file`](../../crates/extensions/README.md#changing-files-permission-fileswrite) writes the result. Needs `files:write`.
- **A git dashboard** (intermediate). Status, log, diff and blame with [`vireo.git`](../../crates/extensions/README.md#git-read-only), which runs off the script's thread and changes nothing.
- **File badges** (basic). [`vireo.explorer.decorate`](../../crates/extensions/README.md#marks-in-the-explorer) marks files the way git marks changes.
- **Scheduled checks and reminders** (basic). [`vireo.set_interval`](../../crates/extensions/README.md#timers) and [`vireo.window.progress`](../../crates/extensions/README.md#progress).

## Tests and debugging

- **Tests of a tool Vireo does not know** (advanced). A `[[test_providers]]` entry and [`vireo.testing.register`](../../crates/extensions/README.md#test-providers): list tests, run them, report each result, and the Testing view does the rest.
- **A debugger for a language** (advanced). A `[[debuggers]]` entry starts any adapter that speaks the Debug Adapter Protocol; the script fills in configurations and reacts to the session: [Debuggers](../../crates/extensions/README.md#debuggers). Starter: [Dart Debugger](../../examples/extensions/dart-debugger). Needs `process`.

## Services and integrations

- **Call an API** (intermediate). [`vireo.http`](../../crates/extensions/README.md#network-permission-network) with a callback or `vireo.await`; needs `network`.
- **Read the output of a program** (basic). [`vireo.process.run`](../../crates/extensions/README.md#programs-permission-process) returns the exit code and the output; needs `process`.
- **Share work between extensions** (advanced). One extension exports functions, others call them: [Calls between extensions](../../crates/extensions/README.md#calls-between-extensions). A shared parser, a shared index.
- **Remember things** (basic). [`vireo.storage`](../../crates/extensions/README.md#storage) for the person or for each workspace.

## Where to start

Create one from a template and change it: `command`, `view`, `page`, `theme` or `language` with `vireo ext new`. The [cookbook](cookbook.md) builds nine extensions in an order that introduces one new part of the API each, and [Extension API 1](api-1.md) lists everything that exists.
