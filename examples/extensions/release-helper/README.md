# Release Helper

Gets a project ready to release: bumps its version everywhere at once, runs its checks, and tells what changed since the last tag.

## Using it

Open **Release** from the view rail. It lists the files that carry a version, the commits since the latest tag, and the files git says changed, and the explorer marks those files with the letter git would show (`M`, `A`, `U`, `D`, `R`) in the color of the change.

- **Prepare … release…** asks for patch, minor or major, shows every line the bump changes in every file, and applies the edit when you confirm. It then runs the **Run checks** task in the terminal panel with a progress notice in the status bar, and offers the release notes when the checks pass.
- **Release Helper: Bump Version…** is the first half alone. The files change in their editors, as one undo step each, and stay unsaved until you save them.
- **Release Helper: Copy Release Notes** puts the commits since the last tag on the clipboard as a Markdown list.
- The status bar item says how many commits there are since the tag; clicking it prepares a release.

The files that carry a version, and the prefix of tags, are in the settings under *Extensions*. A file's version is the first `version = "x.y.z"` line of a TOML file or `"version": "x.y.z"` line of a JSON file. Files that disagree are all brought to the new version of the first.

**Run checks** is a `[[tasks]]` entry in `extension.toml` and runs `cargo test --workspace`; change its command to what your project runs before a release. It appears in *Tasks: Run Task…* too, with its problems read from the output as for any task.

## What it shows of the API

- `vireo.workspace.apply_edit` with `preview = true`: one edit across several files, confirmed line by line.
- `[[tasks]]` and `vireo.tasks.run`, whose callback hears how the task ended.
- `vireo.window.progress` with `cancellable`, and `vireo.window.show_message` with an action.
- `vireo.git.tags`, `vireo.git.log` with `since`, and `vireo.git.status`, all read-only and off the extension's thread.
- `vireo.explorer.decorate`: badges and tones on files, set again whenever the working tree changes.
- `vireo.workspace.watch` and `vireo.set_timeout`: the view is read again a second after the files stop changing, so a build costs one look.
- `vireo.views.register`, a view with sections, lists and an empty state; settings; a status bar item.

It starts the first time the view is shown or a command runs, so it costs nothing until the project is about to be released. Add `activation = ["onStartup"]` to `extension.toml` to have the marks in the explorer from the start.
