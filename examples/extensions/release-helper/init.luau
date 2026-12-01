-- Prepares a release: bumps the version in every file that has one, with a preview of each
-- changed line; runs the project's checks as a task; lists the commits since the last tag; and
-- marks the files git says changed in the explorer. A tour of the workspace half of the API:
-- `apply_edit`, `tasks.run`, `git`, `explorer.decorate`, `workspace.watch`, `window.progress`
-- and timers.

local ui = vireo.ui

type Version = { file: string, line: number, col: number, text: string }

local versions: { Version } = {}
local last_tag: string? = nil
local commits: { any } = {}
local changes: { any } = {}
local problem: string? = nil
local loaded = false
local loading = false
local view: any = nil

-- What the explorer shows for each way a file can have changed.
local BADGES = {
	modified = { "M", "warning" },
	added = { "A", "success" },
	untracked = { "U", "success" },
	deleted = { "D", "error" },
	renamed = { "R", "info" },
	conflicted = { "!", "error" },
	typechange = { "T", "warning" },
}

-- The shapes of a version line in TOML and in JSON; `head` is what comes before the number.
local PATTERNS = {
	'^(%s*version%s*=%s*")(%d+%.%d+%.%d+[%w%.%-]*)"',
	'^(%s*"version"%s*:%s*")(%d+%.%d+%.%d+[%w%.%-]*)"',
}

local function names_in(text: string): { string }
	local names = {}
	for name in string.gmatch(text, "[^,]+") do
		local trimmed = string.match(name, "^%s*(.-)%s*$")
		if trimmed ~= "" then
			table.insert(names, trimmed)
		end
	end
	return names
end

-- Where a file sets its version: the first line that does, counted from 1 as edits are.
local function find_version(file: string, text: string): Version?
	local number = 0
	for line in string.gmatch(text, "([^\n]*)\n?") do
		number += 1
		for _, pattern in PATTERNS do
			local head, version = string.match(line, pattern)
			if head then
				return { file = file, line = number, col = #head + 1, text = version }
			end
		end
	end
	return nil
end

local function bumped(version: string, kind: string): string
	local major, minor, patch = string.match(version, "^(%d+)%.(%d+)%.(%d+)")
	local parts = { tonumber(major) or 0, tonumber(minor) or 0, tonumber(patch) or 0 }
	if kind == "major" then
		return `{parts[1] + 1}.0.0`
	elseif kind == "minor" then
		return `{parts[1]}.{parts[2] + 1}.0`
	end
	return `{parts[1]}.{parts[2]}.{parts[3] + 1}`
end

local function read_versions(): { Version }
	local found = {}
	for _, file in names_in(vireo.settings.get("version_files")) do
		local text = vireo.await(vireo.workspace.read_file, file)
		local version = text and find_version(file, text)
		if version then
			table.insert(found, version)
		end
	end
	return found
end

local function decorate()
	local marks = {}
	for _, change in changes do
		local badge = BADGES[change.kind] or { "?", "muted" }
		local staged = if change.staged then ", staged" else ""
		table.insert(marks, {
			path = change.path,
			badge = badge[1],
			tone = badge[2],
			tooltip = `{change.kind}{staged}`,
		})
	end
	vireo.explorer.decorate(marks)
end

local function show_status()
	if problem or (#commits == 0 and not last_tag) then
		vireo.window.set_status("since", nil)
		return
	end
	vireo.window.set_status("since", { text = `{#commits} since {last_tag or "the start"}` })
end

-- Reads everything the view shows. Runs inside `vireo.async`, because it waits for the disk
-- and for git.
local function load()
	if loading then
		return
	end
	loading = true
	local ok, err = pcall(function()
		versions = read_versions()
		last_tag = nil
		local prefix = vireo.settings.get("tag_prefix")
		for _, tag in vireo.await(vireo.git.tags) or {} do
			if string.sub(tag, 1, #prefix) == prefix then
				last_tag = tag
				break
			end
		end
		local log, why = vireo.await(vireo.git.log, { limit = 100, since = last_tag })
		problem = if log then nil else why
		commits = log or {}
		local status = vireo.await(vireo.git.status)
		changes = if status then status.changes else {}
	end)
	loading = false
	loaded = true
	if not ok then
		problem = tostring(err)
	end
	decorate()
	show_status()
	if view then
		view:refresh()
	end
end

local function refresh()
	vireo.async(load)
end

-- Draws the view again a moment after the files stop changing, so a build costs one look.
local pending = false
local function refresh_soon()
	if pending then
		return
	end
	pending = true
	vireo.set_timeout(1000, function()
		pending = false
		refresh()
	end)
end

local function notes(): string
	local lines = { `## {if last_tag then "Since " .. last_tag else "Changes"}`, "" }
	for _, commit in commits do
		table.insert(lines, `- {commit.subject} ({commit.short_id})`)
	end
	return table.concat(lines, "\n")
end

-- Asks how to bump, shows every changed line for the person to confirm, and returns the new
-- version, or nil when there was nothing to do or they declined. Inside `vireo.async`.
local function bump(): string?
	if not loaded then
		load()
	end
	if #versions == 0 then
		vireo.window.show_message("No file of the version_files setting has a version to bump.", "warning")
		return nil
	end
	local current = versions[1].text
	local kinds = { "patch", "minor", "major" }
	local items = {}
	for _, kind in kinds do
		table.insert(items, { label = kind, detail = `{current} → {bumped(current, kind)}` })
	end
	local choice = vireo.await(vireo.window.pick, items, { placeholder = `Bump {current} to…` })
	if not choice then
		return nil
	end
	local target = bumped(current, kinds[choice])
	local files = {}
	for _, version in versions do
		table.insert(files, {
			path = version.file,
			edits = { {
				from = { line = version.line, col = version.col },
				to = { line = version.line, col = version.col + #version.text },
				text = target,
			} },
		})
	end
	local result, err = vireo.await(vireo.workspace.apply_edit, {
		title = `Bump the version to {target}`,
		preview = true,
		files = files,
	})
	if not result then
		if err then
			vireo.window.show_message(err, "error")
		end
		return nil
	end
	if #result.skipped > 0 then
		local skipped = result.skipped[1]
		vireo.window.show_message(`{skipped.path} was left out: {skipped.reason}.`, "warning")
	end
	refresh()
	return target
end

local function prepare()
	local target = bump()
	if not target then
		return
	end
	local cancelled = false
	local progress
	progress = vireo.window.progress{
		title = `Releasing {target}`,
		cancellable = true,
		on_cancel = function()
			cancelled = true
			progress:done()
		end,
	}
	progress:update{ detail = "Running the checks", fraction = 0.4 }
	local result, why = vireo.await(vireo.tasks.run, "Run checks")
	if cancelled then
		return
	end
	progress:done()
	if why then
		-- The task never started, for instance on a folder of a host that only transfers files.
		vireo.window.show_message(`{target} is bumped, but the checks could not run: {why}`, "warning")
	elseif result and result.outcome == "succeeded" then
		local choice = vireo.await(
			vireo.window.show_message,
			`{target} is ready: the checks passed.`,
			{ actions = { "Copy release notes" } }
		)
		if choice == 1 then
			vireo.clipboard.write(notes())
		end
	else
		vireo.window.show_message(`The checks did not pass, so {target} is not ready.`, "warning")
	end
end

local function open_file(path: string)
	vireo.workspace.open(path)
end

local function version_rows()
	local rows = {}
	for _, version in versions do
		table.insert(rows, ui.row{
			key = version.file,
			label = version.file,
			icon = "file-text",
			badge = version.text,
			on_click = function()
				open_file(version.file)
			end,
		})
	end
	return rows
end

local function commit_rows()
	local rows = {}
	for _, commit in commits do
		table.insert(rows, ui.row{
			key = commit.id,
			label = commit.subject,
			description = `{commit.short_id} · {commit.author}`,
			icon = "git-commit-horizontal",
		})
	end
	return rows
end

local function change_rows()
	local rows = {}
	for _, change in changes do
		local badge = BADGES[change.kind] or { "?", "muted" }
		table.insert(rows, ui.row{
			key = `{change.path}:{change.staged}`,
			label = string.match(change.path, "[^/\\]+$") or change.path,
			description = change.kind,
			badge = badge[1],
			tone = badge[2],
			on_click = function()
				open_file(change.path)
			end,
		})
	end
	return rows
end

vireo.views.register("vireo.release-helper.main", function(v)
	view = v
	if not loaded then
		refresh()
		return ui.progress{ label = "Reading the repository" }
	end
	local current = if #versions > 0 then versions[1].text else nil
	local sections = {
		ui.button{
			label = if current then `Prepare {current} release…` else "Prepare release…",
			icon = "rocket",
			style = "primary",
			on_click = function()
				vireo.async(prepare)
			end,
		},
		ui.section{
			key = "versions",
			title = "Version",
			count = #versions,
			if #versions > 0 then ui.list{ rows = version_rows() } else ui.text("No file of the version_files setting has a version."),
		},
	}
	-- The versions come from files, which every folder has; the rest comes from git.
	if problem then
		table.insert(sections, ui.empty{ icon = "git-branch", title = "No history to show", hint = problem })
		return sections
	end
	table.insert(sections, ui.section{
		key = "commits",
		title = if last_tag then `Since {last_tag}` else "Commits",
		count = #commits,
		if #commits > 0 then ui.list{ rows = commit_rows() } else ui.text("Nothing new since the last tag."),
	})
	table.insert(sections, ui.section{
		key = "changes",
		title = "Changed files",
		count = #changes,
		if #changes > 0 then ui.list{ rows = change_rows() } else ui.text("The working tree is clean."),
	})
	return sections
end)

vireo.commands.register("vireo.release-helper.prepare", function()
	vireo.async(prepare)
end)

vireo.commands.register("vireo.release-helper.bump", function()
	vireo.async(bump)
end)

vireo.commands.register("vireo.release-helper.notes", function()
	vireo.async(function()
		if not loaded then
			load()
		end
		vireo.clipboard.write(notes())
		vireo.window.show_message("Release notes copied.")
	end)
end)

vireo.commands.register("vireo.release-helper.refresh", refresh)

-- Anything that changes the tree, or a save, changes what the view shows.
vireo.workspace.watch("**/*", refresh_soon)
vireo.on("save", refresh_soon)
-- The view can be drawn before a folder is open, and has to be again when one is.
vireo.on("folders", refresh)
