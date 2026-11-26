//! Picking elements of a drawing: by a click, by a box dragged around them, and by the corner of
//! a picture that is held to resize it.

use std::sync::Arc;

use super::geometry::Pt;
use super::shape::Element;

/// The element a click `slack` wide at `at` picks: the one on top of the others, where lines
/// and text come before pictures, which are drawn under them and so are reached through
/// them.
pub fn pick(elements: &[Arc<Element>], at: Pt, slack: f32) -> Option<u64> {
    let picks = |element: &&Arc<Element>| element.picks(at, slack);
    let above = elements
        .iter()
        .rev()
        .filter(|element| !element.is_image())
        .find(picks);
    above
        .or_else(|| {
            elements
                .iter()
                .rev()
                .filter(|element| element.is_image())
                .find(picks)
        })
        .map(|element| element.id)
}

/// The elements whose box meets the box `a`–`b`, given by any two opposite corners, in the order
/// they are stacked.
pub fn in_box(elements: &[Arc<Element>], a: Pt, b: Pt) -> Vec<u64> {
    let (min, max) = (
        [a[0].min(b[0]), a[1].min(b[1])],
        [a[0].max(b[0]), a[1].max(b[1])],
    );
    elements
        .iter()
        .filter(|element| element.meets(min, max))
        .map(|element| element.id)
        .collect()
}

/// The box around the elements called `ids`: its top left and bottom right.
pub fn bounds_of_ids(elements: &[Arc<Element>], ids: &[u64]) -> Option<(Pt, Pt)> {
    elements
        .iter()
        .filter(|element| ids.contains(&element.id))
        .map(|element| element.bounds())
        .reduce(|a, b| {
            (
                [a.0[0].min(b.0[0]), a.0[1].min(b.0[1])],
                [a.1[0].max(b.1[0]), a.1[1].max(b.1[1])],
            )
        })
}

/// The corner of the box `min`–`max` that `at` is within `reach` of, which is where a picture is
/// held to resize it.
pub fn grip_at(min: Pt, max: Pt, at: Pt, reach: f32) -> Option<Pt> {
    [min, [max[0], min[1]], max, [min[0], max[1]]]
        .into_iter()
        .map(|corner| (corner, (at[0] - corner[0]).hypot(at[1] - corner[1])))
        .filter(|(_, distance)| *distance <= reach)
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(corner, _)| corner)
}

/// How big a picture of `natural` pixels is first drawn on a canvas whose visible part is
/// `visible` canvas units across: as it is, unless that is bigger than `share` of the visible
/// part, and never smaller than a thumbnail.
pub fn first_size(natural: (u32, u32), visible: Pt, share: f32) -> Pt {
    #[allow(clippy::cast_precision_loss)]
    let (width, height) = (natural.0.max(1) as f32, natural.1.max(1) as f32);
    let room = [
        (visible[0] * share).max(32.0),
        (visible[1] * share).max(32.0),
    ];
    let scale = (room[0] / width).min(room[1] / height).min(1.0);
    [width * scale, height * scale]
}

#[cfg(test)]
mod tests {
    use super::super::shape::{Ink, Shape};
    use super::*;

    fn element(id: u64, shape: Shape) -> Arc<Element> {
        Arc::new(Element {
            id,
            shape,
            ink: Ink::Ink,
            width: 2.0,
        })
    }

    fn picture(id: u64) -> Arc<Element> {
        element(id, Shape::image([0.0, 0.0], [200.0, 100.0], "a.png"))
    }

    fn line(id: u64) -> Arc<Element> {
        element(
            id,
            Shape::Stroke {
                points: vec![[0.0, 50.0], [200.0, 50.0]],
            },
        )
    }

    #[test]
    fn a_line_on_a_picture_is_picked_before_the_picture() {
        let stack = [picture(1), line(2)];
        assert_eq!(pick(&stack, [100.0, 50.0], 3.0), Some(2));
        assert_eq!(pick(&stack, [100.0, 80.0], 3.0), Some(1));
        assert_eq!(pick(&stack, [500.0, 80.0], 3.0), None);
    }

    #[test]
    fn a_line_is_picked_before_a_picture_added_after_it() {
        // The picture is on top of the line in the list, and under it on the canvas.
        let stack = [line(1), picture(2)];
        assert_eq!(pick(&stack, [100.0, 50.0], 3.0), Some(1));
    }

    #[test]
    fn of_two_pictures_the_later_is_picked() {
        let stack = [picture(1), picture(2)];
        assert_eq!(pick(&stack, [10.0, 10.0], 1.0), Some(2));
    }

    #[test]
    fn the_inside_of_a_rectangle_does_not_hide_what_is_under_it() {
        let rect = element(
            2,
            Shape::rect([0.0, 0.0], [200.0, 100.0]).expect("big enough"),
        );
        let stack = [picture(1), rect];
        assert_eq!(pick(&stack, [100.0, 50.0], 3.0), Some(1));
        assert_eq!(pick(&stack, [100.0, 0.0], 3.0), Some(2));
    }

    #[test]
    fn a_box_picks_what_it_meets_whichever_corner_it_is_dragged_from() {
        let far = element(3, Shape::image([1000.0, 1000.0], [10.0, 10.0], "b.png"));
        let stack = [picture(1), line(2), far];
        assert_eq!(in_box(&stack, [150.0, 60.0], [-20.0, 40.0]), [1, 2]);
        assert_eq!(in_box(&stack, [990.0, 990.0], [1100.0, 1100.0]), [3]);
        assert_eq!(
            in_box(&stack, [400.0, 400.0], [500.0, 500.0]),
            Vec::<u64>::new()
        );
    }

    #[test]
    fn the_box_around_several_elements_covers_them_all() {
        let stack = [picture(1), line(2)];
        let (min, max) = bounds_of_ids(&stack, &[1, 2]).expect("two elements");
        assert!(min[0] <= 0.0 && min[1] <= 0.0 && max[0] >= 200.0 && max[1] >= 100.0);
        assert_eq!(bounds_of_ids(&stack, &[9]), None);
        assert_eq!(bounds_of_ids(&stack, &[]), None);
    }

    #[test]
    fn a_corner_is_held_within_reach_and_the_nearest_wins() {
        let (min, max) = ([0.0, 0.0], [100.0, 50.0]);
        assert_eq!(grip_at(min, max, [3.0, -2.0], 8.0), Some([0.0, 0.0]));
        assert_eq!(grip_at(min, max, [98.0, 52.0], 8.0), Some([100.0, 50.0]));
        assert_eq!(grip_at(min, max, [50.0, 25.0], 8.0), None);
        // A box so small that two corners are in reach gives the nearer.
        assert_eq!(
            grip_at([0.0, 0.0], [10.0, 10.0], [7.0, 7.0], 8.0),
            Some([10.0, 10.0])
        );
    }

    #[test]
    fn a_big_picture_is_first_drawn_to_fit_and_a_small_one_as_it_is() {
        let size = first_size((4000, 2000), [1000.0, 800.0], 0.6);
        assert!((size[0] - 600.0).abs() < 0.01 && (size[1] - 300.0).abs() < 0.01);
        assert_eq!(first_size((100, 50), [1000.0, 800.0], 0.6), [100.0, 50.0]);
        // The proportions are kept for a tall picture too.
        let tall = first_size((1000, 4000), [1000.0, 800.0], 0.6);
        assert!((tall[1] - 480.0).abs() < 0.01 && (tall[0] - 120.0).abs() < 0.01);
        // A canvas zoomed far out still gives a picture a size to be seen at.
        assert!(first_size((10, 10), [1.0, 1.0], 0.6)[0] >= 10.0 - f32::EPSILON);
    }
}
