//! What the editor's popups share beyond the timing of [`vireo_ui::popup`].

use vireo_ui::gpui::base::TextSelection;
use vireo_ui::gpui::{App, ClipboardItem, Window};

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
