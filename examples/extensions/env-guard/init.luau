-- Env Guard: a language tool for .env files, written as providers.
--
-- Every provider is asked by Vireo when a document needs the answer and gets the document as it
-- was at that moment, so nothing here runs while you type. The diagnostics are the exception
-- that proves the rule: they are worked out when a file opens, is saved or its text settles
-- (Vireo reports a change 300 ms after typing pauses), and only for the active file.

local format = require("format")
local known = require("known")
local lint = require("lint")
local parse = require("parse")

local DOTENV = { languages = { "Dotenv" }, patterns = { ".env*", "*.env" } }

-- The file of the document a provider is asked about.
local function read(doc)
	return parse.read(doc.line_count(), doc.line)
end

-- A value as it is shown to people: secrets are hidden and long values cut.
local function shown(entry: parse.Entry): string
	if parse.is_secret(entry.key) then
		return "••••••"
	end
	local value = entry.value
	return if #value > 28 then string.sub(value, 1, 27) .. "…" else value
end

-- What the cursor is on: a key, a `${REF}`, or nothing.
local function target(file: parse.File, ctx)
	local text = file.lines[ctx.position.line]
	if not text then
		return nil
	end
	local at = parse.byte(text, ctx.position.col)
	local entry = file.by_line[ctx.position.line]
	if entry then
		for _, reference in parse.references(text) do
			if at >= reference.from and at < reference.to then
				return { kind = "reference", name = reference.name }
			end
		end
		if at >= entry.key_from and at <= entry.key_to then
			return { kind = "key", name = entry.key }
		end
	end
	return nil
end

-- ---- diagnostics ----

local problems = vireo.diagnostics.create("env-guard")

local function check()
	local path = vireo.editor.path()
	if not path or vireo.editor.language() ~= "Dotenv" then
		return
	end
	local file = parse.read(vireo.editor.line_count(), vireo.editor.line)
	problems.set(path, lint.check(file))
end

vireo.on("open", check)
vireo.on("active_editor", check)
vireo.on("change", check)
vireo.on("save", check)

-- ---- completion ----

vireo.languages.register_completion(DOTENV, function(ctx)
	local text = ctx.doc.line(ctx.position.line)
	local before = string.sub(text, 1, parse.byte(text, ctx.position.col) - 1)
	local file = read(ctx.doc)
	local items = {}
	if string.match(before, "%${[%w_]*$") then
		for _, entry in file.entries do
			table.insert(items, { label = entry.key, kind = "variable", detail = shown(entry), insert = entry.key .. "}" })
		end
	elseif string.match(before, "^%s*[%w_]*$") then
		for key, info in known do
			if not parse.lookup(file, key) then
				table.insert(items, {
					label = key,
					kind = "property",
					detail = info.default,
					docs = info.about,
					insert = key .. "=${1:" .. info.default .. "}$0",
					snippet = true,
					sort = key,
				})
			end
		end
	end
	return items
end, { triggers = { "{" } })

-- ---- hover, definition, references ----

vireo.languages.register_hover(DOTENV, function(ctx)
	local file = read(ctx.doc)
	local found = target(file, ctx)
	if not found then
		return nil
	end
	if found.kind == "reference" then
		local entry = parse.lookup(file, found.name)
		if not entry then
			return "**" .. found.name .. "** is not set in this file."
		end
		return "**" .. found.name .. "** is set on line " .. entry.line .. " to `" .. shown(entry) .. "`."
	end
	local uses = #parse.uses(file, found.name)
	local info = known[found.name]
	local lines = {}
	if info then
		table.insert(lines, info.about)
	end
	if uses == 0 then
		table.insert(lines, "Not used by another value in this file.")
	else
		table.insert(lines, `Used by {uses} value{if uses == 1 then "" else "s"} in this file.`)
	end
	return table.concat(lines, "\n\n")
end)

vireo.languages.register_definition(DOTENV, function(ctx)
	local file = read(ctx.doc)
	local found = target(file, ctx)
	local entry = found and found.kind == "reference" and parse.lookup(file, found.name)
	if entry then
		return { { from = { line = entry.line, col = parse.col(file.lines[entry.line], entry.key_from) } } }
	end
	return nil
end)

vireo.languages.register_references(DOTENV, function(ctx)
	local file = read(ctx.doc)
	local found = target(file, ctx)
	if not found then
		return nil
	end
	local places = {}
	local entry = parse.lookup(file, found.name)
	if entry then
		table.insert(places, { from = { line = entry.line, col = parse.col(file.lines[entry.line], entry.key_from) } })
	end
	for _, use in parse.uses(file, found.name) do
		local range = lint.span(file, use.line, use.from, use.to)
		table.insert(places, { from = range.from, to = range.to })
	end
	return places
end)

-- ---- outline and folding ----

local function key_symbol(file: parse.File, entry: parse.Entry)
	local text = file.lines[entry.line]
	return {
		name = entry.key,
		kind = "key",
		from = { line = entry.line, col = 1 },
		to = { line = entry.line, col = parse.col(text, #text + 1) },
		name_range = lint.span(file, entry.line, entry.key_from, entry.key_to),
	}
end

-- The last line of the section that starts at `index`: just before the next heading, without
-- the blank lines that end it.
local function section_end(file: parse.File, index: number): number
	local stop = if file.sections[index + 1] then file.sections[index + 1].line - 1 else #file.lines
	while stop > file.sections[index].line and string.match(file.lines[stop], "^%s*$") do
		stop -= 1
	end
	return stop
end

vireo.languages.register_symbols(DOTENV, function(ctx)
	local file = read(ctx.doc)
	local symbols = {}
	local current = nil
	local stops = {}
	for index, section in file.sections do
		stops[section.line] = index
	end
	for number = 1, #file.lines do
		local index = stops[number]
		if index then
			local last = section_end(file, index)
			current = {
				name = file.sections[index].title,
				kind = "namespace",
				from = { line = number, col = 1 },
				to = { line = last, col = parse.col(file.lines[last], #file.lines[last] + 1) },
				children = {},
			}
			table.insert(symbols, current)
		elseif file.by_line[number] then
			local symbol = key_symbol(file, file.by_line[number])
			table.insert(if current and number <= current.to.line then current.children else symbols, symbol)
		end
	end
	return symbols
end)

vireo.languages.register_folding(DOTENV, function(ctx)
	local file = read(ctx.doc)
	local folds = {}
	for index, section in file.sections do
		local last = section_end(file, index)
		if last > section.line then
			table.insert(folds, { from = section.line, to = last })
		end
	end
	return folds
end)

-- ---- code actions ----

vireo.languages.register_code_actions(DOTENV, function(ctx)
	local file = read(ctx.doc)
	local line = ctx.range.from.line
	local entry = file.by_line[line]
	local actions = {}
	if entry and entry.value ~= "" then
		local whole = lint.span(file, line, entry.value_from, entry.value_to)
		if not entry.quote then
			table.insert(actions, {
				title = "Wrap the value in quotes",
				kind = "refactor.rewrite",
				edits = { { from = whole.from, to = whole.to, text = `"{entry.value}"` } },
			})
		elseif not string.find(entry.value, "%s") then
			table.insert(actions, {
				title = "Remove the quotes",
				kind = "refactor.rewrite",
				edits = { { from = whole.from, to = whole.to, text = entry.value } },
			})
		end
	end
	if file.lines[line] and not string.match(file.lines[line], "^%s*#") then
		table.insert(actions, {
			title = "Comment out this line",
			kind = "refactor",
			edits = { { from = { line = line, col = 1 }, text = "# " } },
		})
	end
	return actions
end)

-- ---- formatting ----

vireo.languages.register_formatter(DOTENV, function(ctx)
	return format.format(read(ctx.doc))
end)

-- ---- inlay hints and code lenses ----

vireo.languages.register_inlay_hints(DOTENV, function(ctx)
	local file = read(ctx.doc)
	local hints = {}
	for _, entry in file.entries do
		if entry.line >= ctx.range.from.line and entry.line <= ctx.range.to.line then
			for _, reference in parse.references(file.lines[entry.line]) do
				local target = parse.lookup(file, reference.name)
				if target then
					local range = lint.span(file, entry.line, reference.to, reference.to)
					table.insert(hints, { at = range.from, label = `→ {shown(target)}`, kind = "other", pad_left = true })
				end
			end
		end
	end
	return hints
end)

vireo.languages.register_code_lens(DOTENV, function(ctx)
	local file = read(ctx.doc)
	local lenses = {}
	for _, entry in file.entries do
		local uses = #parse.uses(file, entry.key)
		if uses > 0 then
			table.insert(lenses, {
				line = entry.line,
				title = `{uses} use{if uses == 1 then "" else "s"}`,
				command = "vireo.env-guard.show-uses",
				args = { key = entry.key },
			})
		end
	end
	return lenses
end)

vireo.commands.register("vireo.env-guard.show-uses", function(ctx)
	local file = parse.read(vireo.editor.line_count(), vireo.editor.line)
	local uses = parse.uses(file, ctx.args.key)
	local labels = {}
	for _, use in uses do
		table.insert(labels, { label = `Line {use.line}`, detail = file.lines[use.line] })
	end
	vireo.window.pick(labels, { placeholder = `Uses of {ctx.args.key}` }, function(choice)
		if choice then
			local range = lint.span(file, uses[choice].line, uses[choice].from, uses[choice].to)
			vireo.editor.select(range)
		end
	end)
end)

-- ---- inline suggestion ----

vireo.languages.register_inline_completion(DOTENV, function(ctx)
	local text = ctx.doc.line(ctx.position.line)
	local before = string.sub(text, 1, parse.byte(text, ctx.position.col) - 1)
	local key = string.match(before, "^%s*([%w_]+)=$")
	local info = key and known[key]
	if info and info.default ~= "" and parse.byte(text, ctx.position.col) > #text then
		return info.default
	end
	return nil
end, { delay_ms = 200 })
