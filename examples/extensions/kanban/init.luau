-- Opens *.board.json files as a board. The file is the document: the script reads it with
-- `page.document`, changes the board in memory and writes the text back with `set_text`, which
-- marks the tab as unsaved; Ctrl+S writes the file.

local ui = vireo.ui

-- The board of each open file, by path, with the text it was read from. The text tells when
-- the file changed under the page (a revert), so the board is read again.
local boards = {}
-- What is typed in the "add a card" fields and in the "add a column" field, by path.
local drafts = {}

local function read(page)
	local text = page.document:text()
	local state = boards[page.instance]
	if state and state.source == text then
		return state
	end
	local data, err = vireo.json.decode(text)
	if type(data) ~= "table" or type(data.columns) ~= "table" then
		state = { source = text, failure = err or "A board has a list of `columns`." }
	else
		state = { source = text, data = data }
	end
	boards[page.instance] = state
	return state
end

-- Writes the board back as the text of the document.
local function commit(page, state)
	local text = vireo.json.encode(state.data, true) .. "\n"
	state.source = text
	page.document:set_text(text)
end

local function find_column(state, id)
	for _, column in state.data.columns do
		if column.id == id then
			return column
		end
	end
end

local function next_id(state, prefix)
	local highest = 0
	for _, column in state.data.columns do
		for _, card in column.cards do
			highest = math.max(highest, tonumber(string.match(card.id, "%d+")) or 0)
		end
	end
	return prefix .. (highest + 1)
end

-- Takes the cards `keys` out of the column `from` and puts them in `column`, next to `target`.
local function move_cards(state, from, column, keys, target, after)
	local source = find_column(state, from)
	if not source then
		return
	end
	local moving, wanted = {}, {}
	for _, key in keys do
		wanted[key] = true
	end
	local kept = {}
	for _, card in source.cards do
		if wanted[card.id] then
			table.insert(moving, card)
		else
			table.insert(kept, card)
		end
	end
	source.cards = kept
	local cards = column.cards
	local at = #cards + 1
	for index, card in cards do
		if card.id == target then
			at = if after then index + 1 else index
		end
	end
	for offset, card in moving do
		table.insert(cards, at + offset - 1, card)
	end
end

local function card_row(page, state, column, card)
	local function remove(key, keys)
		local wanted = {}
		for _, each in keys do
			wanted[each] = true
		end
		local kept = {}
		for _, other in column.cards do
			if not wanted[other.id] then
				table.insert(kept, other)
			end
		end
		column.cards = kept
		commit(page, state)
	end
	return ui.row{
		key = card.id,
		label = card.title,
		description = card.note,
		badge = card.tag,
		icon = "grip-vertical",
		actions = { { icon = "trash-2", tooltip = "Delete", on_click = remove } },
		menu = { { label = "Delete", icon = "trash-2", danger = true, on_click = remove } },
	}
end

local function column_view(page, state, column)
	local rows = {}
	for _, card in column.cards do
		table.insert(rows, card_row(page, state, column, card))
	end
	local draft_key = page.instance .. "/" .. column.id
	return ui.stack{
		key = column.id,
		gap = 6,
		ui.section{
			key = column.id .. "-section",
			title = column.title,
			count = #column.cards,
			foldable = false,
			ui.list{
				key = column.id,
				group = "cards",
				multiple = true,
				on_move = function(keys, target, place, from)
					move_cards(state, from, column, keys, target, place == "after")
					commit(page, state)
				end,
				rows = rows,
			},
		},
		ui.input{
			key = column.id .. "-add",
			placeholder = "Add a card",
			value = drafts[draft_key] or "",
			on_change = function(text)
				drafts[draft_key] = text
			end,
			on_submit = function(text)
				text = string.match(text, "^%s*(.-)%s*$")
				if text == "" then
					return
				end
				table.insert(column.cards, { id = next_id(state, "c"), title = text })
				drafts[draft_key] = ""
				commit(page, state)
			end,
		},
	}
end

local function overview(state)
	local labels, counts, total = {}, {}, 0
	for _, column in state.data.columns do
		table.insert(labels, column.title)
		table.insert(counts, #column.cards)
		total += #column.cards
	end
	local done = state.data.columns[#state.data.columns]
	return ui.columns{
		key = "overview",
		weights = { 1, 1, 3 },
		ui.stat{ label = "Cards", value = tostring(total) },
		ui.stat{ label = done and done.title or "Done", value = tostring(done and #done.cards or 0), tone = "success" },
		ui.chart{ type = "bar", labels = labels, values = counts, height = 72 },
	}
end

local function add_column_form(page, state)
	local draft_key = page.instance .. "/column"
	local name = drafts[draft_key] or ""
	local failed = drafts[draft_key .. "/error"]
	local function add()
		local title = string.match(drafts[draft_key] or "", "^%s*(.-)%s*$")
		if title == "" then
			drafts[draft_key .. "/error"] = "Give the column a name."
			return
		end
		drafts[draft_key .. "/error"] = nil
		drafts[draft_key] = ""
		table.insert(state.data.columns, { id = next_id(state, "col"), title = title, cards = {} })
		commit(page, state)
	end
	return ui.form{
		key = "new-column",
		ui.field{
			key = "name",
			label = "New column",
			hint = "It is added after the last one.",
			error = failed,
			ui.input{
				key = "column-name",
				placeholder = "Blocked",
				value = name,
				on_change = function(text)
					drafts[draft_key] = text
				end,
				on_submit = add,
			},
		},
		actions = { ui.button{ key = "add-column", label = "Add column", icon = "plus", on_click = add } },
	}
end

vireo.pages.register("vireo.kanban.board", function(page)
	local state = read(page)
	if not state.data then
		return ui.empty{
			icon = "triangle-alert",
			title = "This is not a board",
			hint = state.failure,
			action = { label = "Revert", icon = "undo-2", on_click = function() page.document:revert() end },
		}
	end
	local title = state.data.title or "Board"
	if state.titled ~= title then
		state.titled = title
		page:set_title(title)
	end
	local columns = {}
	for _, column in state.data.columns do
		table.insert(columns, column_view(page, state, column))
	end
	return {
		ui.stack{
			key = "bar",
			horizontal = true,
			padding = 8,
			ui.text{ key = "title", content = `**{state.data.title or "Untitled board"}**` , markdown = true },
			ui.badge{ key = "dirty", label = if page.document:dirty() then "Unsaved" else "Saved", tone = if page.document:dirty() then "warning" else "muted" },
			ui.button{ key = "save", label = "Save", icon = "save", style = "primary", disabled = not page.document:dirty(), on_click = function() page.document:save() end },
			ui.button{ key = "revert", label = "Revert", icon = "undo-2", style = "ghost", disabled = not page.document:dirty(), on_click = function() page.document:revert() end },
		},
		overview(state),
		ui.divider(),
		ui.columns{ key = "board", gap = 12, children = columns },
		ui.divider(),
		add_column_form(page, state),
	}
end)
