//! The tips the welcome page rotates through: a sentence around the keys of
//! a command, which are looked up when the tip is drawn so a rebound key is
//! the one the tip names.

use vireo_ui::gpui::{Action, App};

use crate::actions::{
    CommandPalette, GoToFile, GoToLine, GoToSymbolInFile, GoToSymbolInWorkspace, NavigateBack,
    OpenSettings, ShowSearch, ShowSourceControl, TogglePreview, ToggleSidebar, ToggleTerminal,
};
use crate::keybindings::shortcut;

/// How long a tip stays before the next one.
pub(super) const ROTATE_EVERY: std::time::Duration = std::time::Duration::from_secs(12);

/// A command to point at and the words around its keys.
struct Entry {
    before: &'static str,
    command: fn() -> Box<dyn Action>,
    after: &'static str,
}

const fn entry(
    before: &'static str,
    command: fn() -> Box<dyn Action>,
    after: &'static str,
) -> Entry {
    Entry {
        before,
        command,
        after,
    }
}

/// Every tip, in the order they come round.
const ENTRIES: &[Entry] = &[
    entry(
        "Press",
        || Box::new(GoToFile),
        "to open any file by its name.",
    ),
    entry(
        "Press",
        || Box::new(CommandPalette),
        "to find and run any command.",
    ),
    entry(
        "Press",
        || Box::new(ShowSearch),
        "to search the text of the whole folder.",
    ),
    entry(
        "Press",
        || Box::new(GoToSymbolInFile),
        "to jump to a function or type in the file.",
    ),
    entry(
        "Press",
        || Box::new(GoToSymbolInWorkspace),
        "to find a symbol anywhere in the folder.",
    ),
    entry(
        "Press",
        || Box::new(ToggleTerminal),
        "to open the terminal at the bottom of the window.",
    ),
    entry(
        "Press",
        || Box::new(ToggleSidebar),
        "to give the editor the whole width.",
    ),
    entry(
        "Press",
        || Box::new(ShowSourceControl),
        "to review and commit your changes.",
    ),
    entry(
        "Press",
        || Box::new(GoToLine),
        "to go to a line by its number.",
    ),
    entry(
        "Press",
        || Box::new(NavigateBack),
        "to return to where you were.",
    ),
    entry(
        "Press",
        || Box::new(TogglePreview),
        "to preview a Markdown file as you write it.",
    ),
    entry(
        "Press",
        || Box::new(OpenSettings),
        "to change how Vireo looks and behaves.",
    ),
];

/// A tip ready to draw.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Tip {
    pub before: &'static str,
    /// The keys, such as `Ctrl+P`.
    pub keys: String,
    pub after: &'static str,
}

/// The tips whose command has a key, so none points at a shortcut that does
/// not exist.
pub(super) fn all(cx: &App) -> Vec<Tip> {
    ENTRIES
        .iter()
        .filter_map(|entry| {
            let keys = shortcut(&*(entry.command)(), cx)?;
            Some(Tip {
                before: entry.before,
                keys,
                after: entry.after,
            })
        })
        .collect()
}

/// The tip after `current` out of `count`, wrapping round; `forward` false goes back.
pub(super) fn step(current: usize, count: usize, forward: bool) -> usize {
    if count == 0 {
        return 0;
    }
    if forward {
        (current + 1) % count
    } else {
        (current + count - 1) % count
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tips_come_round_in_both_directions() {
        assert_eq!(step(0, 3, true), 1);
        assert_eq!(step(2, 3, true), 0);
        assert_eq!(step(0, 3, false), 2);
        assert_eq!(step(1, 3, false), 0);
        assert_eq!(step(5, 0, true), 0);
    }

    #[test]
    fn every_tip_reads_as_a_sentence() {
        for entry in ENTRIES {
            assert!(entry.after.ends_with('.'), "{}", entry.after);
            assert_eq!(entry.before, "Press");
        }
    }
}
