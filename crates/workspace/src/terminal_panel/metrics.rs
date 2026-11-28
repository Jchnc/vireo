//! The size of the terminal's text and of the cells it is laid out in.
//!
//! Every size here is in pixels of the screen, at the zoom now: the font of the editors comes
//! zoomed, the size a setting asks for is zoomed here, and nothing is zoomed again where the grid
//! is drawn. The edges of what is drawn over the cells fall on device pixels, which at a zoom of
//! 1.1 or a screen scale of 1.25 are not the pixels of the layout.

use vireo_ui::gpui::{App, SharedString, Window, font, px};
use vireo_ui::zoom;

/// Line height per point of text; 13 points on 18 pixels is how the
/// terminal was drawn before its size became a setting.
const LINE_HEIGHT_RATIO: f32 = 18.0 / 13.0;
const MIN_FONT_SIZE: f32 = 6.0;
const MAX_FONT_SIZE: f32 = 72.0;

/// A rectangle laid over the grid, in pixels from its top left corner.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Span {
    pub left: f32,
    pub top: f32,
    pub width: f32,
    pub height: f32,
}

/// What the grid is drawn with.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Metrics {
    pub family: SharedString,
    pub font_size: f32,
    pub line_height: f32,
    pub cell_width: f32,
    /// The scale of the screen the lines were rounded for.
    scale: f32,
}

impl Metrics {
    /// The font and size the editors of `window` and the terminal's `configured`
    /// font size, 0 for the editor's, ask for right now.
    pub(super) fn wanted(configured: f32, window: &Window, cx: &App) -> (SharedString, f32) {
        let editor_font = vireo_ui::editor_font(window, cx);
        let size = if configured > 0.0 {
            configured.clamp(MIN_FONT_SIZE, MAX_FONT_SIZE) * zoom::factor()
        } else {
            editor_font.size
        };
        (editor_font.family, size)
    }

    /// Measures cells of `family` at `font_size`.
    pub(super) fn measure(family: SharedString, font_size: f32, window: &Window) -> Self {
        let text_system = window.text_system();
        let font_id = text_system.resolve_font(&font(family.clone()));
        let cell_width = text_system
            .advance(font_id, px(font_size), 'M')
            .map_or(font_size * 0.6, |advance| advance.width.as_f32());
        let scale = zoom::screen_scale();
        Self {
            family,
            font_size,
            line_height: line_height(font_size, scale),
            cell_width,
            scale,
        }
    }

    /// The box of `columns` cells starting at `column` of `line`. Its edges are put on device
    /// pixels one by one, so that two boxes that touch still do and none is blurred.
    pub(super) fn cells(&self, line: f32, column: f32, columns: f32) -> Span {
        let snap = |value: f32| snap_to(value, self.scale);
        let (left, right) = (
            snap(column * self.cell_width),
            snap((column + columns) * self.cell_width),
        );
        let (top, bottom) = (
            snap(line * self.line_height),
            snap((line + 1.0) * self.line_height),
        );
        Span {
            left,
            top,
            width: right - left,
            height: bottom - top,
        }
    }

    /// Whether `family` at `font_size` on this screen is what these metrics were taken for.
    pub(super) fn is_for(&self, family: &SharedString, font_size: f32) -> bool {
        self.family == *family
            && self.font_size.to_bits() == font_size.to_bits()
            && self.scale.to_bits() == zoom::screen_scale().to_bits()
    }
}

/// `value` pixels moved to the nearest whole device pixel on a screen of `scale`.
fn snap_to(value: f32, scale: f32) -> f32 {
    (value * scale).round() / scale
}

/// The height of a line of text of `font_size` on a screen of `scale`: a whole number of device
/// pixels, so that the lines and what is painted behind them stay aligned.
fn line_height(font_size: f32, scale: f32) -> f32 {
    snap_to(font_size * LINE_HEIGHT_RATIO, scale)
}

/// A cell dimension of `size` pixels as the device pixels of the screen it is on, which is how
/// the shell is told it.
pub(super) fn cell_pixels(size: f32) -> u16 {
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "a few pixels"
    )]
    let pixels = (size * zoom::screen_scale()).round().clamp(1.0, 255.0) as u16;
    pixels
}

#[cfg(test)]
mod tests {
    use super::*;

    fn metrics(scale: f32) -> Metrics {
        Metrics {
            family: "Mono".into(),
            font_size: 14.0,
            line_height: line_height(14.0, scale),
            cell_width: 8.4,
            scale,
        }
    }

    fn on_device_pixel(value: f32, scale: f32) -> bool {
        let device = value * scale;
        (device - device.round()).abs() < 1e-3
    }

    #[test]
    fn line_height_keeps_the_classic_proportion() {
        assert!((line_height(13.0, 1.0) - 18.0).abs() < f32::EPSILON);
        assert!((line_height(14.0, 1.0) - 19.0).abs() < f32::EPSILON);
    }

    #[test]
    fn a_line_fills_whole_device_pixels_at_any_screen_scale() {
        for scale in [1.0, 1.25, 1.5, 2.0] {
            for size in [11.0, 13.0, 14.5, 19.5, 21.0] {
                let height = line_height(size, scale);
                assert!(
                    on_device_pixel(height, scale),
                    "{size} at {scale}: {height}"
                );
            }
        }
    }

    #[test]
    fn what_is_laid_over_cells_has_its_edges_on_device_pixels_and_touches_its_neighbor() {
        for scale in [1.0, 1.25, 1.5] {
            let grid = metrics(scale);
            for column in 0..40_u16 {
                let (here, next) = (
                    grid.cells(3.0, f32::from(column), 1.0),
                    grid.cells(3.0, f32::from(column) + 1.0, 1.0),
                );
                for edge in [
                    here.left,
                    here.top,
                    here.left + here.width,
                    here.top + here.height,
                ] {
                    assert!(on_device_pixel(edge, scale), "{edge} at {scale}");
                }
                assert!((here.left + here.width - next.left).abs() < 1e-3);
            }
            // A line is as tall as the next one is far down.
            let (a, b) = (grid.cells(4.0, 0.0, 1.0), grid.cells(5.0, 0.0, 1.0));
            assert!((a.top + a.height - b.top).abs() < 1e-3);
        }
    }

    // The screen scale is global, so one test holds it while it checks what depends on it.
    #[test]
    fn the_screen_scale_decides_what_the_shell_is_told_and_when_metrics_are_taken_again() {
        zoom::set_screen_scale(1.0);
        assert_eq!(cell_pixels(7.6), 8);
        assert_eq!(cell_pixels(0.0), 1);
        assert_eq!(cell_pixels(1000.0), 255);
        let grid = metrics(1.0);
        assert!(grid.is_for(&"Mono".into(), 14.0));
        assert!(!grid.is_for(&"Mono".into(), 15.0));
        assert!(!grid.is_for(&"Other".into(), 14.0));
        // Moving to another screen has the lines rounded again.
        zoom::set_screen_scale(1.25);
        assert_eq!(cell_pixels(8.0), 10);
        assert!(!grid.is_for(&"Mono".into(), 14.0));
        zoom::set_screen_scale(1.0);
    }
}
