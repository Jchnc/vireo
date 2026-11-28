//! The line that says how things stand.

use gpui_kit::component::{ActiveTheme as _, h_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, IntoElement, ParentElement as _, RenderOnce, Styled as _, Window, div,
};

use super::toolbar::{INSET, ROW_INSET};
use crate::zoom::{crisp, zoomed};

/// Height of the line: one row of text, a little lower than a row of a list.
const HEIGHT: f32 = 22.0;

/// A line of muted text between the controls of a view and its list, that says how things
/// stand: what a run found, how many results there are, what a session is doing. It may have
/// something before the words, such as a dot or a spinner, and small buttons at its end.
///
/// ```ignore
/// SummaryLine::new("9 tests, not run yet")
///     .actions([watch])
/// ```
///
/// Its words start where those of the rows below do, and its buttons end where the fields
/// above do, so it reads as part of the list and the controls at once. The words are cut off
/// when they do not fit, or after [`lines`](Self::lines) of them.
#[derive(IntoElement)]
pub struct SummaryLine {
    text: AnyElement,
    lead: Option<AnyElement>,
    actions: Vec<AnyElement>,
    lines: usize,
}

impl SummaryLine {
    /// A line that says `text`, which may be any element when it is more than words.
    pub fn new(text: impl IntoElement) -> Self {
        Self {
            text: text.into_any_element(),
            lead: None,
            actions: Vec::new(),
            lines: 1,
        }
    }

    /// Something small before the words: a dot, a spinner or an icon.
    #[must_use]
    pub fn lead(mut self, lead: impl IntoElement) -> Self {
        self.lead = Some(lead.into_any_element());
        self
    }

    /// Buttons at the end of the line.
    #[must_use]
    pub fn actions(mut self, actions: impl IntoIterator<Item = impl IntoElement>) -> Self {
        self.actions
            .extend(actions.into_iter().map(IntoElement::into_any_element));
        self
    }

    /// How many lines of words fit before they are cut off, which is one unless the words
    /// may be long, such as what an exception says.
    #[must_use]
    pub fn lines(mut self, lines: usize) -> Self {
        self.lines = lines.max(1);
        self
    }
}

impl RenderOnce for SummaryLine {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let muted = cx.theme().muted_foreground;
        let single = self.lines == 1;
        h_flex()
            .w_full()
            .flex_none()
            .items_center()
            .gap(zoomed(6.0))
            .min_h(crisp(HEIGHT))
            .pl(zoomed(ROW_INSET))
            .pr(zoomed(INSET))
            .text_size(zoomed(12.0))
            .text_color(muted)
            .when_some(self.lead, |el, lead| {
                el.child(div().flex_none().child(lead))
            })
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .when(single, gpui_kit::Styled::truncate)
                    .when(!single, |el| el.line_clamp(self.lines))
                    .child(self.text),
            )
            .when(!self.actions.is_empty(), |el| {
                el.child(
                    h_flex()
                        .flex_none()
                        .items_center()
                        .gap(zoomed(2.0))
                        .children(self.actions),
                )
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_line_has_room_for_one_row_of_words_at_least() {
        assert_eq!(SummaryLine::new("x").lines, 1);
        assert_eq!(SummaryLine::new("x").lines(0).lines, 1);
        assert_eq!(SummaryLine::new("x").lines(2).lines, 2);
    }

    #[test]
    fn a_line_collects_its_buttons() {
        let line = SummaryLine::new("x").actions([div(), div()]).lead(div());
        assert_eq!(line.actions.len(), 2);
        assert!(line.lead.is_some());
    }
}
