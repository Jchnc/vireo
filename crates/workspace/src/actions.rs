// The derive inside `actions!` expands to `gpui::...` paths.
use vireo_ui::gpui;
use vireo_ui::gpui::{App, KeyBinding, actions};

pub(crate) const KEY_CONTEXT: &str = "Workspace";

actions!(
    workspace,
    [
        NewFile,
        Open,
        OpenFolder,
        Save,
        SaveAs,
        CloseTab,
        NextTab,
        PreviousTab,
        ToggleSidebar,
        ShowExplorer,
        ShowSearch,
        ShowReplace,
        GoToFile,
        ConnectToHost,
        TogglePreview,
        CommandPalette,
        GoToLine,
        GoToSymbolInFile,
        GoToSymbolInWorkspace,
        SelectLanguage,
        SelectIndentation,
        SelectLineEnding,
        CloseOtherTabs,
        CloseTabsToRight,
        CloseAllTabs,
        ToggleTerminal,
        SelectTheme,
        OpenExtensionsFolder,
        ReloadExtensions,
        OpenSettings,
        ToggleProblems,
        CloseBottomPanel,
        ShowSourceControl,
        OpenChanges,
        NewTerminal,
        ToggleWordWrap,
        ToggleBreadcrumbs,
        RestartLanguageServers
    ]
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
        KeyBinding::new(
            if cfg!(target_os = "macos") {
                "cmd-k cmd-o"
            } else {
                "ctrl-k ctrl-o"
            },
            OpenFolder,
            context,
        ),
        KeyBinding::new(
            if cfg!(target_os = "macos") {
                "cmd-k cmd-r"
            } else {
                "ctrl-k ctrl-r"
            },
            ConnectToHost,
            context,
        ),
        KeyBinding::new(secondary!("s"), Save, context),
        KeyBinding::new(secondary!("shift-s"), SaveAs, context),
        KeyBinding::new(secondary!("w"), CloseTab, context),
        KeyBinding::new("ctrl-tab", NextTab, context),
        KeyBinding::new("ctrl-shift-tab", PreviousTab, context),
        KeyBinding::new(secondary!("pagedown"), NextTab, context),
        KeyBinding::new(secondary!("pageup"), PreviousTab, context),
        KeyBinding::new(secondary!("b"), ToggleSidebar, context),
        KeyBinding::new(secondary!("shift-e"), ShowExplorer, context),
        KeyBinding::new(secondary!("shift-f"), ShowSearch, context),
        KeyBinding::new(secondary!("shift-h"), ShowReplace, context),
        KeyBinding::new(secondary!("shift-g"), ShowSourceControl, context),
        KeyBinding::new(secondary!("p"), GoToFile, context),
        KeyBinding::new(secondary!("shift-v"), TogglePreview, context),
        KeyBinding::new(secondary!("shift-p"), CommandPalette, context),
        KeyBinding::new("f1", CommandPalette, context),
        KeyBinding::new("ctrl-g", GoToLine, context),
        KeyBinding::new(secondary!("shift-o"), GoToSymbolInFile, context),
        KeyBinding::new(secondary!("t"), GoToSymbolInWorkspace, context),
        KeyBinding::new(secondary!(","), OpenSettings, context),
        KeyBinding::new("ctrl-`", ToggleTerminal, context),
        KeyBinding::new("ctrl-shift-`", NewTerminal, context),
        // Shift turns the backtick into a tilde on most layouts.
        KeyBinding::new("ctrl-~", NewTerminal, context),
        KeyBinding::new("ctrl-shift-~", NewTerminal, context),
        KeyBinding::new(secondary!("shift-m"), ToggleProblems, context),
        KeyBinding::new("alt-z", ToggleWordWrap, context),
        KeyBinding::new(
            if cfg!(target_os = "macos") {
                "cmd-k cmd-t"
            } else {
                "ctrl-k ctrl-t"
            },
            SelectTheme,
            context,
        ),
        KeyBinding::new(
            if cfg!(target_os = "macos") {
                "cmd-k cmd-w"
            } else {
                "ctrl-k ctrl-w"
            },
            CloseAllTabs,
            context,
        ),
        KeyBinding::new(
            if cfg!(target_os = "macos") {
                "cmd-k v"
            } else {
                "ctrl-k v"
            },
            TogglePreview,
            context,
        ),
    ]);
    if cfg!(not(target_os = "macos")) {
        cx.bind_keys([KeyBinding::new("ctrl-f4", CloseTab, context)]);
    }
}

/// Human-readable form of a shortcut on the primary modifier, such as
/// `shift-f` as `Ctrl+Shift+F`. Space-separated strokes form a chord.
pub(crate) fn shortcut_label(keys: &str) -> String {
    let mac = cfg!(target_os = "macos");
    keys.split(' ')
        .map(|stroke| {
            let keys = stroke.split('-').map(|key| match key {
                "shift" if mac => "\u{21e7}".to_owned(),
                "shift" => "Shift".to_owned(),
                "alt" if mac => "\u{2325}".to_owned(),
                "alt" => "Alt".to_owned(),
                "pageup" => "PgUp".to_owned(),
                "pagedown" => "PgDn".to_owned(),
                key => key.to_uppercase(),
            });
            if mac {
                std::iter::once("\u{2318}".to_owned())
                    .chain(keys)
                    .collect::<String>()
            } else {
                std::iter::once("Ctrl".to_owned())
                    .chain(keys)
                    .collect::<Vec<_>>()
                    .join("+")
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

#[cfg(all(test, not(target_os = "macos")))]
mod tests {
    use super::shortcut_label;

    #[test]
    fn labels_read_like_menus() {
        assert_eq!(shortcut_label("n"), "Ctrl+N");
        assert_eq!(shortcut_label("shift-f"), "Ctrl+Shift+F");
        assert_eq!(shortcut_label("k o"), "Ctrl+K Ctrl+O");
    }
}
