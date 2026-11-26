//! The things a drawing is made of.

use serde::{Deserialize, Serialize};

use super::geometry::{Pt, distance_to_segment};

/// The size text is drawn at unless the drawing says otherwise, in canvas units.
pub const TEXT_SIZE: f32 = 20.0;
/// The width lines are drawn with, in canvas units.
pub const STROKE_WIDTH: f32 = 2.5;

/// What the pointer does on the canvas.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Tool {
    /// Picks elements, alone or with a box dragged around them, and moves, resizes and
    /// deletes what is picked.
    Select,
    /// Draws a freehand line.
    #[default]
    Pen,
    /// Draws a rectangle from corner to corner.
    Rectangle,
    /// Draws an ellipse inside the box that is dragged.
    Ellipse,
    /// Draws an arrow from where the pointer went down to where it comes up.
    Arrow,
    /// Puts a line of text where it is clicked.
    Text,
    /// Removes what the pointer passes over.
    Eraser,
    /// Moves the canvas.
    Hand,
}

/// A color of the drawing, by what it is for rather than by its value, so that the same drawing
/// reads on a dark theme and on a light one. The interface turns each into a color of the theme
/// in use.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Ink {
    /// The text color of the theme: white on a dark one, black on a light one.
    #[default]
    Ink,
    /// A red.
    Red,
    /// An amber.
    Amber,
    /// A green.
    Green,
    /// A blue.
    Blue,
    /// A violet.
    Violet,
}

impl Ink {
    /// Every ink, in the order they are offered.
    pub const ALL: [Self; 6] = [
        Self::Ink,
        Self::Red,
        Self::Amber,
        Self::Green,
        Self::Blue,
        Self::Violet,
    ];

    /// The name of the ink for a tooltip.
    pub fn label(self) -> &'static str {
        match self {
            Self::Ink => "Ink",
            Self::Red => "Red",
            Self::Amber => "Amber",
            Self::Green => "Green",
            Self::Blue => "Blue",
            Self::Violet => "Violet",
        }
    }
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
    /// The ellipse inside a box.
    Ellipse {
        /// The corner of the box with the smaller coordinates.
        min: Pt,
        /// The opposite corner.
        max: Pt,
    },
    /// A line with a head at its end.
    Arrow {
        /// The tail.
        from: Pt,
        /// The head.
        to: Pt,
    },
    /// A line of text.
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
    /// Names the element in the drawing.
    pub id: u64,
    /// What it is and where.
    pub shape: Shape,
    /// What color it is drawn in.
    #[serde(default)]
    pub ink: Ink,
    /// How thick its lines are.
    #[serde(default = "default_width")]
    pub width: f32,
}

fn default_width() -> f32 {
    STROKE_WIDTH
}

/// The smallest side of a picture's box, in canvas units: one that is dragged smaller is kept
/// at this.
pub const MIN_IMAGE_SIDE: f32 = 16.0;

/// The box a line of `text` at `size` takes, which the text is not measured for: letters are a
/// little over half as wide as they are tall in the interface's font.
pub fn text_extent(text: &str, size: f32) -> Pt {
    // A reference is drawn as its label in a chip, which has room for an icon and its edges.
    let columns: usize = crate::pieces(text)
        .iter()
        .map(|piece| match piece {
            crate::Piece::Words(words) => words.chars().count(),
            crate::Piece::Place(found) => found.reference.label().chars().count() + CHIP_COLUMNS,
        })
        .sum::<usize>()
        .max(1);
    #[allow(clippy::cast_precision_loss)]
    [columns as f32 * size * 0.58, size * 1.3]
}

/// The columns of room a chip takes around its label, in the box a text is taken to have.
const CHIP_COLUMNS: usize = 3;

fn corners(a: Pt, b: Pt) -> (Pt, Pt) {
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

    /// A line of text, or none when it is blank.
    pub fn text(at: Pt, text: &str) -> Option<Self> {
        let text = text.trim();
        (!text.is_empty()).then(|| Self::Text {
            at,
            text: text.to_owned(),
            size: TEXT_SIZE,
        })
    }
}

/// The two ends of the head of an arrow from `from` to `to` drawn with lines `width` thick,
/// which its tip joins: the lines of the head lean back from the tip by a quarter of a turn
/// less a little.
pub fn arrow_head(from: Pt, to: Pt, width: f32) -> [Pt; 2] {
    const SPREAD: f32 = 0.45;
    let angle = (to[1] - from[1]).atan2(to[0] - from[0]);
    let length = (width * 4.0).max(12.0);
    [SPREAD, -SPREAD].map(|spread| {
        let back = angle + std::f32::consts::PI + spread;
        [to[0] + length * back.cos(), to[1] + length * back.sin()]
    })
}

/// Whether a box is bigger than a click that moved by accident.
fn big_enough(min: Pt, max: Pt) -> bool {
    (max[0] - min[0]).hypot(max[1] - min[1]) >= 4.0
}

impl Element {
    /// The box the element covers, thickness included: its top left and bottom right.
    pub fn bounds(&self) -> (Pt, Pt) {
        let (min, max) = match &self.shape {
            Shape::Stroke { points } => {
                points
                    .iter()
                    .fold(([f32::MAX; 2], [f32::MIN; 2]), |(min, max), p| {
                        (
                            [min[0].min(p[0]), min[1].min(p[1])],
                            [max[0].max(p[0]), max[1].max(p[1])],
                        )
                    })
            }
            Shape::Rect { min, max }
            | Shape::Ellipse { min, max }
            | Shape::Image { min, max, .. } => (*min, *max),
            Shape::Arrow { from, to } => corners(*from, *to),
            Shape::Text { at, text, size } => {
                let extent = text_extent(text, *size);
                (*at, [at[0] + extent[0], at[1] + extent[1]])
            }
        };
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
            Shape::Rect { min, max } => {
                let (top_right, bottom_left) = ([max[0], min[1]], [min[0], max[1]]);
                near(*min, top_right)
                    || near(top_right, *max)
                    || near(*max, bottom_left)
                    || near(bottom_left, *min)
            }
            Shape::Ellipse { min, max } => ellipse_distance(at, *min, *max) <= reach,
            Shape::Arrow { from, to } => near(*from, *to),
            Shape::Text { .. } => self.covers(at, radius),
            // The eraser passes over a picture to take the lines drawn on it.
            Shape::Image { .. } => false,
        }
    }

    /// Whether `at`, give or take `slack`, is inside the box of the element.
    fn covers(&self, at: Pt, slack: f32) -> bool {
        let (min, max) = self.bounds();
        at[0] >= min[0] - slack
            && at[0] <= max[0] + slack
            && at[1] >= min[1] - slack
            && at[1] <= max[1] + slack
    }

    /// Whether a click `slack` wide at `at` picks the element: its line, as with the eraser,
    /// except for what has a surface, text and pictures, which is picked anywhere on it.
    pub fn picks(&self, at: Pt, slack: f32) -> bool {
        match self.shape {
            Shape::Text { .. } | Shape::Image { .. } => self.covers(at, slack),
            _ => self.touches(at, slack),
        }
    }

    /// Whether the element is a picture, which is drawn under every other kind.
    pub fn is_image(&self) -> bool {
        matches!(self.shape, Shape::Image { .. })
    }

    /// Whether the box of the element meets the box `min`–`max`.
    pub fn meets(&self, min: Pt, max: Pt) -> bool {
        let (low, high) = self.bounds();
        low[0] <= max[0] && high[0] >= min[0] && low[1] <= max[1] && high[1] >= min[1]
    }

    /// The element moved by `delta`, under the name `id`.
    #[must_use]
    pub fn moved(&self, delta: Pt, id: u64) -> Self {
        let by = |p: &Pt| [p[0] + delta[0], p[1] + delta[1]];
        let shape = match &self.shape {
            Shape::Stroke { points } => Shape::Stroke {
                points: points.iter().map(by).collect(),
            },
            Shape::Rect { min, max } => Shape::Rect {
                min: by(min),
                max: by(max),
            },
            Shape::Ellipse { min, max } => Shape::Ellipse {
                min: by(min),
                max: by(max),
            },
            Shape::Arrow { from, to } => Shape::Arrow {
                from: by(from),
                to: by(to),
            },
            Shape::Text { at, text, size } => Shape::Text {
                at: by(at),
                text: text.clone(),
                size: *size,
            },
            Shape::Image { min, max, file } => Shape::Image {
                min: by(min),
                max: by(max),
                file: file.clone(),
            },
        };
        Self {
            id,
            shape,
            ink: self.ink,
            width: self.width,
        }
    }

    /// The picture with its box changed to `min`–`max`, under the name `id`; the same element
    /// for anything but a picture.
    #[must_use]
    pub fn with_box(&self, min: Pt, max: Pt, id: u64) -> Self {
        let shape = match &self.shape {
            Shape::Image { file, .. } => Shape::Image {
                min,
                max,
                file: file.clone(),
            },
            other => other.clone(),
        };
        Self {
            id,
            shape,
            ink: self.ink,
            width: self.width,
        }
    }
}

/// The box `min`–`max` of a picture dragged from its corner `grip` to `to`, the corner across
/// from it staying where it is. Each side keeps at least [`MIN_IMAGE_SIDE`], and dragging past
/// the corner across turns the box over. With `keep_ratio` the box keeps the proportions it
/// had, following whichever way the pointer went further.
pub fn resized_box(min: Pt, max: Pt, grip: Pt, to: Pt, keep_ratio: bool) -> (Pt, Pt) {
    let across = |at: f32, low: f32, high: f32| {
        if (at - low).abs() < (at - high).abs() {
            high
        } else {
            low
        }
    };
    let anchor = [
        across(grip[0], min[0], max[0]),
        across(grip[1], min[1], max[1]),
    ];
    let (width, height) = (max[0] - min[0], max[1] - min[1]);
    let mut side = [
        (to[0] - anchor[0]).abs().max(MIN_IMAGE_SIDE),
        (to[1] - anchor[1]).abs().max(MIN_IMAGE_SIDE),
    ];
    if keep_ratio && width > 0.0 && height > 0.0 {
        let scale = (side[0] / width).max(side[1] / height);
        side = [
            (width * scale).max(MIN_IMAGE_SIDE),
            (height * scale).max(MIN_IMAGE_SIDE),
        ];
    }
    let way = |value: f32| if value < 0.0 { -1.0 } else { 1.0 };
    let far = [
        anchor[0] + way(to[0] - anchor[0]) * side[0],
        anchor[1] + way(to[1] - anchor[1]) * side[1],
    ];
    corners(anchor, far)
}

/// About how far `p` is from the outline of the ellipse in the box `min`–`max`: the distance in
/// the space where the ellipse is a circle, scaled back by the smaller radius. Exact for a
/// circle and close enough for what a pointer does to a drawing.
fn ellipse_distance(p: Pt, min: Pt, max: Pt) -> f32 {
    let center = [f32::midpoint(min[0], max[0]), f32::midpoint(min[1], max[1])];
    let radii = [
        ((max[0] - min[0]) / 2.0).max(0.01),
        ((max[1] - min[1]) / 2.0).max(0.01),
    ];
    let unit = [(p[0] - center[0]) / radii[0], (p[1] - center[1]) / radii[1]];
    (unit[0].hypot(unit[1]) - 1.0).abs() * radii[0].min(radii[1])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn element(shape: Shape) -> Element {
        Element {
            id: 1,
            shape,
            ink: Ink::Ink,
            width: 2.0,
        }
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
        assert!(Shape::arrow([0.0, 0.0], [2.0, 1.0]).is_none());
        assert!(Shape::text([0.0, 0.0], "  ").is_none());
    }

    #[test]
    fn a_rectangle_is_touched_on_its_line_and_not_inside() {
        let rect = element(Shape::rect([0.0, 0.0], [100.0, 100.0]).expect("big enough"));
        assert!(rect.touches([50.0, 1.0], 3.0));
        assert!(rect.touches([100.0, 60.0], 3.0));
        assert!(!rect.touches([50.0, 50.0], 3.0));
    }

    #[test]
    fn an_ellipse_is_touched_on_its_outline() {
        let ellipse = element(Shape::ellipse([0.0, 0.0], [100.0, 50.0]).expect("big enough"));
        assert!(ellipse.touches([50.0, 0.5], 3.0));
        assert!(ellipse.touches([100.0, 25.0], 3.0));
        assert!(!ellipse.touches([50.0, 25.0], 3.0));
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
        let text = element(Shape::text([10.0, 10.0], "hello").expect("not blank"));
        assert!(text.touches([20.0, 20.0], 1.0));
        assert!(!text.touches([500.0, 500.0], 1.0));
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
    fn a_rectangle_is_picked_by_its_line_and_text_anywhere() {
        let rect = element(Shape::rect([0.0, 0.0], [100.0, 100.0]).expect("big enough"));
        assert!(rect.picks([50.0, 0.0], 3.0));
        assert!(
            !rect.picks([50.0, 50.0], 3.0),
            "what is inside stays reachable"
        );
        let text = element(Shape::text([0.0, 0.0], "hello").expect("not blank"));
        assert!(text.picks([10.0, 10.0], 1.0));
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
    fn a_box_meets_the_elements_it_overlaps() {
        let picture = picture();
        assert!(picture.meets([0.0, 0.0], [120.0, 120.0]));
        assert!(picture.meets([150.0, 120.0], [160.0, 130.0]), "inside it");
        assert!(!picture.meets([0.0, 0.0], [50.0, 50.0]));
        assert!(!picture.meets([400.0, 400.0], [500.0, 500.0]));
    }

    #[test]
    fn dragging_a_corner_keeps_the_opposite_corner_in_place() {
        let (min, max) = ([100.0, 100.0], [300.0, 200.0]);
        let (low, high) = resized_box(min, max, [300.0, 200.0], [400.0, 260.0], false);
        assert_eq!((low, high), ([100.0, 100.0], [400.0, 260.0]));
        let (low, high) = resized_box(min, max, [100.0, 100.0], [50.0, 70.0], false);
        assert_eq!((low, high), ([50.0, 70.0], [300.0, 200.0]));
    }

    #[test]
    fn dragging_past_the_opposite_corner_turns_the_box_and_never_collapses_it() {
        let (min, max) = ([100.0, 100.0], [300.0, 200.0]);
        let (low, high) = resized_box(min, max, [300.0, 200.0], [40.0, 30.0], false);
        assert_eq!((low, high), ([40.0, 30.0], [100.0, 100.0]));
        let (low, high) = resized_box(min, max, [300.0, 200.0], [100.0, 100.0], false);
        assert_eq!(high[0] - low[0], MIN_IMAGE_SIDE);
        assert_eq!(high[1] - low[1], MIN_IMAGE_SIDE);
    }

    #[test]
    fn shift_keeps_the_proportions_following_the_longer_way_the_pointer_went() {
        let (min, max) = ([0.0, 0.0], [200.0, 100.0]);
        let (low, high) = resized_box(min, max, [200.0, 100.0], [400.0, 110.0], true);
        assert_eq!((low, high), ([0.0, 0.0], [400.0, 200.0]));
        let (low, high) = resized_box(min, max, [200.0, 100.0], [210.0, 300.0], true);
        assert_eq!((low, high), ([0.0, 0.0], [600.0, 300.0]));
        // From the top left corner the box grows toward the top left.
        let (low, high) = resized_box(min, max, [0.0, 0.0], [-200.0, -50.0], true);
        assert_eq!((low, high), ([-200.0, -100.0], [200.0, 100.0]));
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
    fn an_element_round_trips_through_json() {
        let element = element(Shape::Arrow {
            from: [1.0, 2.0],
            to: [3.0, 4.0],
        });
        let text = serde_json::to_string(&element).expect("serializes");
        assert!(text.contains(r#""type":"arrow""#));
        assert_eq!(
            serde_json::from_str::<Element>(&text).expect("parses"),
            element
        );
    }
}
