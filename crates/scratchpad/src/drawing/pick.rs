//! Picking elements of a drawing: by a click, by a box dragged around them, and the box that
//! is shown around what is picked.

use std::collections::HashSet;
use std::hash::BuildHasher;
use std::sync::Arc;

use super::geometry::Pt;
use super::shape::Element;
use super::xform::Frame;

/// The key of the element a click `slack` wide at `at` picks: the one on top of the others.
pub fn pick(elements: &[Arc<Element>], at: Pt, slack: f32) -> Option<u64> {
    elements
        .iter()
        .rev()
        .find(|element| element.picks(at, slack))
        .map(|element| element.key)
}

/// The keys of the elements that are inside the box `a`–`b`, given by any two opposite corners,
/// in the order they are stacked.
pub fn in_box(elements: &[Arc<Element>], a: Pt, b: Pt) -> Vec<u64> {
    let (min, max) = (
        [a[0].min(b[0]), a[1].min(b[1])],
        [a[0].max(b[0]), a[1].max(b[1])],
    );
    elements
        .iter()
        .filter(|element| element.within(min, max))
        .map(|element| element.key)
        .collect()
}

/// The box around the elements picked, as the elements it holds: its top left and bottom
/// right, thickness included.
pub fn bounds_of_keys<S: BuildHasher>(
    elements: &[Arc<Element>],
    keys: &HashSet<u64, S>,
) -> Option<(Pt, Pt)> {
    union(
        elements
            .iter()
            .filter(|element| keys.contains(&element.key))
            .map(|element| element.bounds()),
    )
}

/// The box around boxes: its top left and bottom right.
pub fn union(boxes: impl Iterator<Item = (Pt, Pt)>) -> Option<(Pt, Pt)> {
    boxes.reduce(|a, b| {
        (
            [a.0[0].min(b.0[0]), a.0[1].min(b.0[1])],
            [a.1[0].max(b.1[0]), a.1[1].max(b.1[1])],
        )
    })
}

/// The box that is held to move, resize and turn what is picked: the box of the element when
/// only one that has a box of its own is picked, which is turned as it is, and the upright box
/// around them all otherwise.
pub fn selection_frame<S: BuildHasher>(
    elements: &[Arc<Element>],
    keys: &HashSet<u64, S>,
) -> Option<Frame> {
    let mut picked = elements
        .iter()
        .filter(|element| keys.contains(&element.key));
    let first = picked.next()?;
    if picked.next().is_none()
        && let Some(frame) = first.frame()
    {
        return Some(frame);
    }
    let (min, max) = union(
        elements
            .iter()
            .filter(|element| keys.contains(&element.key))
            .map(|element| element.extent()),
    )?;
    Some(Frame::upright(min, max))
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
    use super::super::shape::Shape;
    use super::super::style::Style;
    use super::*;

    fn element(id: u64, shape: Shape) -> Arc<Element> {
        let mut element = Element::new(id, shape, &Style::default());
        element.width = 2.0;
        Arc::new(element)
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
    fn the_element_on_top_is_picked() {
        let stack = [picture(1), line(2)];
        assert_eq!(pick(&stack, [100.0, 50.0], 3.0), Some(2));
        assert_eq!(pick(&stack, [100.0, 80.0], 3.0), Some(1));
        assert_eq!(pick(&stack, [500.0, 80.0], 3.0), None);
    }

    #[test]
    fn a_picture_above_a_line_is_picked_before_it() {
        let stack = [line(1), picture(2)];
        assert_eq!(pick(&stack, [100.0, 50.0], 3.0), Some(2));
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
    fn a_box_picks_what_it_holds_whichever_corner_it_is_dragged_from() {
        let far = element(3, Shape::image([1000.0, 1000.0], [10.0, 10.0], "b.png"));
        let stack = [picture(1), line(2), far];
        assert_eq!(in_box(&stack, [210.0, 110.0], [-20.0, -20.0]), [1, 2]);
        assert_eq!(in_box(&stack, [990.0, 990.0], [1100.0, 1100.0]), [3]);
        assert_eq!(
            in_box(&stack, [150.0, 60.0], [-20.0, 40.0]),
            Vec::<u64>::new()
        );
        assert_eq!(
            in_box(&stack, [400.0, 400.0], [500.0, 500.0]),
            Vec::<u64>::new()
        );
    }

    #[test]
    fn the_box_around_several_elements_covers_them_all() {
        let stack = [picture(1), line(2)];
        let keys: HashSet<u64> = [1, 2].into();
        let (min, max) = bounds_of_keys(&stack, &keys).expect("two elements");
        assert!(min[0] <= 0.0 && min[1] <= 0.0 && max[0] >= 200.0 && max[1] >= 100.0);
        assert_eq!(bounds_of_keys(&stack, &[9].into()), None);
        assert_eq!(bounds_of_keys(&stack, &HashSet::new()), None);
    }

    #[test]
    fn one_picked_shape_is_held_by_its_own_box_and_several_by_the_box_around_them() {
        let mut turned = Element::new(
            1,
            Shape::rect([0.0, 0.0], [100.0, 50.0]).expect("big"),
            &Style::default(),
        );
        turned.angle = 0.5;
        let stack = [Arc::new(turned), line(2)];
        let alone = selection_frame(&stack, &[1].into()).expect("picked");
        assert!((alone.angle - 0.5).abs() < f32::EPSILON);
        let both = selection_frame(&stack, &[1, 2].into()).expect("picked");
        assert!(both.angle.abs() < f32::EPSILON);
        assert!(both.half[0] >= 100.0, "{:?}", both.half);
        let stroke = selection_frame(&stack, &[2].into()).expect("picked");
        assert!(
            stroke.angle.abs() < f32::EPSILON,
            "a line has no box of its own"
        );
        assert_eq!(selection_frame(&stack, &HashSet::new()), None);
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
