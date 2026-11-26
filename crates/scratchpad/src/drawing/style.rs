//! How an element is drawn, apart from where it is: its colors, lines and heads.

use serde::{Deserialize, Serialize};

use super::route::Route;

/// The size text is drawn at unless the drawing says otherwise, in canvas units.
pub const TEXT_SIZE: f32 = 20.0;
/// The width lines are drawn with, in canvas units.
pub const STROKE_WIDTH: f32 = 2.5;
/// The widths the interface offers: thin, regular and bold.
pub const STROKE_WIDTHS: [f32; 3] = [1.5, STROKE_WIDTH, 4.5];
/// The sizes of text the interface offers: small, medium, large and extra large.
pub const TEXT_SIZES: [f32; 4] = [14.0, TEXT_SIZE, 28.0, 40.0];
/// How see-through an element can be made, from the most to the least.
pub const OPACITIES: [f32; 4] = [0.25, 0.5, 0.75, 1.0];

/// A color of the drawing, by what it is for rather than by its value, so that the same drawing
/// reads on a dark theme and on a light one. The interface turns each into a color of the theme
/// in use.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Ink {
    /// The text color of the theme: white on a dark one, black on a light one.
    #[default]
    Ink,
    /// A quiet gray.
    Gray,
    /// A red.
    Red,
    /// An amber.
    Amber,
    /// A green.
    Green,
    /// A teal.
    Cyan,
    /// A blue.
    Blue,
    /// A violet.
    Violet,
}

impl Ink {
    /// Every ink, in the order they are offered.
    pub const ALL: [Self; 8] = [
        Self::Ink,
        Self::Gray,
        Self::Red,
        Self::Amber,
        Self::Green,
        Self::Cyan,
        Self::Blue,
        Self::Violet,
    ];

    /// The name of the ink for a tooltip.
    pub fn label(self) -> &'static str {
        match self {
            Self::Ink => "Ink",
            Self::Gray => "Gray",
            Self::Red => "Red",
            Self::Amber => "Amber",
            Self::Green => "Green",
            Self::Cyan => "Teal",
            Self::Blue => "Blue",
            Self::Violet => "Violet",
        }
    }
}

/// What the inside of a rectangle, a diamond or an ellipse is filled with.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Fill {
    /// Nothing: what is behind shows, and only the line can be picked.
    #[default]
    None,
    /// Thin slanted lines.
    Hatch,
    /// A tint of the fill color.
    Solid,
}

/// How a line is broken up.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Dash {
    /// Unbroken.
    #[default]
    Solid,
    /// Short strokes with gaps.
    Dashed,
    /// Dots.
    Dotted,
}

/// What an end of an arrow looks like.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Head {
    /// The line just ends.
    None,
    /// Two lines leaning back from the tip.
    #[default]
    Arrow,
    /// A filled triangle.
    Triangle,
    /// A filled dot.
    Dot,
    /// A short line across.
    Bar,
}

impl Head {
    /// Every head, in the order they are offered.
    pub const ALL: [Self; 5] = [
        Self::None,
        Self::Arrow,
        Self::Triangle,
        Self::Dot,
        Self::Bar,
    ];

    /// The name of the head for a tooltip.
    pub fn label(self) -> &'static str {
        match self {
            Self::None => "No head",
            Self::Arrow => "Arrow",
            Self::Triangle => "Triangle",
            Self::Dot => "Dot",
            Self::Bar => "Bar",
        }
    }
}

/// What a new element is drawn with: the settings the pen holds while nothing is picked.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Style {
    /// The color of its lines and text.
    pub ink: Ink,
    /// How its inside is filled.
    pub fill: Fill,
    /// The color of the fill.
    pub fill_ink: Ink,
    /// How thick its lines are.
    pub width: f32,
    /// How its lines are broken up.
    pub dash: Dash,
    /// How opaque it is, from 0 to 1.
    pub opacity: f32,
    /// Whether the corners of a rectangle are rounded.
    pub round: bool,
    /// Whether its lines are drawn by hand, a little off.
    pub sketchy: bool,
    /// How big text and labels are.
    pub text_size: f32,
    /// What the start of an arrow looks like.
    pub start_head: Head,
    /// What the end of an arrow looks like.
    pub end_head: Head,
    /// How an arrow gets from its start to its end.
    pub route: Route,
}

impl Default for Style {
    fn default() -> Self {
        Self {
            ink: Ink::Ink,
            fill: Fill::None,
            fill_ink: Ink::Blue,
            width: STROKE_WIDTH,
            dash: Dash::Solid,
            opacity: 1.0,
            round: false,
            sketchy: false,
            text_size: TEXT_SIZE,
            start_head: Head::None,
            end_head: Head::Arrow,
            route: Route::Straight,
        }
    }
}

/// One setting of an element, as it is changed.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Prop {
    /// The color of lines and text.
    Ink(Ink),
    /// How the inside is filled.
    Fill(Fill),
    /// The color of the fill.
    FillInk(Ink),
    /// How thick lines are.
    Width(f32),
    /// How lines are broken up.
    Dash(Dash),
    /// How opaque the element is.
    Opacity(f32),
    /// Whether corners are rounded.
    Round(bool),
    /// Whether lines are drawn by hand.
    Sketchy(bool),
    /// How big text and labels are.
    TextSize(f32),
    /// The start of an arrow.
    StartHead(Head),
    /// The end of an arrow.
    EndHead(Head),
    /// How an arrow gets from its start to its end.
    Route(Route),
}

impl Style {
    /// The style with `prop` changed.
    #[must_use]
    pub fn with(mut self, prop: Prop) -> Self {
        match prop {
            Prop::Ink(ink) => self.ink = ink,
            Prop::Fill(fill) => self.fill = fill,
            Prop::FillInk(ink) => self.fill_ink = ink,
            Prop::Width(width) => self.width = width,
            Prop::Dash(dash) => self.dash = dash,
            Prop::Opacity(opacity) => self.opacity = opacity,
            Prop::Round(round) => self.round = round,
            Prop::Sketchy(sketchy) => self.sketchy = sketchy,
            Prop::TextSize(size) => self.text_size = size,
            Prop::StartHead(head) => self.start_head = head,
            Prop::EndHead(head) => self.end_head = head,
            Prop::Route(route) => self.route = route,
        }
        self
    }
}

/// Whether two sizes or widths are the same one, as far as a choice of the interface goes.
pub fn same_size(a: f32, b: f32) -> bool {
    (a - b).abs() < 0.01
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_setting_changes_only_itself() {
        let style = Style::default().with(Prop::Fill(Fill::Solid));
        assert_eq!(style.fill, Fill::Solid);
        assert_eq!(
            Style {
                fill: Fill::None,
                ..style
            },
            Style::default()
        );
    }

    #[test]
    fn the_choices_include_what_new_elements_start_with() {
        let style = Style::default();
        assert!(STROKE_WIDTHS.iter().any(|w| same_size(*w, style.width)));
        assert!(TEXT_SIZES.iter().any(|s| same_size(*s, style.text_size)));
        assert!(OPACITIES.iter().any(|o| same_size(*o, style.opacity)));
    }

    #[test]
    fn inks_are_named_in_the_file_by_their_purpose() {
        assert_eq!(serde_json::to_string(&Ink::Cyan).unwrap(), r#""cyan""#);
        assert_eq!(serde_json::from_str::<Ink>(r#""blue""#).unwrap(), Ink::Blue);
    }
}
