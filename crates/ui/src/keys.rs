//! Keyboard shortcuts drawn as key caps, the way they look on a keyboard.
//!
//! Shortcuts are written as people read them: keys joined by `+`, chords
//! separated by spaces, as in `Ctrl+Shift+F` or `Ctrl+K Ctrl+O`.

use crate::zoom::zoomed;
use gpui_kit::component::ActiveTheme as _;
use gpui_kit::{
    App, FontWeight, IntoElement, ParentElement as _, RenderOnce, SharedString, Styled as _,
    Window, div,
};

/// The keys of a binding for the primary modifier, which is Ctrl on Windows and Linux and Cmd on
/// macOS: `secondary!("shift-p")` is `"ctrl-shift-p"` or `"cmd-shift-p"`. A binding takes a literal,
/// which is why this is a macro and not a function.
#[macro_export]
macro_rules! secondary {
    ($keys:literal) => {
        if cfg!(target_os = "macos") {
            concat!("cmd-", $keys)
        } else {
            concat!("ctrl-", $keys)
        }
    };
}

/// The keys of a binding that is `ctrl-k` and then the primary modifier and a key, as
/// [`secondary!`] writes the modifier.
#[macro_export]
macro_rules! chord {
    ($keys:literal) => {
        if cfg!(target_os = "macos") {
            concat!("cmd-k cmd-", $keys)
        } else {
            concat!("ctrl-k ctrl-", $keys)
        }
    };
}

/// The name of the primary modifier on this system, as a key cap is labeled.
pub const PRIMARY_KEY: &str = if cfg!(target_os = "macos") {
    "Cmd"
} else {
    "Ctrl"
};

/// A shortcut written with Ctrl for the primary modifier, as the system calls it: `Cmd` on macOS,
/// where the key bound with [`secondary!`] is Cmd.
#[must_use]
pub fn primary(text: &str) -> String {
    spelled(text, cfg!(target_os = "macos"))
}

fn spelled(text: &str, mac: bool) -> String {
    if mac {
        text.replace("Ctrl", "Cmd")
    } else {
        text.to_owned()
    }
}

/// Whether the primary modifier is held: Cmd on macOS, Ctrl elsewhere.
#[must_use]
pub fn primary_held(modifiers: &gpui_kit::Modifiers) -> bool {
    if cfg!(target_os = "macos") {
        modifiers.platform
    } else {
        modifiers.control
    }
}

/// How far the lip of a key cap shows below it.
const LIP_DEPTH: f32 = 2.0;

/// How large the caps are drawn.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum KeySize {
    /// In lists and menus.
    Small,
    /// On their own, as on the welcome page.
    #[default]
    Regular,
}

/// A shortcut such as `Ctrl+K Ctrl+O`, drawn as one cap per key.
#[derive(IntoElement)]
pub struct Shortcut {
    strokes: Vec<Vec<SharedString>>,
    size: KeySize,
    subtle: bool,
}

impl Shortcut {
    /// Parses `text`: keys joined by `+`, chords separated by spaces.
    pub fn new(text: &str) -> Self {
        Self {
            strokes: parse(text),
            size: KeySize::Regular,
            subtle: false,
        }
    }

    /// Draws the caps at list size.
    #[must_use]
    pub fn small(mut self) -> Self {
        self.size = KeySize::Small;
        self
    }

    /// Draws the keys as one line of muted text, `Ctrl+Shift+N`, for menus and tips, which
    /// already have words to read and are not made of boxes.
    #[must_use]
    pub fn subtle(mut self) -> Self {
        self.size = KeySize::Small;
        self.subtle = true;
        self
    }
}

/// The keys of each stroke, with names shortened as keyboards print them.
pub(crate) fn parse(text: &str) -> Vec<Vec<SharedString>> {
    text.split_whitespace()
        .map(|stroke| {
            let mut keys: Vec<SharedString> = Vec::new();
            // `Ctrl++` names the plus key: an empty part after a `+`.
            let mut parts = stroke.split('+').peekable();
            while let Some(part) = parts.next() {
                if part.is_empty() {
                    if parts.peek().is_some_and(|next| next.is_empty()) {
                        parts.next();
                        keys.push("+".into());
                    }
                    continue;
                }
                keys.push(key_name(part).into());
            }
            keys
        })
        .filter(|keys| !keys.is_empty())
        .collect()
}

/// The keys as one line of text: `Ctrl+Shift+N`, and `Ctrl+K Ctrl+O` for a chord.
fn plain(strokes: &[Vec<SharedString>]) -> String {
    strokes
        .iter()
        .map(|keys| keys.join("+"))
        .collect::<Vec<_>>()
        .join(" ")
}

fn key_name(key: &str) -> String {
    match key.to_ascii_lowercase().as_str() {
        "escape" | "esc" => "Esc".into(),
        "delete" | "del" => "Del".into(),
        "up" => "\u{2191}".into(),
        "down" => "\u{2193}".into(),
        "left" => "\u{2190}".into(),
        "right" => "\u{2192}".into(),
        "pageup" | "pgup" => "PgUp".into(),
        "pagedown" | "pgdn" => "PgDn".into(),
        "enter" | "return" => "Enter".into(),
        "space" => "Space".into(),
        "backspace" => "Backspace".into(),
        "tab" => "Tab".into(),
        "ctrl" | "control" => "Ctrl".into(),
        "shift" => "Shift".into(),
        "alt" => "Alt".into(),
        "cmd" => "Cmd".into(),
        _ if key.chars().count() == 1 => key.to_uppercase(),
        // F1, Home, End and symbols keep their spelling.
        _ => key.to_owned(),
    }
}

impl RenderOnce for Shortcut {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme();
        if self.subtle {
            return div()
                .flex_none()
                .whitespace_nowrap()
                .text_size(zoomed(11.5))
                .text_color(theme.muted_foreground)
                .child(plain(&self.strokes))
                .into_any_element();
        }
        let (height, text, pad) = match self.size {
            KeySize::Small => (18.0, 10.5, 4.0),
            KeySize::Regular => (21.0, 11.5, 6.0),
        };
        // The cap sits on a darker lip that shows below it, like the side of
        // a real key; a translucent gray reads in light and dark themes.
        let (face, edge, label, lip) = (
            theme.secondary,
            theme.border,
            theme.secondary_foreground,
            theme.muted_foreground.opacity(0.32),
        );
        let cap_height = height - LIP_DEPTH;
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(zoomed(height * 0.35))
            .children(self.strokes.into_iter().map(|keys| {
                div()
                    .flex()
                    .items_center()
                    .gap(zoomed(3.0))
                    .children(keys.into_iter().map(|key| {
                        let cap = div()
                            .h(zoomed(cap_height))
                            .min_w(zoomed(height))
                            .px(zoomed(pad))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded(zoomed(4.0))
                            .border_1()
                            .border_color(edge)
                            .bg(face)
                            .text_size(zoomed(text))
                            .line_height(zoomed(height - 4.0))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(label)
                            .child(key);
                        div()
                            .rounded(zoomed(4.0))
                            .bg(lip)
                            .pb(zoomed(LIP_DEPTH))
                            .child(cap)
                    }))
            }))
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn keys(text: &str) -> Vec<Vec<String>> {
        parse(text)
            .into_iter()
            .map(|stroke| stroke.into_iter().map(|key| key.to_string()).collect())
            .collect()
    }

    #[test]
    fn a_shortcut_is_spelled_with_the_primary_modifier_of_the_system() {
        assert_eq!(spelled("Ctrl+Shift+F", true), "Cmd+Shift+F");
        assert_eq!(spelled("Ctrl+K Ctrl+Alt+S", true), "Cmd+K Cmd+Alt+S");
        assert_eq!(spelled("Ctrl+Shift+F", false), "Ctrl+Shift+F");
        // What names no Ctrl stays as it is.
        assert_eq!(spelled("Alt+Enter", true), "Alt+Enter");
        assert!(primary("Ctrl+S").starts_with(PRIMARY_KEY));
    }

    #[test]
    fn the_command_key_is_a_word_like_the_others() {
        assert_eq!(keys("Cmd+Shift+P"), vec![vec!["Cmd", "Shift", "P"]]);
    }

    #[test]
    fn strokes_and_keys_split_and_read_as_printed() {
        assert_eq!(keys("Ctrl+Shift+f"), vec![vec!["Ctrl", "Shift", "F"]]);
        assert_eq!(
            keys("Ctrl+K Ctrl+O"),
            vec![vec!["Ctrl", "K"], vec!["Ctrl", "O"]]
        );
        assert_eq!(keys("Alt+Up"), vec![vec!["Alt", "\u{2191}"]]);
        assert_eq!(keys("Escape"), vec![vec!["Esc"]]);
        assert_eq!(keys("Shift+F12"), vec![vec!["Shift", "F12"]]);
    }

    #[test]
    fn a_shortcut_reads_as_one_line_of_text() {
        assert_eq!(plain(&parse("Ctrl+Shift+n")), "Ctrl+Shift+N");
        assert_eq!(plain(&parse("Ctrl+K Ctrl+O")), "Ctrl+K Ctrl+O");
        assert_eq!(plain(&parse("Alt+Up")), "Alt+\u{2191}");
        assert_eq!(plain(&parse("Ctrl++")), "Ctrl++");
        assert_eq!(plain(&parse("")), "");
    }

    #[test]
    fn the_plus_key_survives() {
        assert_eq!(keys("Ctrl++"), vec![vec!["Ctrl", "+"]]);
        assert_eq!(keys("Ctrl+`"), vec![vec!["Ctrl", "`"]]);
    }
}
