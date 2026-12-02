-- Reads a dotenv file into the keys it sets, the headings that group them and what is wrong
-- with the lines that are neither.
--
-- Columns inside this file are bytes, counted from 1; `col` and `byte` convert them to the
-- characters of the API and back.

export type Entry = {
	line: number,
	key: string,
	key_from: number,
	key_to: number, -- just past the key
	value: string, -- without its quotes
	value_from: number,
	value_to: number, -- just past the value, quotes included
	quote: string?,
	export: boolean,
}

export type Broken = { line: number, from: number, to: number, message: string }

export type Section = { line: number, title: string }

export type File = {
	lines: { string },
	entries: { Entry },
	by_line: { [number]: Entry },
	broken: { Broken },
	sections: { Section },
}

local M = {}

-- The character column of byte `at` in `text`.
function M.col(text: string, at: number): number
	return (utf8.len(text, 1, at - 1) or at - 1) + 1
end

-- The byte at which character column `col` of `text` starts.
function M.byte(text: string, col: number): number
	return utf8.offset(text, col) or #text + 1
end

function M.is_secret(key: string): boolean
	local upper = string.upper(key)
	for _, word in { "SECRET", "TOKEN", "PASSWORD", "PASSWD", "PRIVATE", "API_KEY", "CREDENTIAL" } do
		if string.find(upper, word, 1, true) then
			return true
		end
	end
	return false
end

-- The value that starts at `from`: its text, the byte after it and the quote around it. Nothing
-- when a quote is never closed.
local function read_value(text: string, from: number): (string?, number, string?)
	local first = string.sub(text, from, from)
	if first == '"' or first == "'" then
		local at = from + 1
		while true do
			local stop = string.find(text, first, at, true)
			if not stop then
				return nil, from, first
			end
			if first == "'" or string.sub(text, stop - 1, stop - 1) ~= "\\" then
				return string.sub(text, from + 1, stop - 1), stop + 1, first
			end
			at = stop + 1
		end
	end
	local stop = string.find(text, "%s#", from) or #text + 1
	local value = string.match(string.sub(text, from, stop - 1), "^(.-)%s*$") :: string
	return value, from + #value, nil
end

local function break_at(file: File, line: number, from: number, to: number, message: string)
	table.insert(file.broken, { line = line, from = from, to = to, message = message })
end

-- How many blanks `text` has from byte `at`.
local function blanks(text: string, at: number): number
	return #(string.match(text, "^%s*", at) or "")
end

local function read_line(file: File, number: number, text: string)
	local from = blanks(text, 1) + 1
	local export = string.match(text, "^export%s+", from)
	local key_from = from + (if export then #export else 0)
	local key = string.match(text, "^[^=%s]+", key_from)
	if not key then
		break_at(file, number, key_from, #text + 1, "Expected KEY=value")
		return
	end
	local key_to = key_from + #key
	local equals = key_to + blanks(text, key_to)
	if string.sub(text, equals, equals) ~= "=" then
		break_at(file, number, key_from, #text + 1, `{key} has no value: write {key}=value`)
		return
	end
	local value_from = equals + 1 + blanks(text, equals + 1)
	local value, value_to, quote = read_value(text, value_from)
	if not value then
		break_at(file, number, value_from, #text + 1, "This quote is never closed")
		return
	end
	local entry: Entry = {
		line = number,
		key = key,
		key_from = key_from,
		key_to = key_to,
		value = value,
		value_from = value_from,
		value_to = value_to,
		quote = quote,
		export = export ~= nil,
	}
	table.insert(file.entries, entry)
	file.by_line[number] = entry
end

-- Reads `count` lines, which `line_at` gives by number.
function M.read(count: number, line_at: (number) -> string?): File
	local file: File = { lines = {}, entries = {}, by_line = {}, broken = {}, sections = {} }
	for number = 1, count do
		local text = line_at(number) or ""
		file.lines[number] = text
		if string.match(text, "^%s*$") then
			continue
		end
		if string.match(text, "^%s*#") then
			local title = string.match(text, "^%s*##+%s*(.-)%s*$")
			if title and title ~= "" then
				table.insert(file.sections, { line = number, title = title })
			end
			continue
		end
		read_line(file, number, text)
	end
	return file
end

export type Reference = { name: string, from: number, to: number } -- `to` is just past the `}`

-- The `${NAME}` references in `text`; a reference with a default (`${NAME:-x}`) is left out.
function M.references(text: string): { Reference }
	local found: { Reference } = {}
	local at = 1
	while true do
		local from, to, name, tail = string.find(text, "%${([%a_][%w_]*)([^}]*)}", at)
		if not from or not to then
			break
		end
		if name and tail == "" then
			table.insert(found, { name = name, from = from, to = to + 1 })
		end
		at = to + 1
	end
	return found
end

-- The key set by `name`, from the last line that sets it.
function M.lookup(file: File, name: string): Entry?
	local found = nil
	for _, entry in file.entries do
		if entry.key == name then
			found = entry
		end
	end
	return found
end

-- Every use of `name` as `${name}`, as `{ line, from, to }` in bytes.
function M.uses(file: File, name: string): { { line: number, from: number, to: number } }
	local uses = {}
	for _, entry in file.entries do
		local text = file.lines[entry.line]
		for _, reference in M.references(text) do
			if reference.name == name then
				table.insert(uses, { line = entry.line, from = reference.from, to = reference.to })
			end
		end
	end
	return uses
end

return M
