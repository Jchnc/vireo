-- Debugs Dart with the adapter the Dart SDK ships (`dart debug_adapter`). The manifest declares
-- the adapter and what launch.json may say about it; this script does what only a script can:
-- it fills in what a configuration leaves out, shows where the program is stopped, asks the
-- adapter for what the protocol has no request for, and starts a session from a command.
-- A tour of `vireo.debug`.

local TYPE = "dart"

-- The folder above `file` that holds a `pubspec.yaml`: the package, which `dart` resolves
-- `package:` imports from and so must run in.
local function package_root(file: string): string?
	local dir = string.match(file, "^(.*)[/\\][^/\\]+$")
	for _ = 1, 12 do
		if not dir or dir == "" then
			return nil
		end
		local text = vireo.await(vireo.workspace.read_file, dir .. "/pubspec.yaml")
		if text then
			return dir
		end
		dir = string.match(dir, "^(.*)[/\\][^/\\]+$")
	end
	return nil
end

-- The file to run when the configuration names none: the file that is open when it is a Dart
-- file, else one of the programs of the package, chosen by the person when there are several.
local function choose_program(): string?
	local open = vireo.editor.path()
	if open and string.match(open, "%.dart$") then
		return open
	end
	local programs = vireo.await(vireo.workspace.find_files, "bin/*.dart")
	if not programs or #programs == 0 then
		vireo.window.show_message("Open the Dart file to debug, or name a program in launch.json.", "warning")
		return nil
	end
	if #programs == 1 then
		return programs[1]
	end
	local items = {}
	for _, path in programs do
		table.insert(items, string.match(path, "[^/\\]+$"))
	end
	local index = vireo.await(vireo.window.pick, items, { placeholder = "Which program to debug?" })
	return if index then programs[index] else nil
end

-- Runs just before a session of the "dart" debugger starts, and may wait for answers.
vireo.debug.register_config_provider(TYPE, function(config, ctx)
	if config.request == "attach" then
		return
	end
	if not config.program then
		config.program = choose_program()
		if not config.program then
			-- Nothing to run: give the session up instead of starting one that fails.
			return false
		end
	end
	-- The package decides what `package:` imports mean, so the program runs in it.
	local root = package_root(config.program)
	if root and (not config.cwd or config.cwd == ctx.folder) then
		config.cwd = root
	end
end)

-- Where the program is stopped, in the status bar, for as long as it is.
vireo.debug.on("started", function(session)
	vireo.window.set_status("dart", { text = "Dart: " .. session.name, tooltip = "A debugging session is running" })
end)

vireo.debug.on("stopped", function(stop)
	local why = stop.description or stop.reason
	vireo.window.set_status("dart", { text = "Dart: paused (" .. why .. ")", tooltip = "The program is stopped" })
end)

vireo.debug.on("terminated", function()
	vireo.window.set_status("dart", nil)
end)

vireo.commands.register("vireo.dart-debugger.debug-file", function(ctx)
	local file = ctx.file
	if not file or not string.match(file, "%.dart$") then
		vireo.window.show_message("Open a Dart file to debug it.", "warning")
		return
	end
	vireo.debug.start({ type = TYPE, name = "Debug " .. string.match(file, "[^/\\]+$"), program = file }, function(ok, err)
		if not ok then
			vireo.window.show_message("The session did not start: " .. tostring(err), "error")
		end
	end)
end)

-- `callService` is a request of the Dart adapter that reaches the VM service of the program;
-- the protocol has no such request, so Vireo's debug view never sends it.
vireo.commands.register("vireo.dart-debugger.vm-info", function()
	vireo.debug.custom_request("callService", { method = "getVM" }, function(vm, err)
		if err then
			vireo.window.show_message("There is no Dart program to ask: " .. err, "warning")
			return
		end
		local isolates = if vm.isolates then #vm.isolates else 0
		vireo.window.show_message(
			string.format("%s on %s, with %d isolate(s), process %s.", vm.name or "Dart VM", vm.operatingSystem or "?", isolates, tostring(vm.pid))
		)
	end)
end)
