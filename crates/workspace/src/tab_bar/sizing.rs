//! How wide each tab of a strip is drawn, by the setting that sizes tabs.
//!
//! All of it is arithmetic on widths, in pixels at a zoom of one, so it is exact and testable
//! without a window. A tab is given either no width of its own, which is as wide as its name
//! (`None`), or a width it keeps whatever its name is, with a name that does not fit cut off.

use crate::settings::TabSizing;

/// How a strip sizes its tabs: the setting and the two widths it reads.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Sizing {
    pub kind: TabSizing,
    /// How wide every tab is when `kind` is `Fixed`.
    pub fixed: f32,
    /// The least a tab shrinks to when `kind` is `Shrink`.
    pub min: f32,
}

/// The width each of the tabs that are `natural` wide with their whole names is drawn at, or
/// `None` for the width of its name. `gap` is the room each tab keeps around it, and `room` how
/// much the strip has for the tabs and those gaps, or `None` while it is not known, which draws
/// them as they are.
///
/// `Fit` leaves every tab at its name. `Fixed` gives every tab the same width, wider or
/// narrower than its name. `Shrink` leaves the tabs at their names while they fit; when they do
/// not, the tabs that are wider than the share each of them has narrow to that share, so the
/// long names give up width together and the short ones keep theirs, and the share never falls
/// below `min`: past that the tabs overflow the strip.
pub(crate) fn widths(
    sizing: Sizing,
    natural: &[f32],
    gap: f32,
    room: Option<f32>,
) -> Vec<Option<f32>> {
    match sizing.kind {
        TabSizing::Fit => vec![None; natural.len()],
        TabSizing::Fixed => vec![Some(sizing.fixed); natural.len()],
        TabSizing::Shrink => {
            let Some(room) = room else {
                return vec![None; natural.len()];
            };
            let left = room - gap * count(natural.len());
            if natural.iter().sum::<f32>() <= left {
                return vec![None; natural.len()];
            }
            let each = share(natural, left).max(sizing.min);
            natural
                .iter()
                .map(|width| (*width > each).then_some(each))
                .collect()
        }
    }
}

/// How wide the tabs that give up width are drawn when `natural` tabs share `room` pixels: the
/// width at which the tabs, the narrower ones as they are and the rest at it, fill `room`.
fn share(natural: &[f32], room: f32) -> f32 {
    let mut sorted = natural.to_vec();
    sorted.sort_by(f32::total_cmp);
    let mut left = room;
    for (done, width) in sorted.iter().enumerate() {
        let level = left / count(sorted.len() - done);
        if *width > level {
            return level;
        }
        left -= width;
    }
    // Everything fits as it is, so no tab gives anything up.
    f32::INFINITY
}

/// Whether a tab that is `natural` wide with its whole name has it cut off at `width`.
pub(crate) fn is_cut(natural: f32, width: Option<f32>) -> bool {
    width.is_some_and(|width| width + CUT_TOLERANCE < natural)
}

/// How much narrower than its name a tab has to be drawn to count as cut: widths are measured
/// and rounded, so a hair under is not.
const CUT_TOLERANCE: f32 = 0.5;

/// `tabs` as a width multiplier.
#[expect(
    clippy::cast_precision_loss,
    reason = "a strip holds a few hundred tabs at most"
)]
fn count(tabs: usize) -> f32 {
    tabs as f32
}

#[cfg(test)]
mod tests {
    use super::*;

    const GAP: f32 = 4.0;

    fn sizing(kind: TabSizing) -> Sizing {
        Sizing {
            kind,
            fixed: 160.0,
            min: 80.0,
        }
    }

    /// What each tab is drawn at, as the width it ends up with.
    fn drawn(sizing: Sizing, natural: &[f32], room: Option<f32>) -> Vec<f32> {
        widths(sizing, natural, GAP, room)
            .into_iter()
            .zip(natural)
            .map(|(width, natural)| width.unwrap_or(*natural))
            .collect()
    }

    #[test]
    fn fit_leaves_every_tab_as_wide_as_its_name_whatever_the_room() {
        let natural = [90.0, 140.0, 200.0];
        for room in [None, Some(0.0), Some(300.0), Some(5000.0)] {
            assert_eq!(
                widths(sizing(TabSizing::Fit), &natural, GAP, room),
                [None, None, None]
            );
        }
    }

    #[test]
    fn fixed_gives_every_tab_the_same_width_wider_or_narrower_than_its_name() {
        let natural = [60.0, 160.0, 240.0];
        assert_eq!(
            widths(sizing(TabSizing::Fixed), &natural, GAP, Some(2000.0)),
            [Some(160.0); 3]
        );
        // It does not depend on the room: a strip that is too narrow scrolls.
        assert_eq!(
            widths(sizing(TabSizing::Fixed), &natural, GAP, None),
            [Some(160.0); 3]
        );
        let narrow = Sizing {
            fixed: 60.0,
            ..sizing(TabSizing::Fixed)
        };
        assert_eq!(widths(narrow, &natural, GAP, Some(20.0)), [Some(60.0); 3]);
    }

    #[test]
    fn shrink_keeps_names_whole_while_the_tabs_fit_with_their_gaps() {
        let natural = [90.0, 140.0, 100.0];
        let whole: f32 = natural.iter().sum::<f32>() + 3.0 * GAP;
        assert_eq!(
            widths(sizing(TabSizing::Shrink), &natural, GAP, Some(whole)),
            [None, None, None]
        );
        assert_eq!(
            widths(
                sizing(TabSizing::Shrink),
                &natural,
                GAP,
                Some(whole + 400.0)
            ),
            [None, None, None]
        );
        // Until the room is known, nothing is shrunk.
        assert_eq!(
            widths(sizing(TabSizing::Shrink), &natural, GAP, None),
            [None, None, None]
        );
    }

    #[test]
    fn shrink_makes_the_wide_tabs_narrower_together_and_leaves_the_short_ones() {
        let natural = [90.0, 240.0, 200.0, 100.0];
        // 130 pixels short of what the tabs need.
        let room = natural.iter().sum::<f32>() + 4.0 * GAP - 130.0;
        let widths = widths(sizing(TabSizing::Shrink), &natural, GAP, Some(room));
        // The two long ones share what the two short ones leave, evenly.
        assert_eq!(widths[0], None);
        assert_eq!(widths[3], None);
        let (long, longer) = (widths[1].expect("shrunk"), widths[2].expect("shrunk"));
        assert!((long - longer).abs() < 0.001);
        assert!((long - 155.0).abs() < 0.001, "{long}");
        // And the row is exactly full.
        let used = 90.0 + long + longer + 100.0 + 4.0 * GAP;
        assert!((used - room).abs() < 0.01);
    }

    #[test]
    fn shrink_gives_the_tabs_one_share_once_every_name_is_too_long_for_it() {
        let natural = [200.0, 220.0, 240.0, 180.0];
        let room = 4.0 * 120.0 + 4.0 * GAP;
        assert_eq!(
            widths(sizing(TabSizing::Shrink), &natural, GAP, Some(room)),
            [Some(120.0); 4]
        );
    }

    #[test]
    fn shrink_never_goes_below_the_minimum_width() {
        let natural = [200.0, 220.0, 240.0, 180.0];
        // Room for four tabs of 30 pixels: well under the minimum.
        let room = 4.0 * 30.0 + 4.0 * GAP;
        assert_eq!(
            drawn(sizing(TabSizing::Shrink), &natural, Some(room)),
            [80.0; 4]
        );
        // A tab whose name is shorter than the minimum keeps its name.
        let natural = [60.0, 220.0, 240.0];
        assert_eq!(
            drawn(sizing(TabSizing::Shrink), &natural, Some(10.0)),
            [60.0, 80.0, 80.0]
        );
        // A strip with no room at all still has a floor.
        assert_eq!(
            drawn(sizing(TabSizing::Shrink), &[300.0], Some(-50.0)),
            [80.0]
        );
    }

    #[test]
    fn shrink_changes_with_the_room_one_pixel_at_a_time() {
        let natural = [180.0, 180.0, 180.0];
        let whole = 3.0 * 180.0 + 3.0 * GAP;
        let mut last = f32::INFINITY;
        for step in 0..=100 {
            #[expect(clippy::cast_precision_loss, reason = "a loop counter")]
            let room = whole - step as f32;
            let widths = drawn(sizing(TabSizing::Shrink), &natural, Some(room));
            let total: f32 = widths.iter().sum::<f32>() + 3.0 * GAP;
            assert!(total <= room.max(3.0 * 80.0 + 3.0 * GAP) + 0.01, "{step}");
            assert!(widths[0] <= last + 0.001, "{step}: it grows again");
            last = widths[0];
        }
    }

    #[test]
    fn a_tab_is_cut_when_it_is_drawn_narrower_than_its_name() {
        assert!(!is_cut(120.0, None));
        assert!(!is_cut(120.0, Some(160.0)));
        assert!(!is_cut(120.0, Some(120.0)));
        assert!(!is_cut(120.0, Some(119.8)));
        assert!(is_cut(120.0, Some(119.0)));
        assert!(is_cut(240.0, Some(80.0)));
    }
}
