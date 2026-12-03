//! The bundled themes keep their text legible: WCAG AA for what is read,
//! and the 3:1 that graphics and state changes need for what is only seen.

use vireo_theme::{Appearance, Color, Theme, ThemeRegistry};

/// What WCAG AA asks of text.
const TEXT: f32 = 4.5;
/// What it asks of disabled-looking text we still want to be findable, and
/// of the outlines and rings that mark a control.
const GRAPHIC: f32 = 3.0;

/// Every bundled theme, the defaults and the others alike.
fn bundled() -> Vec<std::sync::Arc<Theme>> {
    let registry = ThemeRegistry::with_builtins();
    registry
        .names()
        .map(|name| registry.get(name).expect("listed").clone())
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

/// The themes that follow GitHub's palette, which keep the editor's tints
/// to AA as well.
fn github() -> Vec<std::sync::Arc<Theme>> {
    bundled()
        .into_iter()
        .filter(|theme| theme.name.starts_with("GitHub"))
        .collect()
}

#[test]
fn github_text_stays_legible_where_the_editor_tints_it() {
    let themes = github();
    assert_eq!(themes.len(), 2, "GitHub Light and GitHub Dark are bundled");
    let mut failures = Failures::default();
    for theme in themes {
        let c = &theme.colors;
        let ground = c.editor_background;
        // The line the cursor is on is meant to be read, so all of its text
        // passes AA; selected text is only ever passed over, so code colors
        // keep the 3:1 of a graphic, and the plain text AA.
        let current = c.editor_active_line_background.over(ground);
        let selected = c.selection.over(ground);
        for (tint, what, least) in [
            (current, "current line", TEXT),
            (selected, "selection", GRAPHIC),
        ] {
            for (capture, style) in &theme.syntax {
                if let Some(ink) = style.color {
                    failures.check(
                        &theme,
                        &format!("syntax {capture} on the {what}"),
                        ink,
                        tint,
                        least,
                    );
                }
            }
            failures.check(
                &theme,
                &format!("editor_foreground on the {what}"),
                c.editor_foreground,
                tint,
                TEXT,
            );
        }
        failures.check(
            &theme,
            "editor_line_number on the current line",
            c.editor_line_number,
            current,
            TEXT,
        );
        failures.check(
            &theme,
            "editor_active_line_number on the current line",
            c.editor_active_line_number,
            current,
            TEXT,
        );
    }
    failures.assert_none();
}

#[test]
fn the_selection_is_a_visible_step_from_the_current_line() {
    let mut failures = Failures::default();
    for theme in bundled() {
        let c = &theme.colors;
        let ground = c.editor_background;
        failures.check(
            &theme,
            "selection over the editor",
            c.selection.over(ground),
            ground,
            1.2,
        );
        failures.check(
            &theme,
            "selection over the current line",
            c.selection.over(ground),
            c.editor_active_line_background.over(ground),
            1.1,
        );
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

/// What WCAG AAA asks of text, which the high-contrast themes hold themselves to.
const AAA: f32 = 7.0;
/// How much lighter or darker than its neighbour a tab or the current line is, in the
/// high-contrast themes, where a tint too faint to see is no marker.
const CLEAR_STEP: f32 = 1.4;

/// Vireo's high-contrast themes.
fn high_contrast() -> Vec<std::sync::Arc<Theme>> {
    let themes: Vec<_> = bundled()
        .into_iter()
        .filter(|theme| theme.name.starts_with("High Contrast"))
        .collect();
    assert_eq!(
        themes.len(),
        2,
        "High Contrast Dark and High Contrast Light are bundled"
    );
    themes
}

#[test]
fn high_contrast_text_reaches_aaa_on_every_surface() {
    let mut failures = Failures::default();
    for theme in high_contrast() {
        let c = &theme.colors;
        for (name, ground) in surfaces(&theme) {
            for (role, ink) in [
                ("text", c.text),
                ("text_muted", c.text_muted),
                ("accent", c.accent),
                ("error", c.error),
                ("warning", c.warning),
                ("success", c.success),
                ("info", c.info),
            ] {
                failures.check(&theme, &format!("{role} on {name}"), ink, ground, AAA);
            }
            // Disabled text is meant to recede, and still has to be found.
            failures.check(
                &theme,
                &format!("text_disabled on {name}"),
                c.text_disabled,
                ground,
                TEXT,
            );
        }
        failures.check(
            &theme,
            "accent_foreground on accent",
            c.accent_foreground,
            c.accent,
            AAA,
        );
    }
    failures.assert_none();
}

#[test]
fn high_contrast_code_and_terminal_reach_aaa_on_the_editor() {
    let mut failures = Failures::default();
    for theme in high_contrast() {
        let c = &theme.colors;
        let ground = c.editor_background;
        // Code is read on the current line as well, and plain text on the selection;
        // selected code is only passed over, so it keeps the 3:1 of a graphic.
        let current = c.editor_active_line_background.over(ground);
        let selected = c.selection.over(ground);
        for (role, ink) in [
            ("editor_foreground", c.editor_foreground),
            ("editor_line_number", c.editor_line_number),
            ("editor_active_line_number", c.editor_active_line_number),
            ("cursor", c.cursor),
        ] {
            failures.check(&theme, role, ink, ground, AAA);
        }
        for (role, ink) in [
            ("editor_foreground", c.editor_foreground),
            ("editor_line_number", c.editor_line_number),
            ("editor_active_line_number", c.editor_active_line_number),
        ] {
            failures.check(
                &theme,
                &format!("{role} on the current line"),
                ink,
                current,
                AAA,
            );
        }
        failures.check(
            &theme,
            "editor_foreground on the selection",
            c.editor_foreground,
            selected,
            AAA,
        );
        for (capture, style) in &theme.syntax {
            let Some(ink) = style.color else { continue };
            failures.check(&theme, &format!("syntax {capture}"), ink, ground, AAA);
            failures.check(
                &theme,
                &format!("syntax {capture} on the current line"),
                ink,
                current,
                AAA,
            );
            failures.check(
                &theme,
                &format!("syntax {capture} on the selection"),
                ink,
                selected,
                GRAPHIC,
            );
        }
        for (index, ink) in theme.terminal.ansi().into_iter().enumerate() {
            // The ANSI black of a dark theme is its background by design.
            if index == 0 && theme.appearance == Appearance::Dark {
                continue;
            }
            failures.check(&theme, &format!("ansi color {index}"), ink, ground, AAA);
        }
    }
    failures.assert_none();
}

#[test]
fn high_contrast_borders_and_focus_stand_out_from_what_they_separate() {
    let mut failures = Failures::default();
    for theme in high_contrast() {
        let c = &theme.colors;
        let mut grounds = surfaces(&theme).to_vec();
        grounds.push(("editor_background", c.editor_background));
        grounds.push(("tab_active_background", c.tab_active_background));
        for (name, ground) in grounds {
            failures.check(
                &theme,
                &format!("border on {name}"),
                c.border,
                ground,
                GRAPHIC,
            );
            failures.check(
                &theme,
                &format!("border_focused on {name}"),
                c.border_focused,
                ground,
                GRAPHIC,
            );
        }
        // The ring is told from a border by its color, not only by being thicker.
        assert_ne!(
            c.border, c.border_focused,
            "{}: focus looks like a border",
            theme.name
        );
    }
    failures.assert_none();
}

#[test]
fn high_contrast_selection_current_line_and_active_tab_are_unmistakable() {
    let mut failures = Failures::default();
    for theme in high_contrast() {
        let c = &theme.colors;
        let ground = c.editor_background;
        failures.check(
            &theme,
            "selection over the editor",
            c.selection.over(ground),
            ground,
            2.8,
        );
        failures.check(
            &theme,
            "current line over the editor",
            c.editor_active_line_background.over(ground),
            ground,
            CLEAR_STEP,
        );
        failures.check(
            &theme,
            "active tab beside an inactive one",
            c.tab_active_background,
            c.tab_inactive_background,
            CLEAR_STEP,
        );
    }
    failures.assert_none();
}
