-- Shows what a file talks about right between its lines, as widgets:
--
--   * the picture a Markdown, HTML or CSS line names, under that line,
--   * swatches of the colors written on the line of the cursor,
--   * a chart of every column of numbers, under the header of a CSV file.
--
-- Everything is worked out on events (opening, a pause in typing, the cursor
-- moving) and set with `vireo.decorations.set`; Vireo draws the widgets, keeps
-- them in place while the text moves and never asks this script about a widget
-- that is out of sight.

local ui = vireo.ui

local PICTURE_FILES = { md = true, markdown = true, html = true, htm = true, css = true, scss = true, less = true }
local PICTURE_TYPES = { png = true, jpg = true, jpeg = true, svg = true }
local MAX_ROWS = 5000 -- CSV rows read
local MAX_POINTS = 240 -- points of a chart
local MAX_COLUMNS = 4 -- charts under a header

type Item = { [string]: any }

-- What was worked out for the file in the editor, so that moving the cursor
-- does not read the file again.
local cache: { path: string?, items: { Item } } = { path = nil, items = {} }

-- The files that have widgets of this extension, so that a file that never had
-- any is never touched.
local shown: { [string]: boolean } = {}

local function enabled(): boolean
	return vireo.storage.get("off") ~= true
end

local function extension_of(path: string): string
	return string.lower(string.match(path, "%.([%w]+)$") or "")
end

-- Pictures ------------------------------------------------------------------

local function slashes(path: string): string
	return (string.gsub(path, "\\", "/"))
end

-- `relative` as seen from `folder`, with `.` and `..` resolved.
local function join(folder: string, relative: string): string
	local parts = {}
	for part in string.gmatch(folder .. "/" .. relative, "[^/]+") do
		if part == ".." then
			table.remove(parts)
		elseif part ~= "." then
			table.insert(parts, part)
		end
	end
	local joined = table.concat(parts, "/")
	return if string.sub(folder, 1, 1) == "/" then "/" .. joined else joined
end

-- The path of a picture relative to the project, or nil outside it.
local function in_project(file: string, named: string): string?
	local root = vireo.workspace.folders()[1]
	if not root then
		return nil
	end
	local base = slashes(root)
	local full = if string.sub(named, 1, 1) == "/"
		then base .. named
		else join(string.match(slashes(file), "^(.*)/[^/]*$") or "", named)
	if string.lower(string.sub(full, 1, #base + 1)) ~= string.lower(base) .. "/" then
		return nil
	end
	return string.sub(full, #base + 2)
end

-- The pictures a line names: Markdown `![alt](path)`, CSS `url(path)` and HTML `src="path"`.
local function pictures_in(text: string): { string }
	local found = {}
	local function add(path: string?)
		if not path or string.find(path, "^%a[%w+.-]*:") or string.find(path, "^//") then
			return -- an address, not a file
		end
		path = string.match(path, "^([^?#]*)") or path
		if PICTURE_TYPES[extension_of(path)] then
			table.insert(found, path)
		end
	end
	for path in string.gmatch(text, "!%[[^%]]*%]%(%s*<?([^%)%s>]+)") do
		add(path)
	end
	for path in string.gmatch(text, "url%(%s*[\"']?([^\"'%)]+)") do
		add(path)
	end
	for path in string.gmatch(text, "src%s*=%s*[\"']([^\"']+)") do
		add(path)
	end
	return found
end

local function picture_items(file: string, text: string): { Item }
	local items = {}
	local limit = vireo.settings.get("limit")
	local line = 0
	for content in string.gmatch(text, "([^\n]*)\n?") do
		line += 1
		local shown = {}
		for _, named in pictures_in(content) do
			local relative = in_project(file, named)
			if relative then
				table.insert(shown, ui.image{ src = `project:{relative}`, alt = named, width = 280 })
			end
		end
		if #shown > 0 then
			table.insert(items, {
				line = line,
				key = `picture-{line}`,
				height = 6,
				below = ui.stack{ horizontal = true, wrap = true, gap = 8, children = shown },
			})
			if #items >= limit then
				break
			end
		end
	end
	return items
end

-- Colors --------------------------------------------------------------------

-- The colors written on a line: #rgb, #rgba, #rrggbb and #rrggbbaa.
local function colors_in(text: string): { string }
	local found, seen = {}, {}
	for digits in string.gmatch(text, "#(%x+)%f[%W]") do
		local count = #digits
		if (count == 3 or count == 4 or count == 6 or count == 8) and not seen[digits] then
			seen[digits] = true
			table.insert(found, digits)
		end
	end
	return found
end

-- A square of the color as a picture; the alpha, if any, is the opacity.
local function swatch(digits: string): any
	local long = if #digits <= 4 then string.gsub(digits, ".", "%0%0") else digits
	local red, green, blue = string.sub(long, 1, 2), string.sub(long, 3, 4), string.sub(long, 5, 6)
	local alpha = if #long == 8 then (tonumber(string.sub(long, 7, 8), 16) or 255) / 255 else 1
	return ui.image{
		svg = `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 20 20"><rect width="20" height="20" rx="4" fill="#{red}{green}{blue}" fill-opacity="{alpha}" stroke="#808080" stroke-opacity="0.35"/></svg>`,
		width = 20,
		height = 20,
		zoom = false,
	}
end

local function color_item(): Item?
	local cursor = vireo.editor.cursor()
	local content = cursor and vireo.editor.line(cursor.line)
	if not cursor or not content then
		return nil
	end
	local shown = {}
	for _, digits in colors_in(content) do
		table.insert(
			shown,
			ui.stack{ horizontal = true, gap = 6, children = { swatch(digits), ui.text{ content = `#{digits}`, tone = "muted" } } }
		)
	end
	if #shown == 0 then
		return nil
	end
	return {
		line = cursor.line,
		key = "colors",
		height = 2,
		below = ui.stack{ horizontal = true, wrap = true, gap = 14, children = shown },
	}
end

-- CSV charts ----------------------------------------------------------------

local function delimiter_of(header: string): string
	local best, most = ",", 0
	for _, candidate in { ",", ";", "\t" } do
		local _, count = string.gsub(header, candidate, "")
		if count > most then
			best, most = candidate, count
		end
	end
	return best
end

local function split(row: string, delimiter: string): { string }
	local cells = {}
	for cell in string.gmatch(row .. delimiter, "([^" .. delimiter .. "]*)" .. delimiter) do
		local trimmed = string.gsub(cell, "^%s+", "")
		table.insert(cells, (string.gsub(trimmed, '^"(.*)"$', "%1")))
	end
	return cells
end

local function shorten(values: { number }): { number }
	if #values <= MAX_POINTS then
		return values
	end
	local stride = #values / MAX_POINTS
	local picked = {}
	for index = 0, MAX_POINTS - 1 do
		table.insert(picked, values[math.floor(index * stride) + 1])
	end
	return picked
end

local function figure(value: number): string
	return string.format("%.4g", value)
end

-- A chart under the header line for each of the first columns that hold numbers.
local function csv_items(text: string): { Item }
	local header: { string }? = nil
	local delimiter = ","
	local columns: { { name: string, values: { number }, cells: number } } = {}
	local rows = 0
	for content in string.gmatch(text, "([^\n]*)\n?") do
		if content ~= "" then
			if not header then
				delimiter = delimiter_of(content)
				header = split(content, delimiter)
				for index, name in header do
					columns[index] = { name = if name == "" then `column {index}` else name, values = {}, cells = 0 }
				end
			else
				rows += 1
				for index, cell in split(content, delimiter) do
					local column = columns[index]
					if column and cell ~= "" then
						column.cells += 1
						local number = tonumber(cell)
						if number then
							table.insert(column.values, number)
						end
					end
				end
				if rows >= MAX_ROWS then
					break
				end
			end
		end
	end
	local panes = {}
	for _, column in columns do
		-- A column of numbers: most of what is in it reads as one.
		if #column.values >= 3 and #column.values * 10 >= column.cells * 7 then
			local low, high = math.huge, -math.huge
			for _, value in column.values do
				low, high = math.min(low, value), math.max(high, value)
			end
			table.insert(panes, ui.stack{
				gap = 4,
				children = {
					ui.stack{
						horizontal = true,
						gap = 8,
						children = {
							ui.text{ ui.span{ column.name, bold = true } },
							ui.badge{ label = `{figure(low)} to {figure(high)}`, tone = "muted" },
						},
					},
					ui.chart{ type = "area", values = shorten(column.values), height = 72 },
				},
			})
			if #panes == MAX_COLUMNS then
				break
			end
		end
	end
	if #panes == 0 then
		return {}
	end
	return { { line = 1, key = "columns", height = 6, below = ui.columns{ gap = 16, children = panes } } }
end

-- Putting it together -------------------------------------------------------

local function publish()
	local items = table.clone(cache.items)
	if enabled() and vireo.settings.get("colors") then
		local colors = color_item()
		if colors then
			table.insert(items, colors)
		end
	end
	local path = cache.path
	if path and (#items > 0 or shown[path]) then
		shown[path] = #items > 0
		vireo.decorations.set(path, items)
	end
end

-- Works out the previews of the file in the editor and shows them.
local function rebuild()
	local path = vireo.editor.path()
	if not path then
		cache = { path = nil, items = {} }
		return
	end
	local items: { Item } = {}
	if not enabled() then
		if next(shown) ~= nil then
			shown = {}
			vireo.decorations.clear()
		end
	else
		local kind = extension_of(path)
		local text = vireo.editor.text()
		if text and PICTURE_FILES[kind] and vireo.settings.get("images") then
			items = picture_items(path, text)
		elseif text and kind == "csv" and vireo.settings.get("charts") then
			items = csv_items(text)
		end
	end
	cache = { path = path, items = items }
	publish()
end

vireo.commands.register("vireo.inline-previews.toggle", function()
	local off = enabled()
	vireo.storage.set("off", off)
	vireo.window.show_message(if off then "Inline previews are off." else "Inline previews are on.")
	rebuild()
end)

vireo.on("active_editor", rebuild)
vireo.on("open", rebuild)
vireo.on("change", rebuild)
vireo.on("setting", rebuild)
vireo.on("selection", function()
	if cache.path ~= vireo.editor.path() then
		rebuild()
	else
		publish()
	end
end)
rebuild()
