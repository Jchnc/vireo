//! Reading keys as they are pressed, to bind a command to them or to find
//! what a chord does.

use vireo_ui::gpui::Keystroke;

use crate::keymap::{self, host_os, stroke_label};

/// Strokes a chord may have.
const MAX_STROKES: usize = 3;

/// What a keystroke means to a recording.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Typed {
    /// Escape: give up.
    Cancel,
    /// Enter, after keys were recorded: take them.
    Confirm,
    /// Backspace, after keys were recorded: forget the last stroke.
    Back,
    /// A stroke to add, in the spelling of the key bindings file.
    Stroke(String),
    /// A modifier on its own, or a stroke that does not fit: nothing happens.
    Ignored,
}

/// The strokes typed so far.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Recording {
    strokes: Vec<String>,
}

impl Recording {
    /// What `keystroke` does to the recording as it is now. Escape, Enter
    /// and Backspace without modifiers steer the recording once it holds a
    /// stroke (Escape always); before that they are keys like any other.
    pub(crate) fn interpret(&self, keystroke: &Keystroke) -> Typed {
        let plain = !keystroke.modifiers.modified();
        match keystroke.key.as_str() {
            _ if keystroke.is_modifier_key() => Typed::Ignored,
            "escape" if plain => Typed::Cancel,
            "enter" if plain && !self.is_empty() => Typed::Confirm,
            "backspace" if plain && !self.is_empty() => Typed::Back,
            _ if self.strokes.len() >= MAX_STROKES => Typed::Ignored,
            _ => Typed::Stroke(keystroke.unparse(host_os())),
        }
    }

    /// Applies what [`Self::interpret`] said, other than cancelling and
    /// confirming, which the caller acts on.
    pub(crate) fn apply(&mut self, typed: &Typed) {
        match typed {
            Typed::Stroke(stroke) => self.strokes.push(stroke.clone()),
            Typed::Back => {
                self.strokes.pop();
            }
            Typed::Cancel | Typed::Confirm | Typed::Ignored => {}
        }
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.strokes.is_empty()
    }

    /// The keys in the spelling of the key bindings file, or `None` when
    /// nothing was typed or what was typed is not a key.
    pub(crate) fn keys(&self) -> Option<String> {
        if self.is_empty() {
            return None;
        }
        keymap::parse_keys(&self.strokes.join(" "))
            .ok()
            .map(|keys| keys.text)
    }

    /// The keys as people read them: `Ctrl+K Ctrl+O`.
    pub(crate) fn label(&self) -> String {
        self.strokes
            .iter()
            .filter_map(|stroke| keymap::parse_keys(stroke).ok())
            .flat_map(|keys| keys.strokes)
            .map(|stroke| stroke_label(stroke.modifiers, &stroke.key))
            .collect::<Vec<_>>()
            .join(" ")
    }
}

#[cfg(test)]
mod tests {
    use vireo_ui::gpui::Modifiers;

    use super::*;

    fn press(recording: &mut Recording, text: &'static str) -> Typed {
        let keystroke = Keystroke::parse(text).expect("a keystroke");
        let typed = recording.interpret(&keystroke);
        recording.apply(&typed);
        typed
    }

    #[test]
    fn strokes_are_written_as_the_file_spells_them() {
        let mut recording = Recording::default();
        assert_eq!(
            press(&mut recording, "ctrl-shift-p"),
            Typed::Stroke("ctrl-shift-p".into())
        );
        assert_eq!(recording.keys().as_deref(), Some("ctrl-shift-p"));
        assert_eq!(recording.label(), "Ctrl+Shift+P");
    }

    #[test]
    fn chords_are_sequences_of_strokes() {
        let mut recording = Recording::default();
        press(&mut recording, "ctrl-k");
        press(&mut recording, "ctrl-o");
        assert_eq!(recording.keys().as_deref(), Some("ctrl-k ctrl-o"));
        assert_eq!(recording.label(), "Ctrl+K Ctrl+O");
    }

    #[test]
    fn a_chord_stops_growing_after_three_strokes() {
        let mut recording = Recording::default();
        for key in ["a", "b", "c"] {
            press(&mut recording, key);
        }
        assert_eq!(press(&mut recording, "d"), Typed::Ignored);
        assert_eq!(recording.keys().as_deref(), Some("a b c"));
    }

    #[test]
    fn escape_cancels_and_enter_confirms_once_something_was_typed() {
        let mut recording = Recording::default();
        assert_eq!(press(&mut recording, "escape"), Typed::Cancel);
        // Before any key, Enter is a key to bind.
        assert_eq!(
            press(&mut recording, "enter"),
            Typed::Stroke("enter".into())
        );
        assert_eq!(press(&mut recording, "enter"), Typed::Confirm);
        assert_eq!(recording.keys().as_deref(), Some("enter"));
        // With a modifier they are keys again.
        assert_eq!(
            press(&mut recording, "ctrl-enter"),
            Typed::Stroke("ctrl-enter".into())
        );
    }

    #[test]
    fn backspace_forgets_the_last_stroke() {
        let mut recording = Recording::default();
        press(&mut recording, "ctrl-k");
        press(&mut recording, "ctrl-o");
        assert_eq!(press(&mut recording, "backspace"), Typed::Back);
        assert_eq!(recording.keys().as_deref(), Some("ctrl-k"));
        press(&mut recording, "backspace");
        assert_eq!(recording.keys(), None);
        assert_eq!(
            press(&mut recording, "backspace"),
            Typed::Stroke("backspace".into())
        );
    }

    #[test]
    fn a_modifier_alone_is_not_a_stroke() {
        let recording = Recording::default();
        let keystroke = Keystroke {
            key: "control".into(),
            key_char: None,
            modifiers: Modifiers::default(),
        };
        assert_eq!(recording.interpret(&keystroke), Typed::Ignored);
        assert_eq!(recording.keys(), None);
        assert_eq!(recording.label(), "");
    }
}
