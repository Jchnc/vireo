//! The menu of the right mouse button.

use vireo_ui::gpui::component::menu::PopupMenu;
use vireo_ui::gpui::{Context, WeakEntity, Window, px};

use super::TerminalPanel;
use crate::menu_items::{keyed_menu_item, menu_item};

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
    /// The items of the menu; copying needs a selection.
    pub(super) fn build_menu(
        panel: &WeakEntity<Self>,
        has_selection: bool,
        menu: PopupMenu,
    ) -> PopupMenu {
        menu.min_w(px(200.0))
            .item(
                keyed_menu_item(
                    panel,
                    "Copy",
                    COPY,
                    then_focus(|this, _, cx| this.copy_selection(cx)),
                )
                .disabled(!has_selection),
            )
            .item(keyed_menu_item(
                panel,
                "Paste",
                PASTE,
                then_focus(|this, _, cx| this.paste_clipboard(cx)),
            ))
            .item(keyed_menu_item(
                panel,
                "Select All",
                SELECT_ALL,
                then_focus(|this, _, cx| this.select_all(cx)),
            ))
            .separator()
            .item(menu_item(
                panel,
                "Clear",
                then_focus(|this, _, cx| this.clear_buffer(cx)),
            ))
            .item(keyed_menu_item(
                panel,
                "Find…",
                FIND,
                |this, window, cx| {
                    this.open_find(window, cx);
                },
            ))
            .separator()
            .item(menu_item(panel, "Kill Terminal", |this, _, cx| {
                this.close_session(this.active, cx);
            }))
    }
}
