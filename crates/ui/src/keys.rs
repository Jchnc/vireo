//! Keyboard shortcuts drawn as key caps, the way they look on a keyboard.
//!
//! Shortcuts are written as people read them: keys joined by `+`, chords
//! separated by spaces, as in `Ctrl+Shift+F` or `Ctrl+K Ctrl+O`.

use gpui_kit::component::ActiveTheme as _;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::{
    AnyView, App, FontWeight, IntoElement, ParentElement as _, RenderOnce, SharedString,
    Styled as _, Window, div, px, transparent_black,
};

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

    /// Draws flat, muted caps for menus, which already have rows to read.
    #[must_use]
    pub fn subtle(mut self) -> Self {
        self.size = KeySize::Small;
        self.subtle = true;
        self
    }
}

/// The keys of each stroke, with names shortened as keyboards print them.
fn parse(text: &str) -> Vec<Vec<SharedString>> {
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
        "cmd" => "\u{2318}".into(),
        _ if key.chars().count() == 1 => key.to_uppercase(),
        // F1, Home, End and symbols such as ⌘ keep their spelling.
        _ => key.to_owned(),
    }
}

impl RenderOnce for Shortcut {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme();
        let (height, text, pad) = match (self.size, self.subtle) {
            (KeySize::Small, true) => (16.0, 10.5, 4.0),
            (KeySize::Small, false) => (18.0, 10.5, 4.0),
            (KeySize::Regular, _) => (21.0, 11.5, 6.0),
        };
        // The cap sits on a darker lip that shows below it, like the side of
        // a real key; a translucent gray reads in light and dark themes.
        // Subtle caps are flat: an outline and muted letters.
        let (face, edge, label, lip) = if self.subtle {
            (
                transparent_black(),
                theme.border,
                theme.muted_foreground,
                None,
            )
        } else {
            (
                theme.secondary,
                theme.border,
                theme.secondary_foreground,
                Some(theme.muted_foreground.opacity(0.32)),
            )
        };
        let lip_depth = if lip.is_some() { 2.0 } else { 0.0 };
        let cap_height = height - lip_depth;
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(height * 0.35))
            .children(self.strokes.into_iter().map(|keys| {
                div()
                    .flex()
                    .items_center()
                    .gap(px(3.0))
                    .children(keys.into_iter().map(|key| {
                        let cap = div()
                            .h(px(cap_height))
                            .min_w(px(height))
                            .px(px(pad))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded(px(4.0))
                            .border_1()
                            .border_color(edge)
                            .bg(face)
                            .text_size(px(text))
                            .line_height(px(height - 4.0))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(label)
                            .child(key);
                        match lip {
                            Some(lip) => {
                                div().rounded(px(4.0)).bg(lip).pb(px(lip_depth)).child(cap)
                            }
                            None => div().child(cap),
                        }
                    }))
            }))
    }
}

/// A tooltip builder for `text`; a shortcut at its end in parentheses, as
/// in `Match Case (Alt+C)`, is drawn as key caps beside the label.
pub fn tooltip(
    text: impl Into<SharedString>,
) -> impl Fn(&mut Window, &mut App) -> AnyView + 'static {
    let text: SharedString = text.into();
    let split = split_shortcut(&text).map(|(label, keys)| {
        (
            SharedString::from(label.to_owned()),
            SharedString::from(keys.to_owned()),
        )
    });
    move |window, cx| match &split {
        Some((label, keys)) => shortcut_tooltip(label.clone(), keys.clone())(window, cx),
        None => Tooltip::new(text.clone()).build(window, cx),
    }
}

/// `Label (Keys)` split in two when `Keys` reads as a shortcut.
fn split_shortcut(text: &str) -> Option<(&str, &str)> {
    let open = text.rfind(" (")?;
    let keys = text[open + 2..].strip_suffix(')')?;
    let is_key = |key: &str| {
        key.chars().count() == 1
            || (key.starts_with(['F', 'f']) && key[1..].parse::<u8>().is_ok())
            || matches!(
                key.to_ascii_lowercase().as_str(),
                "ctrl"
                    | "shift"
                    | "alt"
                    | "cmd"
                    | "escape"
                    | "esc"
                    | "enter"
                    | "tab"
                    | "space"
                    | "delete"
                    | "del"
                    | "backspace"
                    | "up"
                    | "down"
                    | "left"
                    | "right"
                    | "pageup"
                    | "pagedown"
                    | "pgup"
                    | "pgdn"
                    | "home"
                    | "end"
            )
            || key
                .chars()
                .all(|c| "\u{2318}\u{21e7}\u{2325}\u{2303}".contains(c) || c.is_alphanumeric())
                && key
                    .chars()
                    .any(|c| "\u{2318}\u{21e7}\u{2325}\u{2303}".contains(c))
    };
    let shortcut = !parse(keys).is_empty()
        && keys
            .split_whitespace()
            .flat_map(|stroke| stroke.split('+'))
            .filter(|key| !key.is_empty())
            .all(is_key);
    shortcut.then(|| (&text[..open], keys))
}

/// A tooltip builder showing `label` with its shortcut as key caps.
pub fn shortcut_tooltip(
    label: impl Into<SharedString>,
    keys: impl Into<SharedString>,
) -> impl Fn(&mut Window, &mut App) -> AnyView + 'static {
    let label = label.into();
    let keys = keys.into();
    move |window, cx| {
        let (label, keys) = (label.clone(), keys.clone());
        Tooltip::element(move |_, _| {
            div()
                .flex()
                .items_center()
                .gap_2()
                .child(label.clone())
                .child(Shortcut::new(&keys).small())
        })
        .build(window, cx)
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
    fn tooltips_find_their_shortcut() {
        assert_eq!(
            split_shortcut("Match Case (Alt+C)"),
            Some(("Match Case", "Alt+C"))
        );
        assert_eq!(
            split_shortcut("Open File (Escape)"),
            Some(("Open File", "Escape"))
        );
        assert_eq!(
            split_shortcut("Next Change (F7)"),
            Some(("Next Change", "F7"))
        );
        assert_eq!(
            split_shortcut("Preview (Ctrl+K V)"),
            Some(("Preview", "Ctrl+K V"))
        );
        assert_eq!(split_shortcut("Discard (all files)"), None);
        assert_eq!(split_shortcut("Close"), None);
    }

    #[test]
    fn the_plus_key_survives() {
        assert_eq!(keys("Ctrl++"), vec![vec!["Ctrl", "+"]]);
        assert_eq!(keys("Ctrl+`"), vec![vec!["Ctrl", "`"]]);
    }
}
