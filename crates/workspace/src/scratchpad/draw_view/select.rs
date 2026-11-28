//! What is picked: the box it is held by, what the handles of that box do, and how what is being
//! done to it is shown before it is done.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use vireo_scratchpad::{
    Element, Frame as Oriented, Handle, Map, Pt, Run, Shape, bounds_of_keys, follow_among,
    handle_at, in_box, selection_frame, snapped_angle, turn_handle,
};
use vireo_ui::gpui::{Context, CursorStyle, Window};

use super::{DrawView, Gesture, SelectAll};
use crate::scratchpad::canvas::{Chrome, Held, handle, turn_gap};
use vireo_scratchpad::Tool;

/// How far the pointer may be from a handle and still hold it, in pixels.
pub(super) fn handle_reach() -> f32 {
    handle()
}

/// How long a run of an elbow arrow has to be, in pixels, to be held: a shorter one would have
/// its handle on top of its neighbors'.
fn least_run() -> f32 {
    handle() * 2.0
}

/// How many picked elements are outlined one by one; past that the box around them says it.
const MOST_OUTLINES: usize = 150;
/// How many radians a turn goes by when it is held to steps: fifteen degrees.
const TURN_STEP: f32 = std::f32::consts::PI / 12.0;

/// What the pointer is over of what is picked.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Hit {
    /// A handle that resizes the box.
    Resize(Handle),
    /// The handle that turns the box.
    Turn,
    /// An end of a line that is picked alone: its start when true.
    End(bool),
    /// A run of an elbow arrow that is picked alone, by its place in the path.
    Bend(usize),
}

impl DrawView {
    /// The keys of what is picked, as a set.
    pub(super) fn picked(&self) -> HashSet<u64> {
        self.selected.iter().copied().collect()
    }

    /// The elements that are picked, in the order they are stacked.
    pub(super) fn picked_elements(&self) -> impl Iterator<Item = &Arc<Element>> {
        let picked = self.picked();
        self.board
            .elements()
            .iter()
            .filter(move |element| picked.contains(&element.key))
    }

    /// The arrow that is picked alone.
    pub(super) fn lone_arrow(&self) -> Option<&Arc<Element>> {
        let [only] = self.selected.as_slice() else {
            return None;
        };
        self.board
            .element(*only)
            .filter(|element| matches!(element.shape, Shape::Arrow { .. }))
    }

    /// The box that holds what is picked, how it is held, and whether it can be turned, which
    /// all of it can be: text keeps its proportions, so it is held by the corners.
    fn held_frame(&self) -> Option<(Oriented, Held, bool)> {
        if self.lone_arrow().is_some() {
            return None;
        }
        let frame = selection_frame(self.board.elements(), &self.picked())?;
        let text = self
            .picked_elements()
            .any(|element| matches!(element.shape, Shape::Text { .. }));
        let held = if text { Held::Corners } else { Held::Sides };
        Some((frame, held, true))
    }

    /// The box with room for the handles, as the handles are drawn on it.
    fn grown(&self, frame: Oriented) -> Oriented {
        let room = (handle() / 2.0 + 1.0) / self.view().zoom;
        Oriented {
            half: [frame.half[0] + room, frame.half[1] + room],
            ..frame
        }
    }

    /// What the pointer at the canvas point `at` holds of what is picked.
    pub(super) fn hit_at(&self, at: Pt) -> Option<Hit> {
        let zoom = self.view().zoom;
        let reach = handle_reach() / zoom;
        if let Some(arrow) = self.lone_arrow()
            && let Shape::Arrow { from, to } = arrow.shape
        {
            let near = |p: Pt| (at[0] - p[0]).hypot(at[1] - p[1]) <= reach;
            return if near(to) {
                Some(Hit::End(false))
            } else if near(from) {
                Some(Hit::End(true))
            } else {
                self.held_runs(arrow)
                    .into_iter()
                    .find(|run| near(run.middle))
                    .map(|run| Hit::Bend(run.index))
            };
        }
        let (frame, held, turns) = self.held_frame()?;
        let frame = self.grown(frame);
        if turns {
            let handle = turn_handle(&frame, turn_gap() / zoom);
            if (at[0] - handle[0]).hypot(at[1] - handle[1]) <= reach {
                return Some(Hit::Turn);
            }
        }
        match held {
            Held::Nothing => None,
            held => handle_at(&frame, at, reach, held == Held::Corners).map(Hit::Resize),
        }
    }

    /// The runs of the elbow arrow that are held to move them: the ones long enough, at the zoom
    /// now, to have a handle each.
    pub(super) fn held_runs(&self, arrow: &Element) -> Vec<Run> {
        let zoom = self.view().zoom;
        arrow
            .runs()
            .into_iter()
            .filter(|run| run.length * zoom >= least_run())
            .collect()
    }

    /// How the pointer looks over what it holds.
    pub(super) fn hit_cursor(&self, hit: Hit) -> CursorStyle {
        match hit {
            Hit::Turn => CursorStyle::PointingHand,
            Hit::End(_) => CursorStyle::Crosshair,
            Hit::Bend(index) => {
                let run = self
                    .lone_arrow()
                    .and_then(|arrow| arrow.runs().into_iter().find(|run| run.index == index));
                match run {
                    Some(run) if run.vertical => CursorStyle::ResizeLeftRight,
                    _ => CursorStyle::ResizeUpDown,
                }
            }
            Hit::Resize(handle) => {
                let angle = self.held_frame().map_or(0.0, |(frame, ..)| frame.angle);
                let [sx, sy] = handle.sides();
                let (sin, cos) = angle.sin_cos();
                // Which way the handle points on the screen, in eighths of a turn.
                let (x, y) = (sx * cos - sy * sin, sx * sin + sy * cos);
                let eighths = (y.atan2(x) / std::f32::consts::FRAC_PI_4)
                    .round()
                    .rem_euclid(8.0);
                #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
                let class = eighths as u8 % 4;
                match class {
                    0 => CursorStyle::ResizeLeftRight,
                    1 => CursorStyle::ResizeUpLeftDownRight,
                    2 => CursorStyle::ResizeUpDown,
                    _ => CursorStyle::ResizeUpRightDownLeft,
                }
            }
        }
    }

    /// The map that what is being dragged by a handle makes, when one is.
    pub(super) fn live_map(&self) -> Option<Map> {
        map_of(&self.gesture)
    }

    /// What is drawn over the elements: the outline of what is picked, the handles that hold
    /// it, and what a drag in progress shows.
    pub(super) fn chrome(&self, turned: Option<&Element>) -> Chrome {
        let mut chrome = Chrome::default();
        let map = self.live_map();
        let shift = match &self.gesture {
            Gesture::Moving(moving) => moving.delta,
            _ => [0.0, 0.0],
        };
        if !self.selected.is_empty() {
            let multiple = self.selected.len() > 1;
            let outlined = multiple && self.selected.len() <= MOST_OUTLINES;
            if map.is_none() && (outlined || self.lone_arrow().is_some()) {
                chrome.outlines = self
                    .picked_elements()
                    .map(|element| corners_of(element, shift))
                    .collect();
            }
            if let Some((frame, held, turns)) = self.held_frame() {
                let frame = match &map {
                    Some(map) => map.to,
                    None => frame.moved(shift),
                };
                // What is dragged shows its own outline, and what is typed in has the box it is
                // typed in, which the handles would be around.
                let hide = matches!(self.gesture, Gesture::Moving(_)) || self.editing.is_some();
                chrome.frame = Some((
                    frame,
                    if hide { Held::Nothing } else { held },
                    turns && !hide,
                ));
            }
            if let Some(arrow) = self.lone_arrow()
                && let Shape::Arrow { from, to } = self.live_arrow(arrow).shape
            {
                let at = |p: Pt| [p[0] + shift[0], p[1] + shift[1]];
                chrome.ends = Some([at(from), at(to)]);
                chrome.bends = self
                    .held_runs(&self.live_arrow(arrow))
                    .into_iter()
                    .map(|run| (at(run.middle), run.vertical))
                    .collect();
            }
        }
        // Words that are turned are typed where they are, and the box around them grows with them.
        if let Some(frame) = turned.and_then(Element::frame) {
            chrome.frame = Some((frame, Held::Nothing, false));
        }
        match &self.gesture {
            Gesture::Marquee { from, to, .. } => chrome.marquee = Some((*from, *to)),
            Gesture::Moving(moving) => chrome.guides.clone_from(&moving.guides),
            Gesture::Shape {
                ties: [_, Some(tie)],
                ..
            }
            | Gesture::Dragging { tie: Some(tie), .. } => {
                chrome.tie = self.board.element(*tie).map(|e| corners_of(e, [0.0, 0.0]));
            }
            _ => {}
        }
        chrome
    }

    /// What stands in for elements while something is being done to them, by their names:
    /// what they are becoming, or nothing for what is hidden.
    pub(super) fn standing_in(&self, turned: Option<&Element>) -> HashMap<u64, Option<Element>> {
        let mut standing = HashMap::new();
        let mut put = |old: u64, new: Option<Element>| {
            standing.insert(old, new);
        };
        let old_id = |key: u64| self.board.element(key).map(|e| e.id);
        match &self.gesture {
            Gesture::Moving(moving) => {
                if !moving.copy && self.has_followers() {
                    let picked = self.picked();
                    for new in self
                        .board
                        .preview(&self.selected, &Map::shift(moving.delta))
                    {
                        if !picked.contains(&new.key)
                            && let Some(old) = old_id(new.key)
                        {
                            put(old, Some((*new).clone()));
                        }
                    }
                }
            }
            Gesture::Resizing { .. } | Gesture::Turning { .. } => {
                if let Some(map) = self.live_map() {
                    for new in self.board.preview(&self.selected, &map) {
                        if let Some(old) = old_id(new.key) {
                            put(old, Some((*new).clone()));
                        }
                    }
                }
            }
            Gesture::Dragging {
                key,
                start,
                to,
                tie,
            } => {
                if let Some(arrow) = self.board.element(*key) {
                    put(arrow.id, Some(self.dragged_end(arrow, *start, *to, *tie)));
                }
            }
            Gesture::Bending { key, run, to } => {
                if let Some(arrow) = self.board.element(*key) {
                    put(arrow.id, Some(self.dragged_bend(arrow, *run, *to)));
                }
            }
            _ => {}
        }
        if let Some(editing) = &self.editing {
            self.hide_edited(editing, turned, &mut put);
        }
        standing
    }

    /// The arrow as it is shown while its end is dragged, which is the arrow itself otherwise.
    pub(super) fn live_arrow(&self, arrow: &Element) -> Element {
        match &self.gesture {
            Gesture::Dragging {
                key,
                start,
                to,
                tie,
            } if *key == arrow.key => self.dragged_end(arrow, *start, *to, *tie),
            Gesture::Bending { key, run, to } if *key == arrow.key => {
                self.dragged_bend(arrow, *run, *to)
            }
            Gesture::Moving(moving) if self.picked().contains(&arrow.key) => {
                arrow.moved(moving.delta, arrow.id)
            }
            _ => arrow.clone(),
        }
    }

    /// The arrow with the end `start` at `to`, tied to `tie`, and put on what it is tied to.
    fn dragged_end(&self, arrow: &Element, start: bool, to: Pt, tie: Option<u64>) -> Element {
        follow_among(&arrow.with_end(start, to, tie), self.board.elements())
    }

    /// The arrow with its run `run` put at `to`.
    fn dragged_bend(&self, arrow: &Element, run: usize, to: Pt) -> Element {
        follow_among(&arrow.with_run_at(run, to, arrow.id), self.board.elements())
    }

    /// Whether there are arrows tied to what is picked that do not move with it.
    fn has_followers(&self) -> bool {
        let picked = self.picked();
        let tied = |bind: Option<u64>| bind.is_some_and(|key| picked.contains(&key));
        self.board.elements().iter().any(|arrow| {
            !picked.contains(&arrow.key) && (tied(arrow.start_bind) || tied(arrow.end_bind))
        })
    }

    /// Forgets the picked elements that an undo or a redo took off the canvas.
    pub(super) fn keep_picked_that_remain(&mut self) {
        let board = &self.board;
        self.selected.retain(|key| board.element(*key).is_some());
    }

    pub(super) fn use_select(
        &mut self,
        _: &super::UseSelect,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.use_tool(Tool::Select, window, cx);
    }

    /// Lets go of what is picked, or of the gesture that is under way.
    pub(super) fn clear_selection(
        &mut self,
        _: &super::ClearSelection,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.editing.is_some() {
            self.commit_words(window, cx);
        }
        self.gesture = Gesture::Idle;
        self.selected.clear();
        self.entered = None;
        cx.notify();
    }

    /// Picks everything on the canvas.
    pub(super) fn select_all(
        &mut self,
        _: &SelectAll,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.use_tool(Tool::Select, window, cx);
        self.entered = None;
        self.selected = self
            .board
            .elements()
            .iter()
            .map(|element| element.key)
            .collect();
        cx.notify();
    }

    /// The keys of the elements inside the canvas box `a`–`b`.
    pub(super) fn keys_in(&self, a: Pt, b: Pt) -> Vec<u64> {
        in_box(self.board.elements(), a, b)
    }

    /// The box around what is picked.
    pub(super) fn picked_bounds(&self) -> Option<(Pt, Pt)> {
        bounds_of_keys(self.board.elements(), &self.picked())
    }
}

/// The map that dragging a handle makes: the box stretched, or turned.
pub(super) fn map_of(gesture: &Gesture) -> Option<Map> {
    match gesture {
        Gesture::Resizing {
            frame,
            handle,
            to,
            keep_ratio,
            forced,
            from_center,
        } => Some(Map::resizing(
            *frame,
            *handle,
            *to,
            (*keep_ratio || *forced, *from_center),
        )),
        Gesture::Turning {
            frame,
            from_angle,
            to,
            snap,
        } => {
            let by = pointer_angle(frame.center, *to) - from_angle;
            let by = if *snap {
                snapped_angle(frame.angle + by, TURN_STEP) - frame.angle
            } else {
                by
            };
            Some(Map::rotation(*frame, by))
        }
        _ => None,
    }
}

/// The angle of the line from `center` to `to`.
pub(super) fn pointer_angle(center: Pt, to: Pt) -> f32 {
    (to[1] - center[1]).atan2(to[0] - center[0])
}

/// The four corners of an element's box, moved by `shift`: as it is turned when it has a box of
/// its own, and as it is bounded otherwise.
fn corners_of(element: &Element, shift: Pt) -> [Pt; 4] {
    let corners = element.frame().map_or_else(
        || {
            let (min, max) = element.bounds();
            [min, [max[0], min[1]], max, [min[0], max[1]]]
        },
        |frame| frame.corners(),
    );
    corners.map(|p| [p[0] + shift[0], p[1] + shift[1]])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame() -> Oriented {
        Oriented::upright([0.0, 0.0], [100.0, 100.0])
    }

    #[test]
    fn the_handles_and_their_reach_grow_with_the_interface() {
        let zoom = vireo_ui::zoom::factor();
        assert!((handle() / zoom - 9.0).abs() < 1e-3, "{}", handle());
        assert!((handle_reach() - handle()).abs() < f32::EPSILON);
        // A short run keeps room for its handle, and the room grows with it.
        assert!((least_run() / zoom - 18.0).abs() < 1e-3);
        assert!((turn_gap() / zoom - 22.0).abs() < 1e-3);
    }

    #[test]
    fn dragging_a_handle_makes_the_map_that_stretches_the_box() {
        let gesture = Gesture::Resizing {
            frame: frame(),
            handle: Handle::SouthEast,
            to: [200.0, 100.0],
            keep_ratio: false,
            forced: false,
            from_center: false,
        };
        let map = map_of(&gesture).expect("a map");
        assert_eq!(map.point([100.0, 100.0]), [200.0, 100.0]);
        assert_eq!(map.point([0.0, 0.0]), [0.0, 0.0]);
    }

    #[test]
    fn text_keeps_its_proportions_whatever_is_held() {
        let gesture = Gesture::Resizing {
            frame: frame(),
            handle: Handle::SouthEast,
            to: [200.0, 100.0],
            keep_ratio: false,
            forced: true,
            from_center: false,
        };
        let map = map_of(&gesture).expect("a map");
        let [sx, sy] = map.stretch();
        assert!((sx - sy).abs() < 1e-4, "{sx} {sy}");
    }

    #[test]
    fn holding_alt_resizes_the_box_from_its_middle() {
        let gesture = Gesture::Resizing {
            frame: frame(),
            handle: Handle::SouthEast,
            to: [150.0, 120.0],
            keep_ratio: false,
            forced: false,
            from_center: true,
        };
        let map = map_of(&gesture).expect("a map");
        assert_eq!(map.to.center, frame().center);
        assert_eq!(map.point([100.0, 100.0]), [150.0, 120.0]);
        assert_eq!(map.point([0.0, 0.0]), [-50.0, -20.0]);
    }

    #[test]
    fn shift_still_keeps_the_proportions_with_alt_held() {
        let gesture = Gesture::Resizing {
            frame: frame(),
            handle: Handle::SouthEast,
            to: [200.0, 130.0],
            keep_ratio: true,
            forced: false,
            from_center: true,
        };
        let [sx, sy] = map_of(&gesture).expect("a map").stretch();
        assert!((sx - sy).abs() < 1e-4, "{sx} {sy}");
    }

    #[test]
    fn turning_follows_the_pointer_from_where_it_went_down() {
        let down = pointer_angle(frame().center, [50.0, -30.0]);
        let gesture = Gesture::Turning {
            frame: frame(),
            from_angle: down,
            to: [130.0, 50.0],
            snap: false,
        };
        let map = map_of(&gesture).expect("a map");
        assert!(
            (map.turn() - std::f32::consts::FRAC_PI_2).abs() < 1e-4,
            "{}",
            map.turn()
        );
    }

    #[test]
    fn turning_with_shift_goes_by_steps() {
        let down = pointer_angle(frame().center, [50.0, -30.0]);
        let gesture = Gesture::Turning {
            frame: frame(),
            from_angle: down,
            to: [130.0, 40.0],
            snap: true,
        };
        let turn = map_of(&gesture).expect("a map").turn();
        let steps = turn / TURN_STEP;
        assert!((steps - steps.round()).abs() < 1e-4, "{turn}");
    }

    #[test]
    fn nothing_is_dragged_by_a_handle_in_other_gestures() {
        assert!(map_of(&Gesture::Idle).is_none());
        assert!(map_of(&Gesture::Erasing).is_none());
    }
}
