//! The pictures of the picker's rows that are not files or symbols: the
//! commands that have a meaningful one, and the tools.

use vireo_palette_tools::Glyph;
use vireo_ui::gpui::assets::IconName;

/// The icon of the command called `label`, when there is one that says what
/// it does. Most commands have none, and are drawn without.
pub(super) fn command_icon(label: &str) -> Option<IconName> {
    Some(match label {
        "File: New File" => IconName::FilePlus,
        "File: Open File…" | "File: Open Folder…" | "File: Open Folder in New Window…" => {
            IconName::FolderOpen
        }
        "File: Save" | "File: Save As…" | "File: Save All" => IconName::Save,
        "File: Show Local History" => IconName::Clock,
        "File: Compare Active File With…" | "Git: Open Changes" | "View: Source Control" => {
            IconName::GitCompare
        }
        "Window: New Window" | "Window: Switch Window…" => IconName::AppWindow,
        "Window: Close Window" | "Tabs: Close Tab" | "Tabs: Close All Tabs" => IconName::X,
        "Go Back" => IconName::ArrowLeft,
        "Go Forward" => IconName::ArrowRight,
        "Go to File…" => IconName::File,
        "Go to Line…" => IconName::CornerDownRight,
        "Go to Symbol in Editor…" => IconName::Braces,
        "Go to Symbol in Workspace…" => IconName::Boxes,
        "Rename Symbol" => IconName::Pencil,
        "Find All References" => IconName::TextSearch,
        "Format Document" => IconName::WandSparkles,
        "Find…" | "View: Search in Folder" => IconName::Search,
        "Replace…" | "Replace in Folder…" => IconName::Replace,
        "Remote: Connect…" | "Remote: Show Connections" => IconName::Server,
        "Remote: New Connection…" => IconName::Plus,
        "Remote: Open Folder on Host…" => IconName::FolderOpen,
        "Remote: Reconnect" => IconName::RotateCw,
        "Remote: Disconnect" => IconName::Unplug,
        "Git: Clone Repository…" => IconName::GitBranchPlus,
        "Git: Checkout to…" | "Git: Create Branch from Stash…" => IconName::GitBranch,
        "Git: Fetch" | "Git: Pull" => IconName::CloudDownload,
        "Git: Push" | "Git: Publish Branch" => IconName::CloudUpload,
        "Git: Show Commit Graph" => IconName::GitGraph,
        "Markdown: Toggle Preview" => IconName::Eye,
        "View: Toggle Terminal" | "View: Focus Terminal" | "Terminal: New Terminal" => {
            IconName::SquareTerminal
        }
        "View: Toggle Sidebar" | "View: Show Explorer" => IconName::PanelLeft,
        "View: Split Editor Right" => IconName::Columns2,
        "View: Split Editor Down" => IconName::Rows2,
        "Preferences: Color Theme…" => IconName::Palette,
        "Preferences: Settings" | "Preferences: Open Settings (JSON)" => IconName::Settings,
        "Preferences: Keyboard Shortcuts" => IconName::Keyboard,
        "Help: About Vireo" | "Help: Show Welcome / Onboarding" => IconName::Info,
        "Tabs: Reopen Closed Tab" => IconName::ArchiveRestore,
        "Tasks: Run Task…" | "Tasks: Run Build Task" | "Tasks: Run Test Task" => IconName::Play,
        "Testing: Show Test Explorer" | "Testing: Run All Tests" => IconName::FlaskConical,
        "Scratchpad: Show Scratchpad" | "Scratchpad: New Note" => IconName::NotebookPen,
        "Scratchpad: Capture an Idea" => IconName::Lightbulb,
        "Scratchpad: New Todo List" => IconName::ListTodo,
        "Scratchpad: New Drawing" => IconName::Shapes,
        "Snippets: Insert Snippet" => IconName::Scissors,
        "Git: Sync" | "Language Servers: Restart" | "Explorer: Refresh" => IconName::RefreshCw,
        "Editor: Undo" => IconName::Undo2,
        "Editor: Duplicate Lines" => IconName::CopyPlus,
        "Editor: Delete Lines" => IconName::Trash,
        _ => return None,
    })
}

/// The icon of a tool's answer.
pub(super) fn tool_icon(glyph: Glyph) -> IconName {
    match glyph {
        Glyph::Calculator => IconName::Calculator,
        Glyph::Ruler => IconName::Ruler,
        Glyph::Fingerprint => IconName::FingerprintPattern,
        Glyph::Key => IconName::KeyRound,
        Glyph::Dice => IconName::Dices,
        Glyph::Text => IconName::Pilcrow,
        Glyph::Palette => IconName::Palette,
        Glyph::Binary => IconName::Binary,
        Glyph::Link => IconName::Link,
        Glyph::Braces => IconName::Braces,
        Glyph::Case => IconName::CaseSensitive,
        Glyph::Hash => IconName::Hash,
        Glyph::Clock => IconName::CalendarClock,
        Glyph::Counter => IconName::Type,
        Glyph::Regex => IconName::Regex,
        Glyph::Info => IconName::Info,
        Glyph::Lock => IconName::Lock,
        Glyph::Shield => IconName::ShieldCheck,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_commands_with_icons_are_commands_that_exist() {
        // A label that is no command is a mistake in the list above.
        for label in [
            "File: Save",
            "Git: Fetch",
            "View: Toggle Terminal",
            "Preferences: Settings",
        ] {
            assert!(command_icon(label).is_some(), "{label}");
        }
        assert!(command_icon("View: Zoom In").is_none());
        assert!(command_icon("").is_none());
    }
}
