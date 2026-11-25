//! A drawing: the elements on the canvas, how the canvas is seen and what can be undone.

mod board;
mod geometry;
mod shape;
mod view;

pub use board::{Board, Saved};
pub use geometry::{Pt, finish_stroke, simplify};
pub use shape::{Element, Ink, STROKE_WIDTH, Shape, TEXT_SIZE, Tool, arrow_head, text_extent};
pub use view::{MAX_ZOOM, MIN_ZOOM, View};
