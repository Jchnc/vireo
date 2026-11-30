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
	--- Up to four buttons; the callback gets the number of the one pressed, or nil when none was.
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

--- An element of a view, made by a helper of `vireo.ui`.
type Element = { kind: string }

--- What a view holds: elements, a string for a paragraph, or `false` to leave a place empty.
type Child = Element | string | boolean

--- A button on a section header or a row, shown while the pointer is on it.
type RowAction = {
	--- A Lucide icon name in kebab case.
	icon: string,
	tooltip: string,
	--- A row's action gets the key of the row and the keys of every row selected with it.
	on_click: ((key: string, keys: { string }) -> ())?,
}

--- An entry of a row's context menu, or "-" for a separator. It gets the key of the row and the
--- keys of every row selected with it.
type RowMenuEntry = "-" | {
	label: string,
	icon: string?,
	danger: boolean?,
	on_click: ((key: string, keys: { string }) -> ())?,
}

type SectionProps = {
	[number]: Child,
	key: (string | number)?,
	title: string,
	icon: string?,
	count: number?,
	--- Starts folded; what the person did wins afterwards.
	collapsed: boolean?,
	--- False makes a plain heading.
	foldable: boolean?,
	actions: { RowAction }?,
	--- What the section holds, when not given as the array part.
	children: { Child }?,
}

type RowProps = {
	--- Unique in its list, at any depth.
	key: (string | number)?,
	label: string,
	description: string?,
	icon: string?,
	badge: (string | number)?,
	--- Leave out for the color of the text around it.
	tone: ("plain" | Tone)?,
	--- Runs when the row is clicked or Enter is pressed on it, with its key and the keys of every
	--- row selected with it (just its own unless the list is `multiple`).
	on_click: ((key: string, keys: { string }) -> ())?,
	actions: { RowAction }?,
	menu: { RowMenuEntry }?,
	--- Rows below this one; a function is called only when the row is opened.
	children: ({ Element } | (() -> { Element }))?,
	--- A row with children starts open.
	open: boolean?,
}

type ListProps = {
	[number]: Element | boolean,
	key: (string | number)?,
	--- The key of the row that starts selected.
	selected: string?,
	--- Ctrl and Shift select several rows, and Ctrl+A all of them.
	multiple: boolean?,
	--- The selection changed: the key of the row the cursor is on, and the keys of all selected.
	on_select: ((key: string, keys: { string }) -> ())?,
	--- Rows were dragged onto another row: their keys, the key of that row and "before" or "after".
	--- A list without it cannot be reordered.
	on_move: ((keys: { string }, target: string, place: "before" | "after") -> ())?,
	--- The rows, when not given as the array part.
	rows: { Element }?,
}

type TextProps = {
	key: (string | number)?,
	content: string,
	tone: ("plain" | Tone)?,
	--- Reads `**bold**`, `_italic_` and `` `code` ``.
	markdown: boolean?,
}

type ButtonProps = {
	key: (string | number)?,
	label: string,
	icon: string?,
	style: ("primary" | "secondary" | "ghost")?,
	disabled: boolean?,
	on_click: (() -> ())?,
}

type LinkProps = {
	key: (string | number)?,
	label: string,
	--- A Lucide icon name in kebab case.
	icon: string?,
	disabled: boolean?,
	on_click: (() -> ())?,
}

type InputProps = {
	key: (string | number)?,
	--- Set it and the script owns the text; leave it out and the field keeps what is typed.
	value: string?,
	placeholder: string?,
	--- Draws a search field.
	search: boolean?,
	disabled: boolean?,
	on_change: ((text: string) -> ())?,
	--- Runs on Enter.
	on_submit: ((text: string) -> ())?,
}

type ToggleProps = {
	key: (string | number)?,
	label: string,
	value: boolean?,
	disabled: boolean?,
	on_change: ((on: boolean) -> ())?,
}

type SelectProps = {
	key: (string | number)?,
	value: string?,
	placeholder: string?,
	options: { string | { value: string, label: string? } },
	disabled: boolean?,
	on_change: ((value: string) -> ())?,
}

type ProgressProps = {
	key: (string | number)?,
	--- 0 to 1; leave it out for work of unknown length.
	value: number?,
	label: string?,
}

type EmptyProps = {
	key: (string | number)?,
	icon: string?,
	title: string,
	hint: string?,
	action: { label: string, icon: string?, on_click: (() -> ())? }?,
}

--- A button in the header of a view: give `on_click` to run a function, or `command` to run
--- a command of the extension or of Vireo.
type ViewTool = {
	--- A Lucide icon name in kebab case.
	icon: string,
	tooltip: string,
	on_click: (() -> ())?,
	command: string?,
	disabled: boolean?,
}

--- The table a view's render function receives.
type View = {
	id: string,
	--- Runs the render function again.
	refresh: (self: View) -> (),
	--- Hands over a tree directly instead of returning it.
	render: (self: View, tree: Child | { Child }) -> (),
	--- Puts a count on the view's icon on the rail; nil takes it away.
	set_badge: (self: View, count: number?) -> (),
	--- Sets the buttons in the header of the view; nil puts back those the manifest declares.
	set_tools: (self: View, tools: { ViewTool }?) -> (),
}

type StorageScope = "global" | "workspace"

--- One change a watch hears about.
type FileChange = {
	--- Absolute path.
	path: string,
	kind: "created" | "changed" | "deleted",
}

type WatchHandle = {
	--- Stops hearing about changes.
	stop: (self: WatchHandle) -> (),
}

--- The edits to one file of `vireo.workspace.apply_edit`, in positions of the file as it is on disk.
type FileEdit = {
	path: string,
	edits: { TextEdit },
}

type WorkspaceEdit = {
	--- What the preview is titled.
	title: string?,
	--- Shows the changes and waits for the person to apply them.
	preview: boolean?,
	files: { FileEdit },
}

--- What `apply_edit` answers with; nil instead when the person declined the preview.
type EditResult = {
	applied: number,
	skipped: { { path: string, reason: string } },
}

type ProgressOptions = {
	title: string,
	--- Shows a Cancel button; needs `on_cancel`.
	cancellable: boolean?,
	on_cancel: (() -> ())?,
}

type Progress = {
	--- `detail` says what it is on, `fraction` (0 to 1) how far it is.
	update: (self: Progress, fields: { title: string?, detail: string?, fraction: number? }) -> (),
	--- Takes the notice away.
	done: (self: Progress) -> (),
}

--- A mark on a file or folder in the explorer.
type FileMark = {
	--- Absolute, or relative to the first folder.
	path: string,
	--- One to three characters after the name.
	badge: string?,
	tone: Tone?,
	tooltip: string?,
}

type GitChange = {
	path: string,
	kind: "added" | "modified" | "deleted" | "renamed" | "untracked" | "typechange" | "conflicted",
	staged: boolean,
	--- The old path of a rename.
	from: string?,
}

type GitStatus = {
	root: string,
	branch: string?,
	detached: boolean,
	ahead: number,
	behind: number,
	changes: { GitChange },
}

type GitCommit = {
	id: string,
	short_id: string,
	author: string,
	--- Seconds since the Unix epoch; the history of a file tells `date` as git words it instead.
	time: number?,
	date: string?,
	subject: string,
}

type GitHunk = {
	kind: "added" | "modified" | "deleted",
	old_line: number,
	old_count: number,
	new_line: number,
	new_count: number,
	removed: { string },
	added: { string },
}

type GitBlame = {
	id: string,
	short_id: string,
	author: string,
	time: number,
	summary: string,
}

type TerminalOptions = {
	--- The tab's name; the extension's by default.
	name: string?,
	--- The program, or a command line for the shell; leave out for the shell itself.
	command: string?,
	args: { string }?,
	--- Relative to the first folder; that folder by default.
	cwd: string?,
	env: { [string]: string }?,
	--- Brings the terminal panel to the front; true by default.
	show: boolean?,
	--- Lines the program printed, without escape sequences.
	on_output: ((lines: { string }) -> ())?,
	--- The program ended, with its exit code when known.
	on_exit: ((code: number?) -> ())?,
}

type Terminal = {
	id: number,
	--- Types text; a line break presses Enter.
	send: (self: Terminal, text: string) -> (),
	--- Closes the terminal, ending its program.
	close: (self: Terminal) -> (),
}

type TaskResult = {
	outcome: "succeeded" | "failed" | "stopped",
	code: number?,
}

--- A test or a group of tests; a node with `children` is a group.
type TestNode = {
	--- Names the test in runs and results; unique within the provider.
	id: string?,
	name: string,
	file: string?,
	--- From 1.
	line: number?,
	children: { TestNode }?,
}

type TestResult = {
	id: string,
	status: "running" | "passed" | "failed" | "skipped",
	--- Milliseconds.
	took: number?,
	message: string?,
	file: string?,
	line: number?,
}

type TestProvider = {
	id: string,
	--- Lists the provider's tests, replacing what it listed before.
	set: (self: TestProvider, tests: { TestNode }) -> (),
}

type TestRun = {
	run: number,
	--- The tests to run; empty when all.
	ids: { string },
	all: boolean,
	debug: boolean,
	--- Tells how some tests went, as they finish.
	report: (self: TestRun, results: TestResult | { TestResult }) -> (),
}

type TestHandlers = {
	--- Lists the tests; ends when it returns, and may wait with `vireo.await`.
	discover: (provider: TestProvider) -> (),
	--- Runs the tests; ends when it returns.
	run: (provider: TestProvider, request: TestRun) -> (),
	--- The person stopped a run.
	stop: ((provider: TestProvider, run: number) -> ())?,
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
		--- Runs a command: the id of one of Vireo's (`vireo.go.to-line`), its palette label, or the id
		--- of an extension's.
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
		--- Shows a notification. With a callback it gets the number of the button pressed, or nil when
		--- the notification was dismissed without one.
		show_message: (text: string, options: (MessageLevel | MessageOptions)?, callback: ((choice: number?) -> ())?) -> (),
		--- Sets a status bar item: the `id` of one the manifest declares, or a name of your own.
		--- Text, a table, or nil to hide it.
		set_status: (key: string, status: (string | StatusTable)?) -> (),
		--- Asks the person to choose; the callback gets the number, or nil when dismissed.
		pick: (items: { PickItem }, options: { placeholder: string? }, callback: (index: number?) -> ()) -> (),
		--- Asks for a line of text; the callback gets it, or nil when dismissed.
		input: (options: { prompt: string?, placeholder: string?, value: string? }, callback: (text: string?) -> ()) -> (),
		--- Shows a notice of work that goes on in the status bar.
		progress: (options: ProgressOptions) -> Progress,
	},
	--- Marks on files and folders in the explorer.
	explorer: {
		--- Replaces the extension's marks.
		decorate: (marks: { FileMark }) -> (),
		clear: () -> (),
	},
	--- Read-only questions about the repository of the first folder.
	git: {
		status: (callback: (status: GitStatus?, err: string?) -> ()) -> (),
		--- The name of the current branch.
		branch: (callback: (name: string?, err: string?) -> ()) -> (),
		--- The newest commits of HEAD, those after `since` (a tag, branch or commit), or of a file.
		log: (options: { limit: number?, since: string?, path: string? }?, callback: (commits: { GitCommit }?, err: string?) -> ()) -> (),
		--- Tag names, newest first.
		tags: (callback: (tags: { string }?, err: string?) -> ()) -> (),
		--- The hunks of a file on disk against HEAD.
		diff: (path: string, callback: (diff: { path: string, hunks: { GitHunk } }?, err: string?) -> ()) -> (),
		--- The commit that last changed a line (from 1); nil for a line not committed yet.
		blame: (path: string, line: number, callback: (commit: GitBlame?, err: string?) -> ()) -> (),
	},
	--- Sources of tests for the Testing view, declared in extension.toml.
	testing: {
		register: (id: string, handlers: TestHandlers) -> (),
	},
	--- Calls between extensions: the functions one exports and a dependency offers.
	extensions: {
		--- Offers functions to the extensions that list this one under `dependencies`.
		export: (functions: { [string]: (...any) -> any }) -> (),
		--- A table whose functions call what the extension exports, each with a callback last;
		--- nil when it is not installed or not running.
		get: (id: string) -> { [string]: (...any) -> () }?,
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
		--- Hears about files that were created, changed or deleted in the open folders, in batches.
		watch: (globs: string | { string }, handler: (changes: { FileChange }) -> ()) -> WatchHandle,
		--- Only with the `files:write` permission: writes a file and the folders above it.
		write_file: (path: string, text: string, callback: (ok: boolean?, err: string?) -> ()) -> (),
		--- Only with the `files:write` permission.
		create_dir: (path: string, callback: (ok: boolean?, err: string?) -> ()) -> (),
		--- Only with the `files:write` permission; refuses to replace what exists.
		rename: (from: string, to: string, callback: (ok: boolean?, err: string?) -> ()) -> (),
		--- Only with the `files:write` permission; a folder goes with everything in it.
		delete: (path: string, callback: (ok: boolean?, err: string?) -> ()) -> (),
		--- Only with the `files:write` permission: changes several files as one edit.
		apply_edit: (edit: WorkspaceEdit, callback: (result: EditResult?, err: string?) -> ()) -> (),
	},
	settings: {
		--- The value people set, or the default; an error for a key that is not declared.
		get: (key: string) -> any,
	},
	--- Views declared in extension.toml.
	views: {
		--- Says what a view shows: the function returns its elements, and is called when the
		--- view is shown and after anything done in it.
		register: (id: string, render: (view: View) -> (Child | { Child } | nil)) -> (),
		--- Puts a count on the icon of a view, even before it is drawn; nil takes it away.
		set_badge: (id: string, count: number?) -> (),
		--- Sets the buttons in the header of a view, up to 8; nil puts back those the manifest declares.
		set_tools: (id: string, tools: { ViewTool }?) -> (),
	},
	--- Helpers that build the elements of a view.
	ui: {
		section: (props: SectionProps) -> Element,
		list: (props: ListProps) -> Element,
		row: (props: RowProps) -> Element,
		text: ((content: string) -> Element) & ((props: TextProps) -> Element),
		button: (props: ButtonProps) -> Element,
		link: (props: LinkProps) -> Element,
		input: (props: InputProps) -> Element,
		toggle: (props: ToggleProps) -> Element,
		select: (props: SelectProps) -> Element,
		progress: (props: ProgressProps) -> Element,
		empty: (props: EmptyProps) -> Element,
		divider: (() -> Element) & ((props: { key: (string | number)? }) -> Element),
	},
	--- What the extension remembers between runs.
	storage: {
		--- The value kept under `key`, or nil.
		get: (key: string, scope: StorageScope?) -> any,
		--- Keeps a value of text, numbers, booleans and tables; nil removes the key.
		set: (key: string, value: any, scope: StorageScope?) -> (),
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
	--- Calls `handler` once, after `ms` milliseconds; returns a number to cancel it by.
	set_timeout: (ms: number, handler: () -> ()) -> number,
	--- Calls `handler` every `ms` milliseconds, at least 50; returns a number to cancel it by.
	set_interval: (ms: number, handler: () -> ()) -> number,
	--- Stops a timer.
	cancel_timer: (id: number) -> (),
	--- Only with the `process` permission; nil otherwise.
	terminals: {
		--- Starts a terminal in the panel, and returns it.
		open: (options: TerminalOptions) -> Terminal,
	}?,
	--- Only with the `process` permission; nil otherwise.
	tasks: {
		--- Runs a task of the project, or one of the extension's, and tells how it ended.
		run: (name: string, callback: ((result: TaskResult?, err: string?) -> ())?) -> (),
	}?,
	--- Writes to Vireo's log, prefixed with the extension id.
	log: (...any) -> (),
}
