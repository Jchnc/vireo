//! Painting a drawing: each element is tessellated once and moved to its place on every frame,
//! the pictures are drawn first, from textures made once, and what is picked is outlined over
//! it all.
//!
//! Tessellating a line is what costs, not drawing it, so an element keeps the triangles it was
//! tessellated into. They are made at a scale of their own (a power of two near the zoom) and
//! scaled and translated to the window as they are painted, which is a pass over their
//! vertices. Elements that are off the window are not touched, and when the zoom moves far
//! enough to call for finer triangles only so many are made on one frame, the others keep the
//! ones they have until a later frame, so zooming through a drawing with thousands of strokes
//! does not stall.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use image::{Frame as TextureFrame, RgbaImage};
use vireo_scratchpad::{
    Decoded, Element, Ink, Pt, STROKE_WIDTH, Shape, arrow_head, bounds_of_ids, simplify,
};
use vireo_ui::gpui::component::{ActiveTheme as _, Theme};
use vireo_ui::gpui::{
    App, BorderStyle, Bounds, Corners, Edges, Hsla, Path, PathBuilder, Pixels, Point, RenderImage,
    TextAlign, TextRun, Window, font, point, px, quad, size,
};

/// The most elements tessellated on one frame while the zoom catches up.
const BUDGET: usize = 300;
/// The finest and coarsest scale triangles are made at.
const SCALES: (f32, f32) = (0.0625, 16.0);
/// How many elements the cache may hold beyond those on the canvas, before it is swept.
const SLACK: usize = 256;
/// How many pictures keep a texture beyond those on the canvas, before the others are let go.
const TEXTURES: usize = 24;
/// How far outside an element its outline is drawn when it is picked, in pixels.
const OUTLINE_GAP: f32 = 3.0;
/// The side of the square a corner of a picked picture is held by, in pixels.
pub(super) const HANDLE: f32 = 9.0;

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
    /// The frame with everything in it moved by `delta` canvas units.
    #[must_use]
    fn shifted(self, delta: Pt) -> Self {
        Self {
            top_left: [self.top_left[0] - delta[0], self.top_left[1] - delta[1]],
            ..self
        }
    }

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
        Shape::Text { .. } | Shape::Image { .. } => return None,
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
            let alive: HashSet<u64> = elements.iter().map(|e| e.id).collect();
            self.cached.retain(|id, _| alive.contains(id));
        }
    }

    /// Paints the elements that can be seen, the pictures aside. Returns whether some are still
    /// drawn with triangles of another scale than they should have, for another frame to
    /// settle.
    pub(super) fn paint(
        &mut self,
        window: &mut Window,
        cx: &mut App,
        elements: &[Arc<Element>],
        frame: Frame,
        view: Bounds<Pixels>,
        live: &Live<'_>,
    ) -> bool {
        let theme = cx.theme().clone();
        let wanted = scale_for(frame.zoom);
        let mut remade = 0;
        let mut settled = true;
        let size = [view.size.width.as_f32(), view.size.height.as_f32()];
        for element in elements.iter().filter(|element| !element.is_image()) {
            let frame = live.frame_of(element.id, frame);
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

/// What is happening to the elements at the moment, which is shown before the drawing itself
/// is changed: picked elements that are being moved, and a picture that is being resized.
#[derive(Default)]
pub(super) struct Live<'a> {
    /// The elements that are being moved, and by how much, in canvas units.
    pub moving: Option<(&'a HashSet<u64>, Pt)>,
    /// The picture that is being resized and the box it has now.
    pub resizing: Option<(u64, Pt, Pt)>,
}

impl Live<'_> {
    /// The frame to draw the element `id` in: moved with the others that are being moved.
    fn frame_of(&self, id: u64, frame: Frame) -> Frame {
        match self.moving {
            Some((ids, delta)) if ids.contains(&id) => frame.shifted(delta),
            _ => frame,
        }
    }

    /// The box of the picture `id` as it is shown: where it is being resized to, or where it is.
    fn box_of(&self, id: u64, min: Pt, max: Pt) -> (Pt, Pt) {
        match self.resizing {
            Some((resized, low, high)) if resized == id => (low, high),
            _ => (min, max),
        }
    }
}

/// What is known of a picture: being read, ready to paint, or not readable.
pub(super) enum Slot {
    Loading,
    Ready(Arc<RenderImage>),
    Failed,
}

/// The textures of the pictures of one drawing, made once from the shrunk picture, by the name
/// of its file.
#[derive(Default)]
pub(super) struct Pictures {
    slots: HashMap<String, Slot>,
}

impl Pictures {
    /// Notes that `file` is being read, and reports whether it was not known: it is for the
    /// caller to read then.
    pub(super) fn begin(&mut self, file: &str) -> bool {
        if self.slots.contains_key(file) {
            return false;
        }
        self.slots.insert(file.to_owned(), Slot::Loading);
        true
    }

    /// Keeps what became of `file`.
    pub(super) fn finish(&mut self, file: &str, slot: Slot) {
        self.slots.insert(file.to_owned(), slot);
    }

    /// Lets go of the textures of pictures no longer on the canvas, once there are enough of
    /// them to matter. A picture back after an undo is read again.
    fn sweep(&mut self, window: &mut Window, on_canvas: &HashSet<&str>) {
        if self.slots.len() <= on_canvas.len() + TEXTURES {
            return;
        }
        self.slots.retain(|file, slot| {
            let keep = on_canvas.contains(file.as_str());
            if !keep && let Slot::Ready(image) = slot {
                let _ = window.drop_image(Arc::clone(image));
            }
            keep
        });
    }
}

/// A texture for a decoded picture: the bytes are laid out blue first, as the renderer reads
/// them.
pub(super) fn texture_of(decoded: Decoded) -> Option<RenderImage> {
    let mut bytes = decoded.rgba;
    for pixel in bytes.as_chunks_mut::<4>().0 {
        pixel.swap(0, 2);
    }
    let picture = RgbaImage::from_raw(decoded.width, decoded.height, bytes)?;
    Some(RenderImage::new(vec![TextureFrame::new(picture)]))
}

/// Paints the pictures that can be seen, under everything else on the canvas, in the order
/// they were added.
pub(super) fn paint_pictures(
    window: &mut Window,
    cx: &mut App,
    elements: &[Arc<Element>],
    frame: Frame,
    view: Bounds<Pixels>,
    pictures: &mut Pictures,
    live: &Live<'_>,
) {
    let theme = cx.theme().clone();
    let size = [view.size.width.as_f32(), view.size.height.as_f32()];
    let mut on_canvas = HashSet::new();
    for element in elements.iter().filter(|element| element.is_image()) {
        let Shape::Image { min, max, file } = &element.shape else {
            continue;
        };
        on_canvas.insert(file.as_str());
        let frame = live.frame_of(element.id, frame);
        let (min, max) = live.box_of(element.id, *min, *max);
        let (a, b) = (
            frame_to_local(&frame, min, view),
            frame_to_local(&frame, max, view),
        );
        if b[0] < 0.0 || b[1] < 0.0 || a[0] > size[0] || a[1] > size[1] {
            continue;
        }
        let bounds = Bounds::from_corners(frame.to_window(min), frame.to_window(max));
        match pictures.slots.get(file) {
            Some(Slot::Ready(image)) => {
                let _ = window.paint_image(
                    bounds,
                    bounds,
                    Corners::default(),
                    Arc::clone(image),
                    0,
                    false,
                );
            }
            Some(Slot::Loading) | None => {
                window.paint_quad(quad(
                    bounds,
                    Corners::default(),
                    theme.list_hover,
                    Edges::default(),
                    Hsla::transparent_black(),
                    BorderStyle::Solid,
                ));
            }
            Some(Slot::Failed) => {
                window.paint_quad(quad(
                    bounds,
                    Corners::default(),
                    theme.list_hover,
                    Edges::all(px(1.0)),
                    theme.border,
                    BorderStyle::Solid,
                ));
                paint_label(
                    window,
                    cx,
                    bounds,
                    "Picture not found",
                    theme.muted_foreground,
                );
            }
        }
    }
    pictures.sweep(window, &on_canvas);
}

/// A short line of text in the middle of `bounds`, when it is wide enough to hold it.
fn paint_label(window: &mut Window, cx: &mut App, bounds: Bounds<Pixels>, text: &str, color: Hsla) {
    let font_size = px(12.0);
    if bounds.size.width < px(120.0) || bounds.size.height < px(24.0) {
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
    let origin = point(
        bounds.origin.x + (bounds.size.width - line.width) / 2.0,
        bounds.origin.y + (bounds.size.height - font_size * 1.3) / 2.0,
    );
    let _ = line.paint(origin, font_size * 1.3, TextAlign::Left, None, window, cx);
}

/// How the picked elements are outlined: a line of the theme's accent a little outside each, and
/// when a picture alone is picked the four squares it is resized by.
pub(super) fn paint_picked(
    window: &mut Window,
    cx: &mut App,
    elements: &[Arc<Element>],
    picked: &[u64],
    frame: Frame,
    live: &Live<'_>,
) {
    let accent = cx.theme().primary;
    let surface = cx.theme().background;
    let outline = |window: &mut Window, bounds: Bounds<Pixels>| {
        window.paint_quad(quad(
            bounds,
            Corners::default(),
            Hsla::transparent_black(),
            Edges::all(px(1.0)),
            accent,
            BorderStyle::Solid,
        ));
    };
    for element in elements
        .iter()
        .filter(|element| picked.contains(&element.id))
    {
        let (min, max) = match &element.shape {
            Shape::Image { min, max, .. } => live.box_of(element.id, *min, *max),
            _ => element.bounds(),
        };
        let frame = live.frame_of(element.id, frame);
        outline(window, grown(frame.to_window(min), frame.to_window(max)));
    }
    // A picture picked alone shows what it is resized by.
    if let [only] = picked
        && let Some(element) = elements.iter().find(|element| element.id == *only)
        && let Shape::Image { min, max, .. } = &element.shape
    {
        let frame = live.frame_of(element.id, frame);
        let (min, max) = live.box_of(element.id, *min, *max);
        for corner in [min, [max[0], min[1]], max, [min[0], max[1]]] {
            let at = frame.to_window(corner);
            window.paint_quad(quad(
                Bounds::centered_at(at, size(px(HANDLE), px(HANDLE))),
                Corners::all(px(2.0)),
                surface,
                Edges::all(px(1.5)),
                accent,
                BorderStyle::Solid,
            ));
        }
    }
    // Several picked elements are one group, which has an outline of its own.
    if picked.len() > 1
        && let Some((min, max)) = bounds_of_ids(elements, picked)
    {
        let frame = match live.moving {
            Some((_, delta)) => frame.shifted(delta),
            None => frame,
        };
        outline(
            window,
            grown_by(
                frame.to_window(min),
                frame.to_window(max),
                OUTLINE_GAP * 2.0,
            ),
        );
    }
}

/// The box `a`–`b`, given by two opposite corners, a little bigger on every side.
fn grown(a: Point<Pixels>, b: Point<Pixels>) -> Bounds<Pixels> {
    grown_by(a, b, OUTLINE_GAP)
}

fn grown_by(a: Point<Pixels>, b: Point<Pixels>, by: f32) -> Bounds<Pixels> {
    let by = px(by);
    Bounds::from_corners(point(a.x - by, a.y - by), point(b.x + by, b.y + by))
}

/// The box being dragged around elements to pick them, from one corner to the other.
pub(super) fn paint_marquee(window: &mut Window, cx: &App, frame: Frame, from: Pt, to: Pt) {
    let accent = cx.theme().primary;
    let bounds = Bounds::from_corners(frame.to_window(from), frame.to_window(to));
    window.paint_quad(quad(
        bounds,
        Corners::default(),
        accent.opacity(0.08),
        Edges::all(px(1.0)),
        accent,
        BorderStyle::Solid,
    ));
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
    if text.contains(vireo_scratchpad::SCHEME) {
        let laid = super::ref_text::lay_out(window, cx, text, font_size, color);
        let line_height = font_size * 1.3;
        super::ref_text::paint(
            window,
            cx,
            &laid,
            frame.to_window(at),
            (font_size, line_height),
        );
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
