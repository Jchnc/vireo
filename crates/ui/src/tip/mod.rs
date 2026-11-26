//! Tooltips you can point into.
//!
//! A tip opens once the pointer rests on its trigger and stays while the
//! pointer travels into it, so its text can be selected and copied. A click
//! in it pins it; Escape, a click elsewhere, typing or scrolling closes it.
//! [`attach`] gives an element its tip.

mod state;
mod view;
mod warmup;

pub(crate) use state::hide;

use std::sync::Arc;

use gpui_kit::{
    App, ElementId, InteractiveElement, IntoElement, ParentElement, RenderOnce, SharedString,
    StatefulInteractiveElement, Window,
};

use crate::keys::parse;
use state::TipState;

/// What a tooltip says: a label with the keys of the action it names, and
/// perhaps more below it.
///
/// ```ignore
/// Tip::new("Language server stopped")
///     .detail("Click to restart the language servers")
///     .copyable()
/// ```
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Tip {
    label: SharedString,
    keys: Option<SharedString>,
    detail: Option<SharedString>,
    copyable: bool,
    /// Whether the label is drawn in the code font.
    monospace: bool,
    /// What the copy button copies when that is not what is shown.
    copy: Option<SharedString>,
}

impl Tip {
    /// A tip saying `label`, exactly as given.
    pub fn new(label: impl Into<SharedString>) -> Self {
        Self {
            label: label.into(),
            keys: None,
            detail: None,
            copyable: false,
            monospace: false,
            copy: None,
        }
    }

    /// A tip for a button's name, as in `Match Case (Alt+C)`: a shortcut at
    /// the end in parentheses is drawn as key caps beside the label. Text that
    /// is not a name, such as a path, goes through [`new`](Self::new).
    fn named(name: SharedString) -> Self {
        match split_shortcut(&name) {
            Some((label, keys)) => Self::new(label.to_owned()).keys(keys.to_owned()),
            None => Self::new(name),
        }
    }

    /// Whether the tip says nothing that the visible text of its trigger, `visible`, does not:
    /// a button labelled "Save" needs no tip "Save", and one that carries keys, more text or a
    /// copy button still does.
    pub fn repeats(&self, visible: &str) -> bool {
        !self.is_interactive()
            && self.keys.is_none()
            && self.label.trim().eq_ignore_ascii_case(visible.trim())
    }

    /// Whether there is something in the tip to select or copy, which the pointer may go into
    /// the tip for.
    fn is_interactive(&self) -> bool {
        self.copyable || self.detail.is_some()
    }

    /// The shortcut of the action, drawn as muted text, as in `Ctrl+Shift+F`.
    #[must_use]
    pub fn keys(mut self, keys: impl Into<SharedString>) -> Self {
        self.keys = Some(keys.into());
        self
    }

    /// More, in muted text below the label; it may take several lines.
    #[must_use]
    pub fn detail(mut self, detail: impl Into<SharedString>) -> Self {
        self.detail = Some(detail.into());
        self
    }

    /// Draws the label in the code font, for a signature or a name from the
    /// code, which wraps at its spaces and punctuation.
    #[must_use]
    pub fn monospace(mut self) -> Self {
        self.monospace = true;
        self
    }

    /// Adds a button that copies all of the text, for content that is worth
    /// keeping: paths, names, messages.
    #[must_use]
    pub fn copyable(mut self) -> Self {
        self.copyable = true;
        self
    }

    /// Like [`copyable`](Self::copyable), for a tip whose text is not what is
    /// worth copying: a shortened name, a hint after the message.
    #[must_use]
    pub fn copyable_as(mut self, text: impl Into<SharedString>) -> Self {
        self.copyable = true;
        self.copy = Some(text.into());
        self
    }

    /// What the copy button puts on the clipboard.
    fn copy_text(&self) -> String {
        match (&self.copy, &self.detail) {
            (Some(text), _) => text.to_string(),
            (None, Some(detail)) => format!(
                "{}
{detail}",
                self.label
            ),
            (None, None) => self.label.to_string(),
        }
    }
}

/// Text becomes the tip of a name, with its shortcut split off.
impl From<&str> for Tip {
    fn from(name: &str) -> Self {
        Self::named(name.to_owned().into())
    }
}

impl From<String> for Tip {
    fn from(name: String) -> Self {
        Self::named(name.into())
    }
}

impl From<SharedString> for Tip {
    fn from(name: SharedString) -> Self {
        Self::named(name)
    }
}

/// An element with a tip, for code that builds elements without a window at
/// hand; [`attach`] does the same where there is one.
#[derive(IntoElement)]
pub struct Tipped<E>
where
    E: InteractiveElement + StatefulInteractiveElement + ParentElement + IntoElement + 'static,
{
    id: ElementId,
    tip: Tip,
    element: E,
}

impl<E> Tipped<E>
where
    E: InteractiveElement + StatefulInteractiveElement + ParentElement + IntoElement + 'static,
{
    /// `element`, which `id` names, with `tip`.
    pub fn new(id: impl Into<ElementId>, tip: impl Into<Tip>, element: E) -> Self {
        Self {
            id: id.into(),
            tip: tip.into(),
            element,
        }
    }
}

impl<E> RenderOnce for Tipped<E>
where
    E: InteractiveElement + StatefulInteractiveElement + ParentElement + IntoElement + 'static,
{
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        attach(self.element, &self.id, self.tip, window, cx)
    }
}

/// Gives `element`, which `id` names, a tip. It opens after the pointer has
/// rested on the element for a moment and closes when the pointer has left
/// both, a press on the element sends it away, and an element that moves from
/// under the pointer loses it.
pub fn attach<E>(
    element: E,
    id: &ElementId,
    tip: impl Into<Tip>,
    window: &mut Window,
    cx: &mut App,
) -> E
where
    E: InteractiveElement + StatefulInteractiveElement + ParentElement,
{
    let tip = tip.into();
    let key = ElementId::NamedChild(Arc::new(id.clone()), "tip".into());
    let state = window.use_keyed_state(key, cx, |_, _| TipState::default());
    let popup = state
        .read(cx)
        .is_open()
        .then(|| view::popup(&state, &tip, state.read(cx).trigger(), cx));
    element
        .child(state::watch(state, tip.is_interactive()))
        .children(popup)
}

/// `Label (Keys)` split in two when `Keys` reads as a shortcut.
fn split_shortcut(text: &str) -> Option<(&str, &str)> {
    let open = text.rfind(" (")?;
    let keys = text[open + 2..].strip_suffix(')')?;
    let is_key = |key: &str| {
        key.chars().count() == 1
            || (key.starts_with(['F', 'f']) && key[1..].parse::<u8>().is_ok())
            || matches!(
                key.to_ascii_lowercase().as_str(),
                "ctrl"
                    | "shift"
                    | "alt"
                    | "cmd"
                    | "escape"
                    | "esc"
                    | "enter"
                    | "tab"
                    | "space"
                    | "delete"
                    | "del"
                    | "backspace"
                    | "up"
                    | "down"
                    | "left"
                    | "right"
                    | "pageup"
                    | "pagedown"
                    | "pgup"
                    | "pgdn"
                    | "home"
                    | "end"
            )
            || key
                .chars()
                .all(|c| "\u{2318}\u{21e7}\u{2325}\u{2303}".contains(c) || c.is_alphanumeric())
                && key
                    .chars()
                    .any(|c| "\u{2318}\u{21e7}\u{2325}\u{2303}".contains(c))
    };
    let shortcut = !parse(keys).is_empty()
        && keys
            .split_whitespace()
            .flat_map(|stroke| stroke.split('+'))
            .filter(|key| !key.is_empty())
            .all(is_key);
    shortcut.then(|| (&text[..open], keys))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tips_find_their_shortcut() {
        assert_eq!(
            split_shortcut("Match Case (Alt+C)"),
            Some(("Match Case", "Alt+C"))
        );
        assert_eq!(
            split_shortcut("Open File (Escape)"),
            Some(("Open File", "Escape"))
        );
        assert_eq!(
            split_shortcut("Next Change (F7)"),
            Some(("Next Change", "F7"))
        );
        assert_eq!(
            split_shortcut("Preview (Ctrl+K V)"),
            Some(("Preview", "Ctrl+K V"))
        );
        assert_eq!(split_shortcut("Discard (all files)"), None);
        assert_eq!(split_shortcut("Close"), None);
    }

    #[test]
    fn a_trailing_shortcut_becomes_the_keys() {
        let tip = Tip::from("Match Case (Alt+C)");
        assert_eq!(tip.label, "Match Case");
        assert_eq!(tip.keys.as_deref(), Some("Alt+C"));
        let plain = Tip::from("Discard (all files)");
        assert_eq!(plain.label, "Discard (all files)");
        assert_eq!(plain.keys, None);
        // Text that is not a name is left as it is.
        let path = Tip::new("report (1)");
        assert_eq!(path.label, "report (1)");
        assert_eq!(path.keys, None);
    }

    #[test]
    fn a_tip_that_repeats_the_visible_label_is_not_needed() {
        assert!(Tip::new("New").repeats("New"));
        assert!(Tip::new("Save ").repeats("save"));
        assert!(!Tip::new("New").repeats("New File"));
        // Keys, a detail or a copy button give the tip something to say.
        assert!(!Tip::from("Save (Ctrl+S)").repeats("Save"));
        assert!(!Tip::new("Save").detail("Writes the file").repeats("Save"));
        assert!(!Tip::new("Save").copyable().repeats("Save"));
    }

    #[test]
    fn copying_takes_the_label_and_what_follows() {
        let tip = Tip::new("main").detail("origin/main, 2 ahead");
        assert_eq!(
            tip.copy_text(),
            "main
origin/main, 2 ahead"
        );
        assert_eq!(Tip::new("main").copy_text(), "main");
        let hint = Tip::new("boom")
            .detail("Click to retry")
            .copyable_as("boom");
        assert!(hint.copyable);
        assert_eq!(hint.copy_text(), "boom");
    }
}
