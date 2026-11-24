//! The button that opens and closes the preview of a Markdown file, at the
//! right end of the file's breadcrumbs, where it is hard to miss.

use vireo_ui::form::{Button, FieldSize};
use vireo_ui::gpui::assets::IconName as Lucide;
use vireo_ui::gpui::component::ActiveTheme as _;
use vireo_ui::gpui::{AnyElement, App, ElementId, IntoElement as _, Styled as _, px};

use crate::actions::TogglePreview;
use crate::keybindings::with_shortcut;

/// How wide the button is, for the breadcrumbs to leave room for it.
pub(crate) const WIDTH: f32 = 82.0;

/// Height of the button: a little less than the bar it sits in.
const HEIGHT: f32 = 18.0;

/// The "Preview" button of the file `id`; lit while its preview is open.
pub(crate) fn button(id: u64, showing: bool, cx: &App) -> AnyElement {
    let primary = cx.theme().primary;
    let tip = if showing {
        "Close Preview"
    } else {
        "Open Preview to the Side"
    };
    let button = Button::new(ElementId::from(("toggle-preview", id)), "Preview")
        .icon(Lucide::BookOpenText)
        .size(FieldSize::Small)
        .tooltip(with_shortcut(tip, &TogglePreview, cx))
        .on_click(|_, window, cx| window.dispatch_action(Box::new(TogglePreview), cx))
        .h(px(HEIGHT))
        .px_2()
        .rounded(px(4.0))
        .text_size(px(11.5));
    if showing {
        button
            .bg(primary.opacity(0.18))
            .border_color(primary.opacity(0.55))
            .into_any_element()
    } else {
        button.into_any_element()
    }
}
