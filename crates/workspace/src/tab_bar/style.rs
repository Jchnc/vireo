//! How a tab strip is drawn in each tab style, as plain data: sizes and
//! colors that one render path reads, so the styles share their code.

use vireo_ui::gpui::Hsla;
use vireo_ui::list::TabShape;
use vireo_ui::top_bar::{HEIGHT, PILL_INSET, RULE};

use crate::settings::TabStyle;

/// Thickness of the lines that frame a capsule.
pub(super) const BORDER: f32 = 1.0;

/// How much of a tab group's color tints the fill of its capsule, and its
/// edge.
const CAPSULE_FILL: f32 = 0.14;
const CAPSULE_EDGE: f32 = 0.38;

/// The same for the card that holds a tab group in a list down the side,
/// which spans several rows and so is tinted more softly.
const CARD_FILL: f32 = 0.07;
const CARD_EDGE: f32 = 0.24;

/// How much a strip has to be scrolled before its edge fades.
const FADE_THRESHOLD: f32 = 0.5;

/// How a tab group shows in a strip.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Mark {
    /// A line along the foot of its label and tabs.
    Underline,
    /// A tinted capsule around its label and tabs.
    Capsule,
}

/// The sizes of a strip, in pixels, and what it draws in them.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Metrics {
    /// Height of the whole bar, line below included.
    pub bar: f32,
    /// Height of a tab.
    pub tab: f32,
    /// Radius of the corners of a tab.
    pub tab_radius: f32,
    /// Space between neighboring tabs.
    pub gap: f32,
    /// Space before the first tab and after the last, besides the half of the gap that each tab
    /// has on both its sides.
    pub lead: f32,
    pub mark: Mark,
    /// Height of the label of a tab group.
    pub label: f32,
    /// Radius of the corners of that label.
    pub label_radius: f32,
    /// Space on each side of the name in the label.
    pub label_pad: f32,
    /// Space between a capsule and the tabs it holds.
    pub inset: f32,
    /// Width of the fade where tabs run out of view; none when zero.
    pub fade: f32,
    /// Width of the glow around the bar that shows where a drop lands;
    /// none when zero.
    pub glow: f32,
    /// How far the drop bar stays from the top and the foot of the strip.
    pub drop_inset: f32,
    /// Whether the bar itself draws the line below the tabs, instead of
    /// each tab.
    pub ruled: bool,
    /// Whether the focused group of several has a line along its top.
    pub focus_line: bool,
}

impl TabStyle {
    /// The shape its tabs have.
    pub(crate) fn shape(self) -> TabShape {
        match self {
            Self::Compact => TabShape::Compact,
            Self::Pills => TabShape::Pill,
            Self::Classic => TabShape::Bar,
        }
    }

    /// The sizes of a strip in this style.
    pub(crate) fn metrics(self) -> Metrics {
        match self {
            Self::Compact => Metrics {
                bar: HEIGHT,
                tab: HEIGHT,
                tab_radius: vireo_ui::list::COMPACT_RADIUS,
                gap: 0.0,
                lead: 0.0,
                mark: Mark::Underline,
                label: 20.0,
                label_radius: 5.0,
                label_pad: 7.0,
                inset: 0.0,
                fade: 16.0,
                glow: 6.0,
                drop_inset: 4.0,
                ruled: false,
                focus_line: false,
            },
            Self::Classic => Metrics {
                bar: HEIGHT,
                tab: HEIGHT,
                tab_radius: 6.0,
                gap: 0.0,
                lead: 0.0,
                mark: Mark::Underline,
                label: 20.0,
                label_radius: 5.0,
                label_pad: 7.0,
                inset: 0.0,
                fade: 0.0,
                glow: 6.0,
                drop_inset: 3.0,
                ruled: false,
                focus_line: true,
            },
            Self::Pills => Metrics {
                bar: HEIGHT,
                tab: vireo_ui::list::PILL_HEIGHT,
                tab_radius: vireo_ui::list::PILL_RADIUS,
                // The room around a pill is one length all the way round: above it, below it,
                // before the first and after the last, and between neighbors.
                gap: PILL_INSET,
                lead: PILL_INSET / 2.0,
                mark: Mark::Capsule,
                label: 18.0,
                label_radius: 4.0,
                label_pad: 7.0,
                inset: 1.0,
                fade: 16.0,
                glow: 0.0,
                drop_inset: PILL_INSET,
                ruled: true,
                focus_line: false,
            },
        }
    }
}

impl Metrics {
    /// Height of a capsule: its tabs, the room around them and its frame.
    pub(super) fn capsule(&self) -> f32 {
        self.tab + 2.0 * (self.inset + BORDER)
    }

    /// Corner radius of a capsule, concentric with the tabs it holds so the
    /// space between their corners stays even.
    pub(super) fn capsule_radius(&self) -> f32 {
        self.tab_radius + self.inset + BORDER
    }

    /// Space between a capsule's rounded end and a label that sits in it
    /// concentrically.
    pub(super) fn label_lead(&self) -> f32 {
        (self.capsule() - 2.0 * BORDER - self.label) / 2.0
    }

    /// Height of a row of tabs when a strip wraps: the bar, less the line below it when the bar
    /// draws one, which only the last row has.
    pub(super) fn row(&self) -> f32 {
        if self.ruled {
            self.bar - RULE
        } else {
            self.bar
        }
    }

    /// Half of the space between neighbors.
    pub(super) fn half_gap(&self) -> f32 {
        self.gap / 2.0
    }
}

/// The fill and edge of the capsule of a tab group.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Capsule {
    pub fill: Hsla,
    pub edge: Hsla,
}

impl Capsule {
    /// The capsule of a tab group of `color` on a strip of the color `track`.
    /// Both come out opaque, so capsules cut from several pieces show no seams.
    pub(super) fn new(track: Hsla, color: Hsla) -> Self {
        Self {
            fill: track.blend(color.opacity(CAPSULE_FILL)),
            edge: track.blend(color.opacity(CAPSULE_EDGE)),
        }
    }

    /// The card of a tab group of `color` in a list on `track`.
    pub(super) fn card(track: Hsla, color: Hsla) -> Self {
        Self {
            fill: track.blend(color.opacity(CARD_FILL)),
            edge: track.blend(color.opacity(CARD_EDGE)),
        }
    }
}

/// Which edges of a scrolled strip fade, given its scroll `offset` (negative
/// as tabs move left) and the most it can scroll, `max`: tabs are out of
/// view at the start and at the end.
pub(super) fn fades(offset: f32, max: f32) -> (bool, bool) {
    let before = offset < -FADE_THRESHOLD;
    let after = max > FADE_THRESHOLD && offset > FADE_THRESHOLD - max;
    (before, after)
}

/// How many tabs peek out behind the one under the pointer while `count`
/// tabs are dragged together.
pub(crate) fn stack_depth(count: usize) -> u8 {
    u8::try_from(count.saturating_sub(1).min(2)).unwrap_or(2)
}

#[cfg(test)]
mod tests {
    use vireo_theme::{Appearance, ThemeRegistry};
    use vireo_ui::gpui::hsla;

    use super::super::palette::{color, contrast};
    use super::*;
    use crate::group::TabGroupColor;

    #[test]
    fn pills_are_taller_than_their_tabs_by_the_room_around_them_and_the_line() {
        let m = TabStyle::Pills.metrics();
        assert!((m.bar - m.tab - 2.0 * PILL_INSET - RULE).abs() < f32::EPSILON);
        assert!((22.0..=26.0).contains(&m.tab));
        assert!(
            m.tab_radius < m.tab / 2.0,
            "rounded rectangles, not capsules"
        );
        assert!((m.capsule_radius() - m.tab_radius - m.inset - BORDER).abs() < f32::EPSILON);
        assert!(m.gap > 0.0 && m.fade > 0.0);
    }

    #[test]
    fn every_style_is_as_tall_as_the_bars_beside_it() {
        for style in [TabStyle::Compact, TabStyle::Pills, TabStyle::Classic] {
            assert!(
                (style.metrics().bar - HEIGHT).abs() < f32::EPSILON,
                "{style:?}"
            );
        }
    }

    #[test]
    fn a_row_of_pills_is_what_the_bar_leaves_above_its_line_and_a_row_of_flat_tabs_is_the_bar() {
        let pills = TabStyle::Pills.metrics();
        assert!((pills.row() - 30.0).abs() < f32::EPSILON);
        assert!((pills.row() - pills.tab - 2.0 * PILL_INSET).abs() < f32::EPSILON);
        for style in [TabStyle::Compact, TabStyle::Classic] {
            assert!(
                (style.metrics().row() - HEIGHT).abs() < f32::EPSILON,
                "{style:?}"
            );
        }
    }

    #[test]
    fn a_pill_is_as_far_from_the_start_of_the_strip_as_from_its_top_and_foot() {
        let m = TabStyle::Pills.metrics();
        // What the first pill has before it: the strip's padding and its half of the gap.
        assert!((m.lead + m.half_gap() - PILL_INSET).abs() < f32::EPSILON);
        // And between two pills: the halves of both.
        assert!((2.0 * m.half_gap() - PILL_INSET).abs() < f32::EPSILON);
        // Above and below it: the bar less the line, and the pill, shared out.
        assert!((m.bar - RULE - m.tab - 2.0 * PILL_INSET).abs() < f32::EPSILON);
    }

    #[test]
    fn classic_tabs_fill_the_bar_without_gaps() {
        let m = TabStyle::Classic.metrics();
        assert!((m.bar - m.tab).abs() < f32::EPSILON);
        assert!(m.gap.abs() < f32::EPSILON && m.fade.abs() < f32::EPSILON);
        assert_eq!(m.mark, Mark::Underline);
    }

    #[test]
    fn compact_tabs_fill_a_low_bar_and_the_line_below_is_theirs() {
        let m = TabStyle::Compact.metrics();
        assert!((m.bar - m.tab).abs() < f32::EPSILON);
        assert!(m.bar <= TabStyle::Classic.metrics().bar);
        assert!(m.gap.abs() < f32::EPSILON);
        assert!(
            !m.ruled,
            "each tab draws the line, so the selected one can open"
        );
        assert!(!m.focus_line, "the selected tab marks the focus itself");
        assert!(m.fade > 0.0);
        assert_eq!(TabStyle::Compact.shape(), TabShape::Compact);
    }

    #[test]
    fn a_capsule_fits_in_the_bar_and_a_label_in_the_capsule() {
        for style in [TabStyle::Compact, TabStyle::Pills, TabStyle::Classic] {
            let m = style.metrics();
            if m.mark == Mark::Capsule {
                assert!(m.capsule() < m.bar, "{style:?}");
                assert!(m.label + 2.0 * BORDER < m.capsule(), "{style:?}");
                assert!(m.label_lead() > 0.0);
                assert!(m.label_radius <= m.label / 2.0);
            }
            assert!(m.drop_inset * 2.0 < m.bar);
        }
    }

    #[test]
    fn the_drop_bar_spans_a_whole_pill() {
        let m = TabStyle::Pills.metrics();
        // The line below the bar is outside what the bar leaves for its tabs.
        assert!((m.bar - RULE - 2.0 * m.drop_inset - m.tab).abs() < f32::EPSILON);
    }

    #[test]
    fn capsules_are_opaque_and_tinted_from_faint_to_strong() {
        let track = hsla(0.62, 0.15, 0.1, 1.0);
        for name in TabGroupColor::ALL {
            let capsule = Capsule::new(track, color(name, true));
            assert!((capsule.fill.a - 1.0).abs() < 1e-4, "{name:?}");
            assert!((capsule.edge.a - 1.0).abs() < 1e-4, "{name:?}");
            // The edge is nearer the group's color than the fill, which is
            // nearer the strip.
            assert!(contrast(capsule.edge, track) > contrast(capsule.fill, track));
            assert_ne!(capsule.fill, track);
        }
    }

    #[test]
    fn text_stays_legible_on_every_capsule_in_the_built_in_themes() {
        let registry = ThemeRegistry::with_builtins();
        for appearance in [Appearance::Dark, Appearance::Light] {
            let theme = registry.default_for(appearance);
            let to_hsla = |c| Hsla::from(vireo_ui::color(c));
            let track = to_hsla(theme.colors.tab_inactive_background);
            let text = to_hsla(theme.colors.text);
            let muted = to_hsla(theme.colors.text_muted);
            let dark = appearance == Appearance::Dark;
            for name in TabGroupColor::ALL {
                let capsule = Capsule::new(track, color(name, dark));
                assert!(contrast(text, capsule.fill) >= 7.0, "{name:?} {dark}");
                assert!(contrast(muted, capsule.fill) >= 3.5, "{name:?} {dark}");
            }
        }
    }

    #[test]
    fn edges_fade_only_where_tabs_are_out_of_view() {
        // Fits: nothing to scroll.
        assert_eq!(fades(0.0, 0.0), (false, false));
        // At the start of a long strip, tabs hide past the end.
        assert_eq!(fades(0.0, 300.0), (false, true));
        assert_eq!(fades(-120.0, 300.0), (true, true));
        assert_eq!(fades(-300.0, 300.0), (true, false));
        // A fraction of a pixel is not worth a fade.
        assert_eq!(fades(-0.2, 0.3), (false, false));
    }

    #[test]
    fn dragging_tabs_together_stacks_up_to_two_behind() {
        assert_eq!(stack_depth(0), 0);
        assert_eq!(stack_depth(1), 0);
        assert_eq!(stack_depth(2), 1);
        assert_eq!(stack_depth(3), 2);
        assert_eq!(stack_depth(40), 2);
    }
}
