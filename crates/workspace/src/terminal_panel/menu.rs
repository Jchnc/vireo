//! The menu of the right mouse button.

use vireo_ui::gpui::assets::IconName as Lucide;
use vireo_ui::gpui::{Context, WeakEntity, Window};
use vireo_ui::menu::{Menu, MenuItem};

use super::TerminalPanel;

const COPY: &str = if cfg!(target_os = "macos") {
    "cmd+c"
} else {
    "ctrl+shift+c"
};
const PASTE: &str = if cfg!(target_os = "macos") {
    "cmd+v"
} else {
    "ctrl+v"
};
const SELECT_ALL: &str = if cfg!(target_os = "macos") {
    "cmd+a"
} else {
    "ctrl+shift+a"
};
const FIND: &str = if cfg!(target_os = "macos") {
    "cmd+f"
} else {
    "ctrl+f"
};

/// Runs `action`, then gives the terminal the focus the menu took.
fn then_focus(
    action: impl Fn(&mut TerminalPanel, &mut Window, &mut Context<TerminalPanel>) + 'static,
) -> impl Fn(&mut TerminalPanel, &mut Window, &mut Context<TerminalPanel>) + 'static {
    move |this, window, cx| {
        action(this, window, cx);
        window.focus(&this.focus_handle, cx);
    }
}

impl TerminalPanel {
    /// The items of the menu; copying needs a selection, and pasting text on the clipboard and
    /// a shell to type it into.
    pub(super) fn build_menu(
        panel: &WeakEntity<Self>,
        has_selection: bool,
        can_paste: bool,
    ) -> Menu {
        let item = |label, icon, keys| MenuItem::new(label).icon(icon).keys(keys);
        Menu::new()
            .quick_actions([
                item("Copy", Lucide::Copy, COPY)
                    .disabled(!has_selection)
                    .on_view(panel, then_focus(|this, _, cx| this.copy_selection(cx))),
                item("Paste", Lucide::ClipboardPaste, PASTE)
                    .disabled(!can_paste)
                    .on_view(panel, then_focus(|this, _, cx| this.paste_clipboard(cx))),
            ])
            .item(
                item("Select All", Lucide::ScanText, SELECT_ALL)
                    .on_view(panel, then_focus(|this, _, cx| this.select_all(cx))),
            )
            .separator()
            .item(
                MenuItem::new("Clear")
                    .icon(Lucide::Eraser)
                    .on_view(panel, then_focus(|this, _, cx| this.clear_buffer(cx))),
            )
            .item(
                item("Find…", Lucide::Search, FIND).on_view(panel, |this, window, cx| {
                    this.open_find(window, cx);
                }),
            )
            .separator()
            .item(
                MenuItem::new("Kill Terminal")
                    .icon(Lucide::Trash)
                    .danger()
                    .on_view(panel, |this, _, cx| this.close_session(this.active, cx)),
            )
    }
}
