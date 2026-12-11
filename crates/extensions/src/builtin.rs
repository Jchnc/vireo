//! The commands of Vireo itself that extensions may bind keys to and run.
//!
//! Each has an id that does not change, whatever its name in the command palette becomes. An
//! extension names one wherever the manifest takes a command of its own, in a key binding, a
//! status bar item or a view tool, and runs one with `vireo.commands.run`. The list is short
//! on purpose: the commands people reach for with a key.

use crate::contributions::Permission;

/// A command of Vireo.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BuiltinCommand {
    /// The id extensions name it by: `vireo.` and the area it belongs to, a `.` and its name.
    pub id: &'static str,
    /// What it is called in the command palette.
    pub title: &'static str,
}

impl BuiltinCommand {
    /// The permission an extension needs before it may run this command, if it needs one.
    ///
    /// Commands that start programs or write files do so without asking again, so the
    /// extension that asks for them has to have declared the matching permission, just as it
    /// would for the same thing through its own API.
    pub fn permission(&self) -> Option<Permission> {
        const PROCESS: &[&str] = &[
            "vireo.tasks.",
            "vireo.testing.",
            "vireo.git.",
            "vireo.terminal.",
            "vireo.debug.start",
        ];
        const WRITE: &[&str] = &[
            "vireo.file.save",
            "vireo.file.save-as",
            "vireo.file.save-all",
            "vireo.file.toggle-auto-save",
        ];
        if PROCESS.iter().any(|prefix| self.id.starts_with(prefix)) {
            Some(Permission::Process)
        } else if WRITE.contains(&self.id) {
            Some(Permission::FilesWrite)
        } else {
            None
        }
    }
}

const fn command(id: &'static str, title: &'static str) -> BuiltinCommand {
    BuiltinCommand { id, title }
}

/// The commands of Vireo that extensions can use, grouped by area, in the order the reference
/// lists them.
pub const BUILTIN_COMMANDS: &[BuiltinCommand] = &[
    command("vireo.file.new", "File: New File"),
    command("vireo.file.open", "File: Open File…"),
    command("vireo.file.open-folder", "File: Open Folder…"),
    command("vireo.file.save", "File: Save"),
    command("vireo.file.save-as", "File: Save As…"),
    command("vireo.file.save-all", "File: Save All"),
    command("vireo.file.toggle-auto-save", "File: Toggle Auto Save"),
    command("vireo.file.close-folder", "File: Close Folder"),
    command("vireo.window.new", "Window: New Window"),
    command("vireo.window.close", "Window: Close Window"),
    command("vireo.go.back", "Go Back"),
    command("vireo.go.forward", "Go Forward"),
    command("vireo.go.to-file", "Go to File…"),
    command("vireo.go.to-line", "Go to Line…"),
    command("vireo.go.to-symbol", "Go to Symbol in Editor…"),
    command("vireo.go.to-definition", "Go to Definition"),
    command("vireo.go.next-problem", "Go to Next Problem"),
    command("vireo.go.previous-problem", "Go to Previous Problem"),
    command("vireo.go.next-change", "Go to Next Change"),
    command("vireo.go.previous-change", "Go to Previous Change"),
    command("vireo.editor.find", "Find…"),
    command("vireo.editor.replace", "Replace…"),
    command("vireo.editor.undo", "Editor: Undo"),
    command("vireo.editor.redo", "Editor: Redo"),
    command("vireo.editor.select-all", "Editor: Select All"),
    command(
        "vireo.editor.toggle-line-comment",
        "Editor: Toggle Line Comment",
    ),
    command(
        "vireo.editor.toggle-block-comment",
        "Editor: Toggle Block Comment",
    ),
    command("vireo.editor.expand-selection", "Editor: Expand Selection"),
    command("vireo.editor.shrink-selection", "Editor: Shrink Selection"),
    command("vireo.editor.join-lines", "Editor: Join Lines"),
    command(
        "vireo.editor.sort-lines-ascending",
        "Editor: Sort Lines Ascending",
    ),
    command(
        "vireo.editor.sort-lines-descending",
        "Editor: Sort Lines Descending",
    ),
    command("vireo.editor.duplicate-lines", "Editor: Duplicate Lines"),
    command("vireo.editor.delete-lines", "Editor: Delete Lines"),
    command("vireo.editor.move-lines-up", "Editor: Move Lines Up"),
    command("vireo.editor.move-lines-down", "Editor: Move Lines Down"),
    command("vireo.editor.add-cursor-above", "Editor: Add Cursor Above"),
    command("vireo.editor.add-cursor-below", "Editor: Add Cursor Below"),
    command("vireo.editor.format-document", "Format Document"),
    command("vireo.editor.format-selection", "Format Selection"),
    command("vireo.editor.rename-symbol", "Rename Symbol"),
    command("vireo.editor.find-references", "Find All References"),
    command("vireo.editor.quick-fix", "Quick Fix…"),
    command("vireo.editor.show-hover", "Editor: Show Hover"),
    command(
        "vireo.editor.trigger-suggestions",
        "Editor: Trigger Suggestions",
    ),
    command("vireo.editor.fold", "Fold"),
    command("vireo.editor.unfold", "Unfold"),
    command("vireo.editor.toggle-fold", "Toggle Fold"),
    command("vireo.editor.fold-all", "Fold All"),
    command("vireo.editor.unfold-all", "Unfold All"),
    command("vireo.tabs.close", "Tabs: Close Tab"),
    command("vireo.tabs.close-others", "Tabs: Close Other Tabs"),
    command("vireo.tabs.close-all", "Tabs: Close All Tabs"),
    command("vireo.tabs.next", "Tabs: Next Tab"),
    command("vireo.tabs.previous", "Tabs: Previous Tab"),
    command("vireo.tabs.reopen-closed", "Tabs: Reopen Closed Tab"),
    command("vireo.view.toggle-sidebar", "View: Toggle Sidebar"),
    command("vireo.view.toggle-terminal", "View: Toggle Terminal"),
    command("vireo.view.toggle-problems", "View: Toggle Problems"),
    command(
        "vireo.view.toggle-maximized-panel",
        "View: Toggle Maximized Panel",
    ),
    command("vireo.view.close-panel", "View: Close Panel"),
    command("vireo.view.show-explorer", "View: Show Explorer"),
    command("vireo.view.show-search", "View: Search in Folder"),
    command("vireo.view.show-source-control", "View: Source Control"),
    command("vireo.view.zoom-in", "View: Zoom In"),
    command("vireo.view.zoom-out", "View: Zoom Out"),
    command("vireo.view.reset-zoom", "View: Reset Zoom"),
    command("vireo.view.toggle-word-wrap", "View: Toggle Word Wrap"),
    command("vireo.view.toggle-minimap", "View: Toggle Minimap"),
    command("vireo.view.split-right", "View: Split Editor Right"),
    command("vireo.view.split-down", "View: Split Editor Down"),
    command("vireo.view.focus-editor", "View: Focus Active Editor"),
    command("vireo.view.focus-terminal", "View: Focus Terminal"),
    command("vireo.terminal.new", "Terminal: New Terminal"),
    command("vireo.git.fetch", "Git: Fetch"),
    command("vireo.git.pull", "Git: Pull"),
    command("vireo.git.push", "Git: Push"),
    command("vireo.git.sync", "Git: Sync"),
    command("vireo.git.checkout", "Git: Checkout to…"),
    command("vireo.tasks.run", "Tasks: Run Task…"),
    command("vireo.tasks.run-build", "Tasks: Run Build Task"),
    command("vireo.tasks.run-test", "Tasks: Run Test Task"),
    command("vireo.debug.start", "Debug: Start Debugging"),
    command("vireo.debug.stop", "Debug: Stop Debugging"),
    command("vireo.debug.step-over", "Debug: Step Over"),
    command("vireo.debug.step-into", "Debug: Step Into"),
    command("vireo.debug.step-out", "Debug: Step Out"),
    command("vireo.debug.toggle-breakpoint", "Debug: Toggle Breakpoint"),
    command("vireo.testing.run-all", "Testing: Run All Tests"),
    command(
        "vireo.extensions.show-running",
        "Extensions: Show Running Extensions",
    ),
    command("vireo.bookmarks.toggle", "Bookmarks: Toggle Bookmark"),
    command("vireo.bookmarks.next", "Bookmarks: Next Bookmark"),
    command("vireo.bookmarks.previous", "Bookmarks: Previous Bookmark"),
    command("vireo.preferences.settings", "Preferences: Settings"),
    command(
        "vireo.preferences.keyboard-shortcuts",
        "Preferences: Keyboard Shortcuts",
    ),
];

/// The command of Vireo with the id `id`, if there is one.
pub fn builtin_command(id: &str) -> Option<&'static BuiltinCommand> {
    BUILTIN_COMMANDS.iter().find(|command| command.id == id)
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use super::*;

    const README: &str = include_str!("../README.md");

    #[test]
    fn ids_are_unique_and_follow_one_shape() {
        let mut seen = HashSet::new();
        for command in BUILTIN_COMMANDS {
            assert!(seen.insert(command.id), "{} is listed twice", command.id);
            let parts: Vec<&str> = command.id.split('.').collect();
            assert_eq!(parts.len(), 3, "{}", command.id);
            assert_eq!(parts[0], "vireo", "{}", command.id);
            assert!(
                command
                    .id
                    .bytes()
                    .all(|byte| byte.is_ascii_lowercase() || byte == b'.' || byte == b'-'),
                "{}",
                command.id
            );
        }
    }

    #[test]
    fn commands_that_run_programs_or_write_files_need_a_permission() {
        let needs = |id: &str| builtin_command(id).and_then(BuiltinCommand::permission);
        for id in [
            "vireo.tasks.run",
            "vireo.tasks.run-build",
            "vireo.testing.run-all",
            "vireo.git.push",
            "vireo.git.checkout",
            "vireo.terminal.new",
            "vireo.debug.start",
        ] {
            assert_eq!(needs(id), Some(Permission::Process), "{id}");
        }
        for id in [
            "vireo.file.save",
            "vireo.file.save-as",
            "vireo.file.save-all",
            "vireo.file.toggle-auto-save",
        ] {
            assert_eq!(needs(id), Some(Permission::FilesWrite), "{id}");
        }
        for id in [
            "vireo.file.open",
            "vireo.debug.stop",
            "vireo.editor.format-document",
            "vireo.view.toggle-terminal",
        ] {
            assert_eq!(needs(id), None, "{id}");
        }
    }

    #[test]
    fn the_reference_lists_exactly_these_commands() {
        let listed: HashSet<&str> = README
            .lines()
            .filter_map(|line| line.strip_prefix("| `vireo."))
            .filter_map(|rest| rest.split_once('`').map(|(id, _)| id))
            // Other tables name things such as `vireo.storage`.
            .filter(|id| id.contains('.'))
            .collect();
        let ids: HashSet<&str> = BUILTIN_COMMANDS
            .iter()
            .map(|command| command.id.strip_prefix("vireo.").unwrap_or(command.id))
            .collect();
        let missing: Vec<_> = ids.difference(&listed).collect();
        let extra: Vec<_> = listed.difference(&ids).collect();
        assert!(
            missing.is_empty() && extra.is_empty(),
            "README.md lacks {missing:?} and lists {extra:?}"
        );
    }
}
