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
	--- Rows were dragged to a place of the list: their keys, the key of the row they were dropped on
	--- (nil when the list has none there), "before" or "after" it, and the key of the list they came
	--- from. A list without it cannot be dropped on.
	on_move: ((keys: { string }, target: string?, place: "before" | "after", from: string) -> ())?,
	--- Lists with the same group take rows from one another.
	group: string?,
	--- The rows, when not given as the array part.
	rows: { Element }?,
}

type TextProps = {
	[number]: string | Element | boolean,
	key: (string | number)?,
	--- The words of a plain paragraph; leave it out to give words and elements as the array part.
	content: string?,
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

type TableColumn = string | {
	--- The key the rows give their cells under.
	key: string,
	title: string?,
	--- Pixels; the columns without one share the rest.
	width: number?,
	align: ("start" | "center" | "end")?,
	--- The heading sorts the table.
	sortable: boolean?,
}

--- A cell is text, a number, a switch, or a table.
type TableCell = string | number | boolean | {
	text: (string | number)?,
	tone: ("plain" | Tone)?,
	icon: string?,
	--- Draws the text in a pill.
	badge: boolean?,
	--- What the cell sorts by when its text is not the number.
	value: number?,
}

--- A row of a table: a `key` and a value for each column under the column's key.
type TableRow = {
	key: (string | number),
	tone: ("plain" | Tone)?,
	[string]: TableCell | (string | number),
}

type TableProps = {
	key: (string | number)?,
	columns: { TableColumn },
	rows: { TableRow }?,
	--- How it starts; what the person chooses wins afterwards.
	sort: { column: string, descending: boolean? }?,
	--- "fit" (the default), "fill" or pixels.
	height: ("fit" | "fill" | number)?,
	multiple: boolean?,
	selected: string?,
	--- What it says without rows.
	empty: string?,
	on_select: ((key: string, keys: { string }) -> ())?,
	on_click: ((key: string, keys: { string }) -> ())?,
	on_sort: ((column: string, descending: boolean) -> ())?,
	menu: { RowMenuEntry }?,
}

type MarkdownProps = {
	key: (string | number)?,
	content: string,
	--- Hears the links that Vireo does not follow itself.
	on_link: ((url: string) -> ())?,
}

type CodeProps = {
	key: (string | number)?,
	content: string,
	--- A language Vireo highlights, such as "Rust".
	language: string?,
}

--- Give exactly one of `src`, `svg` and `data`.
type ImageProps = {
	key: (string | number)?,
	--- A relative path in the extension folder, or `project:` and a relative path in the project.
	src: string?,
	svg: string?,
	--- PNG or JPEG bytes as base64.
	data: string?,
	alt: string?,
	width: number?,
	height: number?,
}

type ChartSeries = {
	name: string?,
	values: { number },
	tone: Tone?,
}

type ChartProps = {
	key: (string | number)?,
	type: ("line" | "area" | "bar" | "spark")?,
	--- One series, when not given as `series`.
	values: { number }?,
	series: { ChartSeries }?,
	labels: { string | number }?,
	height: number?,
	min: number?,
	max: number?,
	unit: string?,
}

type TabEntry = {
	key: (string | number),
	label: string,
	icon: string?,
	badge: (string | number)?,
	content: (Child | { Child })?,
}

type TabsProps = {
	key: (string | number)?,
	tabs: { TabEntry },
	--- Without it the person's last choice is kept.
	selected: string?,
	on_change: ((key: string) -> ())?,
}

type StackProps = {
	[number]: Child,
	key: (string | number)?,
	horizontal: boolean?,
	--- Pixels, 0 to 64; 8 by default.
	gap: number?,
	padding: number?,
	align: ("start" | "center" | "end")?,
	wrap: boolean?,
	children: { Child }?,
}

type ColumnsProps = {
	[number]: Child,
	key: (string | number)?,
	gap: number?,
	--- How much of the width each column takes, compared with the others.
	weights: { number }?,
	children: { Child }?,
}

type SplitProps = {
	[number]: Child | { Child },
	key: (string | number)?,
	direction: ("horizontal" | "vertical")?,
	--- Pixels of the first pane.
	size: number?,
	--- Share of the whole, between 0 and 1, for the first pane.
	share: number?,
	--- The least either pane keeps, in pixels.
	min: number?,
	first: { Child }?,
	second: { Child }?,
}

type FieldProps = {
	[number]: Child,
	key: (string | number)?,
	label: string,
	hint: string?,
	--- Takes the hint's place, in the color of errors.
	error: string?,
	required: boolean?,
	children: { Child }?,
}

type FormProps = {
	[number]: Child,
	key: (string | number)?,
	--- Buttons at the end.
	actions: { Element }?,
	children: { Child }?,
}

type BadgeProps = {
	key: (string | number)?,
	label: string,
	tone: ("plain" | Tone)?,
	icon: string?,
}

type SpanProps = {
	[number]: string,
	text: string?,
	bold: boolean?,
	italic: boolean?,
	code: boolean?,
	tone: ("plain" | Tone)?,
}

type StatProps = {
	key: (string | number)?,
	label: string,
	value: string,
	delta: string?,
	tone: ("plain" | Tone)?,
	hint: string?,
	--- Numbers drawn beside the value as a spark.
	spark: { number }?,
}

--- A file a page edits, as the page last saw it.
type Document = {
	path: string,
	--- What the document holds now, with what the page set and has not saved.
	text: (self: Document) -> string,
	--- Whether that differs from the file.
	dirty: (self: Document) -> boolean,
	--- Changes the document, which marks the tab as unsaved; up to 8 MiB.
	set_text: (self: Document, text: string) -> (),
	--- Writes the file.
	save: (self: Document) -> (),
	--- Throws the changes away and reads the file again.
	revert: (self: Document) -> (),
}

--- The table a page's render function, and the functions of a web page, receive.
type Page = View & {
	--- Tells the tabs of one page apart, such as the path of a file; nil for a page of one tab.
	instance: string?,
	set_title: (self: Page, title: string) -> (),
	set_icon: (self: Page, icon: string) -> (),
	close: (self: Page) -> (),
	--- Sends a message to the web page, which its `vireo.onmessage` hears.
	post: (self: Page, message: any) -> (),
	--- The file the page edits, for a page of an editor.
	document: Document?,
}

type PageOptions = {
	title: string?,
	icon: string?,
	--- Makes the tab one of several of the page.
	instance: string?,
	--- Makes a page the manifest does not declare.
	render: ((page: Page) -> (Child | { Child } | nil))?,
}

type WebHandlers = {
	on_message: ((message: any, panel: Page) -> ())?,
	--- The document was changed by something other than the script: a revert.
	on_document: ((panel: Page) -> ())?,
}

type WebOptions = WebHandlers & {
	id: string,
	title: string?,
	icon: string?,
	instance: string?,
	--- A document as text, or ...
	html: string?,
	--- ... an HTML file of the extension folder.
	file: string?,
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
		table: (props: TableProps) -> Element,
		markdown: ((content: string) -> Element) & ((props: MarkdownProps) -> Element),
		code: ((content: string) -> Element) & ((props: CodeProps) -> Element),
		image: (props: ImageProps) -> Element,
		chart: (props: ChartProps) -> Element,
		tabs: (props: TabsProps) -> Element,
		stack: (props: StackProps) -> Element,
		columns: (props: ColumnsProps) -> Element,
		split: (props: SplitProps) -> Element,
		field: (props: FieldProps) -> Element,
		form: (props: FormProps) -> Element,
		badge: (props: BadgeProps) -> Element,
		kbd: ((keys: string) -> Element) & ((props: { key: (string | number)?, keys: string }) -> Element),
		span: (props: SpanProps) -> Element,
		stat: (props: StatProps) -> Element,
	},
	--- Pages: tabs of the editor area an extension fills.
	pages: {
		--- Says what a page declared in extension.toml shows.
		register: (id: string, render: (page: Page) -> (Child | { Child } | nil)) -> (),
		--- Opens the page in a tab, or brings its tab forward.
		open: (id: string, options: PageOptions?) -> (),
	},
	--- Web pages of the extension's own, in tabs. Only with the `webview` permission; nil otherwise.
	webview: {
		--- Says who hears a web page declared in extension.toml.
		register: (id: string, handlers: WebHandlers) -> (),
		--- Opens a web page the manifest does not declare, or a declared one with other content.
		open: (options: WebOptions) -> (),
	}?,
	--- Reading and writing JSON.
	json: {
		--- The value, or nil and a message when the text is not JSON.
		decode: (text: string) -> (any, string?),
		--- Lists and empty tables are arrays, other tables objects with their keys in order.
		encode: (value: any, pretty: boolean?) -> string,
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
	--- Writes to Vireo's log, prefixed with the extension id.
	log: (...any) -> (),
}
