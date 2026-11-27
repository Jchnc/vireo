//! How long what a pointer asks of a big drawing takes. These are measurements, not checks:
//! run them with `cargo test --release -p vireo-scratchpad perf -- --ignored --nocapture`.

use std::collections::HashSet;
use std::time::{Duration, Instant};

use super::{Board, Frame, Handle, Map, Order, Shape, Style, in_box, pick, snap_box};

/// A drawing of `count` elements: freehand strokes of sixty points, shapes with labels, text and
/// arrows tied to the shapes, spread over a big canvas.
fn busy(count: usize) -> Board {
    let mut board = Board::new("busy");
    let mut shapes = Vec::new();
    #[allow(clippy::cast_precision_loss)]
    for at in 0..count {
        let (x, y) = ((at % 40) as f32 * 180.0, (at / 40) as f32 * 140.0);
        let style = Style::default();
        match at % 5 {
            0 => {
                let points = (0..60)
                    .map(|i| [x + i as f32 * 2.0, y + (i as f32 * 0.4).sin() * 20.0])
                    .collect();
                board.add(Shape::Stroke { points }, &style);
            }
            1 | 2 => {
                let shape = if at % 5 == 1 {
                    Shape::rect([x, y], [x + 120.0, y + 70.0])
                } else {
                    Shape::ellipse([x, y], [x + 120.0, y + 70.0])
                };
                let element = board.add(shape.expect("big enough"), &style);
                board.set_label(element.key, "label");
                shapes.push(element.key);
            }
            3 => {
                board.add(
                    Shape::text([x, y], "some text", 20.0).expect("not blank"),
                    &style,
                );
            }
            _ => {
                if let [.., a, b] = shapes.as_slice() {
                    board.add_tied(
                        Shape::arrow([x, y], [x + 100.0, y + 50.0]).expect("long enough"),
                        &style,
                        [Some(*a), Some(*b)],
                    );
                }
            }
        }
    }
    board
}

fn timed<R>(name: &str, runs: u32, mut work: impl FnMut() -> R) -> Duration {
    let started = Instant::now();
    for _ in 0..runs {
        std::hint::black_box(work());
    }
    let each = started.elapsed() / runs;
    println!("{name:<44} {each:>10.2?}");
    each
}

#[test]
#[ignore = "a measurement"]
fn perf_of_a_drawing_of_a_thousand_elements() {
    let board = busy(1000);
    let elements = board.elements();
    println!("{} elements", elements.len());
    timed("pick one (the worst case: nothing there)", 200, || {
        pick(elements, [-500.0, -500.0], 6.0)
    });
    timed("pick one in the middle", 200, || {
        pick(elements, [3000.0, 500.0], 6.0)
    });
    timed("the elements in a box dragged over a screen", 200, || {
        in_box(elements, [2000.0, 0.0], [4000.0, 1100.0])
    });
    let others: Vec<_> = elements.iter().map(|e| e.bounds()).collect();
    timed("the boxes of all, as a move starts", 200, || {
        elements.iter().fold(0.0, |far, e| far + e.bounds().1[0])
    });
    timed("snap a box among all the others", 200, || {
        snap_box(([3000.0, 500.0], [3100.0, 560.0]), &others, 6.0)
    });
    timed("what every element is drawn with", 20, || {
        elements.iter().map(|e| e.parts().line.len()).sum::<usize>()
    });
    let keys: Vec<u64> = elements.iter().map(|e| e.key).take(300).collect();
    let set: HashSet<u64> = keys.iter().copied().collect();
    let frame = super::selection_frame(elements, &set).expect("picked");
    let resize = Map::resizing(frame, Handle::SouthEast, [9000.0, 5000.0], (false, false));
    timed("preview resizing 300 elements", 50, || {
        board.preview(&keys, &resize)
    });
    timed("preview moving 300 elements", 50, || {
        board.preview(&keys, &Map::shift([10.0, 10.0]))
    });
    timed("selection frame of 300", 200, || {
        super::selection_frame(elements, &set)
    });
    let turn = Map::rotation(Frame::upright([0.0, 0.0], [100.0, 100.0]), 0.4);
    let mut edited = busy(1000);
    timed("commit moving 300 elements, with undo", 10, || {
        edited.translate(&keys, [5.0, 5.0]);
        edited.undo()
    });
    timed("commit turning 300 elements, with undo", 10, || {
        edited.transform(&keys, &turn);
        edited.undo()
    });
    timed("reorder 300 elements, with undo", 10, || {
        edited.reorder(&keys, Order::Front);
        edited.undo()
    });
    timed("save to the file", 5, || board.saved().to_bytes());
    let bytes = board.saved().to_bytes().expect("serializes");
    println!("the file is {} bytes", bytes.len());
    timed("read the file", 5, || Board::parse(&bytes));
}
