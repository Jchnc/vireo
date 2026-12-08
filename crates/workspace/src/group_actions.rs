//! Actions and key bindings of the editor groups.

// The derive inside `actions!` expands to `gpui::...` paths.
use vireo_ui::gpui;
use vireo_ui::gpui::{App, KeyBinding, actions};
use vireo_ui::{chord, secondary};

use crate::actions::KEY_CONTEXT;

actions!(
    workspace,
    [
        SplitRight,
        SplitDown,
        FocusNextGroup,
        FocusPreviousGroup,
        FocusGroup1,
        FocusGroup2,
        FocusGroup3,
        MoveEditorToNextGroup,
        MoveEditorToPreviousGroup,
        CloseGroup,
        JoinAllGroups,
        AddTabToNewGroup,
        RemoveTabFromGroup,
        ToggleTabGroup,
        TogglePinTab,
        ReopenSavedGroup,
        ReopenClosedTab,
        ShowRecentlyClosed,
        CancelTabGroupRename
    ]
);

pub(crate) fn init(cx: &mut App) {
    let context = Some(KEY_CONTEXT);
    cx.bind_keys([
        KeyBinding::new(secondary!("\\"), SplitRight, context),
        KeyBinding::new(chord!("\\"), SplitDown, context),
        KeyBinding::new(chord!("right"), FocusNextGroup, context),
        KeyBinding::new(chord!("left"), FocusPreviousGroup, context),
        KeyBinding::new(chord!("p"), TogglePinTab, context),
        KeyBinding::new(secondary!("shift-t"), ReopenClosedTab, context),
        KeyBinding::new(secondary!("1"), FocusGroup1, context),
        KeyBinding::new(secondary!("2"), FocusGroup2, context),
        KeyBinding::new(secondary!("3"), FocusGroup3, context),
        KeyBinding::new(secondary!("alt-right"), MoveEditorToNextGroup, context),
        KeyBinding::new(secondary!("alt-left"), MoveEditorToPreviousGroup, context),
        KeyBinding::new(
            "escape",
            CancelTabGroupRename,
            Some(crate::workspace::RENAME_CONTEXT),
        ),
    ]);
}
