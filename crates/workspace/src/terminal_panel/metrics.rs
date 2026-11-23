//! The size of the terminal's text and of the cells it is laid out in.

use vireo_ui::ActiveVireoTheme as _;
use vireo_ui::gpui::component::ActiveTheme as _;
use vireo_ui::gpui::{App, SharedString, Window, font, px};

use crate::settings::Settings;

/// Line height per point of text; 13 points on 18 pixels is how the
/// terminal was drawn before its size became a setting.
const LINE_HEIGHT_RATIO: f32 = 18.0 / 13.0;
const MIN_FONT_SIZE: f32 = 6.0;
const MAX_FONT_SIZE: f32 = 72.0;

/// What the grid is drawn with.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Metrics {
    pub family: SharedString,
    pub font_size: f32,
    pub line_height: f32,
    pub cell_width: f32,
}

impl Metrics {
    /// The font and size the settings and theme ask for right now.
    pub(super) fn wanted(cx: &App) -> (SharedString, f32) {
        let configured = cx
            .try_global::<Settings>()
            .map_or(0.0, |settings| settings.terminal.font_size);
        let size = if configured > 0.0 {
            configured.clamp(MIN_FONT_SIZE, MAX_FONT_SIZE)
        } else {
            cx.vireo_theme().fonts.editor_size
        };
        (cx.theme().mono_font_family.clone(), size)
    }

    /// Measures cells of `family` at `font_size`.
    pub(super) fn measure(family: SharedString, font_size: f32, window: &Window) -> Self {
        let text_system = window.text_system();
        let font_id = text_system.resolve_font(&font(family.clone()));
        let cell_width = text_system
            .advance(font_id, px(font_size), 'M')
            .map_or(font_size * 0.6, |advance| advance.width.as_f32());
        Self {
            family,
            font_size,
            line_height: line_height(font_size),
            cell_width,
        }
    }

    /// Whether `family` at `font_size` is what these metrics were taken for.
    pub(super) fn is_for(&self, family: &SharedString, font_size: f32) -> bool {
        self.family == *family && self.font_size.to_bits() == font_size.to_bits()
    }
}

/// The height of a line of text of `font_size`.
fn line_height(font_size: f32) -> f32 {
    (font_size * LINE_HEIGHT_RATIO).round()
}

/// A cell dimension in whole pixels, as the shell is told it.
pub(super) fn cell_pixels(size: f32) -> u16 {
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "a few pixels"
    )]
    let pixels = size.round().clamp(1.0, 255.0) as u16;
    pixels
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cell_sizes_are_whole_pixels_within_range() {
        assert_eq!(cell_pixels(7.6), 8);
        assert_eq!(cell_pixels(0.0), 1);
        assert_eq!(cell_pixels(1000.0), 255);
    }

    #[test]
    fn line_height_keeps_the_classic_proportion() {
        assert!((line_height(13.0) - 18.0).abs() < f32::EPSILON);
        assert!((line_height(14.0) - 19.0).abs() < f32::EPSILON);
    }

    #[test]
    fn metrics_know_what_they_were_taken_for() {
        let metrics = Metrics {
            family: "Mono".into(),
            font_size: 14.0,
            line_height: line_height(14.0),
            cell_width: 8.0,
        };
        assert!(metrics.is_for(&"Mono".into(), 14.0));
        assert!(!metrics.is_for(&"Mono".into(), 15.0));
        assert!(!metrics.is_for(&"Other".into(), 14.0));
    }
}
