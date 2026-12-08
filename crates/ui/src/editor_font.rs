//! The font of the editors, which each window has for itself.
//!
//! The theme is shared by every window, but the font of the editors may differ from window to
//! window: a folder's settings file can set the family, the size and the line height, and the mouse
//! wheel makes the text of one window's editors larger. A window therefore keeps its own font
//! choices, and whatever draws editor text asks for the font of the window it draws into, through
//! [`editor_font`]. Nothing a window sets reaches another one, and nothing is swapped in the theme
//! when the focus moves.

use std::collections::HashMap;

use gpui_kit::component::ActiveTheme as _;
use gpui_kit::{AnyWindowHandle, App, FontFeatures, Global, SharedString, Window, WindowId, px};
use vireo_theme::Fonts;

use crate::theme::{
    BaseFonts, FontOverrides, MONOSPACE_FONT, PLATFORM_MONOSPACE_FONT, font_family,
};
use crate::{ActiveVireoTheme as _, zoom};

/// The points the text of the editors of a window may be made larger or smaller by.
const OFFSET_LIMITS: (f32, f32) = (-12.0, 40.0);

/// The font the editors of a window draw their text in.
#[derive(Debug, Clone, PartialEq)]
pub struct EditorFont {
    /// The family, which the theme's default monospace family stands for when nothing names one.
    pub family: SharedString,
    /// The size in logical pixels, at the zoom now.
    pub size: f32,
    /// The height of a row as a multiple of the size.
    pub line_height: f32,
    /// The OpenType features the text is drawn with, which decide whether it has ligatures.
    pub features: FontFeatures,
}

impl EditorFont {
    /// The height of a row of text in logical pixels: a whole number of device pixels, which
    /// keeps rows aligned to them and avoids shimmering text while scrolling at a fractional zoom
    /// or screen scale, and never less than the size.
    #[must_use]
    pub fn row_height(&self) -> f32 {
        self.row_height_at(zoom::screen_scale())
    }

    /// [`EditorFont::row_height`] on a screen of scale `screen`.
    fn row_height_at(&self, screen: f32) -> f32 {
        let height = px(self.size * self.line_height).max(px(self.size));
        zoom::snap_at(height, screen).as_f32()
    }

    /// The font that `base`, the fonts of the theme, make with `overrides` at `zoom`; `fallback`
    /// stands for the family when neither names one.
    fn resolve(
        base: &Fonts,
        overrides: &FontOverrides,
        zoom: f32,
        fallback: &SharedString,
    ) -> Self {
        let fonts = overrides.apply(base.clone(), zoom);
        Self {
            family: font_family(
                &fonts.editor_family,
                MONOSPACE_FONT,
                PLATFORM_MONOSPACE_FONT,
            )
            .unwrap_or_else(|| fallback.clone()),
            size: fonts.editor_size,
            line_height: fonts.editor_line_height,
            features: overrides.editor_features.clone().unwrap_or_default(),
        }
    }
}

/// The font choices of each window.
#[derive(Default)]
struct WindowFonts(HashMap<WindowId, FontOverrides>);

impl Global for WindowFonts {}

/// The font the editors of `window` draw their text in: the choices that window holds on top of
/// the theme, at the zoom now. Windows that hold none have the theme's own.
pub fn editor_font(window: &Window, cx: &App) -> EditorFont {
    let fallback = cx.theme().mono_font_family.clone();
    if let (Some(overrides), Some(base)) =
        (window_overrides(window, cx), cx.try_global::<BaseFonts>())
    {
        return EditorFont::resolve(&base.0, &overrides, zoom::factor(), &fallback);
    }
    let fonts = &cx.vireo_theme().fonts;
    EditorFont {
        family: fallback,
        size: fonts.editor_size,
        line_height: fonts.editor_line_height,
        features: FontFeatures::default(),
    }
}

/// Has the editors of `window` draw their text with `overrides`, which stand for everything the
/// window's settings say about the font; no other window changes. The window is drawn again.
pub fn set_window_fonts(overrides: FontOverrides, window: &mut Window, cx: &mut App) {
    let id = window.window_handle().window_id();
    let open: Vec<WindowId> = cx
        .windows()
        .iter()
        .map(AnyWindowHandle::window_id)
        .collect();
    let fonts = cx.default_global::<WindowFonts>();
    // The fonts of windows that closed go with them.
    fonts.0.retain(|held, _| open.contains(held));
    if fonts.0.get(&id) == Some(&overrides) {
        return;
    }
    fonts.0.insert(id, overrides);
    window.refresh();
}

/// The points the text of the editors of `window` is larger than its settings say, or smaller
/// when negative.
pub fn editor_font_offset(window: &Window, cx: &App) -> f32 {
    window_overrides(window, cx).map_or(0.0, |overrides| overrides.editor_size_offset)
}

/// Makes the text of the editors of `window` `offset` points larger than its settings say, within
/// limits; returns the offset that was set.
pub fn set_editor_font_offset(offset: f32, window: &mut Window, cx: &mut App) -> f32 {
    let offset = if offset.is_finite() {
        offset.clamp(OFFSET_LIMITS.0, OFFSET_LIMITS.1)
    } else {
        0.0
    };
    let mut overrides = window_overrides(window, cx).unwrap_or_default();
    overrides.editor_size_offset = offset;
    set_window_fonts(overrides, window, cx);
    offset
}

fn window_overrides(window: &Window, cx: &App) -> Option<FontOverrides> {
    cx.try_global::<WindowFonts>()?
        .0
        .get(&window.window_handle().window_id())
        .cloned()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn base() -> Fonts {
        let theme = vireo_theme::ThemeRegistry::with_builtins();
        theme
            .default_for(vireo_theme::Appearance::Dark)
            .fonts
            .clone()
    }

    fn resolve(overrides: &FontOverrides, zoom: f32) -> EditorFont {
        EditorFont::resolve(
            &base(),
            overrides,
            zoom,
            &SharedString::from("Fallback Mono"),
        )
    }

    #[test]
    fn a_window_without_choices_has_the_themes_font() {
        let font = resolve(&FontOverrides::default(), 1.0);
        let base = base();
        assert!((font.size - base.editor_size).abs() < f32::EPSILON);
        assert!((font.line_height - base.editor_line_height).abs() < f32::EPSILON);
    }

    #[test]
    fn windows_with_different_choices_have_different_fonts() {
        let wide = FontOverrides {
            editor_family: Some("Fira Code".to_owned()),
            editor_size: Some(18.0),
            editor_line_height: Some(1.8),
            ..FontOverrides::default()
        };
        let small = FontOverrides {
            editor_family: Some("Iosevka".to_owned()),
            editor_size: Some(11.0),
            ..FontOverrides::default()
        };
        let (wide, small) = (resolve(&wide, 1.0), resolve(&small, 1.0));
        assert_eq!(wide.family, "Fira Code");
        assert_eq!(small.family, "Iosevka");
        assert!((wide.size - 18.0).abs() < f32::EPSILON);
        assert!((small.size - 11.0).abs() < f32::EPSILON);
        assert!((wide.line_height - 1.8).abs() < f32::EPSILON);
        assert!((small.line_height - base().editor_line_height).abs() < f32::EPSILON);
    }

    #[test]
    fn the_zoom_and_the_wheel_move_the_size_of_one_window_alone() {
        let choices = FontOverrides {
            editor_size: Some(14.0),
            editor_size_offset: 2.0,
            ..FontOverrides::default()
        };
        assert!((resolve(&choices, 1.0).size - 16.0).abs() < f32::EPSILON);
        assert!((resolve(&choices, 1.5).size - 24.0).abs() < 0.001);
        let untouched = FontOverrides {
            editor_size: Some(14.0),
            ..FontOverrides::default()
        };
        assert!((resolve(&untouched, 1.5).size - 21.0).abs() < 0.001);
    }

    #[test]
    fn a_generic_family_takes_the_themes_default() {
        let mut fonts = base();
        fonts.editor_family = MONOSPACE_FONT.to_owned();
        let font = EditorFont::resolve(
            &fonts,
            &FontOverrides::default(),
            1.0,
            &SharedString::from("Fallback Mono"),
        );
        let expected = PLATFORM_MONOSPACE_FONT.unwrap_or("Fallback Mono");
        assert_eq!(font.family, expected);
    }

    #[test]
    fn rows_are_whole_pixels_and_never_shorter_than_the_text() {
        let font = EditorFont {
            family: "Mono".into(),
            size: 13.0,
            line_height: 1.55,
            features: FontFeatures::default(),
        };
        assert!((font.row_height_at(1.0) - 20.0).abs() < f32::EPSILON);
        let tight = EditorFont {
            line_height: 1.0,
            ..font
        };
        assert!((tight.row_height_at(1.0) - 13.0).abs() < f32::EPSILON);
    }

    #[test]
    fn rows_fall_on_device_pixels_at_a_fractional_screen_scale() {
        let font = EditorFont {
            family: "Mono".into(),
            size: 14.3,
            line_height: 1.55,
            features: FontFeatures::default(),
        };
        for scale in [1.0_f32, 1.25, 1.5, 1.75, 2.0] {
            let height = font.row_height_at(scale);
            let device = height * scale;
            assert!((device - device.round()).abs() < 0.001, "{scale}: {device}");
            assert!(height >= font.size - 1.0 / scale);
        }
        // A scale of one rounds to whole pixels as it always did.
        assert!((font.row_height_at(1.0) - 22.0).abs() < f32::EPSILON);
        let sharp = EditorFont { size: 13.0, ..font };
        assert!((sharp.row_height_at(1.25) - 20.0).abs() < f32::EPSILON);
        // A fraction of a logical pixel is kept where the screen has pixels for it.
        assert!((sharp.row_height_at(1.5) - 20.0).abs() < f32::EPSILON);
        let tall = EditorFont {
            line_height: 1.6,
            ..sharp
        };
        assert!((tall.row_height_at(2.0) - 21.0).abs() < f32::EPSILON);
    }
}
