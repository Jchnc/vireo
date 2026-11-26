//! Painting the elements of a drawing, in the order they are stacked.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, OnceLock};

use vireo_scratchpad::{Element, HATCH_WIDTH, Pt, Seg, Shape, TINT_ALPHA, simplify, text_extent};
use vireo_ui::gpui::component::{ActiveTheme as _, Theme};
use vireo_ui::gpui::{
    App, Bounds, Hsla, Path, PathBuilder, Pixels, Point, Window, point, px, size,
};

use super::pictures::Pictures;
use super::text::{Align, Block, paint_lines};
use super::{Frame, ink_color};

/// The most elements tessellated on one frame while the zoom catches up.
const BUDGET: usize = 300;
/// The finest and coarsest scale triangles are made at.
const SCALES: (f32, f32) = (0.0625, 16.0);
/// How many elements the cache may hold beyond those on the canvas, before it is swept.
const SLACK: usize = 256;
/// How far a line may stray from the drawing when it is thinned for a scale, in pixels at that
/// scale: a fraction of a pixel, which nobody sees, and which spares a zoomed out drawing the
/// tens of thousands of triangles that a hundred strokes of sixty points each would have.
const THINNING: f32 = 0.35;

/// The triangles an element is drawn with, each part of it apart, at `scale` pixels to a canvas
/// unit with the canvas origin at zero.
struct Made {
    scale: f32,
    line: Option<Path<Pixels>>,
    solid: Option<Path<Pixels>>,
    tint: Option<Path<Pixels>>,
    hatch: Option<Path<Pixels>>,
    /// The letters of words that are turned, which a window cannot draw turned itself.
    words: Option<Path<Pixels>>,
}

/// What an element has been tessellated into.
struct Cached {
    /// The box of the element, in canvas units.
    bounds: (Pt, Pt),
    made: Option<Made>,
}

/// The triangles of the elements of one drawing.
#[derive(Default)]
pub(in crate::scratchpad) struct Tessellations {
    cached: HashMap<u64, Cached>,
}

/// What is happening to the elements at the moment, which is shown before the drawing itself
/// is changed.
pub(in crate::scratchpad) struct Live<'a> {
    /// The elements, by key, that are being moved, by how much in canvas units, and whether
    /// they are copied, which leaves the ones that are moved where they are.
    pub moving: Option<(&'a HashSet<u64>, Pt, bool)>,
    /// What is painted in place of an element, by its name: what it is becoming, or nothing
    /// for an element that is hidden.
    pub standing_in: &'a HashMap<u64, Option<Element>>,
}

/// The font that words are drawn from when they are turned, read once: the same file a picture
/// of the drawing takes its text from.
fn outline_font() -> Option<&'static [u8]> {
    static FONT: OnceLock<Option<Vec<u8>>> = OnceLock::new();
    FONT.get_or_init(|| {
        vireo_platform::system_font_file().and_then(|file| std::fs::read(file).ok())
    })
    .as_deref()
}

/// Whether the words of the element are drawn from outlines rather than as text: they are turned,
/// and there is a font to take the outlines from.
fn drawn_as_outlines(element: &Element) -> bool {
    element.angle.abs() > 1e-4
        && (matches!(element.shape, Shape::Text { .. }) || !element.label.is_empty())
        && outline_font().is_some()
}

/// The scale to make triangles at for a zoom: the power of two nearest to it.
fn scale_for(zoom: f32) -> f32 {
    2.0_f32.powf(zoom.log2().round()).clamp(SCALES.0, SCALES.1)
}

fn at_scale(p: Pt, scale: f32) -> Point<Pixels> {
    point(px(p[0] * scale), px(p[1] * scale))
}

fn add_segs(builder: &mut PathBuilder, segs: &[Seg], scale: f32) {
    for seg in segs {
        match *seg {
            Seg::Move(p) => builder.move_to(at_scale(p, scale)),
            Seg::Line(p) => builder.line_to(at_scale(p, scale)),
            Seg::Cubic(a, b, p) => {
                builder.cubic_bezier_to(at_scale(p, scale), at_scale(a, scale), at_scale(b, scale));
            }
            Seg::Close => builder.close(),
        }
    }
}

fn stroked(segs: &[Seg], width: f32, dash: Option<[f32; 2]>, scale: f32) -> Option<Path<Pixels>> {
    if segs.is_empty() {
        return None;
    }
    let mut builder = PathBuilder::stroke(px((width * scale).max(0.5)));
    if let Some([on, off]) = dash {
        builder = builder.dash_array(&[px(on * scale), px(off * scale)]);
    }
    add_segs(&mut builder, segs, scale);
    builder.build().ok()
}

fn filled(segs: &[Seg], scale: f32) -> Option<Path<Pixels>> {
    if segs.is_empty() {
        return None;
    }
    let mut builder = PathBuilder::fill();
    add_segs(&mut builder, segs, scale);
    builder.build().ok()
}

impl Made {
    /// The triangles of `element` at `scale`.
    fn build(element: &Element, scale: f32) -> Self {
        let mut parts = element.parts();
        // A freehand line is thinned to what the scale can show.
        if let Shape::Stroke { points } = &element.shape
            && !parts.line.is_empty()
        {
            let thinned = simplify(points, THINNING / scale);
            parts.line = thinned
                .iter()
                .enumerate()
                .map(|(at, p)| {
                    if at == 0 {
                        Seg::Move(*p)
                    } else {
                        Seg::Line(*p)
                    }
                })
                .collect();
        }
        Self {
            scale,
            line: stroked(
                &parts.line,
                element.width,
                element.dash.pattern(element.width),
                scale,
            ),
            solid: filled(&parts.solid, scale),
            tint: filled(&parts.tint, scale),
            hatch: stroked(&parts.hatch, HATCH_WIDTH, None, scale),
            words: outline_font()
                .filter(|_| drawn_as_outlines(element))
                .and_then(|font| filled(&element.words_outline(font), scale)),
        }
    }

    fn paint(&self, window: &mut Window, element: &Element, frame: &Frame, theme: &Theme) {
        let ink = ink_color(element.ink, theme).opacity(element.opacity);
        let fill = ink_color(element.fill_ink, theme);
        let parts = [
            (&self.tint, fill.opacity(TINT_ALPHA * element.opacity)),
            (&self.hatch, fill.opacity(element.opacity)),
            (&self.line, ink),
            (&self.solid, ink),
            (&self.words, ink),
        ];
        for (path, color) in parts {
            if let Some(path) = path {
                paint_path(window, path, self.scale, frame, color);
            }
        }
    }
}

/// Paints triangles made at `scale`, moved to where the frame puts them.
fn paint_path(window: &mut Window, path: &Path<Pixels>, scale: f32, frame: &Frame, color: Hsla) {
    let k = frame.zoom / scale;
    let shift = frame.to_window([0.0, 0.0]);
    let mut moved = path.clone();
    for vertex in &mut moved.vertices {
        vertex.xy_position = point(
            vertex.xy_position.x * k + shift.x,
            vertex.xy_position.y * k + shift.y,
        );
    }
    moved.bounds = Bounds {
        origin: point(
            path.bounds.origin.x * k + shift.x,
            path.bounds.origin.y * k + shift.y,
        ),
        size: size(path.bounds.size.width * k, path.bounds.size.height * k),
    };
    window.paint_path(moved, color);
}

/// What is the same for every element of a frame of painting.
struct Pass {
    theme: Theme,
    view: Bounds<Pixels>,
    /// The scale triangles ought to be made at.
    wanted: f32,
    /// How many elements have been tessellated on this frame.
    remade: usize,
    /// Whether every element has the triangles it should.
    settled: bool,
}

impl Pass {
    /// Whether the canvas box `min`–`max` is outside the window.
    fn off_screen(&self, frame: &Frame, (min, max): (Pt, Pt)) -> bool {
        let (a, b) = (
            to_local(frame, min, self.view),
            to_local(frame, max, self.view),
        );
        let size = [
            self.view.size.width.as_f32(),
            self.view.size.height.as_f32(),
        ];
        b[0] < 0.0 || b[1] < 0.0 || a[0] > size[0] || a[1] > size[1]
    }

    /// Whether the box is less than a pixel across, which is not worth the triangles.
    fn speck(frame: &Frame, (min, max): (Pt, Pt)) -> bool {
        ((max[0] - min[0]).max(max[1] - min[1])) * frame.zoom < 0.5
    }
}

/// The place of a canvas point in the canvas element, in pixels.
fn to_local(frame: &Frame, p: Pt, view: Bounds<Pixels>) -> Pt {
    let at = frame.to_window(p);
    [
        (at.x - view.origin.x).as_f32(),
        (at.y - view.origin.y).as_f32(),
    ]
}

impl Tessellations {
    /// Forgets the elements that are no longer in the drawing, once there are enough of them to
    /// matter.
    pub(in crate::scratchpad) fn sweep(&mut self, elements: &[Arc<Element>]) {
        if self.cached.len() > elements.len() + SLACK {
            let alive: HashSet<u64> = elements.iter().map(|e| e.id).collect();
            self.cached.retain(|id, _| alive.contains(id));
        }
    }

    /// Paints one element that is not kept, such as the line being drawn or a sample in a
    /// button.
    pub(in crate::scratchpad) fn paint_once(
        window: &mut Window,
        cx: &mut App,
        element: &Element,
        frame: Frame,
    ) {
        let theme = cx.theme().clone();
        let made = Made::build(element, scale_for(frame.zoom));
        made.paint(window, element, &frame, &theme);
        paint_words(window, cx, element, &frame, &theme);
    }
}

/// Paints the text of an element: all of a text element, the label of a shape.
fn paint_words(window: &mut Window, cx: &mut App, element: &Element, frame: &Frame, theme: &Theme) {
    if drawn_as_outlines(element) {
        return;
    }
    let color = ink_color(element.ink, theme).opacity(element.opacity);
    match &element.shape {
        Shape::Text { at, text, size } => {
            let extent = text_extent(text, *size);
            let block = Block {
                text,
                at: frame.to_window(*at),
                size: px(size * frame.zoom),
                width: px(extent[0] * frame.zoom),
                align: Align::Left,
                color,
            };
            paint_lines(window, cx, &block);
        }
        _ if !element.label.is_empty() => {
            let Some(middle) = element.middle() else {
                return;
            };
            let extent = text_extent(&element.label, element.label_size);
            let top_left =
                frame.to_window([middle[0] - extent[0] / 2.0, middle[1] - extent[1] / 2.0]);
            let block = Block {
                text: &element.label,
                at: top_left,
                size: px(element.label_size * frame.zoom),
                width: px(extent[0] * frame.zoom),
                align: Align::Center,
                color,
            };
            paint_lines(window, cx, &block);
        }
        _ => {}
    }
}

/// Paints the elements that can be seen, in the order they are stacked. Returns whether some
/// are still drawn with triangles of another scale than they should have, for another frame to
/// settle.
#[allow(
    clippy::too_many_arguments,
    reason = "everything a frame is painted from"
)]
pub(in crate::scratchpad) fn paint_scene(
    window: &mut Window,
    cx: &mut App,
    tessellations: &mut Tessellations,
    pictures: &mut Pictures,
    elements: &[Arc<Element>],
    frame: Frame,
    view: Bounds<Pixels>,
    live: &Live<'_>,
) -> bool {
    tessellations.sweep(elements);
    let mut pass = Pass {
        theme: cx.theme().clone(),
        view,
        wanted: scale_for(frame.zoom),
        remade: 0,
        settled: true,
    };
    let mut on_canvas = HashSet::new();
    for element in elements {
        if let Shape::Image { file, .. } = &element.shape {
            on_canvas.insert(file.as_str());
        }
        let (shown, kept): (&Element, bool) = match live.standing_in.get(&element.id) {
            Some(Some(other)) => (other, false),
            Some(None) => continue,
            None => (element, true),
        };
        let moved = live.moving.filter(|(keys, ..)| keys.contains(&element.key));
        let frames = match moved {
            Some((_, delta, true)) => [Some(frame), Some(frame.shifted(delta))],
            Some((_, delta, false)) => [Some(frame.shifted(delta)), None],
            None => [Some(frame), None],
        };
        for frame in frames.into_iter().flatten() {
            paint_element(
                window,
                cx,
                &mut pass,
                tessellations,
                pictures,
                shown,
                &frame,
                kept,
            );
        }
    }
    pictures.sweep(window, &on_canvas);
    pass.settled
}

#[allow(
    clippy::too_many_arguments,
    reason = "everything an element is painted from"
)]
fn paint_element(
    window: &mut Window,
    cx: &mut App,
    pass: &mut Pass,
    tessellations: &mut Tessellations,
    pictures: &Pictures,
    element: &Element,
    frame: &Frame,
    kept: bool,
) {
    let cached = kept.then(|| {
        tessellations
            .cached
            .entry(element.id)
            .or_insert_with(|| Cached {
                bounds: element.bounds(),
                made: None,
            })
    });
    let bounds = cached
        .as_ref()
        .map_or_else(|| element.bounds(), |c| c.bounds);
    let words = matches!(element.shape, Shape::Text { .. });
    if pass.off_screen(frame, bounds) || (!words && Pass::speck(frame, bounds)) {
        return;
    }
    if let Shape::Image { file, .. } = &element.shape
        && let Some(shape) = element.frame()
    {
        pictures.paint(window, cx, file, &shape, *frame);
        return;
    }
    match cached {
        Some(cached) => {
            let stale = cached
                .made
                .as_ref()
                .is_none_or(|made| (made.scale - pass.wanted).abs() > f32::EPSILON);
            if stale && pass.remade < BUDGET {
                pass.remade += 1;
                cached.made = Some(Made::build(element, pass.wanted));
            } else if stale {
                pass.settled = false;
            }
            if let Some(made) = &cached.made {
                made.paint(window, element, frame, &pass.theme);
            }
        }
        None => Made::build(element, pass.wanted).paint(window, element, frame, &pass.theme),
    }
    paint_words(window, cx, element, frame, &pass.theme);
}
