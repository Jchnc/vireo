//! The bundled themes keep their text legible: WCAG AA for what is read,
//! and the 3:1 that graphics and state changes need for what is only seen.

use vireo_theme::{Appearance, Color, Theme, ThemeRegistry};

/// What WCAG AA asks of text.
const TEXT: f32 = 4.5;
/// What it asks of disabled-looking text we still want to be findable, and
/// of the outlines and rings that mark a control.
const GRAPHIC: f32 = 3.0;

fn bundled() -> Vec<std::sync::Arc<Theme>> {
    let registry = ThemeRegistry::with_builtins();
    [Appearance::Light, Appearance::Dark]
        .into_iter()
        .map(|appearance| registry.default_for(appearance).clone())
        .collect()
}

/// The surfaces interface text is drawn on.
fn surfaces(theme: &Theme) -> [(&'static str, Color); 7] {
    let c = &theme.colors;
    [
        ("background", c.background),
        ("surface", c.surface),
        ("elevated_surface", c.elevated_surface),
        ("titlebar_background", c.titlebar_background),
        ("statusbar_background", c.statusbar_background),
        ("sidebar_background", c.sidebar_background),
        ("tab_inactive_background", c.tab_inactive_background),
    ]
}

/// Collects what fails instead of stopping at the first, so one run lists
/// every color to fix.
#[derive(Default)]
struct Failures(Vec<String>);

impl Failures {
    fn check(&mut self, theme: &Theme, what: &str, ink: Color, ground: Color, least: f32) {
        let ratio = ink.contrast(ground);
        if ratio < least {
            self.0.push(format!(
                "{}: {what} is {ratio:.2}:1, needs {least}:1",
                theme.name
            ));
        }
    }

    fn assert_none(self) {
        assert!(self.0.is_empty(), "\n{}", self.0.join("\n"));
    }
}

#[test]
fn interface_text_passes_aa_on_every_surface() {
    let mut failures = Failures::default();
    for theme in bundled() {
        let c = &theme.colors;
        for (name, ground) in surfaces(&theme) {
            for (role, ink, least) in [
                ("text", c.text, TEXT),
                ("text_muted", c.text_muted, TEXT),
                ("accent", c.accent, TEXT),
                ("error", c.error, TEXT),
                ("warning", c.warning, TEXT),
                ("success", c.success, TEXT),
                ("info", c.info, TEXT),
                ("text_disabled", c.text_disabled, GRAPHIC),
                ("border_focused", c.border_focused, GRAPHIC),
            ] {
                failures.check(&theme, &format!("{role} on {name}"), ink, ground, least);
            }
        }
        failures.check(
            &theme,
            "accent_foreground on accent",
            c.accent_foreground,
            c.accent,
            TEXT,
        );
    }
    failures.assert_none();
}

#[test]
fn editor_text_passes_aa_on_the_editor_background() {
    let mut failures = Failures::default();
    for theme in bundled() {
        let c = &theme.colors;
        let ground = c.editor_background;
        for (role, ink) in [
            ("editor_foreground", c.editor_foreground),
            ("editor_line_number", c.editor_line_number),
            ("editor_active_line_number", c.editor_active_line_number),
        ] {
            failures.check(&theme, role, ink, ground, TEXT);
        }
        for (capture, style) in &theme.syntax {
            if let Some(ink) = style.color {
                failures.check(&theme, &format!("syntax {capture}"), ink, ground, TEXT);
            }
        }
    }
    failures.assert_none();
}

#[test]
fn terminal_colors_pass_aa_on_the_editor_background() {
    let mut failures = Failures::default();
    for theme in bundled() {
        let ground = theme.colors.editor_background;
        for (index, ink) in theme.terminal.ansi().into_iter().enumerate() {
            // The ANSI black of a dark theme is its background by design.
            if index == 0 && theme.appearance == Appearance::Dark {
                continue;
            }
            failures.check(&theme, &format!("ansi color {index}"), ink, ground, TEXT);
        }
    }
    failures.assert_none();
}

#[test]
fn hover_and_pressed_tints_step_clearly_from_the_surface() {
    let mut failures = Failures::default();
    for theme in bundled() {
        let c = &theme.colors;
        for (name, ground) in surfaces(&theme) {
            let hover = c.hover.over(ground);
            let active = c.active.over(ground);
            // A hover has to be seen, and a press has to read as one step
            // further than it.
            failures.check(&theme, &format!("hover over {name}"), hover, ground, 1.06);
            failures.check(&theme, &format!("active over {name}"), active, ground, 1.12);
            if active.contrast(ground) <= hover.contrast(ground) {
                failures.0.push(format!(
                    "{}: active is no stronger than hover over {name}",
                    theme.name
                ));
            }
        }
    }
    failures.assert_none();
}
