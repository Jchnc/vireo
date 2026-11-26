//! The menu of a chip, whichever surface draws it: a todo, the field a todo or a drawing's text
//! is typed in, the text on a canvas, a note or an idea. Every surface lists the same things
//! and answers them in its own way, so the list is made here and each one says what its items
//! do.

use std::ops::Range;
use std::rc::Rc;

use vireo_scratchpad::FileRef;
use vireo_ui::gpui::assets::IconName;
use vireo_ui::gpui::{App, Window};
use vireo_ui::menu::{Menu, MenuItem};

use super::tracker::State;

/// What the menu of a chip offers to do with its reference.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ChipAction {
    /// Open the file at the line.
    Open,
    /// Open it in the group beside the one in front.
    OpenSide,
    /// Show the file in the file manager of the system.
    Reveal,
    /// Copy the whole path of the file.
    CopyPath,
    /// Copy the path inside its folder, with the line.
    CopyRelative,
    /// Change where the reference points, by writing it out again for the menu of `@` to
    /// complete.
    Edit,
    /// Take the reference away.
    Remove,
}

impl ChipAction {
    /// What a click opens: the file, or the file beside the others when `beside`, as the
    /// control key asks.
    pub(crate) fn opening(beside: bool) -> Self {
        if beside { Self::OpenSide } else { Self::Open }
    }
}

/// What a chosen item is told to the surface as.
pub(crate) type OnAction = Rc<dyn Fn(ChipAction, &mut Window, &mut App)>;

/// What the file a reference leads to allows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Allowed {
    /// Showing it in the file manager: the file has to be there.
    pub reveal: bool,
    /// Copying its whole path: it has to be known, which is where it was when it is gone, and
    /// is not when its folder is not open.
    pub path: bool,
}

impl Allowed {
    /// What a file in `state` allows.
    pub(crate) fn of(state: &State) -> Self {
        Self {
            reveal: matches!(state, State::Fine | State::Renamed(_)),
            path: !matches!(state, State::Closed),
        }
    }
}

/// What the item that shows a file in the file manager says, which each system calls its own
/// way.
pub(crate) fn reveal_label() -> &'static str {
    crate::project_panel::reveal_label()
}

/// The path of the file inside its folder with the line after it, as it is copied:
/// `src/main.rs:12`, or `src/main.rs:12-20` for several lines.
pub(crate) fn relative_with_line(reference: &FileRef) -> String {
    match (reference.line, reference.end_line) {
        (Some(line), Some(end)) => format!("{}:{line}-{end}", reference.path),
        (Some(line), None) => format!("{}:{line}", reference.path),
        _ => reference.path.clone(),
    }
}

/// What taking the link at `link` out of `text` cuts: the link and one space beside it, so that
/// the words around it do not end up with two; none when it is not inside the text.
pub(crate) fn removal(text: &str, link: Range<usize>) -> Option<Range<usize>> {
    text.get(link.clone())?;
    if text[link.end..].starts_with(' ') {
        Some(link.start..link.end + 1)
    } else if text[..link.start].ends_with(' ') {
        Some(link.start - 1..link.end)
    } else {
        Some(link)
    }
}

/// The menu of a chip whose file is in `state`. `on` is told what is chosen.
pub(crate) fn menu(state: &State, on: &OnAction) -> Menu {
    let allowed = Allowed::of(state);
    let item = |label: &'static str, icon: IconName, action: ChipAction| {
        let on = Rc::clone(on);
        MenuItem::new(label)
            .icon(icon)
            .on_click(move |window, cx| on(action, window, cx))
    };
    Menu::new()
        .item(item("Open", IconName::ExternalLink, ChipAction::Open))
        .item(
            item(
                "Open to the Side",
                IconName::PanelRight,
                ChipAction::OpenSide,
            )
            .keys("Ctrl+Click"),
        )
        .item(
            item(reveal_label(), IconName::FolderOpen, ChipAction::Reveal)
                .disabled(!allowed.reveal),
        )
        .separator()
        .item(item("Copy Path", IconName::Copy, ChipAction::CopyPath).disabled(!allowed.path))
        .item(item(
            "Copy Relative Path with Line",
            IconName::ClipboardCopy,
            ChipAction::CopyRelative,
        ))
        .separator()
        .item(item(
            "Edit Reference\u{2026}",
            IconName::Pencil,
            ChipAction::Edit,
        ))
        .item(item("Remove Chip", IconName::Trash, ChipAction::Remove).danger())
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;

    #[test]
    fn the_path_is_copied_with_the_lines() {
        let at = |line, end| FileRef::new(None, "src/main.rs", line, "").through(end);
        assert_eq!(relative_with_line(&at(None, None)), "src/main.rs");
        assert_eq!(relative_with_line(&at(Some(12), None)), "src/main.rs:12");
        assert_eq!(
            relative_with_line(&at(Some(12), Some(20))),
            "src/main.rs:12-20"
        );
    }

    #[test]
    fn a_file_that_is_gone_or_far_away_allows_less() {
        let fine = Allowed::of(&State::Fine);
        assert!(fine.reveal && fine.path);
        let renamed = Allowed::of(&State::Renamed(Arc::from("new.rs")));
        assert!(renamed.reveal && renamed.path);
        let missing = Allowed::of(&State::Missing);
        assert!(!missing.reveal && missing.path);
        let closed = Allowed::of(&State::Closed);
        assert!(!closed.reveal && !closed.path);
    }

    #[test]
    fn the_control_key_opens_a_file_beside_the_others() {
        assert_eq!(ChipAction::opening(false), ChipAction::Open);
        assert_eq!(ChipAction::opening(true), ChipAction::OpenSide);
    }

    #[test]
    fn a_link_leaves_with_one_space_so_that_words_stay_one_space_apart() {
        let cut = |text: &str, link: Range<usize>| {
            let mut text = text.to_owned();
            text.replace_range(removal(&text, link)?, "");
            Some(text)
        };
        assert_eq!(cut("fix [a] now", 4..7).as_deref(), Some("fix now"));
        assert_eq!(cut("see [a]", 4..7).as_deref(), Some("see"));
        assert_eq!(cut("[a] now", 0..3).as_deref(), Some("now"));
        assert_eq!(cut("[a]", 0..3).as_deref(), Some(""));
        assert_eq!(cut("fix [a]. now", 4..7).as_deref(), Some("fix. now"));
        assert_eq!(cut("fix", 2..9), None);
    }
}
