//! What is drawn over the elements of a drawing but is not part of it: the outline of what is
//! picked and the handles that resize and turn it, the guides that show what it lines up with,
//! the box that is dragged to pick, the grid and the ring of the eraser.

use vireo_scratchpad::{Frame as Oriented, Guide, Handle, Pt, TURN_REACH, turn_handle};
use vireo_ui::gpui::component::ActiveTheme as _;
use vireo_ui::gpui::{
    App, BorderStyle, Bounds, Corners, Edges, Hsla, PathBuilder, Pixels, Point, Window, point, px,
    quad, size,
};
use vireo_ui::zoom;

use super::Frame;

/// The side of the square a handle is held by, before the zoom of the interface.
const HANDLE_SIDE: f32 = 9.0;

/// The side of the square a handle is held by, in pixels at the zoom of the interface, so that a
/// handle is as easy to see and to hit when everything else is larger.
pub(in crate::scratchpad) fn handle() -> f32 {
    zoom::scale(HANDLE_SIDE)
}

/// How far the handle that turns a box is from the box, in pixels at the zoom of the interface.
pub(in crate::scratchpad) fn turn_gap() -> f32 {
    zoom::scale(TURN_REACH - 4.0)
}
/// How far from the box outline is drawn when something is picked, in pixels.
const OUTLINE_GAP: f32 = 3.0;
/// Fewest pixels between two lines of the grid before it is drawn with fewer.
const GRID_LEAST: f32 = 9.0;

/// What a box that is picked is held by.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::scratchpad) enum Held {
    /// Eight handles: the corners and the middles of the sides.
    Sides,
    /// Four handles, at the corners, which keep the proportions.
    Corners,
    /// None: the ends of a line are held instead.
    Nothing,
}

/// Everything drawn over the elements for one frame, in canvas units.
#[derive(Default)]
pub(in crate::scratchpad) struct Chrome {
    /// A thin outline around each picked element: the four corners of its box.
    pub outlines: Vec<[Pt; 4]>,
    /// The box that is held to resize and turn what is picked, with how it is held and whether
    /// it can be turned.
    pub frame: Option<(Oriented, Held, bool)>,
    /// The two ends of a line that is picked alone, which are held to move them.
    pub ends: Option<[Pt; 2]>,
    /// The middles of the runs of an elbow arrow that is picked alone, which are held to move
    /// them, and whether each runs up and down.
    pub bends: Vec<(Pt, bool)>,
    /// The corners of the shape that an end of an arrow would be tied to.
    pub tie: Option<[Pt; 4]>,
    /// What the picked elements line up with.
    pub guides: Vec<Guide>,
    /// The box being dragged around elements to pick them.
    pub marquee: Option<(Pt, Pt)>,
}

/// The lines of the grid, `gap` canvas units apart.
#[derive(Clone, Copy)]
pub(in crate::scratchpad) struct Grid {
    pub gap: f32,
}

/// The box `bounds`, its sides and its corner put on whole device pixels, so that a handle or a
/// line of the grid is as sharp at a screen scale of 1.25 as it is at 1. The size is rounded
/// before the corner is, so that what moves across the canvas keeps its size.
fn sharp(bounds: Bounds<Pixels>) -> Bounds<Pixels> {
    let side = |length: Pixels| {
        if length > px(0.0) {
            zoom::snap(length).max(zoom::hairline())
        } else {
            length
        }
    };
    Bounds::new(
        point(zoom::snap(bounds.origin.x), zoom::snap(bounds.origin.y)),
        size(side(bounds.size.width), side(bounds.size.height)),
    )
}

/// A box of the canvas that is painted as a quad: its corner and sides, and its border, are put
/// on whole device pixels.
fn solid(
    bounds: Bounds<Pixels>,
    radius: f32,
    fill: Hsla,
    border: Hsla,
    width: f32,
) -> vireo_ui::gpui::PaintQuad {
    let width = if width > 0.0 {
        zoom::snap(px(width)).max(zoom::hairline())
    } else {
        px(0.0)
    };
    quad(
        sharp(bounds),
        Corners::all(px(radius)),
        fill,
        Edges::all(width),
        border,
        BorderStyle::Solid,
    )
}

/// A closed line through four corners of the window, as a box when it is upright.
fn outline(window: &mut Window, corners: [Point<Pixels>; 4], color: Hsla, width: f32) {
    let upright = corners[0].y == corners[1].y && corners[1].x == corners[2].x;
    if upright {
        let bounds = Bounds::from_corners(corners[0], corners[2]);
        window.paint_quad(solid(bounds, 0.0, Hsla::transparent_black(), color, width));
        return;
    }
    let mut builder = PathBuilder::stroke(px(width));
    builder.move_to(corners[0]);
    for corner in &corners[1..] {
        builder.line_to(*corner);
    }
    builder.close();
    if let Ok(path) = builder.build() {
        window.paint_path(path, color);
    }
}

/// The corners of a box of the canvas, grown by `gap` pixels on every side, in the window.
fn grown(frame: Frame, corners: [Pt; 4], gap: f32) -> [Point<Pixels>; 4] {
    let at = corners.map(|p| frame.to_window(p));
    let middle = point((at[0].x + at[2].x) / 2.0, (at[0].y + at[2].y) / 2.0);
    at.map(|p| {
        let (dx, dy) = ((p.x - middle.x).as_f32(), (p.y - middle.y).as_f32());
        let norm = dx.hypot(dy).max(1.0);
        point(p.x + px(dx / norm * gap), p.y + px(dy / norm * gap))
    })
}

/// Paints the chrome over the elements.
pub(in crate::scratchpad) fn paint_chrome(
    window: &mut Window,
    cx: &App,
    chrome: &Chrome,
    frame: Frame,
) {
    let theme = cx.theme();
    let (accent, surface) = (theme.primary, theme.background);
    if let Some(corners) = chrome.tie {
        let at = grown(frame, corners, 4.0);
        outline(window, at, accent.opacity(0.55), 2.0);
    }
    for corners in &chrome.outlines {
        outline(window, grown(frame, *corners, OUTLINE_GAP), accent, 1.0);
    }
    if let Some((box_, held, turns)) = chrome.frame {
        paint_frame(window, frame, &box_, held, turns, accent, surface);
    }
    if let Some(ends) = chrome.ends {
        for end in ends {
            let at = frame.to_window(end);
            let radius = handle() / 2.0 + 1.0;
            window.paint_quad(solid(
                Bounds::centered_at(at, size(px(radius * 2.0), px(radius * 2.0))),
                radius,
                surface,
                accent,
                1.5,
            ));
        }
    }
    for (middle, vertical) in &chrome.bends {
        // A pill that lies along the run it moves, which slides across.
        let at = frame.to_window(*middle);
        let handle = handle();
        let (long, short) = (px(handle + 4.0), px(handle - 3.0));
        let extent = if *vertical {
            size(short, long)
        } else {
            size(long, short)
        };
        window.paint_quad(solid(
            Bounds::centered_at(at, extent),
            (handle - 3.0) / 2.0,
            surface,
            accent,
            1.5,
        ));
    }
    for guide in &chrome.guides {
        let (a, b) = if guide.vertical {
            ([guide.at, guide.from], [guide.at, guide.to])
        } else {
            ([guide.from, guide.at], [guide.to, guide.at])
        };
        let (a, b) = (frame.to_window(a), frame.to_window(b));
        let bounds = Bounds::from_corners(a, b);
        let width = px(1.0);
        let bounds = if guide.vertical {
            Bounds {
                size: size(width, bounds.size.height),
                ..bounds
            }
        } else {
            Bounds {
                size: size(bounds.size.width, width),
                ..bounds
            }
        };
        window.paint_quad(solid(
            bounds,
            0.0,
            accent.opacity(0.8),
            Hsla::transparent_black(),
            0.0,
        ));
    }
    if let Some((from, to)) = chrome.marquee {
        let bounds = Bounds::from_corners(frame.to_window(from), frame.to_window(to));
        window.paint_quad(solid(bounds, 0.0, accent.opacity(0.08), accent, 1.0));
    }
}

/// The box that is held to resize and turn what is picked, with its handles.
fn paint_frame(
    window: &mut Window,
    frame: Frame,
    box_: &Oriented,
    held: Held,
    turns: bool,
    accent: Hsla,
    surface: Hsla,
) {
    let corners = box_.corners();
    let at = grown(frame, corners, OUTLINE_GAP + 1.0);
    outline(window, at, accent, 1.0);
    let side = handle();
    let square = |window: &mut Window, center: Point<Pixels>, side: f32| {
        window.paint_quad(solid(
            Bounds::centered_at(center, size(px(side), px(side))),
            2.0,
            surface,
            accent,
            1.5,
        ));
    };
    let grown_box = Oriented {
        half: [
            box_.half[0] + (OUTLINE_GAP + 1.0) / frame.zoom,
            box_.half[1] + (OUTLINE_GAP + 1.0) / frame.zoom,
        ],
        ..*box_
    };
    for grip in Handle::ALL {
        let wanted = match held {
            Held::Sides => true,
            Held::Corners => grip.is_corner(),
            Held::Nothing => false,
        };
        if wanted {
            let center = frame.to_window(grown_box.handle_at(grip));
            // A middle of a short side would sit on top of its neighbors.
            let short = (grown_box.half[0].min(grown_box.half[1]) * 2.0 * frame.zoom) < side * 3.0;
            if grip.is_corner() || !short {
                square(window, center, side);
            }
        }
    }
    if turns {
        let top = frame.to_window(grown_box.to_canvas([0.0, -grown_box.half[1]]));
        let knob = frame.to_window(turn_handle(&grown_box, turn_gap() / frame.zoom));
        let mut builder = PathBuilder::stroke(px(1.0));
        builder.move_to(top);
        builder.line_to(knob);
        if let Ok(path) = builder.build() {
            window.paint_path(path, accent);
        }
        window.paint_quad(solid(
            Bounds::centered_at(knob, size(px(side + 1.0), px(side + 1.0))),
            f32::midpoint(side, 1.0),
            surface,
            accent,
            1.5,
        ));
    }
}

/// Paints the lines of the grid under the elements, each on a whole device pixel.
pub(in crate::scratchpad) fn paint_grid(
    window: &mut Window,
    bounds: Bounds<Pixels>,
    frame: Frame,
    grid: Grid,
    color: Hsla,
) {
    let mut gap = grid.gap;
    while gap * frame.zoom < GRID_LEAST {
        gap *= 5.0;
    }
    let (width, height) = (bounds.size.width.as_f32(), bounds.size.height.as_f32());
    let first = |start: f32| (start / gap).floor() * gap;
    let last = [
        frame.top_left[0] + width / frame.zoom,
        frame.top_left[1] + height / frame.zoom,
    ];
    let mut x = first(frame.top_left[0]);
    while x <= last[0] {
        let at = frame.to_window([x, 0.0]).x;
        window.paint_quad(solid(
            Bounds::new(
                point(at, bounds.origin.y),
                size(zoom::hairline(), bounds.size.height),
            ),
            0.0,
            color,
            Hsla::transparent_black(),
            0.0,
        ));
        x += gap;
    }
    let mut y = first(frame.top_left[1]);
    while y <= last[1] {
        let at = frame.to_window([0.0, y]).y;
        window.paint_quad(solid(
            Bounds::new(
                point(bounds.origin.x, at),
                size(bounds.size.width, zoom::hairline()),
            ),
            0.0,
            color,
            Hsla::transparent_black(),
            0.0,
        ));
        y += gap;
    }
}

/// The ring that shows what the eraser reaches, at `at` pixels from the corner of `bounds`.
pub(in crate::scratchpad) fn paint_ring(
    window: &mut Window,
    bounds: Bounds<Pixels>,
    at: Pt,
    radius: f32,
    color: Hsla,
) {
    let radius_px = px(radius);
    let center = point(bounds.origin.x + px(at[0]), bounds.origin.y + px(at[1]));
    window.paint_quad(solid(
        Bounds::centered_at(center, size(radius_px * 2.0, radius_px * 2.0)),
        radius,
        Hsla::transparent_black(),
        color,
        1.0,
    ));
}
