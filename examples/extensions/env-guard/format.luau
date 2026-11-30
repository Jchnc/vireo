-- Writes a dotenv file the way it is usually kept: KEY=value without spaces around the =, no
-- trailing spaces, at most one blank line in a row, and a line break at the end.

local parse = require("parse")

local M = {}

local function entry_text(file: parse.File, entry: parse.Entry): string
	local text = file.lines[entry.line]
	local value = string.sub(text, entry.value_from, entry.value_to - 1)
	local comment = string.match(string.sub(text, entry.value_to), "^%s*(#.*)$")
	local line = `{if entry.export then "export " else ""}{entry.key}={value}`
	if comment then
		line ..= ` {string.match(comment, "^(.-)%s*$")}`
	end
	return line
end

function M.format(file: parse.File): string
	local out: { string } = {}
	for number, text in file.lines do
		local entry = file.by_line[number]
		local line = if entry then entry_text(file, entry) else string.match(text, "^(.-)%s*$") :: string
		if line == "" and (#out == 0 or out[#out] == "") then
			continue
		end
		table.insert(out, line)
	end
	while #out > 0 and out[#out] == "" do
		table.remove(out)
	end
	return if #out == 0 then "" else table.concat(out, "\n") .. "\n"
end

return M
