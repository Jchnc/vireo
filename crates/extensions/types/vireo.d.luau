-- Types of the `vireo` API (extension API version 1), for luau-lsp
-- (`--definitions=vireo.d.luau`). Vireo writes this file into every extension
-- it creates. It follows the API reference in crates/extensions/README.md, one
-- member per line, and a unit test keeps the two in step.

--- A place in a document: both numbers count from 1, `col` in characters.
type Position = { line: number, col: number }

--- A stretch of text from `from` up to `to`.
type Range = { from: Position, to: Position }

--- What a command handler receives.
type CommandContext = {
	--- Path of the active file; nil without one. From the explorer, the file or folder clicked.
	file: string?,
	--- Language of the active file as Vireo names it.
	language: string?,
	--- Selected text; empty when nothing is selected.
	selection: string,
	--- The whole document; nil above 1 MiB.
	text: string?,
}

--- What a `save`, `open`, `change`, `active_editor` or `selection` handler receives.
type FileEvent = {
	file: string?,
	language: string?,
}

--- What a `setting` handler receives.
type SettingEvent = {
	key: string,
	value: any,
}

type EventName = "open" | "save" | "change" | "active_editor" | "selection"

type MessageLevel = "info" | "warning" | "error"

type MessageOptions = {
	level: MessageLevel?,
	--- Up to four buttons; the callback gets the number of the one pressed.
	actions: { string }?,
}

type StatusTable = {
	text: string,
	--- A Lucide icon name in kebab case.
	icon: string?,
	tooltip: string?,
}

type PickItem = string | { label: string, detail: string? }

--- One change of `vireo.editor.edit`; leave out `to` to insert.
type TextEdit = {
	from: Position,
	to: Position?,
	text: string,
}

type Tone = "accent" | "info" | "success" | "warning" | "error" | "muted"

--- A mark drawn in an editor: give `highlight`, `after`, `icon` or `underline`.
type Decoration = {
	line: number?,
	from: Position?,
	to: Position?,
	highlight: boolean?,
	after: string?,
	icon: string?,
	underline: boolean?,
	tone: Tone?,
}

type HttpOptions = {
	headers: { [string]: string }?,
	--- Seconds, at most 120; 30 by default.
	timeout: number?,
}

type HttpResponse = {
	status: number,
	body: string,
	--- Header names in lower case.
	headers: { [string]: string },
}

type ProcessOptions = {
	cwd: string?,
	stdin: string?,
	timeout: number?,
}

type ProcessResult = {
	code: number,
	stdout: string,
	stderr: string,
}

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
		--- Runs a command: the palette label of a built-in one, or the id of an extension's.
		run: (id: string) -> (),
	},
	--- Subscribes to an event. Handlers read the state with `vireo.editor`.
	on: ((event: EventName, handler: (e: FileEvent) -> ()) -> ()) & ((event: "setting", handler: (e: SettingEvent) -> ()) -> ()),
	--- Reads the active editor; every function returns nil when there is none.
	editor: {
		path: () -> string?,
		language: () -> string?,
		--- The whole document; an error above 8 MiB, read it with `line` then.
		text: () -> string?,
		line_count: () -> number?,
		--- Line `n` without its line break, or nil past the end.
		line: (n: number) -> string?,
		cursor: () -> Position?,
		selection: () -> Range?,
		--- Every selection, the primary one first.
		selections: () -> { Range }?,
		selected_text: () -> string?,
		--- Inserts at every cursor.
		insert: (text: string) -> (),
		replace_selection: (text: string) -> (),
		--- Applies edits as one undo step; the callback gets `true` or `nil, err`.
		edit: (edits: { TextEdit }, callback: ((ok: boolean?, err: string?) -> ())?) -> (),
		--- Selects and shows a range; without `to` it places the cursor.
		select: (range: { from: Position, to: Position? }) -> (),
	},
	--- Marks the extension draws in editors, stored and drawn by Vireo.
	decorations: {
		--- Replaces the extension's marks in a file; nil is the active file.
		set: (path: string?, items: { Decoration }) -> (),
		--- Takes the marks away; nil is every file.
		clear: (path: string?) -> (),
	},
	window: {
		--- Shows a notification. With a callback it gets the number of the button pressed.
		show_message: (text: string, options: (MessageLevel | MessageOptions)?, callback: ((choice: number) -> ())?) -> (),
		--- Sets a status bar item: the `id` of one the manifest declares, or a name of your own.
		--- Text, a table, or nil to hide it.
		set_status: (key: string, status: (string | StatusTable)?) -> (),
		--- Asks the person to choose; the callback gets the number, or nil when dismissed.
		pick: (items: { PickItem }, options: { placeholder: string? }, callback: (index: number?) -> ()) -> (),
		--- Asks for a line of text; the callback gets it, or nil when dismissed.
		input: (options: { prompt: string?, placeholder: string?, value: string? }, callback: (text: string?) -> ()) -> (),
	},
	clipboard: {
		--- The callback gets the text, or nil when the clipboard holds none.
		read: (callback: (text: string?) -> ()) -> (),
		write: (text: string) -> (),
	},
	workspace: {
		--- The open folders, the project first.
		folders: () -> { string },
		--- Opens a file; a relative path is relative to the project.
		open: (path: string) -> (),
		--- Reads a UTF-8 file of up to 8 MiB; outside the open folders it needs `files:outside-project`.
		read_file: (path: string, callback: (text: string?, err: string?) -> ()) -> (),
		--- Matches a glob such as `src/**/*.rs`; at most 5000 absolute paths.
		find_files: (glob: string, callback: (paths: { string }?, err: string?) -> ()) -> (),
	},
	settings: {
		--- The value people set, or the default; an error for a key that is not declared.
		get: (key: string) -> any,
	},
	--- Runs a function in which `vireo.await` can wait for callbacks in order.
	async: (body: () -> ()) -> (),
	--- Calls `fn` with the arguments and a callback, and returns what the callback receives.
	await: (fn: (...any) -> (), ...any) -> ...any,
	--- Only with the `network` permission; nil otherwise.
	http: {
		get: (url: string, options: HttpOptions?, callback: (response: HttpResponse?, err: string?) -> ()) -> (),
		post: (url: string, body: string, options: HttpOptions?, callback: (response: HttpResponse?, err: string?) -> ()) -> (),
	}?,
	--- Only with the `process` permission; nil otherwise.
	process: {
		--- Starts a program without a shell, in the project folder.
		run: (command: string, args: { string }, options: ProcessOptions?, callback: (result: ProcessResult?, err: string?) -> ()) -> (),
	}?,
	--- Writes to Vireo's log, prefixed with the extension id.
	log: (...any) -> (),
}
