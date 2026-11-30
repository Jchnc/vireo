-- Lists the files opened or saved in this session, grouped by language, with a
-- pinned section on top. A small tour of `vireo.ui`: a section with actions, a
-- search field, a switch, a tree whose rows carry icons, badges, buttons and a
-- context menu, and an empty state. The pins are kept for the folder that is
-- open with `vireo.storage`, and their number is the count on the view's icon.

local ui = vireo.ui

type Entry = { path: string, language: string, saves: number, seen: number }

local files: { [string]: Entry } = {}
local pinned: { string } = {}
local loaded = false
local seen = 0
local filter = ""
local grouped = true
local view: any = nil

local function name_of(path: string): string
	return string.match(path, "[^/\\]+$") or path
end

local function folder_of(path: string): string
	local folder = string.match(path, "^(.*)[/\\][^/\\]+$") or ""
	return name_of(folder)
end

local function pin_index(path: string): number?
	return table.find(pinned, path)
end

local function note(event, saved: boolean)
	seen += 1
	local entry = files[event.file]
	if entry == nil then
		entry = { path = event.file, language = event.language or "Plain text", saves = 0, seen = seen }
		files[event.file] = entry
	end
	entry.seen = seen
	if saved then
		entry.saves += 1
	end
	if view ~= nil then
		view:refresh()
	end
end

-- The pins of the folder that is open, read the first time the view is drawn: by then
-- Vireo has told the extension which folder that is.
local function load_pins()
	if not loaded then
		loaded = true
		pinned = vireo.storage.get("pinned", "workspace") or {}
		if #pinned > 0 and view ~= nil then
			view:set_badge(#pinned)
		end
	end
end

local function save_pins()
	vireo.storage.set("pinned", pinned, "workspace")
	if view ~= nil then
		view:set_badge(if #pinned > 0 then #pinned else nil)
	end
end

local function toggle_pin(path: string)
	local at = pin_index(path)
	if at ~= nil then
		table.remove(pinned, at)
	else
		table.insert(pinned, path)
	end
	save_pins()
end

local function forget(path: string)
	files[path] = nil
	local at = pin_index(path)
	if at ~= nil then
		table.remove(pinned, at)
		save_pins()
	end
end

-- The row of one file. Every row gets its key, the path, when it is used.
local function file_row(entry: Entry)
	local is_pinned = pin_index(entry.path) ~= nil
	return ui.row({
		key = entry.path,
		label = name_of(entry.path),
		description = folder_of(entry.path),
		icon = "file",
		badge = if entry.saves > 0 then tostring(entry.saves) else nil,
		on_click = vireo.workspace.open,
		actions = {
			{
				icon = if is_pinned then "pin-off" else "pin",
				tooltip = if is_pinned then "Unpin" else "Pin",
				on_click = toggle_pin,
			},
		},
		menu = {
			{ label = "Open", icon = "file", on_click = vireo.workspace.open },
			{ label = if is_pinned then "Unpin" else "Pin", icon = if is_pinned then "pin-off" else "pin", on_click = toggle_pin },
			"-",
			{ label = "Forget", icon = "x", danger = true, on_click = forget },
		},
	})
end

local function matches(entry: Entry): boolean
	return filter == "" or string.find(string.lower(entry.path), string.lower(filter), 1, true) ~= nil
end

-- The files that pass the filter, the latest first.
local function visible(): { Entry }
	local found = {}
	for _, entry in files do
		if matches(entry) then
			table.insert(found, entry)
		end
	end
	table.sort(found, function(a, b)
		return a.seen > b.seen
	end)
	return found
end

local function by_language(entries: { Entry })
	local groups: { [string]: { any } } = {}
	local names = {}
	for _, entry in entries do
		if groups[entry.language] == nil then
			groups[entry.language] = {}
			table.insert(names, entry.language)
		end
		table.insert(groups[entry.language], file_row(entry))
	end
	table.sort(names)
	local rows = {}
	for _, name in names do
		table.insert(rows, ui.row({
			key = "language:" .. name,
			label = name,
			icon = "folder",
			badge = tostring(#groups[name]),
			open = true,
			children = groups[name],
		}))
	end
	return rows
end

local function render()
	local entries = visible()
	local nodes: { any } = {
		ui.input({
			key = "filter",
			search = true,
			placeholder = "Filter files",
			value = filter,
			on_change = function(text: string)
				filter = text
			end,
		}),
		ui.toggle({
			key = "grouped",
			label = "Group by language",
			value = grouped,
			on_change = function(on: boolean)
				grouped = on
			end,
		}),
	}

	local pins = {}
	for _, path in pinned do
		-- A pin from an earlier session is a file nothing has touched yet.
		local entry = files[path] or { path = path, language = "Plain text", saves = 0, seen = 0 }
		if matches(entry) then
			table.insert(pins, file_row(entry))
		end
	end
	if #pins > 0 then
		table.insert(nodes, ui.section({ key = "pinned", title = "Pinned", count = #pins, children = { ui.list({ key = "pins", rows = pins }) } }))
	end

	if next(files) == nil then
		table.insert(nodes, ui.empty({
			key = "nothing",
			icon = "file",
			title = "No files yet",
			hint = "Files you open or save show up here.",
		}))
		return nodes
	end

	local rows = if grouped then by_language(entries) else {}
	if not grouped then
		for _, entry in entries do
			table.insert(rows, file_row(entry))
		end
	end
	table.insert(nodes, ui.section({
		key = "session",
		title = "This session",
		count = #entries,
		actions = {
			{
				icon = "list-x",
				tooltip = "Forget all",
				on_click = function()
					files = {}
					pinned = {}
					save_pins()
				end,
			},
		},
		children = { ui.list({ key = "files", rows = rows }) },
	}))
	return nodes
end

vireo.views.register("vireo.session-files.main", function(self)
	view = self
	load_pins()
	return render()
end)

vireo.on("open", function(event)
	note(event, false)
end)

vireo.on("save", function(event)
	note(event, true)
end)
