//! A drawing: the elements on the canvas, how the canvas is seen and what can be undone.

mod bind;
mod board;
mod chips;
mod detour;
mod geometry;
mod group;
mod metrics;
mod path;
#[cfg(test)]
mod perf;
mod pick;
mod route;
mod shape;
mod sketch;
mod snap;
mod style;
mod view;
mod words;
mod xform;

pub use bind::{BIND_GAP, bind_target, follow, follow_among};
pub use board::{Board, Order, Place, Saved};
pub use chips::{
    CHIP_ALPHA, CHIP_HEIGHT, CHIP_ICON, CHIP_LABEL, CHIP_LABEL_LINE, CHIP_PAD, CHIP_ROUND, ChipBox,
    Placed, lay_line,
};
pub use geometry::{Pt, finish_stroke, simplify};
pub use group::Groups;
pub use metrics::{use_font, width_of};
pub use path::{
    HATCH_WIDTH, Parts, Seg, TINT_ALPHA, arrow_head, corner_radius, flatten, head_length,
};
pub use pick::{bounds_of_keys, first_size, in_box, pick, selection_frame, union};
pub use route::{Block, Route, Run, bent, elbow, leaves_vertically, planned};
pub use shape::{Element, LINE_HEIGHT, MIN_IMAGE_SIDE, Shape, Tool, text_extent};
pub use snap::{GRID, Guide, Snapped, snap_box, to_grid};
pub use style::{
    Dash, Fill, Head, Ink, OPACITIES, Prop, STROKE_WIDTH, STROKE_WIDTHS, Style, TEXT_SIZE,
    TEXT_SIZES, same_size,
};
pub use view::{MAX_ZOOM, MIN_ZOOM, View};
pub use words::{ChipDrawing, WordsDrawing};
pub use xform::{Frame, Handle, MIN_SIDE, Map, TURN_REACH, handle_at, snapped_angle, turn_handle};
