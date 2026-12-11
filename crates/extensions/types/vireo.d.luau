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
	--- What a code action or a code lens that ran this command passed as `args`.
	args: any?,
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

type EventName = "open" | "save" | "change" | "active_editor" | "selection" | "folders"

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

--- A piece of a row between lines: text, or text that runs a command when clicked.
type RowPiece = string | {
	text: string,
	tone: Tone?,
	command: string?,
	args: any?,
}

--- A row between lines: a text, or pieces written side by side.
type Row = string | { RowPiece }

--- A mark drawn in an editor: give `highlight`, `after`, `icon`, `underline`, `above` or `below`.
--- `above` and `below` take a text or a list of at most 32 rows, which sit between lines, or a
--- widget: an element, or a function that returns one, drawn between the lines.
type Decoration = {
	line: number?,
	from: Position?,
	to: Position?,
	highlight: boolean?,
	after: string?,
	icon: string?,
	underline: boolean?,
	above: string | { Row } | Element | ((view: View) -> Child)?,
	below: string | { Row } | Element | ((view: View) -> Child)?,
	--- Names a widget, so that it stays the same one while its line moves; by default its line.
	key: string?,
	--- The rows a widget takes before it is drawn, from 1 to 60.
	height: number?,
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
	--- Hears every link; when set, Vireo follows none itself.
	on_link: ((url: string) -> ())?,
}

type CodeProps = {
	key: (string | number)?,
	content: string,
	--- A language Vireo highlights, such as "Rust".
	language: string?,
	--- Numbers the lines, from `first_line`.
	line_numbers: boolean?,
	--- The number of the first line; giving it numbers the lines.
	first_line: number?,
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
	--- A click toggles between fitting the room and the image's own size; true unless set to false.
	zoom: boolean?,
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
type PageDocument = {
	path: string,
	--- What the document holds now, with what the page set and has not saved.
	text: (self: PageDocument) -> string,
	--- Whether that differs from the file.
	dirty: (self: PageDocument) -> boolean,
	--- Changes the document, which marks the tab as unsaved; up to 8 MiB.
	set_text: (self: PageDocument, text: string) -> (),
	--- Writes the file.
	save: (self: PageDocument) -> (),
	--- Throws the changes away and reads the file again.
	revert: (self: PageDocument) -> (),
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
	document: PageDocument?,
}

type PageOptions = {
	title: string?,
	icon: string?,
	--- Makes the tab one of several of the page.
	instance: string?,
	--- Makes a page the manifest does not declare.
	render: ((page: Page) -> (Child | { Child } | nil))?,
	--- Runs when a tab of the page is closed, with the page; the person closing it, or `page:close()`.
	on_close: ((page: Page) -> ())?,
}

type WebHandlers = {
	on_message: ((message: any, panel: Page) -> ())?,
	--- The document was changed by something other than the script: a revert.
	on_document: ((panel: Page) -> ())?,
	--- The tab was closed.
	on_close: ((panel: Page) -> ())?,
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

--- Languages and files a provider is for: a language name (compared ignoring case; "*" is every
--- language), a list of names, or a table of `languages` and glob `patterns`. A pattern without
--- a "/" is matched against the file name, one with a "/" against the whole path.
type Selector = string | { string } | { languages: { string }?, patterns: { string }? }

--- The document a provider is asked about, as it was when the question was asked.
type Document = {
	path: string?,
	language: string?,
	--- Changes whenever the text does.
	version: number,
	--- The whole text; an error above 8 MiB, read such documents with `line`.
	text: () -> string,
	--- The text of a line, counted from 1, without its line break; nil past the end.
	line: (number: number) -> string?,
	line_count: () -> number,
}

--- What a provider is called with. Which of the optional fields are there depends on the kind.
type ProviderContext = {
	doc: Document,
	--- The cursor or the pointer: completion, hover, definition, references, signature help
	--- and inline completion.
	position: Position?,
	--- The selection or the visible lines: code actions, inlay hints and range formatting.
	range: Range?,
	--- Completion: the character just typed that asked for the list, if one did.
	trigger: string?,
	--- Completion: the word that ends at the cursor.
	word: string?,
	--- Inline completion: whether typing asked, as opposed to the key.
	automatic: boolean?,
	--- Formatting: how the document is indented.
	options: { tab_size: number, insert_spaces: boolean }?,
}

--- A provider answers by returning, by calling `reply`, or, when it waits with `vireo.await`, by
--- returning after. Returning nothing, with nothing started, is "nothing to offer".
type Provider<T> = (ctx: ProviderContext, reply: (answer: T?) -> ()) -> T?

type ProviderOptions = {
	--- How long a question may take, from 50 to 10000 milliseconds, instead of the default of
	--- its kind.
	timeout_ms: number?,
}

type TriggerOptions = {
	--- Characters whose typing asks for completions or the signature of a call.
	triggers: { string }?,
	timeout_ms: number?,
}

type InlineOptions = {
	--- "typing" asks after a pause in typing (the default); "manual" only when the key is pressed.
	trigger: ("typing" | "manual")?,
	--- The pause before typing asks, in milliseconds.
	delay_ms: number?,
	timeout_ms: number?,
}

type CompletionKind = "function" | "method" | "constructor" | "class" | "struct" | "enum" | "interface" | "type" | "module" | "namespace" | "field" | "property" | "variable" | "constant" | "enum_member" | "keyword" | "snippet" | "text"

type CompletionItem = string | {
	label: string,
	kind: CompletionKind?,
	--- A short note after the label, such as a type.
	detail: string?,
	--- Markdown shown in the panel beside the list.
	docs: string?,
	--- What is written; the label when left out.
	insert: string?,
	--- Whether `insert` has placeholders: `$1`, `${1:default}`, `${1|a,b|}`, `$0`.
	snippet: boolean?,
	--- What the item replaces; the word before the cursor when left out.
	replace: Range?,
	--- Edits elsewhere in the document made along with it, such as an import.
	edits: { TextEdit }?,
	--- What the list is ordered by, and what typing is matched against; the label when left out.
	sort: string?,
	filter: string?,
	preselect: boolean?,
}

type CompletionList = { CompletionItem } | {
	items: { CompletionItem },
	--- The list is only some of what fits: typing more asks again.
	incomplete: boolean?,
}

type HoverContent = string | { string } | { contents: string }

type Location = {
	--- The file; the document itself when left out.
	path: string?,
	from: Position,
	to: Position?,
}

type SymbolKind = "file" | "module" | "namespace" | "package" | "class" | "method" | "property" | "field" | "constructor" | "enum" | "interface" | "function" | "variable" | "constant" | "string" | "number" | "boolean" | "array" | "object" | "key" | "null" | "enum_member" | "struct" | "event" | "operator" | "type_parameter"

type DocumentSymbol = {
	name: string,
	kind: SymbolKind?,
	--- Everything the symbol spans, its body included.
	from: Position,
	to: Position?,
	--- Where its name is, which going to it lands on; the start of `from` when left out.
	name_range: Range?,
	children: { DocumentSymbol }?,
}

type CodeAction = {
	title: string,
	--- "quickfix" (the default), "refactor" or "source", or one under them such as "refactor.extract".
	kind: string?,
	--- Edits to the document, made together as one undo step.
	edits: { TextEdit }?,
	--- Edits to other files, each in the positions of the file as it is on disk. Needs the
	--- `files:write` permission; the person sees the changes before they are made.
	files: { { path: string, edits: { TextEdit } } }?,
	--- A command of the extension to run after the edits; it gets `args` as `ctx.args`.
	command: string?,
	args: any?,
	--- The fix to prefer among several for the same thing.
	preferred: boolean?,
}

type InlayHint = {
	at: Position,
	label: string,
	kind: ("type" | "parameter" | "other")?,
	pad_left: boolean?,
	pad_right: boolean?,
}

type CodeLens = {
	--- The line, counted from 1; what is written follows its end.
	line: number,
	title: string,
	--- A command of the extension a click runs; it gets `args` as `ctx.args`.
	command: string?,
	args: any?,
}

type SignatureHelp = string | {
	--- The whole signature.
	label: string,
	parameters: { string | { label: string } }?,
	--- Which parameter is being typed, counted from 1.
	active: number?,
}

type InlineSuggestion = string | { text: string }

--- A stretch of lines that can be folded; the first stays visible.
type FoldingRange = { from: number, to: number }

type DiagnosticFix = {
	title: string,
	edits: { TextEdit },
}

type Diagnostic = {
	from: Position,
	to: Position?,
	message: string,
	--- "error" (the default), "warning", "info" or "hint".
	severity: ("error" | "warning" | "info" | "hint")?,
	--- Names the check; the collection's name when left out.
	source: string?,
	code: string?,
	--- Changes that put it right, offered in the lightbulb and by Ctrl+.
	fixes: { DiagnosticFix }?,
}

--- What `vireo.diagnostics.create` returns.
type DiagnosticCollection = {
	--- Replaces what the collection reports for a file; nil or an empty list clears it.
	set: (path: string, items: { Diagnostic }?) -> (),
	--- Clears one file, or every file.
	clear: (path: string?) -> (),
}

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
	--- Prints text for the person to read: the Output button of the Testing view shows it.
	output: (self: TestRun, text: string) -> (),
}

type TestHandlers = {
	--- Lists the tests; ends when it returns, and may wait with `vireo.await`.
	discover: (provider: TestProvider) -> (),
	--- Runs the tests; ends when it returns.
	run: (provider: TestProvider, request: TestRun) -> (),
	--- The person stopped a run.
	stop: ((provider: TestProvider, run: number) -> ())?,
}

--- A launch configuration as launch.json writes it: the keys every debugger takes and the attributes the debugger declares.
type DebugConfig = {
	name: string,
	type: string,
	request: string?,
	program: string?,
	args: { string }?,
	cwd: string?,
	env: { [string]: string }?,
	stopOnEntry: boolean?,
	[string]: any,
}

type DebugContext = {
	--- The debugger the configuration is for.
	type: string,
	--- The folder that is open, the project first.
	folder: string?,
}

type DebugStarted = { type: string, name: string, request: string }
type DebugStopped = { reason: string, description: string?, thread: number?, file: string?, line: number?, column: number? }
type DebugFrame = { id: number, name: string, file: string?, line: number?, column: number? }
type DebugVariable = { name: string, value: string, type: string? }
type DebugScope = { name: string, variables: { DebugVariable } }
type DebugAdapterEvent = { name: string, body: any }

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
		--- Runs a command: the id of one of Vireo's (`vireo.go.to-line`), its title in the list of
		--- commands, or the id of an extension's. Commands that start programs need `process` and
		--- commands that save files need `files:write`.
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
	--- Language features: each registers a provider for the documents a selector names. See
	--- "Language features" in the reference for what each is asked and what it answers.
	languages: {
		--- Items offered while typing.
		register_completion: (selector: Selector, provider: Provider<CompletionList>, options: TriggerOptions?) -> (),
		--- The popup over a word; Markdown.
		register_hover: (selector: Selector, provider: Provider<HoverContent>, options: ProviderOptions?) -> (),
		--- Where the symbol at the position is defined.
		register_definition: (selector: Selector, provider: Provider<{ Location } | Location>, options: ProviderOptions?) -> (),
		--- Where the symbol at the position is used.
		register_references: (selector: Selector, provider: Provider<{ Location }>, options: ProviderOptions?) -> (),
		--- The outline of a document, which breadcrumbs and Go to Symbol list.
		register_symbols: (selector: Selector, provider: Provider<{ DocumentSymbol }>, options: ProviderOptions?) -> (),
		--- Quick fixes and refactorings for the cursor, offered by the lightbulb and Ctrl+.
		register_code_actions: (selector: Selector, provider: Provider<{ CodeAction }>, options: ProviderOptions?) -> (),
		--- Formats the document: return the edits, or the whole text as it should be.
		register_formatter: (selector: Selector, provider: Provider<{ TextEdit } | string>, options: ProviderOptions?) -> (),
		--- Formats a range of the document, for Format Selection and for what is pasted.
		register_range_formatter: (selector: Selector, provider: Provider<{ TextEdit } | string>, options: ProviderOptions?) -> (),
		--- Text shown inside the code, for the lines in `ctx.range`.
		register_inlay_hints: (selector: Selector, provider: Provider<{ InlayHint }>, options: ProviderOptions?) -> (),
		--- Clickable text after the line of a declaration.
		register_code_lens: (selector: Selector, provider: Provider<{ CodeLens }>, options: ProviderOptions?) -> (),
		--- The signature of the call around the cursor, asked after "(" and ",".
		register_signature_help: (selector: Selector, provider: Provider<SignatureHelp>, options: TriggerOptions?) -> (),
		--- Ghost text after the cursor, which Tab writes.
		register_inline_completion: (selector: Selector, provider: Provider<InlineSuggestion>, options: InlineOptions?) -> (),
		--- Lines that can be folded.
		register_folding: (selector: Selector, provider: Provider<{ FoldingRange }>, options: ProviderOptions?) -> (),
	},
	diagnostics: {
		--- A named collection of problems shown as underlines and in the Problems panel.
		create: (name: string) -> DiagnosticCollection,
	},
	window: {
		--- Shows a notification. With a callback it gets the number of the button pressed, or nil when
		--- the notification was dismissed without one.
		show_message: (text: string, options: (MessageLevel | MessageOptions)?, callback: ((choice: number?) -> ())?) -> (),
		--- Sets a status bar item: the `id` of one the manifest declares, or a name of your own.
		--- Text, a table, or nil to hide it.
		set_status: (key: string, status: (string | StatusTable)?) -> (),
		--- Asks the person to choose; the callback gets the number, or nil when dismissed.
		pick: ((items: { PickItem }, callback: (index: number?) -> ()) -> ()) & ((items: { PickItem }, options: { placeholder: string? }, callback: (index: number?) -> ()) -> ()),
		--- Asks for a line of text; the callback gets it, or nil when dismissed.
		input: ((callback: (text: string?) -> ()) -> ()) & ((options: { prompt: string?, placeholder: string?, value: string? }, callback: (text: string?) -> ()) -> ()),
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
	--- Debugging with the adapters the extension declares in extension.toml.
	debug: {
		--- Fills in a configuration of the debugger `type` before its session starts, and may wait with
		--- `vireo.await`. Change the table it is given or return another; return `false` to give the
		--- session up.
		register_config_provider: (type: string, provider: (config: DebugConfig, ctx: DebugContext) -> (DebugConfig | boolean)?) -> (),
		--- Hears about the sessions of the extension's own debuggers.
		on: ((event: "started", handler: (e: DebugStarted) -> ()) -> ()) & ((event: "stopped", handler: (e: DebugStopped) -> ()) -> ()) & ((event: "terminated", handler: (e: {}) -> ()) -> ()) & ((event: "event", handler: (e: DebugAdapterEvent) -> ()) -> ()),
		--- Reads the call stack of the stopped program, top frame first; the callback gets an error when
		--- the session is not stopped.
		stack: (callback: (frames: { DebugFrame }?, err: string?) -> ()) -> (),
		--- Reads the variables of the frame the person looks at, one entry for each scope that is cheap
		--- to read, such as the locals.
		variables: (callback: (scopes: { DebugScope }?, err: string?) -> ()) -> (),
		--- Sends the adapter of the running session a request of its own; the callback gets its answer.
		custom_request: (command: string, arguments: any, callback: ((body: any, err: string?) -> ())?) -> (),
		--- Starts a session with a configuration of one of the extension's debuggers.
		start: (config: DebugConfig, callback: ((ok: boolean?, err: string?) -> ())?) -> (),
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
		--- The callback gets the text, or nil when the clipboard holds none. Needs the
		--- `clipboard:read` permission: without it this is nil.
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
		register: (id: string, render: (page: Page) -> (Child | { Child } | nil), options: { on_close: ((page: Page) -> ())? }?) -> (),
		--- Opens the page in a tab, or brings its tab forward.
		open: (id: string, options: PageOptions?) -> (),
	},
	--- Web pages of the extension's own, in tabs. Only with the `webview` permission; nil otherwise.
	webview: {
		--- Says who hears a web page declared in extension.toml.
		register: (id: string, handlers: WebHandlers) -> (),
		--- Opens a web page the manifest does not declare, or a declared one with other content.
		open: (options: WebOptions) -> (),
	},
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
	--- Needs the `network` permission: without it the table does not exist at run time.
	http: {
		get: ((url: string, callback: (response: HttpResponse?, err: string?) -> ()) -> ()) & ((url: string, options: HttpOptions, callback: (response: HttpResponse?, err: string?) -> ()) -> ()),
		post: ((url: string, body: string, callback: (response: HttpResponse?, err: string?) -> ()) -> ()) & ((url: string, body: string, options: HttpOptions, callback: (response: HttpResponse?, err: string?) -> ()) -> ()),
	},
	--- Needs the `process` permission: without it the table does not exist at run time.
	process: {
		--- Starts a program without a shell, in the project folder.
		run: ((command: string, args: { string }, callback: (result: ProcessResult?, err: string?) -> ()) -> ()) & ((command: string, args: { string }, options: ProcessOptions, callback: (result: ProcessResult?, err: string?) -> ()) -> ()),
	},
	--- Calls `handler` once, after `ms` milliseconds; returns a number to cancel it by.
	set_timeout: (ms: number, handler: () -> ()) -> number,
	--- Calls `handler` every `ms` milliseconds, at least 50; returns a number to cancel it by.
	set_interval: (ms: number, handler: () -> ()) -> number,
	--- Stops a timer.
	cancel_timer: (id: number) -> (),
	--- Needs the `process` permission: without it the table does not exist at run time.
	terminals: {
		--- Starts a terminal in the panel, and returns it.
		open: (options: TerminalOptions) -> Terminal,
	},
	--- Needs the `process` permission: without it the table does not exist at run time.
	tasks: {
		--- Runs a task of the project, or one of the extension's, and tells how it ended.
		run: (name: string, callback: ((result: TaskResult?, err: string?) -> ())?) -> (),
	},
	--- Writes to Vireo's log, prefixed with the extension id.
	log: (...any) -> (),
}
