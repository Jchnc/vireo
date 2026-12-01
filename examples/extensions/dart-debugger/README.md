# Dart Debugger

Debugs Dart programs with `dart debug_adapter`, the debug adapter that comes with the Dart SDK. Vireo has no Dart debugger of its own; this extension adds one with a manifest and about a hundred lines of Luau, and from then on a Dart session is like any other: breakpoints in the gutter, stepping, variables, the call stack, watches and the debug console.

You need the [Dart SDK](https://dart.dev/get-dart) with `dart` on the `PATH`.

## Try it

1. Open a Dart project, such as one made by `dart create`.
2. Run → *Add Launch Configuration…* and pick **Dart: launch a program**. It lands in `.vireo/launch.json`; type `"adapter": "dart"` and the keys that follow are completed with what each one does.
3. Put a breakpoint in the program and press F5.

Without any launch file, open a `.dart` file and run **Dart Debugger: Debug This File** from the command palette. **Dart Debugger: Show VM Info** asks the running program's VM for its name, system and isolates.

To attach, start the program with `dart run --enable-vm-service bin/main.dart`, pick **Dart: attach to a program** and put the address it prints into `vmServiceUri`.

## What each part does

| In | What it gives |
| --- | --- |
| `[[debuggers]]` | The adapter: `program = "dart"` with `args = ["debug_adapter"]`. A program needs the `process` permission, which is why the manifest asks for it. |
| `[[debuggers.attributes]]` | The keys launch.json takes for `"adapter": "dart"` with their types, defaults and descriptions: what completion offers, what hover says and what the checker reads. `vmServiceUri` is required when attaching. |
| `[[debuggers.configurations]]` | The two entries *Add Launch Configuration* lists, which launch.json also completes as snippets. |
| `vireo.debug.register_config_provider` | Runs just before a session starts. A configuration may leave out `program`: the provider takes the open file, or asks which program of `bin/` to run, and runs it in the package it belongs to (the folder above it with a `pubspec.yaml`, found by reading up the tree). It gives the session up when there is nothing to run. |
| `vireo.debug.on` | The status bar says *Dart: paused (breakpoint)* while the program is stopped and nothing once the session ends. |
| `vireo.debug.custom_request` | `callService` is a request the Dart adapter has and the protocol has not, so Vireo's debug view never sends it; the *Show VM Info* command does. |
| `vireo.debug.start` | *Debug This File* starts a session without a configuration. |

## What it costs

The extension starts when a Dart session begins (`onDebug:dart`, the default for a debugger) or a command runs, so nothing of it runs while you do something else. It holds no timers and watches no files.
