//! What the pointer does on the canvas: drawing with each tool, picking, moving, resizing and
//! turning what is picked, panning and zooming.

use vireo_scratchpad::{
    Frame as Oriented, Pt, Shape, Tool, bind_target, finish_stroke, pick, snap_box, snapped_angle,
    to_grid,
};
use vireo_ui::gpui::{
    Context, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, ScrollEvent, Window, px,
};

use super::select::{Hit, map_of, pointer_angle};
use super::{BIND_REACH, DrawEvent, DrawView, ERASER_RADIUS, Gesture, LINE, Moving, SCROLL_ZOOM};
use crate::scratchpad::chip_menu::ChipAction;

/// How far from a line a click still picks it, in pixels.
const PICK_SLACK: f32 = 6.0;
/// How far a picked element has to be dragged to count as moved rather than clicked, in pixels.
const MOVE_THRESHOLD: f32 = 3.0;
/// How big a box has to be dragged to count as one rather than a click on empty canvas, in
/// pixels.
const BOX_THRESHOLD: f32 = 3.0;
/// How near an element's edge has to be for what is moved to line up with it, in pixels.
const SNAP_REACH: f32 = 6.0;
/// How many radians a line goes by when it is drawn with shift held: fifteen degrees.
const LINE_STEP: f32 = std::f32::consts::PI / 12.0;

impl DrawView {
    /// A canvas point moved to the grid when the grid is on.
    pub(super) fn placed(&self, at: Pt) -> Pt {
        if self.grid { to_grid(at) } else { at }
    }

    /// The key of the shape that an arrow end dropped at `at` is tied to, leaving out `skip`.
    pub(super) fn tie_at(&self, at: Pt, skip: Option<u64>) -> Option<u64> {
        bind_target(
            self.board.elements(),
            at,
            BIND_REACH / self.view().zoom,
            skip,
        )
    }

    pub(super) fn press(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        window.focus(&self.focus, cx);
        self.commit_words(window, cx);
        let local = self.local(event.position);
        let at = self.view().to_canvas(local);
        let tool = if event.button == MouseButton::Middle || self.space {
            Tool::Hand
        } else {
            self.tool
        };
        if !matches!(tool, Tool::Select | Tool::Hand) {
            self.selected.clear();
            self.entered = None;
        }
        let placed = self.placed(at);
        self.gesture = match tool {
            Tool::Select => self.press_select(at, event, window, cx),
            Tool::Pen => Gesture::Pen(vec![at]),
            Tool::Rectangle | Tool::Diamond | Tool::Ellipse | Tool::Line => Gesture::Shape {
                tool,
                from: placed,
                to: placed,
                ties: [None, None],
            },
            Tool::Arrow => Gesture::Shape {
                tool,
                from: placed,
                to: placed,
                ties: [self.tie_at(placed, None), None],
            },
            Tool::Text => {
                self.begin_text(placed, window, cx);
                Gesture::Idle
            }
            Tool::Eraser => {
                self.board.erase_at(at, ERASER_RADIUS / self.view().zoom);
                Gesture::Erasing
            }
            Tool::Hand | Tool::Image => Gesture::Panning(local),
        };
        cx.notify();
    }

    /// What pressing at the canvas point `at` with the select tool starts. With shift the
    /// element clicked joins the ones picked, or leaves them, and a box adds to them.
    fn press_select(
        &mut self,
        at: Pt,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Gesture {
        let shift = event.modifiers.shift;
        // A chip of a text opens its place, which a double click does not wait for.
        if event.click_count < 2
            && !shift
            && let Some(chip) = self.chip_under(self.local(event.position), window, cx)
        {
            cx.emit(DrawEvent::Chip {
                link: chip.reference,
                action: ChipAction::opening(vireo_ui::primary_held(&event.modifiers)),
            });
            return Gesture::Idle;
        }
        if event.click_count >= 2 && !shift {
            return self.double_click(at, window, cx);
        }
        if let Some(hit) = self.hit_at(at) {
            if event.modifiers.alt && matches!(hit, Hit::Resize(_)) {
                cx.emit(DrawEvent::AltUsed);
            }
            return self.hold(hit, at, (shift, event.modifiers.alt));
        }
        let zoom = self.view().zoom;
        if let Some(key) = pick(self.board.elements(), at, PICK_SLACK / zoom) {
            let groups = self.board.groups();
            // A click outside the group that was entered leaves it.
            if self
                .entered
                .is_some_and(|inside| !groups.members(inside).contains(&key))
            {
                self.entered = None;
            }
            // What is clicked is picked with the rest of its group.
            let members = groups.click(key, self.entered);
            let mut clicked = None;
            if shift && members.iter().all(|member| self.selected.contains(member)) {
                self.selected.retain(|picked| !members.contains(picked));
                return Gesture::Idle;
            } else if shift {
                let missing: Vec<u64> = members
                    .into_iter()
                    .filter(|member| !self.selected.contains(member))
                    .collect();
                self.selected.extend(missing);
            } else if !self.selected.contains(&key) {
                self.selected = members;
            } else if self.selected.len() > 1 {
                clicked = Some(members);
            }
            if event.modifiers.alt {
                cx.emit(DrawEvent::AltUsed);
            }
            return Gesture::Moving(self.start_move(at, event.modifiers.alt, clicked));
        }
        if self.selected.len() > 1
            && let Some((min, max)) = self.picked_bounds()
            && at[0] >= min[0]
            && at[0] <= max[0]
            && at[1] >= min[1]
            && at[1] <= max[1]
        {
            if event.modifiers.alt {
                cx.emit(DrawEvent::AltUsed);
            }
            return Gesture::Moving(self.start_move(at, event.modifiers.alt, None));
        }
        let base = if shift {
            self.selected.clone()
        } else {
            Vec::new()
        };
        self.selected.clone_from(&base);
        self.entered = None;
        Gesture::Marquee {
            from: at,
            to: at,
            base,
        }
    }

    /// What holding a handle of what is picked starts.
    fn hold(&self, hit: Hit, at: Pt, (shift, alt): (bool, bool)) -> Gesture {
        let frame = self.picked_frame();
        match (hit, frame) {
            (Hit::Resize(handle), Some(frame)) => Gesture::Resizing {
                frame,
                handle,
                to: at,
                keep_ratio: shift,
                forced: self
                    .picked_elements()
                    .any(|e| matches!(e.shape, Shape::Text { .. })),
                from_center: alt,
            },
            (Hit::Bend(run), _) => {
                self.lone_arrow()
                    .map_or(Gesture::Idle, |arrow| Gesture::Bending {
                        key: arrow.key,
                        run,
                        to: at,
                    })
            }
            (Hit::Turn, Some(frame)) => Gesture::Turning {
                frame,
                from_angle: pointer_angle(frame.center, at),
                to: at,
                snap: shift,
            },
            (Hit::End(start), _) => {
                let Some(arrow) = self.lone_arrow() else {
                    return Gesture::Idle;
                };
                Gesture::Dragging {
                    key: arrow.key,
                    start,
                    to: at,
                    tie: if start {
                        arrow.start_bind
                    } else {
                        arrow.end_bind
                    },
                }
            }
            _ => Gesture::Idle,
        }
    }

    /// The box that is held to resize what is picked, as it is on the canvas.
    fn picked_frame(&self) -> Option<Oriented> {
        vireo_scratchpad::selection_frame(self.board.elements(), &self.picked())
    }

    /// What dragging what is picked starts: the box it is in, and the boxes of the rest, which
    /// it lines up with.
    fn start_move(&self, from: Pt, copy: bool, clicked: Option<Vec<u64>>) -> Moving {
        let picked = self.picked();
        let bounds = self.picked_bounds().unwrap_or(([0.0; 2], [0.0; 2]));
        let others = self
            .board
            .elements()
            .iter()
            .filter(|element| !picked.contains(&element.key))
            .map(|element| element.bounds())
            .collect();
        Moving {
            from,
            delta: [0.0, 0.0],
            copy,
            clicked,
            bounds,
            others,
            guides: Vec::new(),
        }
    }

    /// What double clicking at `at` with the select tool does: enters the group of what is
    /// clicked, when it is in one, so that what is in it is picked alone; types the text of what
    /// has some, types a label in a shape, and puts new text on empty canvas.
    fn double_click(&mut self, at: Pt, window: &mut Window, cx: &mut Context<Self>) -> Gesture {
        let key = pick(self.board.elements(), at, PICK_SLACK / self.view().zoom);
        let groups = self.board.groups();
        if let Some(key) = key
            && let Some(group) = groups.picked(key, self.entered)
        {
            self.entered = Some(group);
            self.selected = groups.click(key, self.entered);
            return Gesture::Idle;
        }
        match key.and_then(|key| self.board.element(key)).map(|e| {
            (
                e.key,
                e.shape.is_box(),
                matches!(e.shape, Shape::Text { .. }),
            )
        }) {
            Some((key, _, true)) => {
                self.selected = vec![key];
                self.edit_text(key, window, cx);
            }
            Some((key, true, false)) => {
                self.selected = vec![key];
                self.edit_label(key, window, cx);
            }
            Some(_) => {}
            None => {
                self.selected.clear();
                let placed = self.placed(at);
                self.begin_text(placed, window, cx);
            }
        }
        Gesture::Idle
    }

    pub(super) fn drag(&mut self, event: &MouseMoveEvent, _: &mut Window, cx: &mut Context<Self>) {
        let local = self.local(event.position);
        self.pointer = Some(local);
        let view = self.view();
        let at = view.to_canvas(local);
        let shift = event.modifiers.shift;
        let gesture = std::mem::take(&mut self.gesture);
        let idle = matches!(gesture, Gesture::Idle);
        self.gesture = match gesture {
            Gesture::Idle => Gesture::Idle,
            Gesture::Pen(mut points) => {
                points.push(at);
                Gesture::Pen(points)
            }
            Gesture::Shape {
                tool, from, ties, ..
            } => {
                let to = shape_end(tool, from, self.placed(at), shift);
                let tie = (tool == Tool::Arrow)
                    .then(|| self.tie_at(to, ties[0]))
                    .flatten();
                Gesture::Shape {
                    tool,
                    from,
                    to,
                    ties: [ties[0], tie],
                }
            }
            Gesture::Erasing => {
                self.board.erase_at(at, ERASER_RADIUS / view.zoom);
                Gesture::Erasing
            }
            Gesture::Panning(last) => {
                let mut view = view;
                view.pan([local[0] - last[0], local[1] - last[1]]);
                self.board.set_view(view);
                Gesture::Panning(local)
            }
            Gesture::Marquee { from, base, .. } => Gesture::Marquee { from, to: at, base },
            Gesture::Moving(mut moving) => {
                self.drag_move(&mut moving, at, shift);
                Gesture::Moving(moving)
            }
            Gesture::Resizing {
                frame,
                handle,
                forced,
                from_center,
                ..
            } => {
                // Alt taken for the first time in the drag is one that is not a tap of the menu.
                if event.modifiers.alt && !from_center {
                    cx.emit(DrawEvent::AltUsed);
                }
                Gesture::Resizing {
                    frame,
                    handle,
                    to: self.placed(at),
                    keep_ratio: shift,
                    forced,
                    from_center: event.modifiers.alt,
                }
            }
            Gesture::Bending { key, run, .. } => Gesture::Bending { key, run, to: at },
            Gesture::Turning {
                frame, from_angle, ..
            } => Gesture::Turning {
                frame,
                from_angle,
                to: at,
                snap: shift,
            },
            Gesture::Dragging { key, start, .. } => {
                let to = self.placed(at);
                let tie = self.tie_at(to, Some(key));
                Gesture::Dragging {
                    key,
                    start,
                    to,
                    tie,
                }
            }
        };
        if idle && self.tool == Tool::Select {
            let hover = self.hit_at(at).map(|hit| self.hit_cursor(hit));
            if hover != self.hover {
                self.hover = hover;
                cx.notify();
            }
        }
        if !matches!(self.gesture, Gesture::Idle) || self.tool == Tool::Eraser {
            cx.notify();
        }
    }

    /// Follows the pointer to the canvas point `at` while what is picked is dragged: lined up
    /// with the grid or with the elements around.
    fn drag_move(&self, moving: &mut Moving, at: Pt, shift: bool) {
        let mut delta = [at[0] - moving.from[0], at[1] - moving.from[1]];
        if shift {
            // One way only: the one the pointer went further.
            if delta[0].abs() >= delta[1].abs() {
                delta[1] = 0.0;
            } else {
                delta[0] = 0.0;
            }
        }
        let (min, max) = moving.bounds;
        moving.guides.clear();
        if self.grid {
            let snapped = to_grid([min[0] + delta[0], min[1] + delta[1]]);
            delta = [snapped[0] - min[0], snapped[1] - min[1]];
        } else {
            let box_ = (
                [min[0] + delta[0], min[1] + delta[1]],
                [max[0] + delta[0], max[1] + delta[1]],
            );
            let snapped = snap_box(box_, &moving.others, SNAP_REACH / self.view().zoom);
            let keep_axis =
                |value: f32, nudge: f32, free: bool| if free { value + nudge } else { value };
            delta = [
                keep_axis(delta[0], snapped.delta[0], !(shift && delta[0] == 0.0)),
                keep_axis(delta[1], snapped.delta[1], !(shift && delta[1] == 0.0)),
            ];
            moving.guides = snapped.guides;
        }
        moving.delta = delta;
    }

    pub(super) fn release(
        &mut self,
        _: &MouseUpEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let gesture = std::mem::take(&mut self.gesture);
        let zoom = self.view().zoom;
        match gesture {
            Gesture::Idle => {}
            Gesture::Pen(raw) => {
                let points = finish_stroke(&raw, zoom);
                self.board.add(Shape::Stroke { points }, &self.style);
                self.changed(cx);
            }
            Gesture::Shape {
                tool,
                from,
                to,
                ties,
            } => self.finish_shape(tool, from, to, ties, cx),
            Gesture::Erasing => {
                self.board.finish_erase();
                self.keep_picked_that_remain();
                self.changed(cx);
            }
            Gesture::Panning(_) => self.changed(cx),
            Gesture::Marquee { from, to, base } => {
                let far = (to[0] - from[0]).abs().max((to[1] - from[1]).abs()) * zoom;
                let mut picked = base;
                if far >= BOX_THRESHOLD {
                    for key in self.keys_in(from, to) {
                        if !picked.contains(&key) {
                            picked.push(key);
                        }
                    }
                }
                // What is boxed is picked with the rest of its group.
                self.selected = self.board.groups().expand(&picked, None);
            }
            Gesture::Moving(moving) => self.finish_move(&moving, cx),
            Gesture::Resizing { .. } | Gesture::Turning { .. } => {
                if let Some(map) = map_of(&gesture).filter(|map| !map.is_identity()) {
                    self.board.transform(&self.selected, &map);
                    self.changed(cx);
                }
            }
            Gesture::Dragging {
                key,
                start,
                to,
                tie,
            } => {
                if self.board.move_end(key, start, to, tie) {
                    self.changed(cx);
                }
            }
            Gesture::Bending { key, run, to } => {
                if self.board.bend(key, run, to) {
                    self.changed(cx);
                }
            }
        }
        // Typing has the focus once the click that started it is over.
        if self.editing.is_none() {
            window.focus(&self.focus, cx);
        }
        cx.notify();
    }

    /// Ends the drag of what is picked: it is moved, or copied and the copies are picked, or
    /// it was only clicked.
    fn finish_move(&mut self, moving: &Moving, cx: &mut Context<Self>) {
        let far = moving.delta[0].hypot(moving.delta[1]) * self.view().zoom;
        if far < MOVE_THRESHOLD {
            if let Some(keys) = &moving.clicked {
                self.selected.clone_from(keys);
            }
            return;
        }
        if moving.copy {
            self.selected = self.board.duplicate(&self.selected, moving.delta);
        } else {
            self.board.translate(&self.selected, moving.delta);
        }
        self.changed(cx);
    }

    /// Adds what the drag of a shape made, when it made one.
    fn finish_shape(
        &mut self,
        tool: Tool,
        from: Pt,
        to: Pt,
        ties: [Option<u64>; 2],
        cx: &mut Context<Self>,
    ) {
        let Some(shape) = shape_of(tool, from, to) else {
            return;
        };
        let element = if matches!(tool, Tool::Arrow | Tool::Line) {
            let mut style = self.style;
            if tool == Tool::Line {
                style.start_head = vireo_scratchpad::Head::None;
                style.end_head = vireo_scratchpad::Head::None;
                style.route = vireo_scratchpad::Route::Straight;
            }
            self.board.add_tied(
                shape,
                &style,
                if tool == Tool::Arrow {
                    ties
                } else {
                    [None, None]
                },
            )
        } else {
            self.board.add(shape, &self.style)
        };
        if !self.sticky {
            self.tool = Tool::Select;
            self.selected = vec![element.key];
        }
        self.changed(cx);
    }

    pub(super) fn scroll(&mut self, event: &ScrollEvent, _: &mut Window, cx: &mut Context<Self>) {
        let delta = event.delta.pixel_delta(px(LINE));
        let (dx, dy) = (delta.x.as_f32(), delta.y.as_f32());
        let mut view = self.view();
        if event.modifiers.control || event.modifiers.platform {
            let local = self.local(event.position);
            view.zoom_at(local, (dy / SCROLL_ZOOM).exp());
        } else if event.modifiers.shift {
            view.pan([dy, dx]);
        } else {
            view.pan([dx, dy]);
        }
        self.set_view(view, cx);
    }
}

/// The shape a drag from `from` to `to` makes with `tool`, when it makes one.
pub(super) fn shape_of(tool: Tool, from: Pt, to: Pt) -> Option<Shape> {
    match tool {
        Tool::Rectangle => Shape::rect(from, to),
        Tool::Diamond => Shape::diamond(from, to),
        Tool::Ellipse => Shape::ellipse(from, to),
        Tool::Arrow | Tool::Line => Shape::arrow(from, to),
        _ => None,
    }
}

/// Where the drag of a shape from `from` ends when the pointer is at `to`: with shift held a
/// box is square and a line goes by steps of a turn.
fn shape_end(tool: Tool, from: Pt, to: Pt, shift: bool) -> Pt {
    if !shift {
        return to;
    }
    let (dx, dy) = (to[0] - from[0], to[1] - from[1]);
    match tool {
        Tool::Rectangle | Tool::Diamond | Tool::Ellipse => {
            let side = dx.abs().max(dy.abs());
            [from[0] + side * dx.signum(), from[1] + side * dy.signum()]
        }
        Tool::Arrow | Tool::Line => {
            let length = dx.hypot(dy);
            let angle = snapped_angle(dy.atan2(dx), LINE_STEP);
            [
                from[0] + length * angle.cos(),
                from[1] + length * angle.sin(),
            ]
        }
        _ => to,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shift_makes_a_box_square_whichever_way_it_is_dragged() {
        assert_eq!(
            shape_end(Tool::Rectangle, [0.0, 0.0], [30.0, 10.0], true),
            [30.0, 30.0]
        );
        assert_eq!(
            shape_end(Tool::Ellipse, [0.0, 0.0], [-10.0, 40.0], true),
            [-40.0, 40.0]
        );
        assert_eq!(
            shape_end(Tool::Rectangle, [0.0, 0.0], [30.0, 10.0], false),
            [30.0, 10.0]
        );
    }

    #[test]
    fn shift_makes_a_line_go_by_steps_of_a_turn_and_keeps_its_length() {
        let end = shape_end(Tool::Arrow, [0.0, 0.0], [100.0, 8.0], true);
        assert!(end[1].abs() < 1e-3, "{end:?}");
        assert!((end[0] - (100.0_f32.hypot(8.0))).abs() < 0.01);
    }

    #[test]
    fn a_drag_makes_the_shape_of_its_tool() {
        assert!(matches!(
            shape_of(Tool::Diamond, [0.0, 0.0], [20.0, 20.0]),
            Some(Shape::Diamond { .. })
        ));
        assert!(matches!(
            shape_of(Tool::Line, [0.0, 0.0], [20.0, 0.0]),
            Some(Shape::Arrow { .. })
        ));
        assert!(shape_of(Tool::Pen, [0.0, 0.0], [20.0, 20.0]).is_none());
        assert!(shape_of(Tool::Rectangle, [0.0, 0.0], [1.0, 1.0]).is_none());
    }
}
