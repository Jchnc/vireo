//! A drawing: the elements on the canvas, how the canvas is seen and what can be undone.

mod bind;
mod board;
mod geometry;
mod path;
#[cfg(test)]
mod perf;
mod pick;
mod shape;
mod sketch;
mod snap;
mod style;
mod view;
mod words;
mod xform;

pub use bind::{BIND_GAP, bind_target, follow};
pub use board::{Board, Order, Place, Saved};
pub use geometry::{Pt, finish_stroke, simplify};
pub use path::{
    HATCH_WIDTH, Parts, Seg, TINT_ALPHA, arrow_head, corner_radius, flatten, head_length,
};
pub use pick::{bounds_of_keys, first_size, in_box, pick, selection_frame, union};
pub use shape::{Element, LINE_HEIGHT, MIN_IMAGE_SIDE, Shape, Tool, text_extent};
pub use snap::{GRID, Guide, Snapped, snap_box, to_grid};
pub use style::{
    Dash, Fill, Head, Ink, OPACITIES, Prop, STROKE_WIDTH, STROKE_WIDTHS, Style, TEXT_SIZE,
    TEXT_SIZES, same_size,
};
pub use view::{MAX_ZOOM, MIN_ZOOM, View};
pub use xform::{Frame, Handle, MIN_SIDE, Map, TURN_REACH, handle_at, snapped_angle, turn_handle};
