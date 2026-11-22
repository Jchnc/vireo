// The derive inside `actions!` expands to `gpui::...` paths.
use vireo_ui::gpui;
use vireo_ui::gpui::{App, KeyBinding, actions};

pub(crate) const KEY_CONTEXT: &str = "Workspace";

actions!(
    workspace,
    [NewFile, Open, Save, SaveAs, CloseTab, NextTab, PreviousTab]
);

// `KeyBinding::new` takes literal platform modifiers, so the primary
// modifier is picked here: Ctrl on Windows and Linux, Cmd on macOS.
macro_rules! secondary {
    ($keys:literal) => {
        if cfg!(target_os = "macos") {
            concat!("cmd-", $keys)
        } else {
            concat!("ctrl-", $keys)
        }
    };
}

pub(crate) fn init(cx: &mut App) {
    let context = Some(KEY_CONTEXT);
    cx.bind_keys([
        KeyBinding::new(secondary!("n"), NewFile, context),
        KeyBinding::new(secondary!("o"), Open, context),
        KeyBinding::new(secondary!("s"), Save, context),
        KeyBinding::new(secondary!("shift-s"), SaveAs, context),
        KeyBinding::new(secondary!("w"), CloseTab, context),
        KeyBinding::new("ctrl-tab", NextTab, context),
        KeyBinding::new("ctrl-shift-tab", PreviousTab, context),
        KeyBinding::new(secondary!("pagedown"), NextTab, context),
        KeyBinding::new(secondary!("pageup"), PreviousTab, context),
    ]);
    if cfg!(not(target_os = "macos")) {
        cx.bind_keys([KeyBinding::new("ctrl-f4", CloseTab, context)]);
    }
}

/// Human-readable form of a primary-modifier shortcut, such as `Ctrl+O`.
pub(crate) fn shortcut_label(key: &str) -> String {
    if cfg!(target_os = "macos") {
        format!("\u{2318}{key}")
    } else {
        format!("Ctrl+{key}")
    }
}
