//! The terminal as a transcript: each command and its output is a block, with the folder, the
//! branch and the time it took above it, and the prompt of the shell at the bottom.
//!
//! The shell is the one that is typed into and the one that draws the lines of text; what is
//! done here is to put the lines the terminal holds in blocks, one below the other, from where
//! the marks of the shell's integration say each command starts and ends. A terminal with no
//! marks, or one where a program has the whole screen, is the grid as it always was.

mod actions;
mod branch;
mod layout;
mod render;
mod text;

use std::collections::HashSet;
use std::time::Duration;

use vireo_terminal::{Block, BlockState, PromptStyle, RowPoint, SelectionKind};
use vireo_ui::gpui::{
    Bounds, Context, KeyDownEvent, MouseDownEvent, MouseMoveEvent, Pixels, Point, ScrollDelta,
    ScrollEvent, bounds, point, size,
};
use vireo_ui::zoom::{crisp, hairline};

pub(super) use self::actions::Facts;
use self::branch::Branches;
use self::layout::{Layout, Region, Sizes, Spec};
use super::{INSET, PADDING, TerminalPanel};

/// How often the time of a running command is drawn again.
const TICK: Duration = Duration::from_secs(1);

/// What one shell keeps of how its blocks are shown.
#[derive(Default)]
pub(super) struct State {
    /// The block that was clicked or stepped to.
    selected: Option<u64>,
    /// The block under the pointer.
    hovered: Option<u64>,
    /// The blocks whose output is hidden.
    collapsed: HashSet<u64>,
    /// How far above the bottom the view is, in pixels.
    scroll: f32,
    /// The height of the blocks when they were last laid out.
    total: f32,
    /// A line of the terminal to bring into view when the blocks are next laid out.
    reveal: Option<usize>,
    /// How the prompt was asked to be drawn when the shell started.
    style: Option<PromptStyle>,
    /// Whether the time of a running command is to be drawn again.
    ticking: bool,
    branches: Branches,
    /// What was drawn last, which the pointer and the keys are read against. `None` while the
    /// shell has nothing to show in blocks.
    frame: Option<Frame>,
}

/// The blocks as they were laid out in the last frame.
struct Frame {
    layout: Layout,
    /// The blocks the layout has, in the same order.
    blocks: Vec<Block>,
    /// The height of the view.
    viewport: f32,
    /// The pixels, from the top of the first block, the view starts at.
    view_top: f32,
    /// Whether the shell is at its prompt with nothing typed, where a command can be sent.
    can_run: bool,
}

impl Frame {
    fn index_of(&self, id: u64) -> Option<usize> {
        self.blocks.iter().position(|block| block.id == id)
    }

    /// The blocks that are done or running, not the prompt.
    fn steps(&self) -> impl Iterator<Item = usize> + '_ {
        (0..self.blocks.len()).filter(|index| !self.layout.specs()[*index].live)
    }
}

impl TerminalPanel {
    /// Whether the shown shell is drawn as blocks. The frame is from before a program that
    /// takes the whole screen may have started, which the terminal says at once.
    pub(super) fn blocks_shown(&self) -> bool {
        self.session().is_some_and(|session| {
            session.blocks.frame.is_some()
                && session
                    .terminal
                    .as_ref()
                    .is_some_and(|terminal| !terminal.alternate_screen())
        })
    }

    /// What a block shows of the shown shell: its sizes at the zoom now.
    fn block_sizes(&self) -> Sizes {
        Sizes {
            line: self.metrics.line_height,
            meta: crisp(20.0).as_f32(),
            top: crisp(10.0).as_f32(),
            bottom: crisp(12.0).as_f32(),
            divider: hairline().as_f32(),
            hidden: crisp(22.0).as_f32(),
        }
    }

    /// The space the blocks are drawn in, which is the body of the panel: the grid is inset in it
    /// as in the grid of a terminal without blocks.
    fn block_viewport(&self) -> Option<Bounds<Pixels>> {
        let grid = self.grid_bounds.get()?;
        let (across, down) = (crisp(INSET), crisp(PADDING));
        Some(bounds(
            point(grid.left() - across, grid.top() - down),
            size(
                grid.size.width + across + across,
                grid.size.height + down + down,
            ),
        ))
    }

    /// Lays the blocks of the shown shell out for a frame and keeps the layout, or forgets it
    /// when the shell has no blocks to show. Whether there are blocks.
    pub(super) fn lay_out_blocks(&mut self, cx: &mut Context<Self>) -> bool {
        let sizes = self.block_sizes();
        let columns = usize::from(self.size.0).max(1);
        let viewport = self.block_viewport().map(|area| area.size.height.as_f32());
        let prompt = self.settings.prompt.style();
        let exited = self.exited();
        let active = self.active;
        let Some(session) = self.sessions.get_mut(active) else {
            return false;
        };
        let session_id = session.id;
        let found = match (&session.terminal, viewport) {
            (Some(terminal), Some(_)) => terminal.blocks(),
            _ => None,
        };
        let (Some(found), Some(viewport)) = (found, viewport) else {
            session.blocks.frame = None;
            return false;
        };
        let state = &mut session.blocks;
        let style = *state.style.get_or_insert(prompt);

        let shown: Vec<Block> = found
            .items
            .into_iter()
            .filter(|block| block.state != BlockState::Empty)
            .collect();
        let oldest = shown.first().map_or(0, |block| block.id);
        state.collapsed.retain(|id| *id >= oldest);
        state.branches.forget_before(oldest);
        let exists = |id: &u64| shown.iter().any(|block| block.id == *id);
        state.selected = state.selected.filter(exists);
        state.hovered = state.hovered.filter(exists);

        let specs = shown
            .iter()
            .map(|block| spec_of(block, style, state.collapsed.contains(&block.id), columns))
            .collect();
        let layout = Layout::new(specs, sizes);
        let total = layout.total();
        if state.scroll > 0.0 && total > state.total {
            state.scroll += total - state.total;
        }
        state.total = total;
        if let Some(row) = state.reveal.take()
            && let Some(top) = layout.row_top(row)
        {
            state.scroll = layout::reveal(top, top + sizes.line, total, viewport, state.scroll);
        }
        state.scroll = layout::clamp_scroll(state.scroll, total, viewport);
        let view_top = layout::view_top(total, viewport, state.scroll);

        let requests = state.branches.requests(&shown);
        let running = shown
            .iter()
            .any(|block| matches!(block.state, BlockState::Running { .. }));
        let tick = running && !std::mem::replace(&mut state.ticking, running);
        let can_run = !exited
            && found.input_empty
            && shown
                .last()
                .is_some_and(|block| block.state == BlockState::Prompt);
        state.frame = Some(Frame {
            layout,
            blocks: shown,
            viewport,
            view_top,
            can_run,
        });

        for request in requests {
            cx.spawn(async move |this, cx| {
                let task_request = request.clone();
                let found = cx
                    .background_executor()
                    .spawn(async move { branch::read(&task_request) })
                    .await;
                let _ = this.update(cx, |this, cx| {
                    if let Some(session) = this.sessions.iter_mut().find(|s| s.id == session_id) {
                        session.blocks.branches.store(&request, found);
                        cx.notify();
                    }
                });
            })
            .detach();
        }
        if tick {
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(TICK).await;
                let _ = this.update(cx, |this, cx| {
                    if let Some(session) = this.sessions.iter_mut().find(|s| s.id == session_id) {
                        session.blocks.ticking = false;
                    }
                    cx.notify();
                });
            })
            .detach();
        }
        true
    }

    fn frame(&self) -> Option<&Frame> {
        self.session()?.blocks.frame.as_ref()
    }

    fn block_state_mut(&mut self) -> Option<&mut State> {
        self.sessions
            .get_mut(self.active)
            .map(|session| &mut session.blocks)
    }

    /// Where `position` is in the blocks, in pixels from the top of the first.
    fn block_y(&self, position: Point<Pixels>) -> Option<f32> {
        let frame = self.frame()?;
        let area = self.block_viewport()?;
        Some(frame.view_top + (position.y - area.top()).as_f32())
    }

    /// The column of the cell `position` is over, which is at most the last, and the first for
    /// a pointer left of the text.
    fn block_column(&self, position: Point<Pixels>) -> usize {
        let Some(grid) = self.grid_bounds.get() else {
            return 0;
        };
        let columns = usize::from(self.size.0).max(1);
        let across = ((position.x - grid.left()).as_f32() / self.metrics.cell_width).floor();
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "not negative, and a screen's worth of cells"
        )]
        let column = across.max(0.0) as usize;
        column.min(columns - 1)
    }

    /// The block `position` is over, and the part of it.
    fn block_at(&self, position: Point<Pixels>) -> Option<(usize, Region)> {
        self.frame()?.layout.locate(self.block_y(position)?)
    }

    /// The line of the terminal and the column `position` is over, when that is a line the
    /// terminal draws.
    pub(super) fn block_cell(&self, position: Point<Pixels>) -> Option<(usize, u16)> {
        let grid = self.grid_bounds.get()?;
        if position.x < grid.left() || position.x >= grid.right() {
            return None;
        }
        let (index, region) = self.block_at(position)?;
        let spec = &self.frame()?.layout.specs()[index];
        let row = match region {
            Region::Command(row) if spec.grid_command => spec.start + row,
            Region::Output(row) => spec.output_start + row,
            _ => return None,
        };
        let column = u16::try_from(self.block_column(position)).ok()?;
        Some((row, column))
    }

    /// The line and column the pointer stands for while text is selected with it: the nearest
    /// line the terminal draws, whatever is under the pointer.
    fn block_drag_point(&self, position: Point<Pixels>) -> Option<RowPoint> {
        let frame = self.frame()?;
        let area = self.block_viewport()?;
        let top = frame.layout.total();
        // A pointer beyond the blocks stands for their first or last line, whatever the distance.
        let inside = position
            .y
            .as_f32()
            .clamp(area.top().as_f32(), area.bottom().as_f32());
        let y = (frame.view_top + inside - area.top().as_f32()).clamp(0.0, (top - 0.01).max(0.0));
        let (index, region) = frame.layout.locate(y)?;
        let spec = &frame.layout.specs()[index];
        let last = spec.end.saturating_sub(1).max(spec.start);
        let (row, column) = match region {
            Region::Command(row) if spec.grid_command => (spec.start + row, None),
            Region::Output(row) => (spec.output_start + row, None),
            Region::Meta | Region::Command(_) => (spec.start, Some(0)),
            Region::Hidden | Region::End => (last, Some(usize::MAX)),
        };
        Some(RowPoint {
            row,
            column: column.unwrap_or_else(|| self.block_column(position)),
        })
    }

    /// Handles a press of the left button over the blocks: selects the block, folds a
    /// collapsed one open, and starts a selection of text. Whether the press was for the
    /// blocks.
    pub(super) fn blocks_mouse_down(
        &mut self,
        event: &MouseDownEvent,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.blocks_shown() {
            return false;
        }
        let hit = self.block_at(event.position);
        let point = self.block_drag_point(event.position);
        let target = hit.and_then(|(index, region)| {
            let frame = self.frame()?;
            let spec = &frame.layout.specs()[index];
            Some((spec.id, spec.live, region))
        });
        if let Some(terminal) = self.active_terminal()
            && event.click_count == 1
        {
            terminal.clear_selection();
        }
        if let Some(state) = self.block_state_mut() {
            state.selected = target.and_then(|(id, live, _)| (!live).then_some(id));
        }
        match target {
            Some((id, _, Region::Hidden)) => self.toggle_collapsed(id, cx),
            Some((_, _, Region::Output(_) | Region::Command(_))) => {
                if let (Some(terminal), Some(point), Some((index, region))) =
                    (self.active_terminal(), point, hit)
                    && selectable(self.frame(), index, region)
                {
                    let kind = match event.click_count {
                        2 => SelectionKind::Word,
                        3.. => SelectionKind::Line,
                        _ => SelectionKind::Simple,
                    };
                    terminal.start_selection_at(point, kind);
                    self.selecting = true;
                    self.begin_drag(event.position, cx);
                }
            }
            _ => {}
        }
        cx.notify();
        true
    }

    /// Follows the pointer over the blocks: the one under it shows its buttons.
    pub(super) fn blocks_mouse_move(&mut self, event: &MouseMoveEvent, cx: &mut Context<Self>) {
        if !self.blocks_shown() {
            return;
        }
        let hovered = self.block_at(event.position).and_then(|(index, _)| {
            let spec = &self.frame()?.layout.specs()[index];
            (!spec.live).then_some(spec.id)
        });
        if let Some(state) = self.block_state_mut()
            && state.hovered != hovered
        {
            state.hovered = hovered;
            cx.notify();
        }
    }

    /// Takes the selection to the line and column of the blocks `position` stands for.
    pub(super) fn blocks_extend_selection(
        &mut self,
        position: Point<Pixels>,
        cx: &mut Context<Self>,
    ) {
        if let (Some(terminal), Some(point)) =
            (self.active_terminal(), self.block_drag_point(position))
        {
            terminal.update_selection_at(point);
            cx.notify();
        }
    }

    /// Scrolls the blocks by what a drag with the pointer at `position` asks, which is something
    /// when it is above or below them. The layout of the frame follows at once, so that the
    /// selection is taken to the line now under the pointer. Whether they scrolled.
    pub(super) fn blocks_drag_scroll(
        &mut self,
        position: Point<Pixels>,
        cx: &mut Context<Self>,
    ) -> bool {
        let (Some(area), Some(frame)) = (self.block_viewport(), self.frame()) else {
            return false;
        };
        let (total, viewport) = (frame.layout.total(), frame.viewport);
        let step = vireo_ui::drag::step(
            position.y.as_f32(),
            area.top().as_f32(),
            area.bottom().as_f32(),
            self.metrics.line_height,
        );
        let Some(state) = self.block_state_mut() else {
            return false;
        };
        let scroll = layout::clamp_scroll(state.scroll - step, total, viewport).round();
        if (scroll - state.scroll).abs() < f32::EPSILON {
            return false;
        }
        state.scroll = scroll;
        if let Some(frame) = state.frame.as_mut() {
            frame.view_top = layout::view_top(total, viewport, scroll);
        }
        cx.notify();
        true
    }

    /// The pointer left the panel: no block shows its buttons.
    pub(super) fn blocks_pointer_left(&mut self, cx: &mut Context<Self>) {
        if let Some(state) = self.block_state_mut()
            && state.hovered.take().is_some()
        {
            cx.notify();
        }
    }

    /// Scrolls the blocks by the wheel. Whether they were.
    pub(super) fn blocks_scroll(&mut self, event: &ScrollEvent, cx: &mut Context<Self>) -> bool {
        let line = self.metrics.line_height;
        let Some(frame) = self.frame() else {
            return false;
        };
        let (total, viewport) = (frame.layout.total(), frame.viewport);
        let pixels = match event.delta {
            ScrollDelta::Lines(delta) => delta.y * 3.0 * line,
            ScrollDelta::Pixels(delta) => delta.y.as_f32(),
        };
        if let Some(state) = self.block_state_mut() {
            let scroll = layout::clamp_scroll(state.scroll + pixels, total, viewport);
            if (scroll - state.scroll).abs() > f32::EPSILON {
                state.scroll = scroll.round();
                cx.notify();
            }
        }
        true
    }

    /// Brings line `row` of the terminal into view, opening the block that holds it when its
    /// output is hidden. Whether the blocks showed it.
    pub(super) fn reveal_in_blocks(&mut self, row: usize) -> bool {
        let Some(frame) = self.frame() else {
            return false;
        };
        let specs = frame.layout.specs();
        let hidden = specs
            .partition_point(|spec| spec.start <= row)
            .checked_sub(1)
            .map(|index| &specs[index])
            .filter(|spec| spec.collapsed && row >= spec.output_start && row < spec.end)
            .map(|spec| spec.id);
        if let Some(state) = self.block_state_mut() {
            if let Some(id) = hidden {
                state.collapsed.remove(&id);
            }
            state.reveal = Some(row);
        }
        true
    }

    /// The keys of the blocks: Ctrl+Up and Ctrl+Down step from block to block, and Escape lets
    /// go of the one that is selected. Whether `event` was one.
    pub(super) fn blocks_key(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) -> bool {
        if !self.blocks_shown() {
            return false;
        }
        let keystroke = &event.keystroke;
        let mods = &keystroke.modifiers;
        let plain = !mods.alt && !mods.shift && !mods.platform;
        match keystroke.key.as_str() {
            "up" if mods.control && plain => self.step_block(false, cx),
            "down" if mods.control && plain => self.step_block(true, cx),
            "escape" if !mods.control && plain => {
                let Some(state) = self.block_state_mut() else {
                    return false;
                };
                if state.selected.take().is_none() {
                    return false;
                }
                cx.notify();
            }
            _ => return false,
        }
        true
    }

    /// Selects the block after the selected one, or before it, and shows it. Past the last
    /// block the selection ends, and the view goes to the prompt.
    fn step_block(&mut self, forward: bool, cx: &mut Context<Self>) {
        let Some(frame) = self.frame() else {
            return;
        };
        let steps: Vec<usize> = frame.steps().collect();
        let current = self
            .session()
            .and_then(|session| session.blocks.selected)
            .and_then(|id| frame.index_of(id))
            .and_then(|index| steps.iter().position(|step| *step == index));
        let next = match (current, forward) {
            (None, false) => steps.len().checked_sub(1),
            (None, true) => None,
            (Some(at), false) => Some(at.saturating_sub(1)),
            (Some(at), true) => (at + 1 < steps.len()).then_some(at + 1),
        };
        let target = next.map(|at| steps[at]);
        let shown = target.and_then(|index| {
            let (top, height) = frame.layout.span(index)?;
            Some((frame.blocks[index].id, top, height))
        });
        let (total, viewport) = (frame.layout.total(), frame.viewport);
        let Some(state) = self.block_state_mut() else {
            return;
        };
        if let Some((id, top, height)) = shown {
            state.selected = Some(id);
            state.scroll = layout::reveal(top, top + height, total, viewport, state.scroll);
        } else {
            state.selected = None;
            state.scroll = 0.0;
        }
        cx.notify();
    }

    /// What is typed goes to the shell, at the prompt: the selection of a block is over.
    pub(super) fn blocks_typed(&mut self) {
        if let Some(state) = self.block_state_mut() {
            state.selected = None;
            state.scroll = 0.0;
        }
    }

    /// The block under the pointer, for the menu of the right button.
    pub(super) fn hovered_block(&self) -> Option<Facts> {
        let id = self.session()?.blocks.hovered?;
        self.facts_of(id)
    }
}

/// Whether the line under the pointer is one that text can be selected in.
fn selectable(frame: Option<&Frame>, index: usize, region: Region) -> bool {
    frame.is_some_and(|frame| {
        let spec = &frame.layout.specs()[index];
        match region {
            Region::Command(_) => spec.grid_command,
            Region::Output(_) => true,
            _ => false,
        }
    })
}

/// What the layout needs to know of `block`.
fn spec_of(block: &Block, style: PromptStyle, collapsed: bool, columns: usize) -> Spec {
    let live = block.state == BlockState::Prompt;
    let minimal = style == PromptStyle::Minimal;
    let typed = block
        .command
        .as_deref()
        .filter(|command| !command.trim().is_empty());
    let (command_rows, grid_command) = match typed {
        _ if live => (block.end.saturating_sub(block.start).max(1), true),
        Some(command) if minimal => (text::command_rows(command, columns), false),
        _ => (block.output_start.saturating_sub(block.start), true),
    };
    Spec {
        id: block.id,
        live,
        meta: minimal || !live,
        start: block.start,
        output_start: block.output_start,
        end: block.end,
        command_rows,
        grid_command,
        collapsed: collapsed && !live,
    }
}

#[cfg(test)]
mod tests {
    use vireo_terminal::BlockState;

    use super::*;

    fn block(state: BlockState, command: Option<&str>) -> Block {
        Block {
            id: 7,
            state,
            cwd: None,
            command: command.map(str::to_owned),
            start: 10,
            output_start: 12,
            end: 20,
            input: None,
        }
    }

    fn finished() -> BlockState {
        BlockState::Finished {
            code: Some(0),
            took: Duration::from_millis(5),
        }
    }

    #[test]
    fn in_the_minimal_style_the_command_is_drawn_by_itself() {
        let spec = spec_of(
            &block(finished(), Some("cargo test")),
            PromptStyle::Minimal,
            false,
            80,
        );
        assert!(!spec.grid_command && spec.meta && !spec.live);
        assert_eq!(spec.command_rows, 1);
        assert_eq!(spec.output_rows(), 8);
    }

    #[test]
    fn a_long_command_takes_the_lines_the_terminal_would_break_it_into() {
        let long = "x".repeat(170);
        let spec = spec_of(
            &block(finished(), Some(&long)),
            PromptStyle::Minimal,
            false,
            80,
        );
        assert_eq!(spec.command_rows, 3);
    }

    #[test]
    fn in_the_shell_style_and_without_a_known_command_the_terminal_draws_the_prompt() {
        let shell = spec_of(
            &block(finished(), Some("ls")),
            PromptStyle::Shell,
            false,
            80,
        );
        assert!(shell.grid_command);
        assert_eq!(shell.command_rows, 2);
        let unknown = spec_of(&block(finished(), None), PromptStyle::Minimal, false, 80);
        assert!(unknown.grid_command);
        assert_eq!(unknown.command_rows, 2);
        let blank = spec_of(
            &block(finished(), Some("  ")),
            PromptStyle::Minimal,
            false,
            80,
        );
        assert!(blank.grid_command);
    }

    #[test]
    fn the_prompt_is_drawn_by_the_terminal_and_is_never_collapsed() {
        let live = spec_of(
            &block(BlockState::Prompt, None),
            PromptStyle::Minimal,
            true,
            80,
        );
        assert!(live.live && live.grid_command && live.meta && !live.collapsed);
        assert_eq!(live.command_rows, 10);
        // The prompt of the shell has the folder in it already.
        let shell = spec_of(
            &block(BlockState::Prompt, None),
            PromptStyle::Shell,
            false,
            80,
        );
        assert!(!shell.meta);
    }
}
