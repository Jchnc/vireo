-- Marks lines that start a note (TODO, FIXME, ...) with an icon, a tint or an
-- underline, counts them in the status bar and jumps between them.
--
-- It starts with Vireo, subscribes to what changes the marks, and does all its
-- work from those events: nothing here runs while you type.

local TONES = { FIXME = "error", HACK = "warning" }

type Note = { line: number, col: number, tag: string, text: string }

local function tags(): { string }
	local list = {}
	for tag in string.gmatch(vireo.settings.get("tags"), "[^,%s]+") do
		table.insert(list, tag)
	end
	return list
end

-- Finds the first tag on a line, as a whole word.
local function find_tag(text: string, wanted: { string }): (string?, number?)
	for _, tag in wanted do
		local escaped = string.gsub(tag, "%W", "%%%0")
		local at = string.find(text, "%f[%w_]" .. escaped .. "%f[^%w_]")
		if at then
			return tag, at
		end
	end
	return nil, nil
end

local function scan(): { Note }
	local ok, text = pcall(vireo.editor.text)
	if not ok or not text then
		return {}
	end
	local wanted, limit = tags(), vireo.settings.get("limit")
	local notes: { Note } = {}
	local line = 0
	for content in string.gmatch(text, "([^\n]*)\n?") do
		line += 1
		local tag, col = find_tag(content, wanted)
		if tag and col then
			table.insert(notes, { line = line, col = col, tag = tag, text = content })
			if #notes >= limit then
				break
			end
		end
	end
	return notes
end

local function mark(note: Note)
	local tone = TONES[note.tag] or "info"
	local style = vireo.settings.get("style")
	if style == "highlight" then
		return { line = note.line, highlight = true, tone = tone }
	elseif style == "underline" then
		return {
			from = { line = note.line, col = note.col },
			to = { line = note.line, col = note.col + #note.tag },
			underline = true,
			tone = tone,
		}
	end
	return { line = note.line, icon = "list-todo", tone = tone }
end

local notes: { Note } = {}

local function refresh()
	if not vireo.editor.path() then
		notes = {}
		vireo.window.set_status("count", nil)
		return
	end
	notes = scan()
	local marks = {}
	for _, note in notes do
		table.insert(marks, mark(note))
	end
	vireo.decorations.set(nil, marks)
	local count = #notes
	vireo.window.set_status("count", {
		text = if count == 1 then "1 note" else `{count} notes`,
	})
end

local function go_to(note: Note)
	vireo.editor.select({ from = { line = note.line, col = 1 } })
end

vireo.commands.register("vireo.margin-notes.next", function()
	if #notes == 0 then
		vireo.window.show_message("No notes in this file.")
		return
	end
	local here = vireo.editor.cursor()
	for _, note in notes do
		if here and note.line > here.line then
			return go_to(note)
		end
	end
	go_to(notes[1]) -- wraps to the first
end)

vireo.commands.register("vireo.margin-notes.list", function()
	vireo.async(function()
		local rows = {}
		for _, note in notes do
			table.insert(rows, { label = string.match(note.text, "^%s*(.-)%s*$"), detail = `line {note.line}` })
		end
		if #rows == 0 then
			vireo.window.show_message("No notes in this file.")
			return
		end
		local picked = vireo.await(vireo.window.pick, rows, { placeholder = "Go to a note" })
		if picked then
			go_to(notes[picked])
		end
	end)
end)

vireo.on("active_editor", refresh)
vireo.on("change", refresh)
vireo.on("setting", refresh)
refresh()
