# Extension API 1

The whole surface an extension can use, in one page. It lists names and where to find them; the [reference](../../crates/extensions/README.md) has every field, every limit and an example for each function.

## What a version promises

An extension names the API it is written for in its manifest with `api = "1"`. Vireo refuses an extension that names another major version, with the reason (`the extension needs api 2, but this Vireo supports api 1; update Vireo`). A minor part such as `"1.2"` is accepted and ignored.

Within version 1 the API only grows. New functions, manifest keys, element fields and events are added without changing what exists, so an extension written against 1 keeps working.

The types in `vireo.d.luau` and the reference list the same functions, and a test keeps them in step.

## Manifest

| Key | Adds | Reference |
| --- | --- | --- |
| `id`, `name`, `version`, `api`, `description`, `authors`, `categories`, `keywords`, `homepage`, `repository` | identity and the registry listing | [Manifest](../../crates/extensions/README.md#manifest) |
| `main`, `activation`, `dependencies` | the script, what starts it, the extensions it calls | [Manifest](../../crates/extensions/README.md#manifest) |
| `permissions` | `network`, `process`, `files:write`, `files:outside-project`, `webview`, `clipboard:read` | [Permissions](../../crates/extensions/README.md#permissions) |
| `[[commands]]` | palette commands | [Manifest](../../crates/extensions/README.md#manifest) |
| `[[keybindings]]`, `[[menus]]`, `[[status_items]]`, `[[settings]]` | keys, context menu items, status bar items, typed settings | [Key bindings](../../crates/extensions/README.md#key-bindings), [Menu items](../../crates/extensions/README.md#menu-items), [Status bar items](../../crates/extensions/README.md#status-bar-items), [Settings](../../crates/extensions/README.md#settings) |
| `[[views]]`, `[[pages]]`, `[[editors]]` | sidebar and panel views, editor tabs, editors of file types | [Views](../../crates/extensions/README.md#views), [Pages](../../crates/extensions/README.md#pages), [Custom editors](../../crates/extensions/README.md#custom-editors) |
| `[[themes]]`, `[[icon_themes]]` | color themes and icon themes | [Manifest](../../crates/extensions/README.md#manifest) |
| `[[languages]]`, `[[snippets]]`, `[[language_servers]]` | languages with grammars and queries, snippets, language servers | [Languages](../../crates/extensions/README.md#languages), [Snippets](../../crates/extensions/README.md#snippets) |
| `[[tasks]]`, `[[test_providers]]`, `[[debuggers]]` | tasks, test providers, debug adapters | [Tasks](../../crates/extensions/README.md#tasks), [Test providers](../../crates/extensions/README.md#test-providers), [Debuggers](../../crates/extensions/README.md#debuggers) |

Commands of Vireo itself, such as `vireo.file.save-all`, can be named by key bindings, menu items, status bar items, view tools and `vireo.commands.run`: [Commands of Vireo](../../crates/extensions/README.md#commands-of-vireo).

## Script

| Namespace | Does | Permission |
| --- | --- | --- |
| `vireo.commands` | `register` a command, `run` any command | none |
| `vireo.on` | hear `open`, `save`, `change`, `active_editor`, `selection`, `folders` and `setting` | none |
| `vireo.editor` | read the active editor (`path`, `language`, `text`, `line`, `cursor`, `selection`), change it (`insert`, `replace_selection`, `edit`), `select` | none |
| `vireo.decorations` | marks in the editor: tints, text, gutter icons, underlines, rows and widgets between lines | none |
| `vireo.window` | notifications, status bar items, `pick`, `input`, `progress` | none |
| `vireo.clipboard` | `write` | none |
| `vireo.clipboard` (reading) | `read` | `clipboard:read` |
| `vireo.settings`, `vireo.storage` | the extension's settings; values kept between runs | none |
| `vireo.json` | `decode`, `encode` | none |
| `vireo.workspace` | `folders`, `open`, `read_file`, `find_files`, `watch` | none, or `files:outside-project` beyond the open folders |
| `vireo.workspace` (writing) | `write_file`, `create_dir`, `rename`, `delete`, `apply_edit` | `files:write` |
| `vireo.git` | read-only `status`, `branch`, `log`, `tags`, `diff`, `blame` | none |
| `vireo.explorer` | `decorate` and `clear` marks on files | none |
| `vireo.languages`, `vireo.diagnostics` | providers: completion, hover, definition, references, symbols, code actions, formatting, inlay hints, code lenses, signature help, inline completion, folding; problems | none |
| `vireo.views`, `vireo.pages`, `vireo.ui` | register views and pages, set header tools and badges, build elements | none |
| `vireo.webview` | web pages of the extension's own | `webview` |
| `vireo.testing` | a provider for the Testing view | none |
| `vireo.debug` | configuration providers and the events, stack and variables of a session | none; `process` for a debugger that starts a program |
| `vireo.extensions` | `export` functions, `get` another extension's | none |
| `vireo.set_timeout`, `vireo.set_interval`, `vireo.cancel_timer` | timers | none |
| `vireo.async`, `vireo.await` | write a chain of callbacks in order | none |
| `vireo.http` | `get`, `post` | `network` |
| `vireo.process` | `run` a program | `process` |
| `vireo.terminals`, `vireo.tasks` | start a terminal, run a task | `process` |
| `vireo.log`, `print`, `vireo.extension`, `require` | the log; the extension's own id, name and version; modules of the folder | none |

Each is in [Luau API](../../crates/extensions/README.md#luau-api) and [Language features](../../crates/extensions/README.md#language-features). Functions that wait take a callback last, or run under `vireo.await`: [Callbacks and await](../../crates/extensions/README.md#callbacks-and-await).

## Elements

`vireo.ui` builds what views, pages and widgets show: `section`, `list`, `row`, `text`, `button`, `link`, `input`, `toggle`, `select`, `progress`, `empty`, `divider`, `table`, `markdown`, `code`, `image`, `chart`, `tabs`, `stack`, `columns`, `split`, `field`, `form`, `badge`, `kbd`, `span` and `stat`. An element is a plain table: no styles, colors or sizes, so every interface has Vireo's own look. See [Elements](../../crates/extensions/README.md#elements).

## Tools

| Command | Does |
| --- | --- |
| `vireo ext new <name> [--template command\|theme\|view\|page\|language]` | creates an extension, with the types and the manifest schema |
| `vireo ext check [folder]` | validates the manifest, files, scripts, commands and queries |
| `vireo ext pack [folder]` | writes `<id>-<version>.vireoext` |
| `vireo ext build-grammar <folder>` | builds a grammar to WebAssembly and checks the extension |
| `vireo ext keygen`, `publish`, `yank`, `rotate-key`, `registry check` | sign and host a registry: [Publishing](publishing.md) |

## Left out on purpose

- No VS Code extensions, themes or API names: the API is Vireo's own.
- No access to the interface thread, to Vireo's internals or to the computer beyond what a permission names.
- No custom drawing: elements have no styles. A page that needs more is a web page of its own.
- No `locals` query in a language and no `formatter` key: scope-aware answers and formatting are providers.
