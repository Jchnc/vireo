-- A dashboard of the open project. It reads up to 600 source files, counts their lines and the
-- notes (TODO and FIXME) in them, and draws the result as stats, a chart, a table and a list.

local ui = vireo.ui

local LIMIT = 600
local SOURCE = {
	rs = "Rust", luau = "Luau", lua = "Lua", ts = "TypeScript", js = "JavaScript", py = "Python",
	go = "Go", java = "Java", kt = "Kotlin", c = "C", h = "C", cpp = "C++", cs = "C#",
	md = "Markdown", toml = "TOML", json = "JSON", css = "CSS", html = "HTML", yml = "YAML", yaml = "YAML",
}

local scan = { phase = "idle" }

local function relative(path)
	local root = vireo.workspace.folders()[1] or ""
	local trimmed = string.sub(path, 1, #root) == root and string.sub(path, #root + 2) or path
	return (string.gsub(trimmed, "\\", "/"))
end

local function count_lines(text)
	local lines, notes = 0, {}
	for line in string.gmatch(text .. "\n", "(.-)\n") do
		lines += 1
		local note = string.match(line, "TODO[:%s]+(.*)") or string.match(line, "FIXME[:%s]+(.*)")
		if note and #notes < 5 then
			table.insert(notes, { line = lines, text = string.sub(note, 1, 120) })
		end
	end
	return lines, notes
end

local function start(page)
	scan = { phase = "scanning", done = 0, total = 0, files = {}, notes = {}, languages = {}, lines = 0 }
	page:refresh()
	vireo.workspace.find_files("**/*", function(paths, err)
		if not paths then
			scan = { phase = "failed", error = err or "The project could not be listed." }
			page:refresh()
			return
		end
		local picked = {}
		for _, path in paths do
			local extension = string.match(path, "%.(%w+)$")
			if extension and SOURCE[string.lower(extension)] and #picked < LIMIT then
				table.insert(picked, path)
			end
		end
		scan.total = #picked
		if scan.total == 0 then
			scan.phase = "done"
			page:refresh()
			return
		end
		for _, path in picked do
			vireo.workspace.read_file(path, function(text)
				scan.done += 1
				if text then
					local lines, notes = count_lines(text)
					local language = SOURCE[string.lower(string.match(path, "%.(%w+)$"))]
					scan.lines += lines
					scan.languages[language] = (scan.languages[language] or 0) + lines
					table.insert(scan.files, { path = relative(path), lines = lines, bytes = #text, language = language })
					for _, note in notes do
						table.insert(scan.notes, { path = relative(path), line = note.line, text = note.text })
					end
				end
				if scan.done == scan.total then
					scan.phase = "done"
				end
				if scan.done % 40 == 0 or scan.phase == "done" then
					page:refresh()
				end
			end)
		end
	end)
end

local function largest_files()
	table.sort(scan.files, function(a, b) return a.lines > b.lines end)
	local rows = {}
	for index, file in scan.files do
		rows[index] = { key = file.path, file = file.path, language = { text = file.language, badge = true }, lines = file.lines, size = file.bytes }
	end
	return ui.table{
		key = "files",
		columns = {
			{ key = "file", title = "File", sortable = true },
			{ key = "language", title = "Language", width = 120, sortable = true },
			{ key = "lines", title = "Lines", width = 80, align = "end", sortable = true },
			{ key = "size", title = "Bytes", width = 90, align = "end", sortable = true },
		},
		rows = rows,
		sort = { column = "lines", descending = true },
		height = 360,
		on_click = function(key) vireo.workspace.open(key) end,
	}
end

local function languages()
	local names = {}
	for name in scan.languages do
		table.insert(names, name)
	end
	table.sort(names, function(a, b) return scan.languages[a] > scan.languages[b] end)
	local labels, values = {}, {}
	for index = 1, math.min(#names, 8) do
		labels[index], values[index] = names[index], scan.languages[names[index]]
	end
	return ui.chart{ type = "bar", labels = labels, values = values, height = 200 }
end

local function notes()
	if #scan.notes == 0 then
		return ui.empty{ icon = "circle-check", title = "No notes in the code", hint = "Nothing marked TODO or FIXME." }
	end
	local rows = {}
	for index, note in scan.notes do
		rows[index] = ui.row{
			key = note.path .. ":" .. note.line,
			label = note.text,
			description = note.path .. ":" .. note.line,
			icon = "message-square-warning",
			on_click = function() vireo.workspace.open(note.path) end,
		}
	end
	return ui.list{ key = "notes", rows = rows }
end

vireo.pages.register("vireo.project-pulse.dashboard", function(page)
	if scan.phase == "idle" then
		start(page)
	end
	if scan.phase == "failed" then
		return ui.empty{ icon = "triangle-alert", title = "Could not read the project", hint = scan.error,
			action = { label = "Try again", icon = "refresh-cw", on_click = function() start(page) end } }
	end
	local scanning = scan.phase == "scanning"
	local folder = vireo.workspace.folders()[1]
	if not folder then
		return ui.empty{ icon = "folder-open", title = "Open a folder first", hint = "The dashboard is about the project that is open." }
	end
	return ui.stack{
		padding = 16, gap = 14,
		ui.stack{
			key = "bar", horizontal = true, gap = 10, align = "center",
			ui.text{ key = "title", content = `**{string.match(folder, "[^/\\]+$") or folder}**`, markdown = true },
			if scanning then ui.badge{ key = "scanning", label = `Reading {scan.done}/{scan.total}`, tone = "info" } else false,
			ui.button{ key = "rescan", label = "Scan again", icon = "refresh-cw", style = "ghost", disabled = scanning, on_click = function() start(page) end },
		},
		ui.columns{
			key = "stats", weights = { 1, 1, 1, 1 },
			ui.stat{ label = "Source files", value = tostring(#scan.files) },
			ui.stat{ label = "Lines", value = tostring(scan.lines) },
			ui.stat{ label = "Languages", value = tostring((function() local n = 0 for _ in scan.languages do n += 1 end return n end)()) },
			ui.stat{ label = "Notes", value = tostring(#scan.notes), tone = if #scan.notes > 0 then "warning" else "success" },
		},
		ui.tabs{
			key = "tabs",
			tabs = {
				{ key = "files", label = "Largest files", icon = "files", content = largest_files() },
				{ key = "languages", label = "Languages", icon = "chart-column", content = languages() },
				{ key = "notes", label = "Notes", icon = "message-square-warning", badge = #scan.notes, content = notes() },
			},
		},
	}
end)
