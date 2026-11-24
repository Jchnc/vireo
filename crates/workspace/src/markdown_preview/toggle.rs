//! The button that opens and closes the preview of a Markdown file, at the
//! right end of the file's breadcrumbs, where it is hard to miss.

use vireo_ui::gpui::assets::IconName as Lucide;
use vireo_ui::gpui::component::ActiveTheme as _;
use vireo_ui::gpui::{AnyElement, App, ElementId, IntoElement as _};

use crate::actions::TogglePreview;
use crate::breadcrumbs::trailing_button;
use crate::keybindings::with_shortcut;

/// How wide the button is, for the breadcrumbs to leave room for it.
pub(crate) const WIDTH: f32 = 82.0;

/// The "Preview" button of the file `id`; lit while its preview is open.
pub(crate) fn button(id: u64, showing: bool, cx: &App) -> AnyElement {
    let tip = if showing {
        "Close Preview"
    } else {
        "Open Preview to the Side"
    };
    trailing_button(
        ElementId::from(("toggle-preview", id)),
        "Preview",
        Lucide::BookOpenText,
        showing.then_some(cx.theme().primary),
    )
    .tooltip(with_shortcut(tip, &TogglePreview, cx))
    .on_click(|_, window, cx| window.dispatch_action(Box::new(TogglePreview), cx))
    .into_any_element()
}
