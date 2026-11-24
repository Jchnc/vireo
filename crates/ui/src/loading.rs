//! What is shown while something is being waited for: a [`Spinner`] for a wait with no
//! shape, a [`Loading`] note for a wait with a name, and [`Skeleton`] blocks and rows
//! that stand where the content will be, so the page does not jump when it arrives.
//!
//! Use a skeleton when the shape of what is coming is known (a list, a card, a graph) and
//! a spinner when it is not, such as a command running. Plain text such as "Loading…"
//! says as little as a blank page and looks unfinished.
//!
//! Everything holds still while `workbench.reduce_motion` is on: the spinner stops and the
//! skeleton is a flat block.

use std::time::Duration;

use gpui_kit::assets::IconName;
use gpui_kit::component::{ActiveTheme as _, Icon, StyledExt as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    Animation, AnimationExt as _, App, Hsla, IntoElement, ParentElement as _, RenderOnce,
    SharedString, StyleRefinement, Styled, Transformation, Window, div, linear_color_stop,
    linear_gradient, percentage, px, relative,
};

use crate::zoom::zoomed;

/// How long a turn of the spinner takes.
const TURN: Duration = Duration::from_millis(900);

/// How long the highlight of a skeleton takes to cross it.
const SWEEP: Duration = Duration::from_millis(1600);

/// The width of the highlight, as a share of the block it crosses.
const HIGHLIGHT: f32 = 0.55;

/// A small ring that turns, for a wait that has no shape: connecting, a command running.
///
/// ```ignore
/// Spinner::new().size(14.0)
/// ```
#[derive(IntoElement)]
pub struct Spinner {
    icon: IconName,
    size: f32,
    color: Option<Hsla>,
}

impl Spinner {
    /// A spinner of 14 px in the muted color of the text.
    pub fn new() -> Self {
        Self {
            icon: IconName::LoaderCircle,
            size: 14.0,
            color: None,
        }
    }

    /// A turning icon other than the ring, such as the arrows of a refresh.
    #[must_use]
    pub fn icon(mut self, icon: IconName) -> Self {
        self.icon = icon;
        self
    }

    /// The side of the spinner, in pixels at a zoom of one.
    #[must_use]
    pub fn size(mut self, size: f32) -> Self {
        self.size = size;
        self
    }

    /// The color of the ring, instead of the muted color of the text.
    #[must_use]
    pub fn color(mut self, color: Hsla) -> Self {
        self.color = Some(color);
        self
    }
}

impl Default for Spinner {
    fn default() -> Self {
        Self::new()
    }
}

impl RenderOnce for Spinner {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let color = self.color.unwrap_or(cx.theme().muted_foreground);
        div().flex_none().child(
            Icon::new(self.icon)
                .size(zoomed(self.size))
                .text_color(color)
                .with_animation(
                    "spin",
                    Animation::new(TURN).repeat_synced(),
                    |icon, turn| icon.transform(Transformation::rotate(percentage(turn))),
                ),
        )
    }
}

/// A spinner with the name of what is being waited for beside it, for the places where a
/// whole panel is waiting. The text names the wait without an ellipsis, the spinner says it
/// is still going.
///
/// ```ignore
/// Loading::new("Reading the history")
/// ```
#[derive(IntoElement)]
pub struct Loading {
    label: SharedString,
    size: f32,
    style: StyleRefinement,
}

impl Loading {
    /// A note naming what is being waited for.
    pub fn new(label: impl Into<SharedString>) -> Self {
        Self {
            label: label.into(),
            size: 12.0,
            style: StyleRefinement::default(),
        }
    }
}

impl Styled for Loading {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl RenderOnce for Loading {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let muted = cx.theme().muted_foreground;
        div()
            .flex()
            .items_center()
            .gap(zoomed(8.0))
            .text_size(zoomed(self.size))
            .text_color(muted)
            .child(Spinner::new().size(self.size + 2.0).color(muted))
            .child(self.label)
            .refine_style(&self.style)
    }
}

/// A block standing where something will be, with a highlight that sweeps across it.
///
/// A block is as wide as its parent and as tall as a line of text unless it is given a
/// size, and it follows the corners of whatever it is given.
///
/// ```ignore
/// Skeleton::new().w(px(120.0)).h(px(10.0))
/// ```
#[derive(IntoElement)]
pub struct Skeleton {
    style: StyleRefinement,
}

impl Skeleton {
    /// A block of the width of its parent, as tall as a line of text.
    pub fn new() -> Self {
        Self {
            style: StyleRefinement::default(),
        }
    }

    /// A line of text of `width` pixels.
    pub fn line(width: f32) -> Self {
        Self::new().w(zoomed(width))
    }

    /// A circle of `diameter` pixels, where an icon or an avatar will be.
    pub fn circle(diameter: f32) -> Self {
        Self::new()
            .size(zoomed(diameter))
            .rounded(px(diameter * 2.0))
    }
}

impl Default for Skeleton {
    fn default() -> Self {
        Self::new()
    }
}

impl Styled for Skeleton {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

/// The color of a skeleton at rest and of the highlight crossing it.
fn tones(foreground: Hsla) -> (Hsla, Hsla) {
    (foreground.opacity(0.08), foreground.opacity(0.07))
}

impl RenderOnce for Skeleton {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let (base, glow) = tones(cx.theme().foreground);
        let clear = Hsla { a: 0.0, ..glow };
        // Each half fades from or into nothing, so the highlight has no edges.
        let half = |from: Hsla, to: Hsla| {
            div().w(relative(0.5)).h_full().bg(linear_gradient(
                90.0,
                linear_color_stop(from, 0.0),
                linear_color_stop(to, 1.0),
            ))
        };
        let highlight = div()
            .absolute()
            .top_0()
            .h_full()
            .w(relative(HIGHLIGHT))
            .flex()
            .child(half(clear, glow))
            .child(half(glow, clear))
            .with_animation(
                "sweep",
                Animation::new(SWEEP).repeat_synced(),
                |highlight, sweep| highlight.left(relative(-HIGHLIGHT + (1.0 + HIGHLIGHT) * sweep)),
            );
        div()
            .relative()
            .flex_none()
            .overflow_hidden()
            .w_full()
            .h(zoomed(10.0))
            .rounded(px(4.0))
            .bg(base)
            .refine_style(&self.style)
            .child(highlight)
    }
}

/// What stands at the start of a skeleton row.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Lead {
    /// Only the text.
    None,
    /// A small square, as a file icon is.
    #[default]
    Icon,
    /// A round dot, as a commit or a status is.
    Dot,
}

/// How much of the row each line takes, repeating, so a list does not look stamped.
const WIDTHS: [f32; 7] = [0.62, 0.8, 0.5, 0.72, 0.9, 0.56, 0.7];

/// The width of the line of row `index`, as a share of the space for it.
fn share(index: usize) -> f32 {
    WIDTHS[index % WIDTHS.len()]
}

/// Rows of placeholder in the shape of a list, for a list that is being fetched.
///
/// ```ignore
/// SkeletonRows::new(8).lead(Lead::Dot).two_lines()
/// ```
#[derive(IntoElement)]
pub struct SkeletonRows {
    count: usize,
    height: f32,
    lead: Lead,
    two_lines: bool,
    style: StyleRefinement,
}

impl SkeletonRows {
    /// `count` rows of 24 px, each with an icon and a line.
    pub fn new(count: usize) -> Self {
        Self {
            count,
            height: 24.0,
            lead: Lead::default(),
            two_lines: false,
            style: StyleRefinement::default(),
        }
    }

    /// What stands before each line.
    #[must_use]
    pub fn lead(mut self, lead: Lead) -> Self {
        self.lead = lead;
        self
    }

    /// The height of a row, in pixels at a zoom of one.
    #[must_use]
    pub fn row_height(mut self, height: f32) -> Self {
        self.height = height;
        self
    }

    /// A second, shorter line under each, for rows with a title and a detail. Make the
    /// rows taller with [`row_height`](Self::row_height) to hold it.
    #[must_use]
    pub fn two_lines(mut self) -> Self {
        self.two_lines = true;
        self
    }
}

impl Styled for SkeletonRows {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

/// The side of the lead of a row, which is a share of its height.
fn lead_side(height: f32) -> f32 {
    (height * 0.55).clamp(10.0, 20.0)
}

impl RenderOnce for SkeletonRows {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let (height, lead) = (self.height, self.lead);
        let two_lines = self.two_lines;
        let side = lead_side(height);
        div()
            .flex()
            .flex_col()
            .w_full()
            .children((0..self.count).map(move |index| {
                let bar = if two_lines { 8.0 } else { 10.0 };
                div()
                    .flex()
                    .items_center()
                    .gap(zoomed(10.0))
                    .h(zoomed(height))
                    .px(zoomed(12.0))
                    .when(lead == Lead::Icon, |row| {
                        row.child(Skeleton::new().size(zoomed(side)).rounded(px(4.0)))
                    })
                    .when(lead == Lead::Dot, |row| {
                        row.child(Skeleton::circle(side * 0.7))
                    })
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_w_0()
                            .gap(zoomed(5.0))
                            .child(Skeleton::new().h(zoomed(bar)).w(relative(share(index))))
                            .when(two_lines, |lines| {
                                lines.child(
                                    Skeleton::new()
                                        .h(zoomed(bar))
                                        .w(relative(share(index + 3) * 0.7)),
                                )
                            }),
                    )
            }))
            .refine_style(&self.style)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lines_of_neighbouring_rows_differ_in_length() {
        for index in 0..WIDTHS.len() {
            assert!((share(index) - share(index + 1)).abs() > f32::EPSILON);
        }
    }

    #[test]
    fn the_lengths_repeat_and_always_fit_the_row() {
        assert!((share(0) - share(WIDTHS.len())).abs() < f32::EPSILON);
        assert!((0..40).all(|index| (0.3..=1.0).contains(&share(index))));
    }

    #[test]
    fn the_lead_of_a_row_stays_small_in_tall_and_short_rows() {
        assert!((lead_side(12.0) - 10.0).abs() < f32::EPSILON);
        assert!((lead_side(24.0) - 13.2).abs() < 1e-4);
        assert!((lead_side(80.0) - 20.0).abs() < f32::EPSILON);
    }

    #[test]
    fn the_highlight_rests_and_glows_with_the_text() {
        let text = gpui_kit::hsla(0.0, 0.0, 0.9, 1.0);
        let (base, glow) = tones(text);
        assert!(base.a > 0.0 && base.a < 0.2);
        assert!(glow.a > 0.0 && glow.a < 0.2);
        assert!((base.l - text.l).abs() < f32::EPSILON);
    }
}
