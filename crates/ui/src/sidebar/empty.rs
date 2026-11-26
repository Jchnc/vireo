//! What a view or a section says when it has nothing to list.

use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, FontWeight, IntoElement, ParentElement as _, RenderOnce, SharedString, Styled,
    Window, div,
};

use crate::keys::Shortcut;
use crate::zoom::zoomed;

/// Size of the icon of a state, and the space between it and the words.
const ICON: f32 = 15.0;
const ICON_GAP: f32 = 8.0;

/// Space around a state, left and right and above and below. Its icon is level with the icons
/// of the rows of the lists it stands in for.
const INSET_X: f32 = super::toolbar::ROW_INSET;
const INSET_Y: f32 = 12.0;

/// How far the words of a note are set in: under the title of a section header, which sits
/// past the row's inset, its chevron and the gap after it.
const NOTE_INDENT: f32 = 27.0;

/// A quiet state for a whole view, or the body of one: a small icon and a short line, then if
/// need be a hint in muted text and the one or two things to do about it as
/// [`LinkButton`](super::LinkButton)s.
///
/// ```ignore
/// EmptyState::new(IconName::BookMarked, "No saved requests yet")
///     .hint("Save one with Ctrl+S to keep it here.")
///     .action(LinkButton::new("new", "New request").icon(IconName::Plus))
/// ```
///
/// It is set to the left, level with the rows of the lists it stands in for, and it never
/// overflows: the words wrap, and the actions wrap onto a second line when the view is too
/// narrow for them side by side.
#[derive(IntoElement)]
pub struct EmptyState {
    icon: Icon,
    title: SharedString,
    hint: Option<SharedString>,
    actions: Vec<AnyElement>,
}

impl EmptyState {
    /// A state called `title`, marked with `icon`.
    pub fn new(icon: impl Into<Icon>, title: impl Into<SharedString>) -> Self {
        Self {
            icon: icon.into(),
            title: title.into(),
            hint: None,
            actions: Vec::new(),
        }
    }

    /// A line in muted text under the title that says why, or what to do.
    #[must_use]
    pub fn hint(mut self, hint: impl Into<SharedString>) -> Self {
        self.hint = Some(hint.into());
        self
    }

    /// Something to do about it: a [`LinkButton`](super::LinkButton), alone or in a wrapper
    /// that gives it a menu.
    #[must_use]
    pub fn action(mut self, action: impl IntoElement) -> Self {
        self.actions.push(action.into_any_element());
        self
    }
}

impl RenderOnce for EmptyState {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme();
        // The hint and the actions line up with the title, not with the icon.
        let lead = ICON + ICON_GAP;
        div()
            .flex()
            .flex_col()
            .flex_none()
            .w_full()
            .min_w_0()
            .px(zoomed(INSET_X))
            .py(zoomed(INSET_Y))
            .gap(zoomed(4.0))
            .child(
                div()
                    .flex()
                    .items_start()
                    .gap(zoomed(ICON_GAP))
                    .child(
                        div()
                            .flex_none()
                            // The line of the title is a little taller than the icon.
                            .mt(zoomed(1.0))
                            .text_color(theme.muted_foreground)
                            .child(self.icon.with_size(zoomed(ICON))),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_size(zoomed(12.5))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(theme.foreground)
                            .child(self.title),
                    ),
            )
            .when_some(self.hint, |el, hint| {
                el.child(
                    div()
                        .pl(zoomed(lead))
                        .min_w_0()
                        .text_size(zoomed(12.0))
                        .text_color(theme.muted_foreground)
                        .child(hint),
                )
            })
            .when(!self.actions.is_empty(), |el| {
                el.child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap_x(zoomed(2.0))
                        .gap_y(zoomed(2.0))
                        .mt(zoomed(4.0))
                        // The text of an action starts a little in from its tint.
                        .ml(zoomed(lead - 6.0))
                        .children(self.actions),
                )
            })
    }
}

/// The line that stands where a section of a list has no rows: muted text, level with the
/// titles of the section, with an icon before it or the keys of what fills the section in
/// after it.
///
/// ```ignore
/// EmptyNote::new("Mark a line with").keys("Ctrl+Alt+K")
/// ```
#[derive(IntoElement)]
pub struct EmptyNote {
    text: SharedString,
    icon: Option<Icon>,
    keys: Option<SharedString>,
    indent: f32,
    single_line: bool,
}

impl EmptyNote {
    /// A note saying `text`.
    pub fn new(text: impl Into<SharedString>) -> Self {
        Self {
            text: text.into(),
            icon: None,
            keys: None,
            indent: NOTE_INDENT,
            single_line: false,
        }
    }

    /// A small icon before the text, such as a check for what is done.
    #[must_use]
    pub fn icon(mut self, icon: impl Into<Icon>) -> Self {
        self.icon = Some(icon.into());
        self
    }

    /// A shortcut after the text, drawn as key caps.
    #[must_use]
    pub fn keys(mut self, keys: impl Into<SharedString>) -> Self {
        self.keys = Some(keys.into()).filter(|keys| !keys.is_empty());
        self
    }

    /// Keeps the note to one line, cut off with an ellipsis when it does not fit, for a note that
    /// stands in a row of a list, which is as tall as any other.
    #[must_use]
    pub fn single_line(mut self) -> Self {
        self.single_line = true;
        self
    }

    /// Sets the note in `indent` from the start of the row, at a zoom of one, for a note under
    /// rows that are set in further than the titles of a section.
    #[must_use]
    pub fn indent(mut self, indent: f32) -> Self {
        self.indent = indent;
        self
    }
}

impl RenderOnce for EmptyNote {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let muted = cx.theme().muted_foreground;
        let icon_room = ICON - 3.0;
        let single = self.single_line;
        div()
            .flex()
            .when(!single, Styled::flex_wrap)
            .items_center()
            .gap_x(zoomed(5.0))
            .gap_y(zoomed(3.0))
            .w_full()
            .min_w_0()
            .pl(zoomed(self.indent))
            .pr(zoomed(8.0))
            .py(zoomed(3.0))
            .text_size(zoomed(12.0))
            .text_color(muted)
            .when_some(self.icon, |el, icon| {
                el.child(div().flex_none().child(icon.with_size(zoomed(icon_room))))
            })
            .child(
                div()
                    .min_w_0()
                    .when(single, Styled::truncate)
                    .child(self.text),
            )
            .when_some(self.keys, |el, keys| {
                el.child(div().flex_none().child(Shortcut::new(&keys).subtle()))
            })
    }
}

#[cfg(test)]
mod tests {
    use gpui_kit::assets::IconName;

    use super::*;

    #[test]
    fn a_note_without_keys_draws_none() {
        assert!(EmptyNote::new("Nothing here").keys("").keys.is_none());
        let note = EmptyNote::new("Mark a line with").keys("Ctrl+Alt+K");
        assert_eq!(note.keys.as_deref(), Some("Ctrl+Alt+K"));
    }

    #[test]
    fn a_note_wraps_unless_it_is_kept_to_a_line() {
        assert!(!EmptyNote::new("x").single_line);
        assert!(EmptyNote::new("x").single_line().single_line);
    }

    #[test]
    fn a_note_is_level_with_the_titles_of_a_section_unless_set_elsewhere() {
        assert!((EmptyNote::new("x").indent - NOTE_INDENT).abs() < f32::EPSILON);
        assert!((EmptyNote::new("x").indent(40.0).indent - 40.0).abs() < f32::EPSILON);
    }

    #[test]
    fn a_state_collects_its_hint_and_its_actions() {
        let state = EmptyState::new(IconName::Plus, "Empty")
            .hint("Why")
            .action(div())
            .action(div());
        assert_eq!(state.hint.as_deref(), Some("Why"));
        assert_eq!(state.actions.len(), 2);
    }
}
