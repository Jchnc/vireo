//! Debugging in the gutter: the dots of breakpoints, which a click puts and takes away, and
//! the arrow and the band of the line the program stopped on.
//!
//! The view knows only what to draw. Which breakpoints there are, what became of them in
//! the adapter and where the program is belong to the window around it: clicking asks
//! through [`EditorEvent::BreakpointRequested`], and the window answers with
//! [`EditorView::set_breakpoints`] and [`EditorView::set_execution`]. Marks follow the text
//! as it is edited, and [`EditorView::breakpoint_moves`] tells where they went.

use vireo_editor_core::TextChange;
use vireo_ui::gpui::{Bounds, Context, Pixels, Point};

use crate::runs::map_line;
use crate::view::{EditorEvent, EditorView};

/// What a breakpoint does, which its dot shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BreakpointKind {
    /// It stops every time.
    Stop,
    /// It stops when a condition or a hit count says so.
    Conditional,
    /// It prints a message and goes on.
    Log,
}

/// How far a breakpoint is in effect, which its dot shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BreakpointState {
    /// It is in effect, or nothing is debugged to tell it is not.
    Active,
    /// The user turned it off.
    Disabled,
    /// The debugger could not place it.
    Unverified,
}

/// A breakpoint on a line, as the gutter draws it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BreakpointMark {
    /// The line, from zero.
    pub line: usize,
    /// What it does.
    pub kind: BreakpointKind,
    /// How far it is in effect.
    pub state: BreakpointState,
    /// What the tip says: the condition, the message or why it is unverified.
    pub note: Option<String>,
}

/// The line the program is stopped on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ExecutionMark {
    /// The line, from zero.
    pub line: usize,
    /// Whether it is the frame that stopped, or one that called it.
    pub current: bool,
}

/// What a click or a choice in the gutter's menu asks to do with the breakpoint on a line.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BreakpointChange {
    /// Put one there, or take it away.
    Toggle,
    /// Turn it on or off.
    SetEnabled(bool),
    /// Ask for its condition.
    EditCondition,
    /// Ask for its hit count.
    EditHitCount,
    /// Ask for the message it logs.
    EditLogMessage,
}

/// What the view keeps about debugging.
#[derive(Default)]
pub(crate) struct DebugGutter {
    marks: Vec<BreakpointMark>,
    /// The version of the text the marks' lines are of.
    marks_version: u64,
    execution: Option<ExecutionMark>,
    execution_version: u64,
    /// Where each line's slot in the gutter was drawn last frame, with the line.
    pub hits: Vec<(Bounds<Pixels>, usize)>,
    /// The line whose slot the pointer is over.
    pub hovered: Option<usize>,
}

impl EditorView {
    /// Shows the breakpoints in `marks`, by line, replacing those shown.
    pub fn set_breakpoints(&mut self, marks: Vec<BreakpointMark>, cx: &mut Context<Self>) {
        let version = self.editor.buffer().version();
        self.tell_peers(cx, {
            let marks = marks.clone();
            move |peer, cx| {
                peer.debug.marks.clone_from(&marks);
                peer.debug.marks_version = version;
                cx.notify();
            }
        });
        self.debug.marks = marks;
        self.debug.marks_version = version;
        cx.notify();
    }

    /// Shows where the program is stopped, or nowhere.
    pub fn set_execution(&mut self, mark: Option<ExecutionMark>, cx: &mut Context<Self>) {
        let version = self.editor.buffer().version();
        self.tell_peers(cx, move |peer, cx| {
            peer.debug.execution = mark;
            peer.debug.execution_version = version;
            cx.notify();
        });
        self.debug.execution = mark;
        self.debug.execution_version = version;
        cx.notify();
    }

    /// Where the lines of the breakpoints shown went as the text was edited since: each line
    /// as it was given, and as it is now, or `None` when an edit rewrote it.
    pub fn breakpoint_moves(&self) -> Vec<(usize, Option<usize>)> {
        let changes = self.changes_since_marks().unwrap_or_default();
        self.debug
            .marks
            .iter()
            .map(|mark| (mark.line, map_line(mark.line, &changes)))
            .collect()
    }

    /// The breakpoints shown, on the lines they are on now.
    pub(crate) fn current_marks(&self) -> Vec<BreakpointMark> {
        let changes = self.changes_since_marks().unwrap_or_default();
        self.debug
            .marks
            .iter()
            .filter_map(|mark| {
                let line = map_line(mark.line, &changes)?;
                Some(BreakpointMark {
                    line,
                    ..mark.clone()
                })
            })
            .collect()
    }

    /// The line the program is stopped on, in the text as it is now.
    pub(crate) fn current_execution(&self) -> Option<ExecutionMark> {
        let mark = self.debug.execution?;
        let changes = self
            .editor
            .buffer()
            .changes_since(self.debug.execution_version)
            .unwrap_or_default();
        Some(ExecutionMark {
            line: map_line(mark.line, &changes)?,
            ..mark
        })
    }

    /// The edits since the marks were given, or none when they are not known any more.
    fn changes_since_marks(&self) -> Option<Vec<TextChange>> {
        self.editor.buffer().changes_since(self.debug.marks_version)
    }

    /// The breakpoint on `line`, as it is shown now.
    pub(crate) fn mark_on(&self, line: usize) -> Option<BreakpointMark> {
        self.current_marks()
            .into_iter()
            .find(|mark| mark.line == line)
    }

    /// The line whose gutter slot is at `position`.
    pub(crate) fn breakpoint_hit(&self, position: Point<Pixels>) -> Option<usize> {
        self.debug
            .hits
            .iter()
            .find(|(bounds, _)| bounds.contains(&position))
            .map(|(_, line)| *line)
    }

    /// Remembers which line's slot the pointer is over, to preview a dot there.
    pub(crate) fn track_breakpoint_hover(
        &mut self,
        position: Point<Pixels>,
        cx: &mut Context<Self>,
    ) {
        let over = self.breakpoint_hit(position);
        if over != self.debug.hovered {
            self.debug.hovered = over;
            cx.notify();
        }
    }

    /// Asks the window to do `change` to the breakpoint on `line`.
    pub(crate) fn change_breakpoint(
        &mut self,
        line: usize,
        change: BreakpointChange,
        cx: &mut Context<Self>,
    ) {
        self.dismiss_popups(cx);
        cx.emit(EditorEvent::BreakpointRequested { line, change });
    }

    /// Asks the window to put a breakpoint on the line of the cursor, or take it away.
    pub fn toggle_breakpoint_at_cursor(&mut self, cx: &mut Context<Self>) {
        let line = self.newest_row();
        self.change_breakpoint(line, BreakpointChange::Toggle, cx);
    }
}
