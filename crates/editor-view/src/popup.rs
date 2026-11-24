//! What the editor's popups share beyond the timing of [`vireo_ui::popup`].

use vireo_ui::gpui::base::TextSelection;
use vireo_ui::gpui::component::ActiveTheme as _;
use vireo_ui::gpui::{
    App, ClipboardItem, Div, ElementId, InteractiveElement as _, Stateful, Styled as _, Window,
    div, px,
};
use vireo_ui::zoom::zoomed;

/// The card the editor's popups are drawn on: the popover background, a
/// hairline border and a soft shadow, with selectable text in the size the
/// popups share. The caller adds the contents, the size and the scrolling.
pub(crate) fn card(id: impl Into<ElementId>, cx: &App) -> Stateful<Div> {
    let theme = cx.theme();
    div()
        .id(id)
        .relative()
        .occlude()
        .bg(theme.popover)
        .text_color(theme.popover_foreground)
        .border_1()
        .border_color(theme.border)
        .rounded(px(8.0))
        .shadow_lg()
        .cursor_text()
        .text_size(zoomed(13.0))
        .line_height(px(19.5))
}

/// Copies what is selected in a popup; whether there was anything. With
/// nothing selected the copy is left to the editor.
pub(crate) fn copy_selection(window: &mut Window, cx: &mut App) -> bool {
    let text = TextSelection::selected_text(window, cx);
    if text.is_empty() {
        return false;
    }
    cx.write_to_clipboard(ClipboardItem::new_string(text));
    true
}
