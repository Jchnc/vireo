use std::rc::Rc;
use std::sync::Arc;

use gpui_kit::component::{Theme as ComponentTheme, ThemeConfig, ThemeConfigColors, ThemeMode};
use gpui_kit::{App, Global, Rgba, SharedString, WindowBackgroundAppearance, rgba};
use vireo_theme::{Appearance, Backdrop, Color, Theme};

/// How far the outline of a control is moved from the theme's border toward
/// its muted text color.
const INPUT_BORDER_STRENGTH: f32 = 0.4;
use crate::zoom;

const SYSTEM_UI_FONT: &str = "system-ui";
const MONOSPACE_FONT: &str = "monospace";

// The Windows 11 shell and terminal fonts; elsewhere the defaults already fit.
const PLATFORM_UI_FONT: Option<&str> = if cfg!(windows) {
    Some("Segoe UI Variable Text")
} else {
    None
};
const PLATFORM_MONOSPACE_FONT: Option<&str> = if cfg!(windows) {
    Some("Cascadia Mono")
} else {
    None
};

struct ActiveThemeGlobal(Arc<Theme>);

impl Global for ActiveThemeGlobal {}

/// Access to the theme applied with [`apply_theme`].
pub trait ActiveVireoTheme {
    /// The active Vireo theme.
    ///
    /// # Panics
    ///
    /// Panics if [`apply_theme`] has not run yet.
    fn vireo_theme(&self) -> &Arc<Theme>;
}

impl ActiveVireoTheme for App {
    fn vireo_theme(&self) -> &Arc<Theme> {
        &self.global::<ActiveThemeGlobal>().0
    }
}

/// Makes `theme` the active theme and restyles every open window.
pub fn apply_theme(theme: Arc<Theme>, cx: &mut App) {
    // User settings for fonts and the zoom apply on top of whichever theme is chosen.
    let overrides = cx
        .try_global::<FontOverrides>()
        .cloned()
        .unwrap_or_default();
    let zoom = zoom::factor();
    let theme = if overrides.is_empty() && (zoom - 1.0).abs() < f32::EPSILON {
        theme
    } else {
        Arc::new(overrides.apply((*theme).clone(), zoom))
    };
    let config = Rc::new(component_config(&theme));
    ComponentTheme::update(cx, |component| component.apply_config(&config));

    let background = window_background(&theme);
    for window in cx.windows() {
        let _ = window.update(cx, |_, window, _| {
            window.set_background_appearance(background);
        });
    }
    cx.set_global(ActiveThemeGlobal(theme));
    cx.refresh_windows();
}

/// Font choices from the user's settings, overriding the theme's.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct FontOverrides {
    /// Editor font family.
    pub editor_family: Option<String>,
    /// Editor font size in logical pixels.
    pub editor_size: Option<f32>,
    /// Editor line height as a multiple of the font size.
    pub editor_line_height: Option<f32>,
    /// Interface font size in logical pixels.
    pub ui_size: Option<f32>,
    /// Points added to the editor font size, for zooming the text of the editor alone.
    pub editor_size_offset: f32,
}

impl Global for FontOverrides {}

impl FontOverrides {
    fn is_empty(&self) -> bool {
        *self == Self::default()
    }

    /// `theme` with these fonts, at `zoom` times their size.
    fn apply(&self, mut theme: Theme, zoom: f32) -> Theme {
        if let Some(family) = &self.editor_family {
            theme.fonts.editor_family.clone_from(family);
        }
        if let Some(size) = self.editor_size {
            theme.fonts.editor_size = size.clamp(6.0, 72.0);
        }
        if let Some(height) = self.editor_line_height {
            theme.fonts.editor_line_height = height.clamp(1.0, 3.0);
        }
        if let Some(size) = self.ui_size {
            theme.fonts.ui_size = size.clamp(8.0, 32.0);
        }
        if self.editor_size_offset.abs() > f32::EPSILON {
            theme.fonts.editor_size =
                (theme.fonts.editor_size + self.editor_size_offset).clamp(6.0, 72.0);
        }
        theme.fonts.editor_size *= zoom;
        theme.fonts.ui_size *= zoom;
        theme
    }
}

/// Converts a theme color to a GPUI color.
pub fn color(color: Color) -> Rgba {
    rgba(u32::from_be_bytes([color.r, color.g, color.b, color.a]))
}

/// Window material requested by `theme`.
pub fn window_background(theme: &Theme) -> WindowBackgroundAppearance {
    match theme.window.backdrop {
        Backdrop::Opaque => WindowBackgroundAppearance::Opaque,
        Backdrop::Transparent => WindowBackgroundAppearance::Transparent,
        Backdrop::Blurred => WindowBackgroundAppearance::Blurred,
        Backdrop::Mica => WindowBackgroundAppearance::MicaBackdrop,
        Backdrop::MicaAlt => WindowBackgroundAppearance::MicaAltBackdrop,
    }
}

// The component library derives hover, active and per-widget shades from
// these base colors, so only the roles Vireo defines are mapped.
fn component_config(theme: &Theme) -> ThemeConfig {
    let c = &theme.colors;
    let solid = |color: Color| Some(SharedString::from(color.to_string()));
    let backdrop = |color: Color| solid(see_through(color, theme));

    let mut colors = ThemeConfigColors::default();
    colors.background = backdrop(c.background);
    colors.foreground = solid(c.text);
    colors.border = solid(c.border);
    // The outline of fields, switches and outlined buttons: a step firmer
    // than the border that only divides regions, so a control is easy to
    // find on any surface.
    colors.input = solid(c.border.mix(c.text_muted, INPUT_BORDER_STRENGTH));
    colors.ring = solid(c.border_focused);
    colors.muted = solid(c.surface);
    colors.muted_foreground = solid(c.text_muted);
    colors.accent = solid(c.hover);
    colors.accent_foreground = solid(c.text);
    colors.primary = solid(c.accent);
    colors.primary_foreground = solid(c.accent_foreground);
    colors.secondary = solid(c.surface);
    colors.secondary_foreground = solid(c.text);
    colors.popover = solid(c.elevated_surface);
    colors.popover_foreground = solid(c.text);
    colors.selection = solid(c.selection);
    colors.list_hover = solid(c.hover);
    colors.list_active = solid(c.active);
    colors.danger = solid(c.error);
    colors.warning = solid(c.warning);
    colors.success = solid(c.success);
    colors.info = solid(c.info);
    colors.title_bar = backdrop(c.titlebar_background);
    colors.title_bar_border = solid(c.border);
    colors.status_bar = backdrop(c.statusbar_background);
    colors.status_bar_border = solid(c.border);
    colors.sidebar = backdrop(c.sidebar_background);
    colors.sidebar_foreground = solid(c.text);
    colors.sidebar_border = solid(c.border);
    colors.tab = solid(c.tab_inactive_background);
    colors.tab_active = solid(c.tab_active_background);
    colors.tab_bar = solid(c.tab_inactive_background);
    colors.tab_foreground = solid(c.text_muted);
    colors.tab_active_foreground = solid(c.text);
    colors.scrollbar_thumb = solid(c.scrollbar_thumb);
    colors.caret = solid(c.cursor);
    colors.window_border = solid(c.border);

    let mut config = ThemeConfig::default();
    config.name = theme.name.clone().into();
    config.mode = match theme.appearance {
        Appearance::Light => ThemeMode::Light,
        Appearance::Dark => ThemeMode::Dark,
    };
    config.font_family = font_family(&theme.fonts.ui_family, SYSTEM_UI_FONT, PLATFORM_UI_FONT);
    config.font_size = Some(theme.fonts.ui_size);
    config.mono_font_family = font_family(
        &theme.fonts.editor_family,
        MONOSPACE_FONT,
        PLATFORM_MONOSPACE_FONT,
    );
    config.mono_font_size = Some(theme.fonts.editor_size);
    config.radius = Some(whole_pixels(theme.radius.medium));
    config.radius_lg = Some(whole_pixels(theme.radius.large));
    config.colors = colors;
    config
}

// Generic names resolve to the platform's preferred family, or else to the
// component library's defaults. Missing families fall back safely in GPUI,
// so older systems without these fonts still render.
fn font_family(family: &str, generic: &str, platform: Option<&str>) -> Option<SharedString> {
    if family == generic {
        platform.map(|name| SharedString::from(name.to_owned()))
    } else {
        Some(family.to_owned().into())
    }
}

// Chrome surfaces let the window material show through; content surfaces
// such as the editor stay opaque for legibility.
fn see_through(color: Color, theme: &Theme) -> Color {
    if theme.window.backdrop == Backdrop::Opaque {
        return color;
    }
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "opacity is validated to 0..=1, so the product stays within u8"
    )]
    let alpha = (f32::from(color.a) * theme.window.opacity).round() as u8;
    Color { a: alpha, ..color }
}

#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "radii are small non-negative pixel values"
)]
fn whole_pixels(value: f32) -> usize {
    value.max(0.0).round() as usize
}

#[cfg(test)]
mod tests {
    use vireo_theme::ThemeRegistry;

    use super::*;

    #[test]
    fn opaque_backdrop_keeps_colors() {
        let mut theme = (**ThemeRegistry::with_builtins().default_for(Appearance::Dark)).clone();
        theme.window.backdrop = Backdrop::Opaque;
        theme.window.opacity = 0.5;
        let color = Color::rgb(10, 20, 30);
        assert_eq!(see_through(color, &theme), color);
    }

    #[test]
    fn material_backdrop_scales_alpha() {
        let mut theme = (**ThemeRegistry::with_builtins().default_for(Appearance::Dark)).clone();
        theme.window.backdrop = Backdrop::Mica;
        theme.window.opacity = 0.5;
        assert_eq!(see_through(Color::rgb(10, 20, 30), &theme).a, 128);
    }

    #[test]
    fn generic_font_names_defer_to_platform() {
        assert_eq!(font_family("system-ui", SYSTEM_UI_FONT, None), None);
        assert_eq!(
            font_family("system-ui", SYSTEM_UI_FONT, Some("Segoe UI")).as_deref(),
            Some("Segoe UI")
        );
        assert_eq!(
            font_family("Inter", SYSTEM_UI_FONT, Some("Segoe UI")).as_deref(),
            Some("Inter")
        );
    }
}
