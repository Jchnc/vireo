//! Cutting what the interface draws over a page out of the page.
//!
//! The page is a window or a view of the system's, drawn above the interface, so a menu or a toast
//! that opens over it can only show if the page is cut away there. The shapes are worked out here,
//! once, whatever the system cuts them with.

use super::{Hole, Layout, Rect};

/// The holes of `layout` in the page's own pixels, cut to the page: the parts that lie outside it
/// are dropped, and a hole that is left with no area is no hole.
pub(super) fn relative_holes(layout: &Layout, size: (i32, i32)) -> Vec<Hole> {
    let origin = layout.bounds;
    layout
        .holes
        .iter()
        .filter_map(|hole| {
            let (end_x, end_y) = hole.rect.end();
            let (left, top) = (
                (hole.rect.x - origin.x).max(0),
                (hole.rect.y - origin.y).max(0),
            );
            let (right, bottom) = (
                (end_x - origin.x).min(size.0),
                (end_y - origin.y).min(size.1),
            );
            (right > left && bottom > top).then_some(Hole {
                rect: Rect {
                    x: left,
                    y: top,
                    width: right - left,
                    height: bottom - top,
                },
            })
        })
        .collect()
}

/// The rectangles that are left of a page of `size` when `holes` are cut out of it, in bands that
/// do not overlap. For a system that draws a shape rather than takes a region away.
#[cfg(any(target_os = "macos", test))]
pub(super) fn visible_rects(size: (i32, i32), holes: &[Hole]) -> Vec<Rect> {
    let mut edges = vec![0, size.1];
    for hole in holes {
        edges.extend([
            hole.rect.y.clamp(0, size.1),
            hole.rect.end().1.clamp(0, size.1),
        ]);
    }
    edges.sort_unstable();
    edges.dedup();
    let mut rects = Vec::new();
    for band in edges.windows(2) {
        let (top, bottom) = (band[0], band[1]);
        // The holes that cover this band, left to right.
        let mut covering: Vec<(i32, i32)> = holes
            .iter()
            .filter(|hole| hole.rect.y <= top && hole.rect.end().1 >= bottom)
            .map(|hole| {
                (
                    hole.rect.x.clamp(0, size.0),
                    hole.rect.end().0.clamp(0, size.0),
                )
            })
            .collect();
        covering.sort_unstable();
        let mut cursor = 0;
        for (left, right) in covering {
            if left > cursor {
                rects.push(Rect {
                    x: cursor,
                    y: top,
                    width: left - cursor,
                    height: bottom - top,
                });
            }
            cursor = cursor.max(right);
        }
        if cursor < size.0 {
            rects.push(Rect {
                x: cursor,
                y: top,
                width: size.0 - cursor,
                height: bottom - top,
            });
        }
    }
    rects
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hole(x: i32, y: i32, width: i32, height: i32) -> Hole {
        Hole {
            rect: Rect {
                x,
                y,
                width,
                height,
            },
        }
    }

    fn layout(holes: Vec<Hole>) -> Layout {
        Layout {
            bounds: Rect {
                x: 100,
                y: 50,
                width: 200,
                height: 100,
            },
            visible: true,
            zoom: 1.0,
            viewport: None,
            dpi: 1.0,
            holes,
        }
    }

    #[test]
    fn holes_are_moved_to_the_page_and_cut_to_it() {
        let holes = relative_holes(
            &layout(vec![
                // Inside.
                hole(120, 60, 30, 20),
                // Overhanging the left and top edges.
                hole(90, 40, 30, 30),
                // Overhanging the right and bottom edges.
                hole(280, 140, 50, 50),
                // Beside the page.
                hole(400, 60, 10, 10),
                // Above it, touching only the corner.
                hole(100, 0, 50, 50),
            ]),
            (200, 100),
        );
        let rects: Vec<Rect> = holes.iter().map(|hole| hole.rect).collect();
        assert_eq!(
            rects,
            vec![
                Rect {
                    x: 20,
                    y: 10,
                    width: 30,
                    height: 20
                },
                Rect {
                    x: 0,
                    y: 0,
                    width: 20,
                    height: 20
                },
                Rect {
                    x: 180,
                    y: 90,
                    width: 20,
                    height: 10
                },
            ]
        );
    }

    fn area(rects: &[Rect]) -> i32 {
        rects.iter().map(|r| r.width * r.height).sum()
    }

    #[test]
    fn a_page_without_holes_is_one_piece() {
        assert_eq!(
            visible_rects((200, 100), &[]),
            vec![Rect {
                x: 0,
                y: 0,
                width: 200,
                height: 100
            }]
        );
    }

    #[test]
    fn what_is_left_around_a_hole_does_not_overlap_it_or_itself() {
        let rects = visible_rects((200, 100), &[hole(50, 20, 40, 30)]);
        assert_eq!(area(&rects), 200 * 100 - 40 * 30);
        // Three bands: above, beside, below.
        assert_eq!(rects.len(), 4);
        for (a, b) in rects
            .iter()
            .enumerate()
            .flat_map(|(i, a)| rects[i + 1..].iter().map(move |b| (a, b)))
        {
            let apart =
                a.end().0 <= b.x || b.end().0 <= a.x || a.end().1 <= b.y || b.end().1 <= a.y;
            assert!(apart, "{a:?} overlaps {b:?}");
        }
    }

    #[test]
    fn overlapping_holes_are_cut_once() {
        let rects = visible_rects((100, 100), &[hole(10, 10, 50, 50), hole(40, 30, 50, 50)]);
        // 50x50 and 50x50 that share 20x30.
        assert_eq!(area(&rects), 100 * 100 - (2500 + 2500 - 20 * 30));
    }

    #[test]
    fn a_hole_over_the_whole_page_leaves_nothing() {
        assert_eq!(visible_rects((50, 50), &[hole(0, 0, 50, 50)]), Vec::new());
        assert_eq!(
            visible_rects((50, 50), &[hole(-10, -10, 100, 100)]),
            Vec::new()
        );
    }
}
