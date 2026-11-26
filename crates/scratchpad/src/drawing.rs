//! A drawing: the elements on the canvas, how the canvas is seen and what can be undone.

mod board;
mod geometry;
mod pick;
mod shape;
mod view;

pub use board::{Board, Saved};
pub use geometry::{Pt, finish_stroke, simplify};
pub use pick::{bounds_of_ids, first_size, grip_at, in_box, pick};
pub use shape::{
    Element, Ink, MIN_IMAGE_SIDE, STROKE_WIDTH, Shape, TEXT_SIZE, Tool, arrow_head, resized_box,
    text_extent,
};
pub use view::{MAX_ZOOM, MIN_ZOOM, View};
