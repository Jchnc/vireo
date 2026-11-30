-- Types of the `vireo` API, for luau-lsp (`--definitions=vireo.d.luau`).
-- Vireo writes this file into every extension it creates. It follows the API
-- reference in crates/extensions/README.md, one member per line.

--- What a command handler receives.
type CommandContext = {
	--- Path of the active file.
	file: string?,
	--- Language of the active file as Vireo names it.
	language: string?,
	--- Selected text; empty when nothing is selected.
	selection: string,
	--- The whole document; nil above 1 MiB.
	text: string?,
}

--- What a `save` or `open` handler receives.
type FileEvent = {
	file: string,
	language: string?,
}

type MessageLevel = "info" | "warning" | "error"

declare vireo: {
	--- The extension's own manifest values.
	extension: {
		id: string,
		name: string,
		version: string,
	},
	commands: {
		--- Implements a command declared in extension.toml. Registering an
		--- undeclared id, or the same id twice, raises an error.
		register: (id: string, handler: (ctx: CommandContext) -> ()) -> (),
	},
	--- Subscribes to a file event.
	on: (event: "save" | "open", handler: (event: FileEvent) -> ()) -> (),
	window: {
		--- Shows a notification. `level` defaults to "info".
		show_message: (text: string, level: MessageLevel?) -> (),
		--- Sets a status bar item of this extension; nil removes it.
		set_status: (key: string, text: string?) -> (),
	},
	editor: {
		--- Inserts text at the cursor.
		insert: (text: string) -> (),
		--- Replaces the selection, or inserts at the cursor when nothing is selected.
		replace_selection: (text: string) -> (),
	},
	workspace: {
		--- Opens a file; relative paths are relative to the open folder.
		open: (path: string) -> (),
	},
	--- Writes to Vireo's log, prefixed with the extension id.
	log: (...any) -> (),
}
