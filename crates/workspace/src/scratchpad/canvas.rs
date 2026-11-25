//! Painting a drawing: each element is tessellated once and moved to its place on every frame.
//!
//! Tessellating a line is what costs, not drawing it, so an element keeps the triangles it was
//! tessellated into. They are made at a scale of their own (a power of two near the zoom) and
//! scaled and translated to the window as they are painted, which is a pass over their
//! vertices. Elements that are off the window are not touched, and when the zoom moves far
//! enough to call for finer triangles only so many are made on one frame, the others keep the
//! ones they have until a later frame, so zooming through a drawing with thousands of strokes
//! does not stall.

use std::collections::HashMap;
use std::sync::Arc;

use vireo_scratchpad::{Element, Ink, Pt, STROKE_WIDTH, Shape, arrow_head, simplify};
use vireo_ui::gpui::component::{ActiveTheme as _, Theme};
use vireo_ui::gpui::{
    App, BorderStyle, Bounds, Corners, Edges, Hsla, Path, PathBuilder, Pixels, Point, TextAlign,
    TextRun, Window, font, point, px, quad, size,
};

/// The most elements tessellated on one frame while the zoom catches up.
const BUDGET: usize = 300;
/// The finest and coarsest scale triangles are made at.
const SCALES: (f32, f32) = (0.0625, 16.0);
/// How many elements the cache may hold beyond those on the canvas, before it is swept.
const SLACK: usize = 256;

/// What an element has been tessellated into.
struct Cached {
    /// The box of the element, in canvas units.
    bounds: (Pt, Pt),
    /// The triangles, at `scale` pixels to a canvas unit with the canvas origin at zero.
    path: Option<(f32, Path<Pixels>)>,
}

/// The triangles of the elements of one drawing.
#[derive(Default)]
pub(super) struct Tessellations {
    cached: HashMap<u64, Cached>,
}

/// A color of the theme for an ink.
pub(super) fn ink_color(ink: Ink, theme: &Theme) -> Hsla {
    match ink {
        Ink::Ink => theme.foreground,
        Ink::Red => theme.red,
        Ink::Amber => theme.yellow,
        Ink::Green => theme.green,
        Ink::Blue => theme.blue,
        Ink::Violet => theme.magenta,
    }
}

/// Where the canvas is in the window.
#[derive(Clone, Copy)]
pub(super) struct Frame {
    /// The window's position of the canvas point at the top left of the canvas.
    pub origin: Point<Pixels>,
    /// Pixels to a canvas unit.
    pub zoom: f32,
    /// The canvas point at the top left of the canvas.
    pub top_left: Pt,
}

impl Frame {
    fn to_window(self, p: Pt) -> Point<Pixels> {
        point(
            self.origin.x + px((p[0] - self.top_left[0]) * self.zoom),
            self.origin.y + px((p[1] - self.top_left[1]) * self.zoom),
        )
    }
}

/// The scale to make triangles at for a zoom: the power of two nearest to it.
fn scale_for(zoom: f32) -> f32 {
    2.0_f32.powf(zoom.log2().round()).clamp(SCALES.0, SCALES.1)
}

fn at_scale(p: Pt, scale: f32) -> Point<Pixels> {
    point(px(p[0] * scale), px(p[1] * scale))
}

/// How far a line may stray from the drawing when it is thinned for a scale, in pixels at that
/// scale: a fraction of a pixel, which nobody sees, and which spares a zoomed out drawing the
/// tens of thousands of triangles that a hundred strokes of sixty points each would have.
const THINNING: f32 = 0.35;

/// The line work of an element as one stroked path at `scale`.
fn tessellate(element: &Element, scale: f32) -> Option<Path<Pixels>> {
    let mut builder = PathBuilder::stroke(px(element.width * scale));
    match &element.shape {
        Shape::Stroke { points } => {
            let thinned = simplify(points, THINNING / scale);
            let (first, rest) = thinned.split_first()?;
            // A dot has no line to stroke.
            if rest.iter().all(|p| same(*p, *first)) {
                return None;
            }
            builder.move_to(at_scale(*first, scale));
            for p in rest {
                builder.line_to(at_scale(*p, scale));
            }
        }
        Shape::Rect { min, max } => {
            builder.move_to(at_scale(*min, scale));
            builder.line_to(at_scale([max[0], min[1]], scale));
            builder.line_to(at_scale(*max, scale));
            builder.line_to(at_scale([min[0], max[1]], scale));
            builder.close();
        }
        Shape::Ellipse { min, max } => ellipse(&mut builder, *min, *max, scale),
        Shape::Arrow { from, to } => {
            builder.move_to(at_scale(*from, scale));
            builder.line_to(at_scale(*to, scale));
            for wing in arrow_head(*from, *to, element.width) {
                builder.move_to(at_scale(*to, scale));
                builder.line_to(at_scale(wing, scale));
            }
        }
        Shape::Text { .. } => return None,
    }
    builder.build().ok()
}

/// An ellipse as four curves, which a circle's quarter is within a hair of.
fn ellipse(builder: &mut PathBuilder, min: Pt, max: Pt, scale: f32) {
    const KAPPA: f32 = 0.552_285;
    let center = [f32::midpoint(min[0], max[0]), f32::midpoint(min[1], max[1])];
    let (rx, ry) = ((max[0] - min[0]) / 2.0, (max[1] - min[1]) / 2.0);
    let at = |x: f32, y: f32| at_scale([center[0] + x, center[1] + y], scale);
    builder.move_to(at(rx, 0.0));
    builder.cubic_bezier_to(at(0.0, ry), at(rx, ry * KAPPA), at(rx * KAPPA, ry));
    builder.cubic_bezier_to(at(-rx, 0.0), at(-rx * KAPPA, ry), at(-rx, ry * KAPPA));
    builder.cubic_bezier_to(at(0.0, -ry), at(-rx, -ry * KAPPA), at(-rx * KAPPA, -ry));
    builder.cubic_bezier_to(at(rx, 0.0), at(rx * KAPPA, -ry), at(rx, -ry * KAPPA));
    builder.close();
}

impl Tessellations {
    /// Forgets the elements that are no longer in the drawing, once there are enough of them to
    /// matter.
    pub(super) fn sweep(&mut self, elements: &[Arc<Element>]) {
        if self.cached.len() > elements.len() + SLACK {
            let alive: std::collections::HashSet<u64> = elements.iter().map(|e| e.id).collect();
            self.cached.retain(|id, _| alive.contains(id));
        }
    }

    /// Paints the elements that can be seen. Returns whether some are still drawn with
    /// triangles of another scale than they should have, for another frame to settle.
    pub(super) fn paint(
        &mut self,
        window: &mut Window,
        cx: &mut App,
        elements: &[Arc<Element>],
        frame: Frame,
        view: Bounds<Pixels>,
    ) -> bool {
        let theme = cx.theme().clone();
        let wanted = scale_for(frame.zoom);
        let mut remade = 0;
        let mut settled = true;
        let size = [view.size.width.as_f32(), view.size.height.as_f32()];
        for element in elements {
            let cached = self.cached.entry(element.id).or_insert_with(|| Cached {
                bounds: element.bounds(),
                path: None,
            });
            let (min, max) = cached.bounds;
            let (a, b) = (
                frame_to_local(&frame, min, view),
                frame_to_local(&frame, max, view),
            );
            let off_screen = b[0] < 0.0 || b[1] < 0.0 || a[0] > size[0] || a[1] > size[1];
            // Less than a pixel of something is not worth the triangles.
            let speck = (b[0] - a[0]).max(b[1] - a[1]) < 0.5
                && !matches!(element.shape, Shape::Text { .. });
            if off_screen || speck {
                continue;
            }
            let color = ink_color(element.ink, &theme);
            match &element.shape {
                Shape::Text { at, text, size } => {
                    paint_text(window, cx, &frame, *at, text, *size, color);
                }
                Shape::Stroke { points } if cached.path.is_none() && is_dot(points) => {
                    paint_dot(window, &frame, points[0], element.width, color);
                }
                _ => {
                    let stale = cached
                        .path
                        .as_ref()
                        .is_none_or(|(scale, _)| (*scale - wanted).abs() > f32::EPSILON);
                    if stale && remade < BUDGET {
                        remade += 1;
                        cached.path = tessellate(element, wanted).map(|path| (wanted, path));
                    } else if stale {
                        settled = false;
                    }
                    if let Some((scale, path)) = &cached.path {
                        paint_path(window, path, *scale, &frame, color);
                    }
                }
            }
        }
        settled
    }

    /// Paints one element that is not kept, such as the stroke being drawn.
    pub(super) fn paint_once(window: &mut Window, cx: &mut App, element: &Element, frame: Frame) {
        let theme = cx.theme().clone();
        let color = ink_color(element.ink, &theme);
        match &element.shape {
            Shape::Text { at, text, size } => {
                paint_text(window, cx, &frame, *at, text, *size, color);
            }
            Shape::Stroke { points } if is_dot(points) => {
                paint_dot(window, &frame, points[0], element.width, color);
            }
            _ => {
                let scale = scale_for(frame.zoom);
                if let Some(path) = tessellate(element, scale) {
                    paint_path(window, &path, scale, &frame, color);
                }
            }
        }
    }
}

/// Whether two points are the same one, as far as a pixel can tell.
fn same(a: Pt, b: Pt) -> bool {
    (a[0] - b[0]).abs() < f32::EPSILON && (a[1] - b[1]).abs() < f32::EPSILON
}

fn is_dot(points: &[Pt]) -> bool {
    points
        .first()
        .is_some_and(|first| points.iter().all(|p| same(*p, *first)))
}

/// The place of a canvas point in the canvas element, in pixels.
fn frame_to_local(frame: &Frame, p: Pt, view: Bounds<Pixels>) -> Pt {
    let at = frame.to_window(p);
    [
        (at.x - view.origin.x).as_f32(),
        (at.y - view.origin.y).as_f32(),
    ]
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

fn paint_dot(window: &mut Window, frame: &Frame, at: Pt, width: f32, color: Hsla) {
    let radius = px((width * frame.zoom / 2.0).max(1.0));
    let center = frame.to_window(at);
    window.paint_quad(quad(
        Bounds::centered_at(center, size(radius * 2.0, radius * 2.0)),
        Corners::all(radius),
        color,
        Edges::all(px(0.0)),
        Hsla::transparent_black(),
        BorderStyle::Solid,
    ));
}

fn paint_text(
    window: &mut Window,
    cx: &mut App,
    frame: &Frame,
    at: Pt,
    text: &str,
    size: f32,
    color: Hsla,
) {
    let font_size = px(size * frame.zoom);
    if font_size < px(3.0) {
        return;
    }
    let run = TextRun {
        len: text.len(),
        font: font(cx.theme().font_family.clone()),
        color,
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    let line = window
        .text_system()
        .shape_line(text.to_owned().into(), font_size, &[run], None);
    let line_height = font_size * 1.3;
    let _ = line.paint(
        frame.to_window(at),
        line_height,
        TextAlign::Left,
        None,
        window,
        cx,
    );
}

/// The line the pointer draws while it is down, as an element that is not part of the drawing.
pub(super) fn preview(shape: Shape, ink: Ink) -> Element {
    Element {
        id: 0,
        shape,
        ink,
        width: STROKE_WIDTH,
    }
}
