//! Copying, pasting, selecting and clearing, from the keyboard and from the
//! context menu.

use vireo_ui::gpui::{ClipboardItem, Context, KeyDownEvent, Modifiers};

use super::TerminalPanel;

/// The keys of the clipboard.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ClipboardKey {
    Copy,
    Paste,
    SelectAll,
}

/// Which clipboard key, if any, `key` with `mods` is.
///
/// Ctrl+C copies only while text is selected, and is the shell's interrupt
/// otherwise; the other keys never reach the shell.
fn classify(mods: Modifiers, key: &str, mac: bool, selected: bool) -> Option<ClipboardKey> {
    let primary = if mac { mods.platform } else { mods.control };
    if (primary && mods.shift && key == "c")
        || (mac && mods.platform && key == "c")
        || (mods.control && key == "c" && selected)
    {
        Some(ClipboardKey::Copy)
    } else if (primary && key == "v") || (mods.shift && key == "insert") {
        Some(ClipboardKey::Paste)
    } else if primary && key == "a" && (mods.shift || mac) {
        Some(ClipboardKey::SelectAll)
    } else {
        None
    }
}

impl TerminalPanel {
    /// Whether any text is selected.
    pub(super) fn has_selection(&self) -> bool {
        self.active_terminal()
            .is_some_and(|terminal| terminal.selected_text().is_some())
    }

    /// Puts the selected text on the clipboard.
    pub(super) fn copy_selection(&mut self, cx: &mut Context<Self>) {
        let Some(terminal) = self.active_terminal() else {
            return;
        };
        if let Some(text) = terminal.selected_text() {
            cx.write_to_clipboard(ClipboardItem::new_string(text));
            terminal.clear_selection();
            cx.notify();
        }
    }

    /// Types the clipboard's text into the shell.
    pub(super) fn paste_clipboard(&self, cx: &mut Context<Self>) {
        if self.exited() {
            return;
        }
        let text = cx.read_from_clipboard().and_then(|item| item.text());
        if let (Some(terminal), Some(text)) = (self.active_terminal(), text) {
            terminal.paste(&text);
        }
    }

    pub(super) fn select_all(&mut self, cx: &mut Context<Self>) {
        if let Some(terminal) = self.active_terminal() {
            terminal.select_all();
            cx.notify();
        }
    }

    /// Empties the scrollback and the screen above the prompt.
    pub(super) fn clear_buffer(&mut self, cx: &mut Context<Self>) {
        if let Some(terminal) = self.active_terminal() {
            terminal.clear();
            cx.notify();
        }
    }

    /// Handles the copy, paste and select all keys; whether `event` was one.
    pub(super) fn clipboard_key(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) -> bool {
        let keystroke = &event.keystroke;
        let key = classify(
            keystroke.modifiers,
            &keystroke.key,
            cfg!(target_os = "macos"),
            self.has_selection(),
        );
        match key {
            Some(ClipboardKey::Copy) => self.copy_selection(cx),
            Some(ClipboardKey::Paste) => self.paste_clipboard(cx),
            Some(ClipboardKey::SelectAll) => self.select_all(cx),
            None => {}
        }
        key.is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CTRL: Modifiers = Modifiers {
        control: true,
        alt: false,
        shift: false,
        platform: false,
        function: false,
    };
    const CTRL_SHIFT: Modifiers = Modifiers {
        shift: true,
        ..CTRL
    };
    const CMD: Modifiers = Modifiers {
        control: false,
        platform: true,
        ..CTRL
    };
    const SHIFT: Modifiers = Modifiers {
        control: false,
        shift: true,
        ..CTRL
    };

    #[test]
    fn ctrl_c_copies_only_a_selection() {
        assert_eq!(classify(CTRL, "c", false, true), Some(ClipboardKey::Copy));
        assert_eq!(classify(CTRL, "c", false, false), None);
        assert_eq!(
            classify(CTRL_SHIFT, "c", false, false),
            Some(ClipboardKey::Copy)
        );
    }

    #[test]
    fn paste_keys() {
        assert_eq!(classify(CTRL, "v", false, false), Some(ClipboardKey::Paste));
        assert_eq!(
            classify(SHIFT, "insert", false, false),
            Some(ClipboardKey::Paste)
        );
        assert_eq!(classify(CMD, "v", true, false), Some(ClipboardKey::Paste));
    }

    #[test]
    fn select_all_needs_shift_except_on_macos() {
        assert_eq!(classify(CTRL, "a", false, false), None);
        assert_eq!(
            classify(CTRL_SHIFT, "a", false, false),
            Some(ClipboardKey::SelectAll)
        );
        assert_eq!(
            classify(CMD, "a", true, false),
            Some(ClipboardKey::SelectAll)
        );
    }

    #[test]
    fn command_c_copies_on_macos_and_other_keys_are_left_alone() {
        assert_eq!(classify(CMD, "c", true, false), Some(ClipboardKey::Copy));
        assert_eq!(classify(CTRL, "f", false, true), None);
        assert_eq!(classify(Modifiers::default(), "v", false, false), None);
    }
}
