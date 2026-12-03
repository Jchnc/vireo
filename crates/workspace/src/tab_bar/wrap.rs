//! Tabs that go on in more rows, for `workbench.tab_overflow` set to `wrap`.
//!
//! All of it is arithmetic on widths and places, so it is exact and testable without a window.
//! A strip of several rows is still one run of tabs: where the rows break is decided from the
//! widths its children had when last drawn, and a place in the strip is a number that counts
//! the row too, so the arithmetic that finds the gap a drop lands in, which works along one
//! line, works along all of them.

use crate::group::TabGroupId;

/// How much of a number that counts places along a strip one row takes: wider than any window,
/// so that every place in a row is before every place in the next, and small enough for the
/// number to stay exact to a fraction of a pixel over the rows a strip has.
pub(super) const ROW_SPAN: f32 = 20_000.0;

/// The place `x` pixels along row `row`, as one number that grows from the start of the first
/// row to the end of the last.
#[expect(
    clippy::cast_precision_loss,
    reason = "a strip has a few dozen rows at most"
)]
pub(super) fn along(row: usize, x: f32) -> f32 {
    row as f32 * ROW_SPAN + x
}

/// The row of a place made by [`along`], and how far along it is; a place before the first row
/// is on the first.
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "the quotient is a small whole number, and not below zero"
)]
pub(super) fn split(place: f32) -> (usize, f32) {
    let row = (place / ROW_SPAN).floor().max(0.0) as usize;
    (row, place - along(row, 0.0))
}

/// The row of a child whose top is at `top`, in rows `pitch` apart that start at `origin`.
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "the quotient is a small whole number, and not below zero"
)]
pub(super) fn row_of(top: f32, origin: f32, pitch: f32) -> usize {
    if pitch <= 0.0 {
        return 0;
    }
    ((top - origin) / pitch + 0.5).floor().max(0.0) as usize
}

/// The row of `rows` that a pointer `y` pixels down the window is over, in rows `pitch` apart
/// that start at `origin`: above the first is the first and below the last is the last.
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "the quotient is a small whole number, and not below zero"
)]
pub(super) fn row_at(y: f32, origin: f32, pitch: f32, rows: usize) -> usize {
    if pitch <= 0.0 {
        return 0;
    }
    let row = ((y - origin) / pitch).floor().max(0.0) as usize;
    row.min(rows.saturating_sub(1))
}

/// A child of a strip as the rows are made: how wide it was drawn, and the tab group it is a
/// part of, which is the label that starts the group and its tabs.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Piece {
    pub width: f32,
    pub group: Option<TabGroupId>,
}

/// Where the rows of `pieces` begin after the first, as the positions of the pieces that start
/// them, for rows `room` wide. Pieces fill a row in order and the next goes to the row below
/// when it does not fit; the pieces of a tab group stay in one row when it fits in one, as that
/// keeps its capsule whole, and are broken like the rest when it does not. `gap` is the room a
/// group keeps around it besides its pieces.
pub(super) fn row_starts(pieces: &[Piece], gap: f32, room: f32) -> Vec<usize> {
    let mut starts = Vec::new();
    let mut used = 0.0;
    let mut at = 0;
    while at < pieces.len() {
        let unit = unit_at(pieces, at, gap, room);
        let width: f32 = pieces[at..at + unit].iter().map(|piece| piece.width).sum();
        let width = width + if unit > 1 { gap } else { 0.0 };
        if used > 0.0 && used + width > room {
            starts.push(at);
            used = 0.0;
        }
        used += width;
        at += unit;
    }
    starts
}

/// How many pieces from `at` stay together: the tab group that starts there, if it fits in a row.
fn unit_at(pieces: &[Piece], at: usize, gap: f32, room: f32) -> usize {
    let Some(group) = pieces[at].group else {
        return 1;
    };
    let unit = pieces[at..]
        .iter()
        .take_while(|piece| piece.group == Some(group))
        .count();
    let width: f32 = pieces[at..at + unit].iter().map(|piece| piece.width).sum();
    if width + gap <= room { unit } else { 1 }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::group::TabGroups;

    fn group() -> TabGroupId {
        let mut groups = TabGroups::default();
        groups.insert_slot(0, None);
        groups.group_tabs(&[0], None).expect("grouped").0
    }

    fn loose(widths: &[f32]) -> Vec<Piece> {
        widths
            .iter()
            .map(|width| Piece {
                width: *width,
                group: None,
            })
            .collect()
    }

    #[test]
    fn a_place_remembers_its_row_and_stays_in_order() {
        assert!((along(0, 40.0) - 40.0).abs() < f32::EPSILON);
        assert_eq!(split(along(0, 40.0)).0, 0);
        for (row, x) in [(0, 10.0), (1, 0.0), (1, 700.5), (4, 1919.0)] {
            let (found, along_row) = split(along(row, x));
            assert_eq!(found, row);
            assert!((along_row - x).abs() < 0.01, "{row} {x}");
        }
        // Every place in a row comes before every place of the row below.
        assert!(along(0, 5000.0) < along(1, 0.0));
        assert!(along(2, 0.0) < along(3, 0.0));
        // A place left of the strip is in its first row.
        assert_eq!(split(-30.0), (0, -30.0));
    }

    #[test]
    fn a_child_is_in_the_row_its_top_is_nearest_to() {
        assert_eq!(row_of(100.0, 100.0, 30.0), 0);
        assert_eq!(row_of(100.4, 100.0, 30.0), 0);
        assert_eq!(row_of(130.0, 100.0, 30.0), 1);
        assert_eq!(row_of(158.0, 100.0, 30.0), 2);
        assert_eq!(row_of(40.0, 100.0, 30.0), 0);
        assert_eq!(row_of(500.0, 100.0, 0.0), 0);
    }

    #[test]
    fn a_pointer_is_over_the_row_under_it_or_the_nearest_one() {
        assert_eq!(row_at(105.0, 100.0, 30.0, 3), 0);
        assert_eq!(row_at(129.0, 100.0, 30.0, 3), 0);
        assert_eq!(row_at(130.0, 100.0, 30.0, 3), 1);
        assert_eq!(row_at(189.0, 100.0, 30.0, 3), 2);
        // Above the strip and below it, the first and the last row.
        assert_eq!(row_at(20.0, 100.0, 30.0, 3), 0);
        assert_eq!(row_at(900.0, 100.0, 30.0, 3), 2);
        assert_eq!(row_at(900.0, 100.0, 30.0, 0), 0);
    }

    #[test]
    fn tabs_that_fit_are_one_row() {
        assert_eq!(
            row_starts(&loose(&[100.0, 100.0, 100.0]), 4.0, 300.0),
            Vec::<usize>::new()
        );
        assert_eq!(
            row_starts(&loose(&[100.0, 100.0, 100.0]), 4.0, 900.0),
            Vec::<usize>::new()
        );
        assert_eq!(row_starts(&[], 4.0, 300.0), Vec::<usize>::new());
    }

    #[test]
    fn tabs_fill_a_row_and_the_next_one_goes_below() {
        let pieces = loose(&[100.0; 7]);
        // Three to a row in 320 pixels.
        assert_eq!(row_starts(&pieces, 4.0, 320.0), [3, 6]);
        // Exactly full is still a row.
        assert_eq!(row_starts(&pieces, 4.0, 300.0), [3, 6]);
        assert_eq!(row_starts(&pieces, 4.0, 299.0), [2, 4, 6]);
    }

    #[test]
    fn a_tab_wider_than_the_row_has_one_to_itself() {
        let pieces = loose(&[100.0, 500.0, 100.0, 100.0]);
        assert_eq!(row_starts(&pieces, 4.0, 300.0), [1, 2]);
        // And the first of all is never pushed below an empty row.
        assert_eq!(
            row_starts(&loose(&[500.0]), 4.0, 300.0),
            Vec::<usize>::new()
        );
    }

    #[test]
    fn every_piece_is_in_the_row_it_is_counted_in_and_none_is_lost() {
        let pieces = loose(&[90.0, 140.0, 60.0, 200.0, 80.0, 80.0, 120.0, 40.0]);
        let starts = row_starts(&pieces, 4.0, 330.0);
        let mut rows = vec![0.0_f32; starts.len() + 1];
        for (at, piece) in pieces.iter().enumerate() {
            rows[starts.partition_point(|start| *start <= at)] += piece.width;
        }
        assert!(rows.iter().all(|width| *width <= 330.0), "{rows:?}");
        assert!((rows.iter().sum::<f32>() - 810.0).abs() < 0.001);
        // No row could have taken the first piece of the next one.
        for (row, start) in starts.iter().enumerate() {
            assert!(rows[row] + pieces[*start].width > 330.0, "{row}");
        }
    }

    #[test]
    fn a_tab_group_stays_whole_in_a_row_when_it_fits_in_one() {
        let a = group();
        // A loose tab, then a group of a label and two tabs, then a loose tab.
        let pieces = [
            Piece {
                width: 100.0,
                group: None,
            },
            Piece {
                width: 40.0,
                group: Some(a),
            },
            Piece {
                width: 100.0,
                group: Some(a),
            },
            Piece {
                width: 100.0,
                group: Some(a),
            },
            Piece {
                width: 100.0,
                group: None,
            },
        ];
        // The first row has room for the tab and the label and one tab of the group, but not
        // for the group, so the whole group goes below.
        assert_eq!(row_starts(&pieces, 4.0, 260.0), [1, 4]);
        // With room for all of it, no break.
        assert_eq!(row_starts(&pieces, 4.0, 600.0), Vec::<usize>::new());
    }

    #[test]
    fn a_tab_group_wider_than_a_row_is_broken_like_loose_tabs() {
        let a = group();
        let pieces: Vec<Piece> = [40.0, 100.0, 100.0, 100.0, 100.0]
            .into_iter()
            .map(|width| Piece {
                width,
                group: Some(a),
            })
            .collect();
        assert_eq!(row_starts(&pieces, 4.0, 150.0), [2, 3, 4]);
    }
}
