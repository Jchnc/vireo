//! Editor actions and their default key bindings.

use vireo_ui::gpui;
use vireo_ui::gpui::{App, KeyBinding};

/// `ctrl-` on Windows and Linux, `cmd-` on macOS. `KeyBinding::new` cannot
/// resolve the `secondary-` alias on its own.
macro_rules! secondary {
    ($keys:literal) => {
        if cfg!(target_os = "macos") {
            concat!("cmd-", $keys)
        } else {
            concat!("ctrl-", $keys)
        }
    };
}

/// `ctrl-k` then `ctrl-` and the key, or the same with `cmd-` on macOS.
macro_rules! chord {
    ($key:literal) => {
        if cfg!(target_os = "macos") {
            concat!("cmd-k cmd-", $key)
        } else {
            concat!("ctrl-k ctrl-", $key)
        }
    };
}

pub(crate) const KEY_CONTEXT: &str = "Editor";
/// Added to the editor's key context while its text has merge conflicts, so the keys that move
/// between them and settle them stay free for other uses the rest of the time.
pub(crate) const CONFLICTS_CONTEXT: &str = "conflicts";
/// Where the conflict keys apply: `KEY_CONTEXT` with `CONFLICTS_CONTEXT` added.
const CONFLICT_KEYS_CONTEXT: &str = "Editor && conflicts";

vireo_ui::gpui::actions!(
    editor,
    [
        MoveLeft,
        MoveRight,
        MoveUp,
        MoveDown,
        SelectLeft,
        SelectRight,
        SelectUp,
        SelectDown,
        MoveWordLeft,
        MoveWordRight,
        SelectWordLeft,
        SelectWordRight,
        Home,
        End,
        SelectHome,
        SelectEnd,
        MoveToStart,
        MoveToEnd,
        SelectToStart,
        SelectToEnd,
        PageUp,
        PageDown,
        SelectPageUp,
        SelectPageDown,
        Backspace,
        Delete,
        DeleteWordLeft,
        DeleteWordRight,
        Newline,
        Tab,
        Outdent,
        SelectAll,
        Copy,
        Cut,
        Paste,
        PastePlain,
        Undo,
        Redo,
        SelectNextOccurrence,
        AddCursorAbove,
        AddCursorBelow,
        ColumnSelectLeft,
        ColumnSelectRight,
        ColumnSelectUp,
        ColumnSelectDown,
        MoveLinesUp,
        MoveLinesDown,
        DuplicateLines,
        DeleteLines,
        ToggleComment,
        ToggleBlockComment,
        JoinLines,
        SortLinesAscending,
        SortLinesDescending,
        TransformToUppercase,
        TransformToLowercase,
        TransformToTitleCase,
        TrimTrailingWhitespace,
        ExpandSelection,
        ShrinkSelection,
        CollapseSelections,
        ShowCompletions,
        ShowInlineSuggestion,
        ShowHover,
        GoToDefinition,
        Find,
        FindReplace,
        FindNext,
        FindPrevious,
        CloseFind,
        ToggleFindCase,
        ToggleFindWord,
        ToggleFindRegex,
        ReplaceNext,
        ReplaceAll,
        JumpToBracket,
        RenameSymbol,
        FindReferences,
        FormatDocument,
        FormatSelection,
        CodeActions,
        Fold,
        Unfold,
        ToggleFold,
        FoldAll,
        UnfoldAll,
        FoldLevel1,
        FoldLevel2,
        FoldLevel3,
        FoldLevel4,
        FoldLevel5,
        FoldLevel6,
        FoldLevel7,
        FoldAllBlockComments,
        FoldAllExceptCursor,
        NextChange,
        PreviousChange,
        RevertHunk,
        ShowHunk,
        StageHunk,
        StageSelectedRanges,
        NextConflict,
        PreviousConflict,
        AcceptCurrent,
        AcceptIncoming,
        AcceptBoth,
        AcceptAllCurrent,
        AcceptAllIncoming,
        CompareConflict,
    ]
);

/// Registers the editor key bindings. Called by [`crate::init`], after the
/// interface layer is initialized.
pub(crate) fn init(cx: &mut App) {
    cx.bind_keys(bindings());
    cx.bind_keys(conflict_bindings());
    let find = Some(crate::find::FIND_CONTEXT);
    cx.bind_keys([
        KeyBinding::new("escape", CloseFind, find),
        KeyBinding::new(secondary!("f"), Find, find),
        KeyBinding::new("f3", FindNext, find),
        KeyBinding::new("shift-f3", FindPrevious, find),
        KeyBinding::new("alt-c", ToggleFindCase, find),
        KeyBinding::new("alt-w", ToggleFindWord, find),
        KeyBinding::new("alt-r", ToggleFindRegex, find),
        KeyBinding::new(secondary!("alt-enter"), ReplaceAll, find),
    ]);
}

fn bindings() -> Vec<KeyBinding> {
    let context = Some(KEY_CONTEXT);
    let mut bindings = vec![
        KeyBinding::new("left", MoveLeft, context),
        KeyBinding::new("right", MoveRight, context),
        KeyBinding::new("up", MoveUp, context),
        KeyBinding::new("down", MoveDown, context),
        KeyBinding::new("shift-left", SelectLeft, context),
        KeyBinding::new("shift-right", SelectRight, context),
        KeyBinding::new("shift-up", SelectUp, context),
        KeyBinding::new("shift-down", SelectDown, context),
        KeyBinding::new("home", Home, context),
        KeyBinding::new("end", End, context),
        KeyBinding::new("shift-home", SelectHome, context),
        KeyBinding::new("shift-end", SelectEnd, context),
        KeyBinding::new(secondary!("home"), MoveToStart, context),
        KeyBinding::new(secondary!("end"), MoveToEnd, context),
        KeyBinding::new(secondary!("shift-home"), SelectToStart, context),
        KeyBinding::new(secondary!("shift-end"), SelectToEnd, context),
        KeyBinding::new("pageup", PageUp, context),
        KeyBinding::new("pagedown", PageDown, context),
        KeyBinding::new("shift-pageup", SelectPageUp, context),
        KeyBinding::new("shift-pagedown", SelectPageDown, context),
        KeyBinding::new("backspace", Backspace, context),
        KeyBinding::new("shift-backspace", Backspace, context),
        KeyBinding::new("delete", Delete, context),
        KeyBinding::new("enter", Newline, context),
        KeyBinding::new("shift-enter", Newline, context),
        KeyBinding::new("tab", Tab, context),
        KeyBinding::new("shift-tab", Outdent, context),
        KeyBinding::new(secondary!("a"), SelectAll, context),
        KeyBinding::new(secondary!("c"), Copy, context),
        KeyBinding::new(secondary!("x"), Cut, context),
        KeyBinding::new(secondary!("v"), Paste, context),
        KeyBinding::new(secondary!("shift-alt-v"), PastePlain, context),
        KeyBinding::new(secondary!("z"), Undo, context),
        KeyBinding::new(secondary!("shift-z"), Redo, context),
        KeyBinding::new(secondary!("y"), Redo, context),
        KeyBinding::new(secondary!("d"), SelectNextOccurrence, context),
        KeyBinding::new(secondary!("alt-up"), AddCursorAbove, context),
        KeyBinding::new(secondary!("alt-down"), AddCursorBelow, context),
        KeyBinding::new(secondary!("shift-alt-left"), ColumnSelectLeft, context),
        KeyBinding::new(secondary!("shift-alt-right"), ColumnSelectRight, context),
        KeyBinding::new(secondary!("shift-alt-up"), ColumnSelectUp, context),
        KeyBinding::new(secondary!("shift-alt-down"), ColumnSelectDown, context),
        KeyBinding::new("alt-up", MoveLinesUp, context),
        KeyBinding::new("alt-down", MoveLinesDown, context),
        KeyBinding::new(secondary!("shift-d"), DuplicateLines, context),
        KeyBinding::new(secondary!("shift-k"), DeleteLines, context),
        KeyBinding::new(secondary!("/"), ToggleComment, context),
        KeyBinding::new("shift-alt-a", ToggleBlockComment, context),
        KeyBinding::new("ctrl-j", JoinLines, context),
        KeyBinding::new(chord!("x"), TrimTrailingWhitespace, context),
        KeyBinding::new("ctrl-space", ShowCompletions, context),
        KeyBinding::new("alt-\\", ShowInlineSuggestion, context),
        KeyBinding::new("f12", GoToDefinition, context),
        KeyBinding::new(
            if cfg!(target_os = "macos") {
                "cmd-k cmd-i"
            } else {
                "ctrl-k ctrl-i"
            },
            ShowHover,
            context,
        ),
        KeyBinding::new("f2", RenameSymbol, context),
        KeyBinding::new("shift-f12", FindReferences, context),
        KeyBinding::new("shift-alt-f", FormatDocument, context),
        KeyBinding::new(chord!("f"), FormatSelection, context),
        KeyBinding::new(secondary!("."), CodeActions, context),
        KeyBinding::new(secondary!("f"), Find, context),
        KeyBinding::new(
            if cfg!(target_os = "macos") {
                "cmd-alt-f"
            } else {
                "ctrl-h"
            },
            FindReplace,
            context,
        ),
        KeyBinding::new("f3", FindNext, context),
        KeyBinding::new("shift-f3", FindPrevious, context),
        KeyBinding::new(secondary!("shift-\\"), JumpToBracket, context),
        KeyBinding::new(secondary!("shift-["), Fold, context),
        KeyBinding::new(secondary!("shift-]"), Unfold, context),
        // Shift turns the brackets into braces on most layouts.
        KeyBinding::new(secondary!("{"), Fold, context),
        KeyBinding::new(secondary!("}"), Unfold, context),
        KeyBinding::new(secondary!("shift-{"), Fold, context),
        KeyBinding::new(secondary!("shift-}"), Unfold, context),
        KeyBinding::new(chord!("l"), ToggleFold, context),
        KeyBinding::new(chord!("0"), FoldAll, context),
        KeyBinding::new(chord!("j"), UnfoldAll, context),
        KeyBinding::new("escape", CollapseSelections, context),
    ];
    bindings.extend(word_bindings(context));
    bindings.extend(expand_bindings(context));
    bindings.extend(fold_level_bindings(context));
    bindings.extend(change_bindings(context));
    #[cfg(target_os = "macos")]
    bindings.extend(macos_line_bindings(context));
    bindings
}

// Folding to a depth, all comments, or all but the cursor's blocks.
fn fold_level_bindings(context: Option<&str>) -> Vec<KeyBinding> {
    vec![
        KeyBinding::new(chord!("1"), FoldLevel1, context),
        KeyBinding::new(chord!("2"), FoldLevel2, context),
        KeyBinding::new(chord!("3"), FoldLevel3, context),
        KeyBinding::new(chord!("4"), FoldLevel4, context),
        KeyBinding::new(chord!("5"), FoldLevel5, context),
        KeyBinding::new(chord!("6"), FoldLevel6, context),
        KeyBinding::new(chord!("7"), FoldLevel7, context),
        KeyBinding::new(chord!("/"), FoldAllBlockComments, context),
        KeyBinding::new(chord!("-"), FoldAllExceptCursor, context),
    ]
}

// Moving between changes and acting on them, which are macOS-aware like the rest.
fn change_bindings(context: Option<&str>) -> Vec<KeyBinding> {
    vec![
        KeyBinding::new("alt-f5", NextChange, context),
        KeyBinding::new("shift-alt-f5", PreviousChange, context),
        KeyBinding::new(
            if cfg!(target_os = "macos") {
                "cmd-k cmd-alt-r"
            } else {
                "ctrl-k ctrl-alt-r"
            },
            RevertHunk,
            context,
        ),
        KeyBinding::new(
            if cfg!(target_os = "macos") {
                "cmd-k cmd-alt-s"
            } else {
                "ctrl-k ctrl-alt-s"
            },
            StageSelectedRanges,
            context,
        ),
        KeyBinding::new(chord!("h"), ShowHunk, context),
    ]
}

// Moving between merge conflicts and settling them. They apply only while the text has
// conflicts. Accepting one side is `ctrl-k` then `ctrl-alt-` the first letter of its name, and
// shift makes it every conflict.
fn conflict_bindings() -> Vec<KeyBinding> {
    let context = Some(CONFLICT_KEYS_CONTEXT);
    vec![
        KeyBinding::new("f7", NextConflict, context),
        KeyBinding::new("shift-f7", PreviousConflict, context),
        KeyBinding::new(chord!("alt-c"), AcceptCurrent, context),
        KeyBinding::new(chord!("alt-i"), AcceptIncoming, context),
        KeyBinding::new(chord!("alt-b"), AcceptBoth, context),
        KeyBinding::new(chord!("shift-alt-c"), AcceptAllCurrent, context),
        KeyBinding::new(chord!("shift-alt-i"), AcceptAllIncoming, context),
    ]
}

// Growing the selection to the syntax around it and back. The keys VS Code uses on macOS
// are taken there by selecting words, so the chord with Control is used instead.
fn expand_bindings(context: Option<&str>) -> Vec<KeyBinding> {
    if cfg!(target_os = "macos") {
        vec![
            KeyBinding::new("ctrl-cmd-shift-right", ExpandSelection, context),
            KeyBinding::new("ctrl-cmd-shift-left", ShrinkSelection, context),
        ]
    } else {
        vec![
            KeyBinding::new("shift-alt-right", ExpandSelection, context),
            KeyBinding::new("shift-alt-left", ShrinkSelection, context),
        ]
    }
}

// Kept separate because the keystroke strings must be 'static literals.
fn word_bindings(context: Option<&str>) -> Vec<KeyBinding> {
    if cfg!(target_os = "macos") {
        vec![
            KeyBinding::new("alt-left", MoveWordLeft, context),
            KeyBinding::new("alt-right", MoveWordRight, context),
            KeyBinding::new("alt-shift-left", SelectWordLeft, context),
            KeyBinding::new("alt-shift-right", SelectWordRight, context),
            KeyBinding::new("alt-backspace", DeleteWordLeft, context),
            KeyBinding::new("alt-delete", DeleteWordRight, context),
        ]
    } else {
        vec![
            KeyBinding::new("ctrl-left", MoveWordLeft, context),
            KeyBinding::new("ctrl-right", MoveWordRight, context),
            KeyBinding::new("ctrl-shift-left", SelectWordLeft, context),
            KeyBinding::new("ctrl-shift-right", SelectWordRight, context),
            KeyBinding::new("ctrl-backspace", DeleteWordLeft, context),
            KeyBinding::new("ctrl-delete", DeleteWordRight, context),
        ]
    }
}

#[cfg(target_os = "macos")]
fn macos_line_bindings(context: Option<&str>) -> Vec<KeyBinding> {
    vec![
        KeyBinding::new("cmd-left", Home, context),
        KeyBinding::new("cmd-right", End, context),
        KeyBinding::new("cmd-shift-left", SelectHome, context),
        KeyBinding::new("cmd-shift-right", SelectEnd, context),
        KeyBinding::new("cmd-up", MoveToStart, context),
        KeyBinding::new("cmd-down", MoveToEnd, context),
        KeyBinding::new("cmd-shift-up", SelectToStart, context),
        KeyBinding::new("cmd-shift-down", SelectToEnd, context),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    // KeyBinding::new panics on a malformed keystroke, which would otherwise
    // only surface when the application starts.
    #[test]
    fn default_bindings_parse() {
        assert!(bindings().len() > 40);
    }

    // Two commands on the same keys in one context would leave one of them unreachable.
    #[test]
    fn no_keys_are_bound_to_two_commands() {
        let all = bindings();
        for (index, binding) in all.iter().enumerate() {
            for other in &all[index + 1..] {
                assert!(
                    binding.keystrokes() != other.keystrokes()
                        || binding.action().name() == other.action().name(),
                    "{:?} is bound to {} and to {}",
                    binding.keystrokes(),
                    binding.action().name(),
                    other.action().name()
                );
            }
        }
    }

    #[test]
    fn conflict_keys_apply_where_the_view_says_it_has_conflicts() {
        assert_eq!(
            CONFLICT_KEYS_CONTEXT,
            format!("{KEY_CONTEXT} && {CONFLICTS_CONTEXT}")
        );
    }

    // A chord that two actions share in the one editor would leave the second unreachable.
    #[test]
    fn conflict_keys_do_not_repeat_other_editor_keys() {
        let others = bindings();
        for binding in conflict_bindings() {
            assert!(
                others
                    .iter()
                    .all(|other| other.keystrokes() != binding.keystrokes()),
                "{:?} is bound twice",
                binding.keystrokes()
            );
        }
    }
}
