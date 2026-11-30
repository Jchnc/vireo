//! The small pill that counts what a row holds.

use crate::zoom::zoomed;
use gpui_kit::component::ActiveTheme as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    App, IntoElement, ParentElement as _, RenderOnce, SharedString, Styled as _, Window, div,
};

/// A count or a short word in a pill, as at the end of a file's row in the problems list or
/// of a section header in source control.
///
/// ```ignore
/// ListRow::new(("file", index)).label(name).trailing(CountBadge::new(3))
/// ```
#[derive(IntoElement)]
pub struct CountBadge {
    label: SharedString,
    quiet: bool,
}

impl CountBadge {
    /// A pill showing `count`.
    pub fn new(count: usize) -> Self {
        Self::text(count.to_string())
    }

    /// A pill showing a short `label`.
    pub fn text(label: impl Into<SharedString>) -> Self {
        Self {
            label: label.into(),
            quiet: false,
        }
    }

    /// Draws the count as plain muted text, without the pill.
    #[must_use]
    pub fn quiet(mut self) -> Self {
        self.quiet = true;
        self
    }
}

impl RenderOnce for CountBadge {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme();
        div()
            .flex_none()
            .px_1p5()
            .rounded(zoomed(8.0))
            .when(!self.quiet, |el| el.bg(theme.secondary))
            .text_size(zoomed(11.0))
            .text_color(theme.muted_foreground)
            .child(self.label)
    }
}
