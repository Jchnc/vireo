//! The things a drawing is made of.

use serde::{Deserialize, Serialize};

use super::chips::lay_line;
use super::geometry::{Pt, distance_to_segment};
use super::metrics::width_of;
use super::route::Route;
use super::style::{Dash, Fill, Head, Ink, Prop, STROKE_WIDTH, Style, TEXT_SIZE};
use super::xform::{Frame, Map};

/// What the pointer does on the canvas.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Tool {
    /// Picks elements, alone or with a box dragged around them, and moves, resizes, turns and
    /// deletes what is picked.
    #[default]
    Select,
    /// Moves the canvas.
    Hand,
    /// Draws a rectangle from corner to corner.
    Rectangle,
    /// Draws a diamond inside the box that is dragged.
    Diamond,
    /// Draws an ellipse inside the box that is dragged.
    Ellipse,
    /// Draws an arrow from where the pointer went down to where it comes up.
    Arrow,
    /// Draws a line from where the pointer went down to where it comes up.
    Line,
    /// Draws a freehand line.
    Pen,
    /// Puts text where it is clicked.
    Text,
    /// Adds pictures.
    Image,
    /// Removes what the pointer passes over.
    Eraser,
}

/// The geometry of one element.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Shape {
    /// A freehand line through its points.
    Stroke {
        /// The points, from where the pen went down.
        points: Vec<Pt>,
    },
    /// A rectangle, `min` being the corner at the top left.
    Rect {
        /// The corner with the smaller coordinates.
        min: Pt,
        /// The opposite corner.
        max: Pt,
    },
    /// A diamond whose corners are the middles of the sides of a box.
    Diamond {
        /// The corner of the box with the smaller coordinates.
        min: Pt,
        /// The opposite corner.
        max: Pt,
    },
    /// The ellipse inside a box.
    Ellipse {
        /// The corner of the box with the smaller coordinates.
        min: Pt,
        /// The opposite corner.
        max: Pt,
    },
    /// A straight line, which has a head at either end or at none.
    Arrow {
        /// The tail.
        from: Pt,
        /// The head.
        to: Pt,
    },
    /// Text, of one line or several.
    Text {
        /// The top left corner of the text.
        at: Pt,
        /// What it says.
        text: String,
        /// The height of its letters.
        size: f32,
    },
    /// A picture, kept in a file beside the drawing, stretched over a box.
    Image {
        /// The corner of the box with the smaller coordinates.
        min: Pt,
        /// The opposite corner.
        max: Pt,
        /// The name of the picture's file in the drawing's folder of pictures.
        file: String,
    },
}

/// One thing on the canvas.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Element {
    /// Names this version of the element. An element that is changed is a new one with a name
    /// of its own, so that what was worked out for the old one is not taken for it.
    pub id: u64,
    /// Names the element through all its versions: what arrows are tied to and what is picked.
    /// Files from before it was kept have none, and the name stands for it then.
    #[serde(default)]
    pub key: u64,
    /// What it is and where.
    pub shape: Shape,
    /// What color it is drawn in.
    #[serde(default)]
    pub ink: Ink,
    /// How thick its lines are.
    #[serde(default = "default_width")]
    pub width: f32,
    /// How the inside of a rectangle, a diamond or an ellipse is filled.
    #[serde(default, skip_serializing_if = "is_default")]
    pub fill: Fill,
    /// The color of the fill.
    #[serde(
        default = "default_fill_ink",
        skip_serializing_if = "is_default_fill_ink"
    )]
    pub fill_ink: Ink,
    /// How its lines are broken up.
    #[serde(default, skip_serializing_if = "is_default")]
    pub dash: Dash,
    /// How opaque it is, from 0 to 1.
    #[serde(default = "one", skip_serializing_if = "is_one")]
    pub opacity: f32,
    /// Whether the corners of a rectangle are rounded.
    #[serde(default, skip_serializing_if = "is_default")]
    pub round: bool,
    /// Whether its lines are drawn by hand, a little off.
    #[serde(default, skip_serializing_if = "is_default")]
    pub sketchy: bool,
    /// How far a rectangle, a diamond, an ellipse, a picture or a text is turned about the middle
    /// of its box, in radians clockwise. The label of a shape is turned with it.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub angle: f32,
    /// The text inside a rectangle, a diamond or an ellipse.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub label: String,
    /// How big the letters of the label are.
    #[serde(
        default = "default_text_size",
        skip_serializing_if = "is_default_text_size"
    )]
    pub label_size: f32,
    /// What the start of an arrow looks like.
    #[serde(default = "head_none", skip_serializing_if = "is_head_none")]
    pub start_head: Head,
    /// What the end of an arrow looks like.
    #[serde(default, skip_serializing_if = "is_default")]
    pub end_head: Head,
    /// The element the start of an arrow is tied to, by its key.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub start_bind: Option<u64>,
    /// The element the end of an arrow is tied to, by its key.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub end_bind: Option<u64>,
    /// How an arrow gets from its start to its end.
    #[serde(default, skip_serializing_if = "is_default")]
    pub route: Route,
    /// Whether an elbow arrow leaves along the vertical axis rather than the horizontal one.
    #[serde(default, skip_serializing_if = "is_default")]
    pub vertical: bool,
    /// How far the run across of an elbow arrow is moved from halfway between its ends, along
    /// the axis it leaves by.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub bend: f32,
    /// The corners of the route of an elbow arrow between its ends, when it is not the usual
    /// one: bent, or around the shapes it is tied to.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub waypoints: Vec<Pt>,
    /// How far each run of the way an elbow arrow goes around shapes that is not at an end of it
    /// was dragged sideways from where the search put it, in the order of the runs.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub shifts: Vec<f32>,
    /// The groups the element is in, the innermost first, by name. What is in a group is picked,
    /// moved, turned and deleted with the rest of it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub groups: Vec<u64>,
}

fn default_width() -> f32 {
    STROKE_WIDTH
}

fn default_fill_ink() -> Ink {
    Style::default().fill_ink
}

fn default_text_size() -> f32 {
    TEXT_SIZE
}

fn head_none() -> Head {
    Head::None
}

fn one() -> f32 {
    1.0
}

fn is_default<T: Default + PartialEq>(value: &T) -> bool {
    *value == T::default()
}

#[allow(
    clippy::trivially_copy_pass_by_ref,
    reason = "serde passes a reference"
)]
fn is_default_fill_ink(ink: &Ink) -> bool {
    *ink == default_fill_ink()
}

#[allow(
    clippy::trivially_copy_pass_by_ref,
    reason = "serde passes a reference"
)]
fn is_one(value: &f32) -> bool {
    (*value - 1.0).abs() < f32::EPSILON
}

#[allow(
    clippy::trivially_copy_pass_by_ref,
    reason = "serde passes a reference"
)]
fn is_zero(value: &f32) -> bool {
    value.abs() < f32::EPSILON
}

#[allow(
    clippy::trivially_copy_pass_by_ref,
    reason = "serde passes a reference"
)]
fn is_default_text_size(value: &f32) -> bool {
    (*value - TEXT_SIZE).abs() < f32::EPSILON
}

#[allow(
    clippy::trivially_copy_pass_by_ref,
    reason = "serde passes a reference"
)]
fn is_head_none(head: &Head) -> bool {
    *head == Head::None
}

/// The smallest side of a picture's box, in canvas units: one that is dragged smaller is kept
/// at this.
pub const MIN_IMAGE_SIDE: f32 = 16.0;

/// How tall a line of text is, in letter heights.
pub const LINE_HEIGHT: f32 = 1.3;

/// The box a text of one line or several at `size` takes: as wide as its widest line is set in
/// the font the interface uses (see `use_font`) and as tall as its lines. A reference in a line is a chip, which has room for an icon and its edges.
pub fn text_extent(text: &str, size: f32) -> Pt {
    extent_by(text, size, width_of)
}

/// [`text_extent`] with the width of words worked out by `measure`.
fn extent_by(text: &str, size: f32, measure: impl Fn(&str, f32) -> f32) -> Pt {
    let widest = text
        .lines()
        .map(|line| lay_line(line, size, |words, size| ((), measure(words, size))).1)
        .fold(0.0, f32::max);
    let lines = text.lines().count().max(1);
    #[allow(clippy::cast_precision_loss)]
    [
        // Even a text that has nothing in it has room for the cursor.
        widest.max(measure("n", size)),
        lines as f32 * size * LINE_HEIGHT,
    ]
}

/// The box around `points`: its top left and bottom right.
fn around_points(points: &[Pt]) -> (Pt, Pt) {
    points
        .iter()
        .fold(([f32::MAX; 2], [f32::MIN; 2]), |(min, max), p| {
            (
                [min[0].min(p[0]), min[1].min(p[1])],
                [max[0].max(p[0]), max[1].max(p[1])],
            )
        })
}

pub(crate) fn corners(a: Pt, b: Pt) -> (Pt, Pt) {
    (
        [a[0].min(b[0]), a[1].min(b[1])],
        [a[0].max(b[0]), a[1].max(b[1])],
    )
}

impl Shape {
    /// A rectangle between two corners given in any order, or none when it is too small to be
    /// anything but a click.
    pub fn rect(a: Pt, b: Pt) -> Option<Self> {
        let (min, max) = corners(a, b);
        big_enough(min, max).then_some(Self::Rect { min, max })
    }

    /// A diamond in the box between two corners given in any order, or none when it is too
    /// small.
    pub fn diamond(a: Pt, b: Pt) -> Option<Self> {
        let (min, max) = corners(a, b);
        big_enough(min, max).then_some(Self::Diamond { min, max })
    }

    /// An ellipse in the box between two corners given in any order, or none when it is too
    /// small.
    pub fn ellipse(a: Pt, b: Pt) -> Option<Self> {
        let (min, max) = corners(a, b);
        big_enough(min, max).then_some(Self::Ellipse { min, max })
    }

    /// An arrow, or none when it is too short.
    pub fn arrow(from: Pt, to: Pt) -> Option<Self> {
        let (min, max) = corners(from, to);
        big_enough(min, max).then_some(Self::Arrow { from, to })
    }

    /// A picture from `file`, whose box has its top left corner at `at` and is `size` big.
    pub fn image(at: Pt, size: Pt, file: &str) -> Self {
        Self::Image {
            min: at,
            max: [
                at[0] + size[0].max(MIN_IMAGE_SIDE),
                at[1] + size[1].max(MIN_IMAGE_SIDE),
            ],
            file: file.to_owned(),
        }
    }

    /// Text, or none when it is blank.
    pub fn text(at: Pt, text: &str, size: f32) -> Option<Self> {
        let text = text.trim_matches(['\n', '\r']).trim_end();
        (!text.trim().is_empty()).then(|| Self::Text {
            at,
            text: text.to_owned(),
            size,
        })
    }

    /// Whether the shape is a box that has an inside and can be turned and labeled.
    pub fn is_box(&self) -> bool {
        matches!(
            self,
            Self::Rect { .. } | Self::Diamond { .. } | Self::Ellipse { .. }
        )
    }
}

/// Whether a box is bigger than a click that moved by accident.
fn big_enough(min: Pt, max: Pt) -> bool {
    (max[0] - min[0]).hypot(max[1] - min[1]) >= 4.0
}

/// The farthest from the origin that a point of an element is kept, in canvas units. A drawing is
/// read from a file, and from the clipboard, that anything can have written: a coordinate past
/// this would make the lengths worked out from it too big for the loops and the pictures that
/// are made from them. Nothing a person draws comes near it.
pub const LIMIT: f32 = 1.0e6;
/// The biggest letters an element has, in canvas units.
const MOST_TEXT_SIZE: f32 = 2000.0;
/// The thickest line an element has, in canvas units.
const MOST_WIDTH: f32 = 256.0;

/// `value` held to `-most..=most`, or `otherwise` when it is not a number.
fn within(value: f32, most: f32, otherwise: f32) -> f32 {
    if value.is_finite() {
        value.clamp(-most, most)
    } else {
        otherwise
    }
}

/// `point` with each coordinate held to the limit.
pub(super) fn bounded_point(point: &mut Pt) {
    *point = [within(point[0], LIMIT, 0.0), within(point[1], LIMIT, 0.0)];
}

impl Element {
    /// The element with every measure that came from outside held to what can be drawn: points
    /// within [`LIMIT`], sizes that are numbers, an opacity from 0 to 1.
    #[must_use]
    pub fn bounded(mut self) -> Self {
        match &mut self.shape {
            Shape::Stroke { points } => points.iter_mut().for_each(bounded_point),
            Shape::Rect { min, max }
            | Shape::Diamond { min, max }
            | Shape::Ellipse { min, max }
            | Shape::Image { min, max, .. } => {
                bounded_point(min);
                bounded_point(max);
            }
            Shape::Arrow { from, to } => {
                bounded_point(from);
                bounded_point(to);
            }
            Shape::Text { at, size, .. } => {
                bounded_point(at);
                *size = within(*size, MOST_TEXT_SIZE, TEXT_SIZE).max(1.0);
            }
        }
        self.waypoints.iter_mut().for_each(bounded_point);
        self.shifts
            .iter_mut()
            .for_each(|shift| *shift = within(*shift, LIMIT, 0.0));
        self.bend = within(self.bend, LIMIT, 0.0);
        self.width = within(self.width, MOST_WIDTH, STROKE_WIDTH).max(0.0);
        self.label_size = within(self.label_size, MOST_TEXT_SIZE, TEXT_SIZE).max(1.0);
        self.opacity = within(self.opacity, 1.0, 1.0).max(0.0);
        self.angle = within(self.angle, 1.0e4, 0.0);
        self
    }
}

impl Element {
    /// A new element with the name `id`, drawn in `style`.
    pub fn new(id: u64, shape: Shape, style: &Style) -> Self {
        let element = Self {
            id,
            key: id,
            shape,
            ink: style.ink,
            width: style.width,
            fill: style.fill,
            fill_ink: style.fill_ink,
            dash: style.dash,
            opacity: style.opacity,
            round: style.round,
            sketchy: style.sketchy,
            angle: 0.0,
            label: String::new(),
            label_size: style.text_size,
            start_head: style.start_head,
            end_head: style.end_head,
            start_bind: None,
            end_bind: None,
            route: style.route,
            vertical: false,
            bend: 0.0,
            waypoints: Vec::new(),
            shifts: Vec::new(),
            groups: Vec::new(),
        };
        if element.route == Route::Elbow {
            element.aimed()
        } else {
            element
        }
    }

    /// How the element is drawn.
    pub fn style(&self) -> Style {
        Style {
            ink: self.ink,
            fill: self.fill,
            fill_ink: self.fill_ink,
            width: self.width,
            dash: self.dash,
            opacity: self.opacity,
            round: self.round,
            sketchy: self.sketchy,
            text_size: match &self.shape {
                Shape::Text { size, .. } => *size,
                _ => self.label_size,
            },
            start_head: self.start_head,
            end_head: self.end_head,
            route: self.route,
        }
    }

    /// Whether `prop` is a setting that means something for this kind of element.
    pub fn takes(&self, prop: Prop) -> bool {
        let line = !matches!(self.shape, Shape::Text { .. } | Shape::Image { .. });
        match prop {
            Prop::Ink(_) => !matches!(self.shape, Shape::Image { .. }),
            Prop::Opacity(_) => !matches!(self.shape, Shape::Image { .. }),
            Prop::Fill(_) | Prop::FillInk(_) => self.shape.is_box(),
            Prop::Round(_) => matches!(self.shape, Shape::Rect { .. }),
            Prop::Width(_) | Prop::Dash(_) | Prop::Sketchy(_) => line,
            Prop::TextSize(_) => {
                !matches!(self.shape, Shape::Stroke { .. } | Shape::Image { .. })
                    && !matches!(self.shape, Shape::Arrow { .. })
            }
            Prop::StartHead(_) | Prop::EndHead(_) | Prop::Route(_) => {
                matches!(self.shape, Shape::Arrow { .. })
            }
        }
    }

    /// The element with `prop` changed, under the name `id`, or the same element renamed when
    /// the setting means nothing for it.
    #[must_use]
    pub fn with_prop(&self, prop: Prop, id: u64) -> Self {
        let mut next = self.clone();
        next.id = id;
        if !self.takes(prop) {
            return next;
        }
        match prop {
            Prop::Ink(ink) => next.ink = ink,
            Prop::Fill(fill) => next.fill = fill,
            Prop::FillInk(ink) => next.fill_ink = ink,
            Prop::Width(width) => next.width = width,
            Prop::Dash(dash) => next.dash = dash,
            Prop::Opacity(opacity) => next.opacity = opacity,
            Prop::Round(round) => next.round = round,
            Prop::Sketchy(sketchy) => next.sketchy = sketchy,
            Prop::TextSize(size) => match &mut next.shape {
                Shape::Text { size: own, .. } => *own = size,
                _ => next.label_size = size,
            },
            Prop::StartHead(head) => next.start_head = head,
            Prop::EndHead(head) => next.end_head = head,
            Prop::Route(route) => {
                next.route = route;
                next = next.aimed();
            }
        }
        next
    }

    /// The element with its label changed, under the name `id`.
    #[must_use]
    pub fn with_label(&self, label: &str, id: u64) -> Self {
        let mut next = self.clone();
        next.id = id;
        label
            .trim_matches(['\n', '\r'])
            .trim_end()
            .clone_into(&mut next.label);
        next
    }

    /// The element with its text changed, under the name `id`; the same element for anything
    /// but text. Text that is turned stays about the same middle, which is what it turns about,
    /// so that it grows and shrinks where it is seen and not toward a corner it is not seen by.
    #[must_use]
    pub fn with_text(&self, text: &str, id: u64) -> Self {
        let mut next = self.clone();
        next.id = id;
        let middle = self.frame().map(|frame| frame.center);
        if let Shape::Text {
            at,
            text: own,
            size,
        } = &mut next.shape
        {
            text.trim_matches(['\n', '\r']).trim_end().clone_into(own);
            if let Some(middle) = middle.filter(|_| self.angle != 0.0) {
                let extent = text_extent(own, *size);
                *at = [middle[0] - extent[0] / 2.0, middle[1] - extent[1] / 2.0];
            }
        }
        next
    }

    /// The box of the element as a box that may be turned, for what has one: the shapes with an
    /// inside, pictures and text.
    pub fn frame(&self) -> Option<Frame> {
        match &self.shape {
            Shape::Rect { min, max }
            | Shape::Diamond { min, max }
            | Shape::Ellipse { min, max }
            | Shape::Image { min, max, .. } => Some(Frame {
                angle: self.angle,
                ..Frame::upright(*min, *max)
            }),
            Shape::Text { at, text, size } => {
                let extent = text_extent(text, *size);
                Some(Frame {
                    angle: self.angle,
                    ..Frame::upright(*at, [at[0] + extent[0], at[1] + extent[1]])
                })
            }
            Shape::Stroke { .. } | Shape::Arrow { .. } => None,
        }
    }

    /// The box around what the element is, without the thickness of its line: its top left and
    /// bottom right.
    pub fn extent(&self) -> (Pt, Pt) {
        if let Some(frame) = self.frame() {
            return frame.bounds();
        }
        match &self.shape {
            Shape::Stroke { points } => around_points(points),
            // An arrow that goes around shapes reaches beyond the line between its ends.
            Shape::Arrow { .. } => around_points(&self.route_points()),
            _ => unreachable!("the other shapes have a frame"),
        }
    }

    /// The box the element covers, thickness included: its top left and bottom right.
    pub fn bounds(&self) -> (Pt, Pt) {
        let (min, max) = self.extent();
        // An arrow's head sticks out a little more than its line is thick.
        let pad = match self.shape {
            Shape::Arrow { .. } => self.width + 12.0,
            Shape::Text { .. } | Shape::Image { .. } => 0.0,
            _ => self.width / 2.0,
        };
        ([min[0] - pad, min[1] - pad], [max[0] + pad, max[1] + pad])
    }

    /// Whether a disc of `radius` at `at` touches the element: its line, not the empty inside of
    /// a rectangle or an ellipse, so that what is drawn around something can be erased without
    /// erasing it.
    pub fn touches(&self, at: Pt, radius: f32) -> bool {
        let reach = radius + self.width / 2.0;
        let near = |from: Pt, to: Pt| distance_to_segment(at, from, to) <= reach;
        match &self.shape {
            Shape::Stroke { points } => match points.as_slice() {
                [] => false,
                [only] => near(*only, *only),
                _ => points.windows(2).any(|pair| near(pair[0], pair[1])),
            },
            Shape::Arrow { .. } => self
                .route_points()
                .windows(2)
                .any(|pair| near(pair[0], pair[1])),
            Shape::Rect { .. } | Shape::Diamond { .. } | Shape::Ellipse { .. } => {
                self.outline_distance(at) <= reach
            }
            Shape::Text { .. } => self.covers(at, radius),
            // The eraser passes over a picture to take the lines drawn on it.
            Shape::Image { .. } => false,
        }
    }

    /// How far `at` is from the outline of a shape with an inside.
    fn outline_distance(&self, at: Pt) -> f32 {
        let Some(frame) = self.frame() else {
            return f32::MAX;
        };
        let local = frame.to_local(at);
        let [hx, hy] = frame.half;
        let along = |corners: [Pt; 4]| {
            (0..4)
                .map(|at| distance_to_segment(local, corners[at], corners[(at + 1) % 4]))
                .fold(f32::MAX, f32::min)
        };
        match &self.shape {
            Shape::Rect { .. } => along([[-hx, -hy], [hx, -hy], [hx, hy], [-hx, hy]]),
            Shape::Diamond { .. } => along([[0.0, -hy], [hx, 0.0], [0.0, hy], [-hx, 0.0]]),
            _ => ellipse_distance(local, hx, hy),
        }
    }

    /// Whether `at` is inside a shape that has an inside.
    fn inside(&self, at: Pt, slack: f32) -> bool {
        let Some(frame) = self.frame() else {
            return false;
        };
        let p = frame.to_local(at);
        let (hx, hy) = (frame.half[0] + slack, frame.half[1] + slack);
        match &self.shape {
            Shape::Rect { .. } => p[0].abs() <= hx && p[1].abs() <= hy,
            Shape::Diamond { .. } => p[0].abs() / hx + p[1].abs() / hy <= 1.0,
            _ => (p[0] / hx).powi(2) + (p[1] / hy).powi(2) <= 1.0,
        }
    }

    /// Whether `at`, give or take `slack`, is inside the box of the element, as it is turned.
    fn covers(&self, at: Pt, slack: f32) -> bool {
        if let Some(frame) = self.frame() {
            let p = frame.to_local(at);
            return p[0].abs() <= frame.half[0] + slack && p[1].abs() <= frame.half[1] + slack;
        }
        let (min, max) = self.bounds();
        at[0] >= min[0] - slack
            && at[0] <= max[0] + slack
            && at[1] >= min[1] - slack
            && at[1] <= max[1] + slack
    }

    /// Whether a click `slack` wide at `at` picks the element: its line, as with the eraser,
    /// except for what has a surface: text, pictures, a filled shape and the label of a shape,
    /// which are picked anywhere on them.
    pub fn picks(&self, at: Pt, slack: f32) -> bool {
        match self.shape {
            Shape::Text { .. } | Shape::Image { .. } => self.covers(at, slack),
            Shape::Rect { .. } | Shape::Diamond { .. } | Shape::Ellipse { .. } => {
                self.touches(at, slack)
                    || (self.fill != Fill::None && self.inside(at, slack))
                    || self.label_covers(at, slack)
            }
            _ => self.touches(at, slack),
        }
    }

    /// Whether `at` is on the label of a shape.
    fn label_covers(&self, at: Pt, slack: f32) -> bool {
        if self.label.is_empty() {
            return false;
        }
        let Some(frame) = self.frame() else {
            return false;
        };
        let extent = text_extent(&self.label, self.label_size);
        let p = frame.to_local(at);
        p[0].abs() <= extent[0] / 2.0 + slack && p[1].abs() <= extent[1] / 2.0 + slack
    }

    /// Whether the element is a picture.
    pub fn is_image(&self) -> bool {
        matches!(self.shape, Shape::Image { .. })
    }

    /// Whether the box of the element is inside the box `min`–`max`.
    pub fn within(&self, min: Pt, max: Pt) -> bool {
        let (low, high) = self.bounds();
        low[0] >= min[0] && high[0] <= max[0] && low[1] >= min[1] && high[1] <= max[1]
    }

    /// Whether the box of the element meets the box `min`–`max`.
    pub fn meets(&self, min: Pt, max: Pt) -> bool {
        let (low, high) = self.bounds();
        low[0] <= max[0] && high[0] >= min[0] && low[1] <= max[1] && high[1] >= min[1]
    }

    /// The element carried by `map`, under the name `id`.
    #[must_use]
    pub fn mapped(&self, map: &Map, id: u64) -> Self {
        let mut next = self.clone();
        next.id = id;
        let at = |p: &Pt| map.point(*p);
        let stretch = map.stretch();
        let moved_box = |min: Pt, max: Pt, turn: bool| {
            let frame = Frame::upright(min, max);
            let center = map.point(frame.center);
            let half = [frame.half[0] * stretch[0], frame.half[1] * stretch[1]];
            (center, half, if turn { map.turn() } else { 0.0 })
        };
        match &mut next.shape {
            Shape::Stroke { points } => points.iter_mut().for_each(|p| *p = at(p)),
            Shape::Arrow { from, to } => {
                *from = at(from);
                *to = at(to);
                next.waypoints.iter_mut().for_each(|p| *p = at(p));
            }
            Shape::Rect { min, max }
            | Shape::Diamond { min, max }
            | Shape::Ellipse { min, max }
            | Shape::Image { min, max, .. } => {
                let (center, half, turn) = moved_box(*min, *max, true);
                (*min, *max) = around(center, half);
                next.angle = self.angle + turn;
            }
            Shape::Text {
                at: corner,
                text,
                size,
            } => {
                let extent = text_extent(text, *size);
                let middle = map.point([corner[0] + extent[0] / 2.0, corner[1] + extent[1] / 2.0]);
                let scale = f32::midpoint(stretch[0], stretch[1]);
                *size = (*size * scale).clamp(4.0, 400.0);
                let extent = text_extent(text, *size);
                *corner = [middle[0] - extent[0] / 2.0, middle[1] - extent[1] / 2.0];
                next.angle = self.angle + map.turn();
            }
        }
        // Tied ends are put on their shapes again, which works out the axis of an elbow.
        if self.start_bind.is_none() && self.end_bind.is_none() {
            next = next.aimed();
        }
        next
    }

    /// The arrow with its start or its end at `to` and tied to the element `tie`, or to none; the
    /// same element for anything but an arrow.
    #[must_use]
    pub fn with_end(&self, start: bool, to: Pt, tie: Option<u64>) -> Self {
        let mut next = self.clone();
        if let Shape::Arrow { from, to: end } = &mut next.shape {
            if start {
                *from = to;
                next.start_bind = tie;
            } else {
                *end = to;
                next.end_bind = tie;
            }
        }
        next.aimed()
    }

    /// The element moved by `delta`, under the name `id`.
    #[must_use]
    pub fn moved(&self, delta: Pt, id: u64) -> Self {
        let mut next = self.clone();
        next.id = id;
        let by = |p: &mut Pt| *p = [p[0] + delta[0], p[1] + delta[1]];
        match &mut next.shape {
            Shape::Stroke { points } => points.iter_mut().for_each(by),
            Shape::Arrow { from, to } => {
                by(from);
                by(to);
                next.waypoints.iter_mut().for_each(by);
            }
            Shape::Rect { min, max }
            | Shape::Diamond { min, max }
            | Shape::Ellipse { min, max }
            | Shape::Image { min, max, .. } => {
                by(min);
                by(max);
            }
            Shape::Text { at, .. } => by(at),
        }
        next
    }
}

/// The box of the given half sides around `center`.
fn around(center: Pt, half: Pt) -> (Pt, Pt) {
    (
        [center[0] - half[0], center[1] - half[1]],
        [center[0] + half[0], center[1] + half[1]],
    )
}

/// About how far `p`, given relative to the middle of an ellipse of the radii `rx` and `ry`, is
/// from its outline: the distance in the space where the ellipse is a circle, scaled back by the
/// smaller radius. Exact for a circle and close enough for what a pointer does to a drawing.
fn ellipse_distance(p: Pt, rx: f32, ry: f32) -> f32 {
    let radii = [rx.max(0.01), ry.max(0.01)];
    let unit = [p[0] / radii[0], p[1] / radii[1]];
    (unit[0].hypot(unit[1]) - 1.0).abs() * radii[0].min(radii[1])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn element(shape: Shape) -> Element {
        let mut element = Element::new(1, shape, &Style::default());
        element.width = 2.0;
        element
    }

    #[test]
    fn corners_are_put_in_order() {
        let Some(Shape::Rect { min, max }) = Shape::rect([10.0, 20.0], [0.0, 5.0]) else {
            panic!("a rectangle");
        };
        assert_eq!((min, max), ([0.0, 5.0], [10.0, 20.0]));
    }

    #[test]
    fn a_click_that_moved_a_little_draws_nothing() {
        assert!(Shape::rect([0.0, 0.0], [1.0, 1.0]).is_none());
        assert!(Shape::diamond([0.0, 0.0], [1.0, 1.0]).is_none());
        assert!(Shape::arrow([0.0, 0.0], [2.0, 1.0]).is_none());
        assert!(Shape::text([0.0, 0.0], "  \n ", 20.0).is_none());
    }

    #[test]
    fn a_rectangle_is_touched_on_its_line_and_not_inside() {
        let rect = element(Shape::rect([0.0, 0.0], [100.0, 100.0]).expect("big enough"));
        assert!(rect.touches([50.0, 1.0], 3.0));
        assert!(rect.touches([100.0, 60.0], 3.0));
        assert!(!rect.touches([50.0, 50.0], 3.0));
    }

    #[test]
    fn a_diamond_is_touched_on_its_sides() {
        let diamond = element(Shape::diamond([0.0, 0.0], [100.0, 100.0]).expect("big enough"));
        assert!(diamond.touches([25.0, 25.0], 2.0));
        assert!(diamond.touches([50.0, 0.5], 2.0));
        assert!(
            !diamond.touches([5.0, 5.0], 2.0),
            "the corner of its box is empty"
        );
        assert!(!diamond.touches([50.0, 50.0], 2.0));
    }

    #[test]
    fn an_ellipse_is_touched_on_its_outline() {
        let ellipse = element(Shape::ellipse([0.0, 0.0], [100.0, 50.0]).expect("big enough"));
        assert!(ellipse.touches([50.0, 0.5], 3.0));
        assert!(ellipse.touches([100.0, 25.0], 3.0));
        assert!(!ellipse.touches([50.0, 25.0], 3.0));
    }

    #[test]
    fn a_turned_rectangle_is_touched_where_it_is_drawn() {
        let mut rect = element(Shape::rect([0.0, 0.0], [100.0, 20.0]).expect("big enough"));
        rect.angle = std::f32::consts::FRAC_PI_2;
        // Turned a quarter, it stands 20 wide and 100 high about the point (50, 10).
        assert!(rect.touches([50.0, -39.0], 3.0));
        assert!(!rect.touches([95.0, 10.0], 3.0));
        let (min, max) = rect.bounds();
        assert!(min[1] < -39.0 && max[1] > 59.0);
    }

    #[test]
    fn a_stroke_is_touched_near_any_of_its_segments() {
        let stroke = element(Shape::Stroke {
            points: vec![[0.0, 0.0], [50.0, 0.0], [50.0, 50.0]],
        });
        assert!(stroke.touches([25.0, 2.0], 2.0));
        assert!(stroke.touches([52.0, 30.0], 2.0));
        assert!(!stroke.touches([20.0, 30.0], 2.0));
    }

    #[test]
    fn text_is_touched_anywhere_inside_it() {
        let text = element(Shape::text([10.0, 10.0], "hello", 20.0).expect("not blank"));
        assert!(text.touches([20.0, 20.0], 1.0));
        assert!(!text.touches([500.0, 500.0], 1.0));
    }

    #[test]
    fn text_of_several_lines_is_as_tall_as_its_lines() {
        let one = text_extent("hello", 20.0);
        let two = text_extent("hello\nhi", 20.0);
        assert!((two[1] - 2.0 * one[1]).abs() < 1e-3);
        assert!((two[0] - one[0]).abs() < 1e-3, "as wide as the longer line");
    }

    #[test]
    fn a_reference_in_a_text_takes_the_room_of_its_chip() {
        let words = text_extent("see main.rs:12", 20.0);
        let link = crate::FileRef::new(None, "src/main.rs", Some(12), "").markdown();
        let chip = text_extent(&format!("see {link}"), 20.0);
        // The label is the same, and the chip has room around it that the words do not.
        assert!(chip[0] > words[0]);
        assert!((chip[1] - words[1]).abs() < 1e-3);
        let wide = text_extent(
            &format!(
                "ab
{link}"
            ),
            20.0,
        );
        assert!(
            (wide[0] - text_extent(&link, 20.0)[0]).abs() < 1e-3,
            "the widest line"
        );
    }

    #[test]
    fn a_text_is_as_wide_as_its_words_are_measured_to_be() {
        let measure = |words: &str, size: f32| {
            words
                .chars()
                .map(|ch| if ch == 'i' { 0.25 } else { 0.7 })
                .sum::<f32>()
                * size
        };
        assert!((extent_by("iiii", 20.0, measure)[0] - 20.0).abs() < 1e-3);
        assert!((extent_by("WWWW", 20.0, measure)[0] - 56.0).abs() < 1e-3);
        assert!(
            (extent_by(
                "ii
WWW
ii",
                20.0,
                measure
            )[0] - 42.0)
                .abs()
                < 1e-3,
            "the widest line"
        );
        // A text with nothing in it has room for the cursor.
        assert!((extent_by("", 20.0, measure)[0] - 14.0).abs() < 1e-3);
        // The label of a chip is measured smaller than the words around it.
        let link = crate::FileRef::new(None, "a.rs", None, "").markdown();
        let chip = extent_by(&link, 20.0, measure);
        let label = crate::FileRef::new(None, "a.rs", None, "").label();
        let expected = measure(&label, 20.0 * crate::CHIP_LABEL)
            + 20.0 * (crate::CHIP_PAD * 3.0 + crate::CHIP_ICON);
        assert!((chip[0] - expected).abs() < 1e-3, "{} {expected}", chip[0]);
    }

    #[test]
    fn bounds_cover_the_thickness_of_the_line() {
        let rect = element(Shape::rect([0.0, 0.0], [10.0, 10.0]).expect("big enough"));
        assert_eq!(rect.bounds(), ([-1.0, -1.0], [11.0, 11.0]));
    }

    fn picture() -> Element {
        element(Shape::image([100.0, 100.0], [200.0, 100.0], "a.png"))
    }

    #[test]
    fn a_picture_is_picked_anywhere_on_it_and_not_erased() {
        let picture = picture();
        assert!(picture.picks([150.0, 150.0], 2.0));
        assert!(picture.picks([99.0, 99.0], 2.0));
        assert!(!picture.picks([50.0, 50.0], 2.0));
        assert!(
            !picture.touches([150.0, 150.0], 5.0),
            "the eraser leaves it"
        );
        assert!(picture.is_image());
    }

    #[test]
    fn a_shape_is_picked_by_its_line_and_by_its_inside_only_when_filled() {
        let mut rect = element(Shape::rect([0.0, 0.0], [100.0, 100.0]).expect("big enough"));
        assert!(rect.picks([50.0, 0.0], 3.0));
        assert!(
            !rect.picks([50.0, 50.0], 3.0),
            "what is inside stays reachable"
        );
        rect.fill = Fill::Solid;
        assert!(rect.picks([50.0, 50.0], 3.0));
        assert!(!rect.picks([150.0, 50.0], 3.0));
        let text = element(Shape::text([0.0, 0.0], "hello", 20.0).expect("not blank"));
        assert!(text.picks([10.0, 10.0], 1.0));
    }

    #[test]
    fn the_label_of_a_shape_picks_it() {
        let mut rect = element(Shape::rect([0.0, 0.0], [200.0, 100.0]).expect("big enough"));
        assert!(!rect.picks([100.0, 50.0], 2.0));
        rect.label = "hello".to_owned();
        assert!(rect.picks([100.0, 50.0], 2.0));
        assert!(!rect.picks([100.0, 10.0], 2.0));
    }

    #[test]
    fn a_picture_has_at_least_a_small_box() {
        let Shape::Image { min, max, .. } = Shape::image([0.0, 0.0], [0.0, 0.0], "a.png") else {
            panic!("a picture");
        };
        assert_eq!(
            (max[0] - min[0], max[1] - min[1]),
            (MIN_IMAGE_SIDE, MIN_IMAGE_SIDE)
        );
    }

    #[test]
    fn moving_an_element_moves_all_of_it_and_renames_it() {
        let moved = picture().moved([10.0, -5.0], 9);
        assert_eq!(moved.id, 9);
        assert_eq!(moved.key, picture().key, "it is still the same element");
        assert_eq!(moved.bounds(), ([110.0, 95.0], [310.0, 195.0]));
        let stroke = element(Shape::Stroke {
            points: vec![[0.0, 0.0], [1.0, 2.0]],
        });
        let Shape::Stroke { points } = stroke.moved([3.0, 3.0], 2).shape else {
            panic!("a stroke");
        };
        assert_eq!(points, [[3.0, 3.0], [4.0, 5.0]]);
        let arrow = element(Shape::arrow([0.0, 0.0], [10.0, 10.0]).expect("long enough"));
        let Shape::Arrow { from, to } = arrow.moved([1.0, 1.0], 3).shape else {
            panic!("an arrow");
        };
        assert_eq!((from, to), ([1.0, 1.0], [11.0, 11.0]));
    }

    #[test]
    fn a_box_holds_the_elements_inside_it_and_meets_those_it_overlaps() {
        let picture = picture();
        assert!(picture.meets([0.0, 0.0], [120.0, 120.0]));
        assert!(picture.meets([150.0, 120.0], [160.0, 130.0]), "inside it");
        assert!(!picture.meets([0.0, 0.0], [50.0, 50.0]));
        assert!(!picture.meets([400.0, 400.0], [500.0, 500.0]));
        assert!(picture.within([0.0, 0.0], [400.0, 400.0]));
        assert!(!picture.within([0.0, 0.0], [250.0, 250.0]));
    }

    #[test]
    fn turned_text_keeps_its_middle_when_its_words_change() {
        let mut turned = element(Shape::text([100.0, 100.0], "one", 20.0).expect("not blank"));
        turned.angle = 0.5;
        let before = turned.frame().expect("a box").center;
        let longer = turned.with_text("a much longer line", 2);
        let after = longer.frame().expect("a box").center;
        assert!(
            (before[0] - after[0]).abs() < 1e-3 && (before[1] - after[1]).abs() < 1e-3,
            "{before:?} {after:?}"
        );
        // Upright text grows to the right of the corner it starts at.
        let upright = element(Shape::text([100.0, 100.0], "one", 20.0).expect("not blank"));
        let wider = upright.with_text("a much longer line", 3);
        let Shape::Text { at, .. } = wider.shape else {
            panic!("text");
        };
        assert!((at[0] - 100.0).abs() < 1e-4 && (at[1] - 100.0).abs() < 1e-4);
    }

    #[test]
    fn mapping_a_resize_stretches_every_kind_of_element() {
        let frame = Frame::upright([0.0, 0.0], [100.0, 100.0]);
        let map = Map::resizing(
            frame,
            super::super::xform::Handle::SouthEast,
            [200.0, 300.0],
            (false, false),
        );
        let rect = element(Shape::rect([0.0, 0.0], [100.0, 100.0]).expect("big enough"));
        let (min, max) = rect.mapped(&map, 5).extent();
        assert_eq!((min, max), ([0.0, 0.0], [200.0, 300.0]));
        let stroke = element(Shape::Stroke {
            points: vec![[0.0, 0.0], [100.0, 100.0]],
        });
        let Shape::Stroke { points } = stroke.mapped(&map, 6).shape else {
            panic!("a stroke");
        };
        assert_eq!(points[1], [200.0, 300.0]);
        let text = element(Shape::text([0.0, 0.0], "hello", 20.0).expect("not blank"));
        let Shape::Text { size, .. } = text.mapped(&map, 7).shape else {
            panic!("text");
        };
        assert!(size > 20.0, "text grows with its box");
    }

    #[test]
    fn mapping_a_turn_turns_a_shape_and_carries_the_others_around() {
        let frame = Frame::upright([0.0, 0.0], [100.0, 100.0]);
        let map = Map::rotation(frame, 0.5);
        let rect = element(Shape::rect([0.0, 0.0], [100.0, 100.0]).expect("big enough"));
        assert!((rect.mapped(&map, 5).angle - 0.5).abs() < 1e-6);
        let arrow = element(Shape::arrow([0.0, 50.0], [100.0, 50.0]).expect("long enough"));
        let Shape::Arrow { from, .. } = arrow.mapped(&map, 6).shape else {
            panic!("an arrow");
        };
        assert!(
            (from[0] - 50.0).abs() > 1.0,
            "its end went round the middle"
        );
    }

    #[test]
    fn a_turned_picture_is_picked_where_it_is_drawn() {
        let mut picture = picture();
        picture.angle = std::f32::consts::FRAC_PI_2;
        // 200 wide and 100 high about (200, 150): turned a quarter it is 100 wide, 200 high.
        assert!(picture.picks([200.0, 60.0], 1.0));
        assert!(picture.picks([200.0, 240.0], 1.0));
        assert!(
            !picture.picks([120.0, 150.0], 1.0),
            "where it was is empty now"
        );
        let (min, max) = picture.bounds();
        assert!((min[1] - 50.0).abs() < 1e-3 && (max[1] - 250.0).abs() < 1e-3);
    }

    #[test]
    fn turned_text_is_picked_where_it_is_drawn_and_keeps_its_place_in_the_middle() {
        let mut text = element(Shape::text([0.0, 0.0], "hello world", 20.0).expect("text"));
        let middle = text.frame().expect("a box").center;
        text.angle = std::f32::consts::FRAC_PI_2;
        assert_eq!(text.frame().expect("a box").center, middle);
        let extent = text_extent("hello world", 20.0);
        // Turned a quarter, what was its width is its height above the middle.
        assert!(text.picks([middle[0], middle[1] - extent[0] / 2.0 + 2.0], 1.0));
        assert!(!text.picks([middle[0] + extent[0] / 2.0 - 2.0, middle[1]], 1.0));
    }

    #[test]
    fn mapping_a_turn_turns_text_and_pictures_about_the_middle_of_the_map() {
        let map = Map::rotation(Frame::upright([0.0, 0.0], [400.0, 400.0]), 0.5);
        let text = element(Shape::text([0.0, 0.0], "hello", 20.0).expect("text"));
        let turned = text.mapped(&map, 8);
        assert!((turned.angle - 0.5).abs() < 1e-6);
        let Shape::Text { size, .. } = turned.shape else {
            panic!("text");
        };
        assert!((size - 20.0).abs() < 1e-3, "turning does not resize");
        let picture = picture().mapped(&map, 9);
        assert!((picture.angle - 0.5).abs() < 1e-6);
        let again = picture.mapped(&map, 10);
        assert!((again.angle - 1.0).abs() < 1e-6, "turns add up");
    }

    #[test]
    fn a_turn_is_kept_by_the_file_and_an_old_file_has_none() {
        let mut text = element(Shape::text([0.0, 0.0], "hello", 20.0).expect("text"));
        text.angle = 0.75;
        let json = serde_json::to_string(&text).expect("serializes");
        assert!(json.contains("angle"));
        assert_eq!(
            serde_json::from_str::<Element>(&json).expect("parses"),
            text
        );
        let old = r#"{"id":1,"shape":{"type":"image","min":[0,0],"max":[9,9],"file":"a.png"}}"#;
        let picture: Element = serde_json::from_str(old).expect("parses");
        assert!(picture.angle.abs() < f32::EPSILON);
    }

    #[test]
    fn an_elbow_arrow_is_touched_on_its_bends_and_not_on_its_diagonal() {
        let style = Style {
            route: Route::Elbow,
            ..Style::default()
        };
        let arrow = Element::new(
            1,
            Shape::arrow([0.0, 0.0], [100.0, 100.0]).expect("long"),
            &style,
        );
        // Sideways first, as the ends are as far one way as the other.
        assert!(arrow.touches([25.0, 0.0], 2.0));
        assert!(arrow.touches([50.0, 60.0], 2.0));
        assert!(arrow.touches([75.0, 100.0], 2.0));
        assert!(!arrow.touches([20.0, 20.0], 2.0), "the diagonal is empty");
    }

    #[test]
    fn changing_the_route_of_an_arrow_aims_it() {
        let arrow = element(Shape::arrow([0.0, 0.0], [10.0, 90.0]).expect("long"));
        assert!(arrow.takes(Prop::Route(Route::Elbow)));
        let elbow = arrow.with_prop(Prop::Route(Route::Elbow), 2);
        assert_eq!(elbow.route, Route::Elbow);
        assert!(elbow.vertical, "it goes further down than across");
        let back = elbow.with_prop(Prop::Route(Route::Straight), 3);
        assert!(!back.vertical);
        let rect = element(Shape::rect([0.0, 0.0], [10.0, 10.0]).expect("big"));
        assert!(!rect.takes(Prop::Route(Route::Elbow)));
    }

    #[test]
    fn a_setting_means_something_only_to_what_has_it() {
        let rect = element(Shape::rect([0.0, 0.0], [10.0, 10.0]).expect("big enough"));
        let stroke = element(Shape::Stroke {
            points: vec![[0.0, 0.0], [5.0, 5.0]],
        });
        assert!(rect.takes(Prop::Fill(Fill::Solid)));
        assert!(!stroke.takes(Prop::Fill(Fill::Solid)));
        assert_eq!(
            stroke.with_prop(Prop::Fill(Fill::Solid), 9).fill,
            Fill::None
        );
        assert_eq!(rect.with_prop(Prop::Fill(Fill::Solid), 9).fill, Fill::Solid);
        assert_eq!(rect.with_prop(Prop::TextSize(40.0), 9).label_size, 40.0);
        let text = element(Shape::text([0.0, 0.0], "a", 20.0).expect("not blank"));
        let Shape::Text { size, .. } = text.with_prop(Prop::TextSize(40.0), 9).shape else {
            panic!("text");
        };
        assert!((size - 40.0).abs() < f32::EPSILON);
    }

    #[test]
    fn a_picture_round_trips_through_json() {
        let picture = picture();
        let text = serde_json::to_string(&picture).expect("serializes");
        assert!(text.contains(r#""type":"image""#));
        assert!(text.contains(r#""file":"a.png""#));
        assert_eq!(
            serde_json::from_str::<Element>(&text).expect("parses"),
            picture
        );
    }

    #[test]
    fn an_element_round_trips_through_json_and_keeps_only_what_is_not_usual() {
        let mut element = element(Shape::Arrow {
            from: [1.0, 2.0],
            to: [3.0, 4.0],
        });
        let text = serde_json::to_string(&element).expect("serializes");
        assert!(text.contains(r#""type":"arrow""#));
        assert!(!text.contains("fill"), "{text}");
        assert!(!text.contains("opacity"), "{text}");
        element.end_head = Head::None;
        element.start_bind = Some(7);
        element.dash = Dash::Dashed;
        let text = serde_json::to_string(&element).expect("serializes");
        assert_eq!(
            serde_json::from_str::<Element>(&text).expect("parses"),
            element
        );
    }

    #[test]
    fn a_drawing_from_before_the_styles_is_read_with_the_usual_ones() {
        let old =
            r#"{"id":4,"shape":{"type":"arrow","from":[0,0],"to":[9,9]},"ink":"red","width":2.5}"#;
        let element: Element = serde_json::from_str(old).expect("parses");
        assert_eq!(element.ink, Ink::Red);
        assert_eq!(element.end_head, Head::Arrow, "an arrow had a head");
        assert_eq!(element.start_head, Head::None);
        assert_eq!(element.fill, Fill::None);
        assert!((element.opacity - 1.0).abs() < f32::EPSILON);
        assert_eq!(element.key, 0, "normalized when the drawing is read");
    }
}
