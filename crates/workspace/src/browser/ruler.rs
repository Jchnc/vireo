//! The ruler over the responsive frame.
//!
//! It is a scale of widths laid out from the frame's axis, and a mark stands where the frame's
//! edge would be at that width, so the edges move along a ruler that stays where it is and a
//! drag that sticks to a breakpoint sticks to its mark. Under the ticks run the bands between the
//! breakpoints, the way a media query bar names them; a click on one sets the frame's width.
//!
//! The ticks are painted in one pass rather than built as elements, since a ruler that is a
//! thousand pixels wide has hundreds of them and is repainted at every step of a drag.

use std::cell::RefCell;
use std::rc::Rc;

use vireo_ui::ActiveVireoTheme as _;
use vireo_ui::gpui::component::{ActiveTheme as _, Theme};
use vireo_ui::gpui::{
    AnyElement, App, Bounds, Context, Hsla, InteractiveElement as _, IntoElement,
    ParentElement as _, Pixels, ShapedLine, SharedString, StatefulInteractiveElement as _,
    Styled as _, TextAlign, TextRun, Window, canvas, div, fill, font, point, px, size,
};
use vireo_ui::tip::{Tip, Tipped};
use vireo_ui::zoom::{crisp, hairline, snap as snap_to_pixels, zoomed};
use vireo_webview::device::{self, Band, Frame, Weight};

use super::BrowserView;
use super::page::placement;

/// Height of the ruler.
pub(super) const HEIGHT: f32 = 36.0;
/// Where the bands start, and how tall they are.
const BANDS_TOP: f32 = 3.0;
const BAND_HEIGHT: f32 = 11.0;
/// How tall the ticks are: at a number, between two numbers, and the finest.
const TICKS: [f32; 3] = [7.0, 5.0, 3.0];
/// The size of the numbers and of the line they stand in.
const NUMBER_SIZE: f32 = 9.0;
const NUMBER_LINE: f32 = 10.0;
/// The space between a number and the tick under it.
const NUMBER_GAP: f32 = 2.0;
/// The type of the bands, in pixels.
const BAND_TEXT: f32 = 9.5;
/// How thick the bar under the frame's width is, and how tall its end caps are.
const SPAN: f32 = 2.0;
const CAP: f32 = 9.0;
/// The least a band is wide for it to be drawn, in pixels.
const BAND_LEAST: f32 = 3.0;
/// The space kept between a band and its neighbour, and between the last one and the edge.
const BAND_GAP: f32 = 1.0;

/// The colors the ruler is drawn in.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Tones {
    /// The marks beyond the frame.
    faint: Hsla,
    /// The marks within the frame's width.
    strong: Hsla,
    /// The frame's own width.
    accent: Hsla,
}

/// The numbers of the ruler, shaped once and kept for as long as they look the same, since the
/// ruler is painted at every step of a drag and its numbers are the same step after step.
#[derive(Default)]
pub(super) struct Numbers {
    look: Option<(Tones, Pixels, SharedString)>,
    lines: Vec<((u32, bool), ShapedLine)>,
}

impl Numbers {
    /// The number `width`, shaped in the look of a mark inside the frame or beyond it.
    fn line(
        &mut self,
        (width, inside): (u32, bool),
        look: (Tones, Pixels, &SharedString),
        window: &Window,
    ) -> &ShapedLine {
        let (tones, size, family) = look;
        if self
            .look
            .as_ref()
            .is_none_or(|(known, big, name)| (known, big, name) != (&tones, &size, family))
        {
            self.look = Some((tones, size, family.clone()));
            self.lines.clear();
        }
        let at = if let Some(at) = self
            .lines
            .iter()
            .position(|(key, _)| *key == (width, inside))
        {
            at
        } else {
            let text = width.to_string();
            let run = TextRun {
                len: text.len(),
                font: font(family.clone()),
                color: if inside { tones.strong } else { tones.faint },
                background_color: None,
                underline: None,
                strikethrough: None,
            };
            let line = window
                .text_system()
                .shape_line(text.into(), size, &[run], None);
            self.lines.push(((width, inside), line));
            self.lines.len() - 1
        };
        &self.lines[at].1
    }
}

/// What painting the ticks needs.
struct Ticks {
    zoom: f64,
    /// The frame's width, in CSS pixels.
    frame: u32,
    tones: Tones,
    family: SharedString,
    numbers: Rc<RefCell<Numbers>>,
}

/// The pixels of a length of the ruler, which is a few thousand at most.
#[allow(clippy::cast_possible_truncation)]
fn narrow(value: f64) -> f32 {
    value as f32
}

impl Ticks {
    /// Paints the ticks, their numbers and the bar under the frame's width in `bounds`.
    fn paint(&self, bounds: Bounds<Pixels>, window: &mut Window, cx: &mut App) {
        // Lines are a device pixel wide and start and end on one, so they stay sharp.
        let snap = |value: f32| snap_to_pixels(px(value)).as_f32();
        let hair = hairline();
        let (left, width) = (f32::from(bounds.origin.x), f32::from(bounds.size.width));
        let bottom = f32::from(bounds.origin.y + bounds.size.height);
        let axis = left + width / 2.0;
        // A frame that is cut to the space is no wider on the ruler than the space.
        let edge = device::offset_of(self.frame, self.zoom).min(f64::from(width) / 2.0);
        let line = |x: f32, from: f32, to: f32, color: Hsla, window: &mut Window| {
            let (from, to) = (snap(from), snap(to));
            let bounds = Bounds::new(point(px(snap(x)), px(from)), size(hair, px(to - from)));
            window.paint_quad(fill(bounds, color));
        };
        let number_size = zoomed(NUMBER_SIZE);
        let number_top = bottom - zoomed(TICKS[0]).as_f32() - zoomed(NUMBER_GAP).as_f32();
        let number_top = number_top - zoomed(NUMBER_LINE).as_f32();
        let mut numbers = self.numbers.borrow_mut();
        let reach = f64::from(width) / 2.0 - 1.0;
        for mark in device::marks(reach, self.zoom) {
            let tall = crisp(
                TICKS[match mark.weight {
                    Weight::Label => 0,
                    Weight::Half => 1,
                    Weight::Fine => 2,
                }],
            )
            .as_f32();
            // A mark at the frame's edge is inside it, whichever way the rounding went.
            let inside = mark.offset <= edge + 0.5;
            let color = if inside {
                self.tones.strong
            } else {
                self.tones.faint
            };
            let sides: &[f32] = if mark.width == 0 {
                &[0.0]
            } else {
                &[-1.0, 1.0]
            };
            for side in sides {
                let x = axis + side * narrow(mark.offset);
                line(x, bottom - tall, bottom, color, window);
                // The numbers are on the right only: a second set the other way would double the
                // text of a ruler that is read in one direction.
                if mark.weight == Weight::Label && mark.width > 0 && *side > 0.0 {
                    let shaped = numbers.line(
                        (mark.width, inside),
                        (self.tones, number_size, &self.family),
                        window,
                    );
                    let half = f32::from(shaped.width) / 2.0;
                    if x - half >= left && x + half <= left + width {
                        let origin = point(px(x - half), px(number_top));
                        let _ = shaped.paint(
                            origin,
                            zoomed(NUMBER_LINE),
                            TextAlign::Left,
                            None,
                            window,
                            cx,
                        );
                    }
                }
            }
        }
        // The frame's width: a bar between its edges, capped at both ends.
        let edge = narrow(edge);
        let thick = crisp(SPAN).as_f32();
        let (start, end) = (snap(axis - edge), snap(axis + edge));
        let span = Bounds::new(
            point(px(start), px(snap(bottom - thick))),
            size(px(end - start), px(thick)),
        );
        window.paint_quad(fill(span, self.tones.accent));
        for side in [-1.0, 1.0] {
            line(
                axis + side * edge,
                bottom - crisp(CAP).as_f32(),
                bottom,
                self.tones.accent,
                window,
            );
        }
    }
}

/// One band of the media query bar, as it stands for a zoom and a width of the ruler.
#[derive(Clone)]
struct Slot {
    band: Band,
    left: f32,
    width: f32,
    /// What is written in it, when it is wide enough for anything.
    label: Option<SharedString>,
    tip: Tip,
}

/// The bands for a zoom and a width of the ruler, which do not change while the frame is resized.
#[derive(Default)]
pub(super) struct Bands {
    key: Option<(u32, u64)>,
    slots: Vec<Slot>,
}

impl Bands {
    /// The slots of the bands for `zoom` in a ruler `space` pixels wide.
    fn slots(&mut self, zoom: f64, space: f32) -> &[Slot] {
        // The ruler's width in whole pixels and the zoom's bits say whether anything moved.
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let key = (space.max(0.0).round() as u32, zoom.to_bits());
        if self.key != Some(key) {
            self.key = Some(key);
            self.slots = layout(zoom, space);
        }
        &self.slots
    }
}

/// Where the bands go in a ruler `space` pixels wide: right of the axis, where the numbers are
/// read, and none that would be too narrow to see or that starts past the end.
fn layout(zoom: f64, space: f32) -> Vec<Slot> {
    let reach = f64::from(space) / 2.0 - f64::from(BAND_GAP);
    let axis = space / 2.0;
    let mut slots = Vec::new();
    for band in device::bands() {
        let (near, far) = band.edges(zoom, reach);
        let (near, far) = (narrow(near), narrow(far));
        let wide = far - near - 2.0 * BAND_GAP;
        if wide < BAND_LEAST {
            continue;
        }
        let label = band
            .label(f64::from(wide - 6.0), f64::from(BAND_TEXT))
            .map(SharedString::from);
        let tip = Tip::new(band.name()).detail(format!("Click to resize to {} px", band.snap()));
        slots.push(Slot {
            band,
            left: axis + near + BAND_GAP,
            width: wide,
            label,
            tip,
        });
    }
    slots
}

/// What a band is drawn in.
fn band_look(active: bool, theme: &Theme) -> (Hsla, Hsla, Hsla) {
    let (rest, hover) = (
        theme.muted_foreground.opacity(0.1),
        theme.muted_foreground.opacity(0.2),
    );
    if active {
        (theme.ring.opacity(0.2), theme.ring.opacity(0.3), theme.ring)
    } else {
        (rest, hover, theme.muted_foreground)
    }
}

impl BrowserView {
    /// The ruler over the frame: the media query bands, the ticks, and, while the frame is
    /// dragged, its size.
    pub(super) fn render_ruler(&self, frame: &Frame, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let desk = vireo_ui::color(cx.vireo_theme().colors.sidebar_background);
        let space = self.paint.space.get();
        let zoom = placement(frame, space).zoom;
        let width = frame.size().0;
        let tones = Tones {
            faint: theme.muted_foreground.opacity(0.6),
            strong: theme.foreground.opacity(0.8),
            accent: theme.ring,
        };
        let ticks = Ticks {
            zoom,
            frame: width,
            tones,
            family: theme.mono_font_family.clone(),
            numbers: self.paint.numbers.clone(),
        };
        let bands = self.bands_row(width, (zoom, space.0), &theme, cx);
        let readout = self
            .drag
            .is_some()
            .then(|| Self::readout(frame, zoom, space.0, &theme));
        div()
            .id("browser-ruler")
            .relative()
            .flex_none()
            .w_full()
            .h(crisp(HEIGHT))
            .bg(desk)
            .child(
                canvas(
                    |_, _, _| (),
                    move |bounds, (), window, cx| ticks.paint(bounds, window, cx),
                )
                .absolute()
                .size_full(),
            )
            .children(bands)
            .children(readout)
            .into_any_element()
    }

    /// The bands that the media queries of a page would cut the widths into.
    fn bands_row(
        &self,
        frame_width: u32,
        (zoom, space): (f64, f32),
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        if !self.show_bands || space <= 0.0 {
            return Vec::new();
        }
        let mut memo = self.paint.bands.borrow_mut();
        memo.slots(zoom, space)
            .iter()
            .enumerate()
            .map(|(index, slot)| {
                let (rest, hover, text) = band_look(slot.band.holds(frame_width), theme);
                let id = ("browser-band", index);
                let snap = slot.band.snap();
                let band = div()
                    .id(id)
                    .absolute()
                    .top(crisp(BANDS_TOP))
                    .left(snap_to_pixels(px(slot.left)))
                    .w(snap_to_pixels(px(slot.width)))
                    .h(crisp(BAND_HEIGHT))
                    .flex()
                    .items_center()
                    .justify_center()
                    .overflow_hidden()
                    .rounded(zoomed(3.0))
                    .cursor_pointer()
                    .bg(rest)
                    .text_size(zoomed(BAND_TEXT))
                    .text_color(text)
                    .hover(move |style| style.bg(hover))
                    .children(slot.label.clone())
                    .on_click(cx.listener(move |this, _, _, cx| this.snap_width(snap, cx)));
                Tipped::new(id, slot.tip.clone(), band).into_any_element()
            })
            .collect()
    }

    /// The frame's size while it is dragged, in a chip over the ruler at the frame's right edge.
    fn readout(frame: &Frame, zoom: f64, space: f32, theme: &Theme) -> AnyElement {
        let text = device::size_text(frame.size());
        let text = if zoom < 0.995 {
            format!("{text} \u{b7} {}%", (zoom * 100.0).round())
        } else {
            text
        };
        // The chip is as wide as its text, which is about as wide as digits are, and is kept
        // within the ruler.
        let chars = f32::from(u16::try_from(text.chars().count()).unwrap_or(u16::MAX));
        let wide = chars * 0.6 * BAND_TEXT + 14.0;
        let edge = narrow(device::offset_of(frame.size().0, zoom));
        let left = (space / 2.0 + edge - wide / 2.0).clamp(2.0, (space - wide - 2.0).max(2.0));
        div()
            .absolute()
            .top(crisp(BANDS_TOP - 1.0))
            .left(px(left))
            .w(px(wide))
            .h(crisp(BAND_HEIGHT + 2.0))
            .flex()
            .items_center()
            .justify_center()
            .rounded(zoomed(4.0))
            .bg(theme.foreground)
            .text_color(theme.background)
            .text_size(zoomed(BAND_TEXT))
            .child(text)
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_bands_run_right_from_the_axis_without_gaps_in_between() {
        let slots = layout(1.0, 1000.0);
        assert!(!slots.is_empty());
        // The first starts at the axis, and each starts where the one before ends, a gap apart.
        assert!((slots[0].left - (500.0 + BAND_GAP)).abs() < 1e-3);
        for pair in slots.windows(2) {
            let end = pair[0].left + pair[0].width + BAND_GAP;
            assert!((end - (pair[1].left - BAND_GAP)).abs() < 1e-3, "{end}");
        }
    }

    #[test]
    fn bands_that_would_be_too_narrow_or_start_past_the_end_are_left_out() {
        let seen = |zoom, space| -> Vec<Band> {
            layout(zoom, space).iter().map(|slot| slot.band).collect()
        };
        let all = seen(1.0, 4000.0);
        assert_eq!(all.len(), device::bands().count());
        let narrow = seen(0.25, 300.0);
        assert!(narrow.len() < all.len());
        let small = seen(1.0, 420.0);
        assert!(
            small
                .iter()
                .all(|band| device::offset_of(band.from, 1.0) < 210.0)
        );
        assert!(small.len() < all.len());
    }

    #[test]
    fn a_band_is_written_only_as_far_as_it_fits() {
        let slots = layout(1.0, 1000.0);
        let label = |from: u32| {
            slots
                .iter()
                .find(|slot| slot.band.from == from)
                .and_then(|slot| slot.label.clone())
        };
        // The band over 375 to 768 is wide enough to say its range, and the one over 320 to 375
        // is only wide enough for its end.
        assert_eq!(label(375).as_deref(), Some("375\u{2013}768"));
        assert_eq!(label(320).as_deref(), Some("375"));
    }

    #[test]
    fn the_layout_is_only_worked_out_again_when_the_zoom_or_the_width_changes() {
        let mut bands = Bands::default();
        let first = bands.slots(1.0, 1000.0).len();
        let key = bands.key;
        // A frame that is resized leaves both alone.
        assert_eq!(bands.slots(1.0, 1000.0).len(), first);
        assert_eq!(bands.key, key);
        bands.slots(0.5, 1000.0);
        assert_ne!(bands.key, key);
    }
}
