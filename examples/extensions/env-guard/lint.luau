-- What is wrong in a dotenv file, each with the change that puts it right when there is one.

local parse = require("parse")

type Item = {
	from: { line: number, col: number },
	to: { line: number, col: number },
	message: string,
	severity: string,
	code: string,
	fixes: { { title: string, edits: { any } } }?,
}

local M = {}

-- A range of one line, from byte `from` up to byte `to`.
function M.span(file: parse.File, line: number, from: number, to: number)
	local text = file.lines[line]
	return {
		from = { line = line, col = parse.col(text, from) },
		to = { line = line, col = parse.col(text, to) },
	}
end

local function replace(file: parse.File, line: number, from: number, to: number, text: string)
	local range = M.span(file, line, from, to)
	return { from = range.from, to = range.to, text = text }
end

-- The edit that deletes a whole line, its line break included.
local function remove_line(file: parse.File, line: number)
	if line < #file.lines then
		return { from = { line = line, col = 1 }, to = { line = line + 1, col = 1 }, text = "" }
	end
	local text = file.lines[line]
	return { from = { line = line, col = 1 }, to = { line = line, col = parse.col(text, #text + 1) }, text = "" }
end

local function add(items: { Item }, file: parse.File, line: number, from: number, to: number, rest: any)
	local range = M.span(file, line, from, to)
	rest.from, rest.to = range.from, range.to
	table.insert(items, rest)
end

local function check_key(items: { Item }, file: parse.File, entry: parse.Entry)
	if not string.match(entry.key, "^[%a_][%w_]*$") then
		add(items, file, entry.line, entry.key_from, entry.key_to, {
			message = `{entry.key} is not a name a shell can use: write letters, digits and _`,
			severity = "error",
			code = "invalid-key",
		})
	elseif entry.key ~= string.upper(entry.key) then
		add(items, file, entry.line, entry.key_from, entry.key_to, {
			message = "Keys are written in capitals",
			severity = "warning",
			code = "lowercase-key",
			fixes = {
				{
					title = `Rename to {string.upper(entry.key)}`,
					edits = { replace(file, entry.line, entry.key_from, entry.key_to, string.upper(entry.key)) },
				},
			},
		})
	end
end

local function check_value(items: { Item }, file: parse.File, entry: parse.Entry)
	if entry.value == "" and not entry.quote then
		add(items, file, entry.line, entry.key_from, entry.value_to, {
			message = `{entry.key} is empty`,
			severity = "hint",
			code = "empty-value",
		})
	elseif not entry.quote and string.find(entry.value, "%s") then
		add(items, file, entry.line, entry.value_from, entry.value_to, {
			message = "A value with spaces needs quotes",
			severity = "warning",
			code = "unquoted-space",
			fixes = {
				{
					title = "Wrap the value in quotes",
					edits = { replace(file, entry.line, entry.value_from, entry.value_to, `"{entry.value}"`) },
				},
			},
		})
	end
	for _, reference in parse.references(file.lines[entry.line]) do
		if not parse.lookup(file, reference.name) then
			add(items, file, entry.line, reference.from, reference.to, {
				message = `{reference.name} is not set in this file; it has to come from the environment`,
				severity = "info",
				code = "undefined-reference",
			})
		end
	end
end

local function check_spaces(items: { Item }, file: parse.File, number: number)
	local text = file.lines[number]
	local at = string.find(text, "%s+$")
	if at then
		add(items, file, number, at, #text + 1, {
			message = "Trailing spaces",
			severity = "hint",
			code = "trailing-space",
			fixes = { { title = "Remove them", edits = { replace(file, number, at, #text + 1, "") } } },
		})
	end
end

function M.check(file: parse.File): { Item }
	local items: { Item } = {}
	local first: { [string]: number } = {}
	for _, entry in file.entries do
		check_key(items, file, entry)
		check_value(items, file, entry)
		local before = first[entry.key]
		if before then
			add(items, file, entry.line, entry.key_from, entry.key_to, {
				message = `{entry.key} is already set on line {before}; this one wins`,
				severity = "warning",
				code = "duplicate-key",
				fixes = { { title = "Remove this line", edits = { remove_line(file, entry.line) } } },
			})
		else
			first[entry.key] = entry.line
		end
	end
	for _, broken in file.broken do
		add(items, file, broken.line, broken.from, broken.to, {
			message = broken.message,
			severity = "error",
			code = "syntax",
		})
	end
	for number = 1, #file.lines do
		check_spaces(items, file, number)
	end
	return items
end

return M
