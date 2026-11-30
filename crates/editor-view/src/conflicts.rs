//! Merge conflicts in the text: finding them, moving between them and settling them.
//!
//! The lines of the markers come from [`vireo_editor_core::conflicts`]. Reading every line of a
//! text costs, so the view looks only when it has a reason: a text that holds `<<<<<<<` is read
//! once when it is shown or replaced by a reload, and while it has conflicts the edits that
//! cannot have changed a marker line are told apart from the ones that could, and only the
//! latter read it again. A text without markers is never read again until it is replaced.
//! Drawing lives in `element::conflicts`.

use vireo_editor_core::conflicts::{self, Conflict, Resolution};
use vireo_editor_core::{Buffer, Point, TextChange};
use vireo_ui::gpui::{
    Bounds, Context, Div, InteractiveElement as _, KeyContext, Pixels, Point as ScreenPoint,
    Stateful, Window,
};

use crate::actions::{
    AcceptAllCurrent, AcceptAllIncoming, AcceptBoth, AcceptCurrent, AcceptIncoming,
    CONFLICTS_CONTEXT, CompareConflict, KEY_CONTEXT, NextConflict, PreviousConflict,
};
use crate::view::{EditorEvent, EditorView};

/// Texts longer than this, in bytes, are not searched for conflicts: reading every line of them
/// would be felt, and a file that size is not being merged by hand.
const MAX_SCANNED_BYTES: usize = 8 * 1024 * 1024;

/// What a link on the line that opens a conflict does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum LinkAction {
    AcceptCurrent,
    AcceptIncoming,
    AcceptBoth,
    Compare,
}

impl LinkAction {
    /// The links, in the order they are written.
    pub(crate) const ALL: [Self; 4] = [
        Self::AcceptCurrent,
        Self::AcceptIncoming,
        Self::AcceptBoth,
        Self::Compare,
    ];

    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::AcceptCurrent => "Accept Current",
            Self::AcceptIncoming => "Accept Incoming",
            Self::AcceptBoth => "Accept Both",
            Self::Compare => "Compare",
        }
    }
}

/// What the view keeps about the conflicts of its text.
#[derive(Default)]
pub(crate) struct ConflictState {
    /// Whether the text was looked at since it was shown.
    checked: bool,
    /// The buffer version the conflicts were found in.
    version: u64,
    /// The conflicts, in order.
    pub(crate) blocks: Vec<Conflict>,
    /// Where each link was drawn last frame, with the conflict and what it does.
    pub(crate) hits: Vec<(Bounds<Pixels>, (usize, LinkAction))>,
    /// The link the pointer is over.
    pub(crate) hovered: Option<(usize, LinkAction)>,
}

impl ConflictState {
    /// Brings the conflicts up to date with `buffer`, reading the text only when that is needed.
    ///
    /// Edits that are not known any more, as when the text was replaced by a reload made through
    /// another view of the document, are read again whatever the text held before: a merge may
    /// just have written markers into it.
    fn sync(&mut self, buffer: &Buffer) {
        let version = buffer.version();
        if !self.checked {
            self.checked = true;
            self.version = version;
            self.blocks = find(buffer);
        } else if self.version != version {
            let reread = match buffer.changes_since(self.version) {
                None => true,
                // Without conflicts nothing is looked for, however the text changes.
                Some(changes) => {
                    !self.blocks.is_empty()
                        && needs_reading(&self.blocks, &changes, |row| {
                            starts_like_marker(buffer, row)
                        })
                }
            };
            self.version = version;
            if reread {
                self.blocks = find(buffer);
            }
        }
    }
}

impl EditorView {
    /// Brings the conflicts up to date with the text, reading it only when that is needed.
    pub(crate) fn sync_conflicts(&mut self) {
        self.conflicts.sync(&self.editor.buffer());
    }

    /// How many conflicts the text has.
    pub fn conflict_count(&mut self) -> usize {
        self.sync_conflicts();
        self.conflicts.blocks.len()
    }

    /// The key context of the view: the editor's, with the one that switches on the conflict keys
    /// while the text has conflicts.
    pub(crate) fn key_context(&mut self) -> KeyContext {
        let language = self
            .language()
            .map(|language| language_key(language.name()));
        editor_context(self.conflict_count() > 0, language)
    }

    /// Whether the cursor is on a line of a conflict, markers included.
    pub(crate) fn conflict_at_cursor(&self) -> bool {
        conflict_at(&self.conflicts.blocks, self.cursor_line()).is_some()
    }

    /// Moves the cursor to the `<<<<<<<` of the next or previous conflict, wrapping around the
    /// text.
    pub(crate) fn go_to_conflict(
        &mut self,
        forward: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.sync_conflicts();
        let row = self.cursor_line();
        let Some(index) = step(&self.conflicts.blocks, row, forward) else {
            return;
        };
        let offset = self.editor.buffer().point_to_offset(Point {
            row: self.conflicts.blocks[index].start,
            column: 0,
        });
        self.select_range(offset..offset, window, cx);
    }

    /// The line of the newest cursor.
    fn cursor_line(&self) -> usize {
        let head = self.editor.selections().newest().head;
        self.editor.buffer().offset_to_point(head).row
    }

    /// Settles conflict `index` as `how` asks, as one undo step.
    pub(crate) fn accept_conflict(
        &mut self,
        index: usize,
        how: Resolution,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.sync_conflicts();
        let Some(conflict) = self.conflicts.blocks.get(index) else {
            return;
        };
        let edit = conflict.resolve(self.editor.buffer().rope(), how);
        self.dismiss_popups(cx);
        self.apply(window, cx, |editor| editor.apply_edits(vec![edit]));
    }

    /// Settles the conflict the cursor is in.
    fn accept_at_cursor(&mut self, how: Resolution, window: &mut Window, cx: &mut Context<Self>) {
        self.sync_conflicts();
        let row = self.cursor_line();
        if let Some(index) = conflict_at(&self.conflicts.blocks, row) {
            self.accept_conflict(index, how, window, cx);
        }
    }

    /// Settles every conflict the same way, as one undo step.
    fn accept_all(&mut self, how: Resolution, window: &mut Window, cx: &mut Context<Self>) {
        self.sync_conflicts();
        let edits =
            conflicts::resolve_all(self.editor.buffer().rope(), &self.conflicts.blocks, how);
        if edits.is_empty() {
            return;
        }
        self.dismiss_popups(cx);
        self.apply(window, cx, |editor| editor.apply_edits(edits));
    }

    /// Asks the window to compare the two sides of conflict `index`: the text with the conflict
    /// settled each way.
    fn compare_conflict(&mut self, index: usize, cx: &mut Context<Self>) {
        self.sync_conflicts();
        let Some(conflict) = self.conflicts.blocks.get(index) else {
            return;
        };
        let guard = self.editor.buffer();
        let rope = guard.rope();
        let settled = |how| {
            let edit = conflict.resolve(rope, how);
            let mut text = rope.to_string();
            text.replace_range(edit.range, &edit.text);
            text
        };
        let event = EditorEvent::ConflictCompareRequested {
            current_label: side_label(&conflict.current_label, "Current"),
            current_text: settled(Resolution::Current),
            incoming_label: side_label(&conflict.incoming_label, "Incoming"),
            incoming_text: settled(Resolution::Incoming),
        };
        drop(guard);
        self.dismiss_popups(cx);
        cx.emit(event);
    }

    /// Does what a link above a conflict says.
    pub(crate) fn run_conflict_link(
        &mut self,
        index: usize,
        action: LinkAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let how = match action {
            LinkAction::AcceptCurrent => Resolution::Current,
            LinkAction::AcceptIncoming => Resolution::Incoming,
            LinkAction::AcceptBoth => Resolution::Both,
            LinkAction::Compare => return self.compare_conflict(index, cx),
        };
        self.accept_conflict(index, how, window, cx);
    }

    /// The link at `position`.
    pub(crate) fn conflict_hit(
        &self,
        position: ScreenPoint<Pixels>,
    ) -> Option<(usize, LinkAction)> {
        self.conflicts
            .hits
            .iter()
            .find(|(bounds, _)| bounds.contains(&position))
            .map(|(_, link)| *link)
    }

    /// Remembers which link the pointer is over, which is drawn lit.
    pub(crate) fn track_conflict_hover(
        &mut self,
        position: ScreenPoint<Pixels>,
        cx: &mut Context<Self>,
    ) {
        let over = self.conflict_hit(position);
        if over != self.conflicts.hovered {
            self.conflicts.hovered = over;
            cx.notify();
        }
    }
}

/// How the language `name` is written in a key context: `language == rust`. Lowercase, with
/// every run of other characters as one `-`.
pub fn language_key(name: &str) -> String {
    let mut key = String::new();
    for ch in name.chars() {
        if ch.is_ascii_alphanumeric() {
            key.push(ch.to_ascii_lowercase());
        } else if !key.ends_with('-') {
            key.push('-');
        }
    }
    key.trim_matches('-').to_owned()
}

/// The key context of an editor, which the keys of merge conflicts join when `conflicts`.
fn editor_context(conflicts: bool, language: Option<String>) -> KeyContext {
    let mut context = KeyContext::default();
    context.add(KEY_CONTEXT);
    if let Some(language) = language {
        context.set("language", language);
    }
    if conflicts {
        context.add(CONFLICTS_CONTEXT);
    }
    context
}

/// Registers the commands that move between conflicts and settle them.
pub(crate) fn conflict_keys(root: Stateful<Div>, cx: &mut Context<EditorView>) -> Stateful<Div> {
    root.on_action(cx.listener(|this, _: &NextConflict, window, cx| {
        this.go_to_conflict(true, window, cx);
    }))
    .on_action(cx.listener(|this, _: &PreviousConflict, window, cx| {
        this.go_to_conflict(false, window, cx);
    }))
    .on_action(cx.listener(|this, _: &AcceptCurrent, window, cx| {
        this.accept_at_cursor(Resolution::Current, window, cx);
    }))
    .on_action(cx.listener(|this, _: &AcceptIncoming, window, cx| {
        this.accept_at_cursor(Resolution::Incoming, window, cx);
    }))
    .on_action(cx.listener(|this, _: &AcceptBoth, window, cx| {
        this.accept_at_cursor(Resolution::Both, window, cx);
    }))
    .on_action(cx.listener(|this, _: &AcceptAllCurrent, window, cx| {
        this.accept_all(Resolution::Current, window, cx);
    }))
    .on_action(cx.listener(|this, _: &AcceptAllIncoming, window, cx| {
        this.accept_all(Resolution::Incoming, window, cx);
    }))
    .on_action(cx.listener(|this, _: &CompareConflict, _, cx| {
        this.sync_conflicts();
        let row = this.cursor_line();
        if let Some(index) = conflict_at(&this.conflicts.blocks, row) {
            this.compare_conflict(index, cx);
        }
    }))
}

/// The conflicts of `buffer`, found only when its text holds a `<<<<<<<` at all and is not too
/// long to read.
fn find(buffer: &Buffer) -> Vec<Conflict> {
    let rope = buffer.rope();
    if buffer.len() > MAX_SCANNED_BYTES || !conflicts::rope_has_start_marker(rope) {
        return Vec::new();
    }
    conflicts::find_in_rope(rope)
}

/// Whether line `row` begins with a character a marker begins with.
fn starts_like_marker(buffer: &Buffer, row: usize) -> bool {
    row < buffer.line_count()
        && buffer
            .line(row)
            .chars()
            .next()
            .is_some_and(|ch| matches!(ch, '<' | '=' | '>' | '|'))
}

/// Whether `changes`, the edits made since `blocks` were found, may have added, removed or
/// changed a marker. An edit inside one line that is not a marker line and does not begin like
/// one cannot have.
fn needs_reading(
    blocks: &[Conflict],
    changes: &[TextChange],
    starts_like_marker: impl Fn(usize) -> bool,
) -> bool {
    changes.iter().any(|change| {
        let row = change.start_point.row;
        let inside_one_line = change.old_end_point.row == row && change.new_end_point.row == row;
        !inside_one_line || is_marker_line(blocks, row) || starts_like_marker(row)
    })
}

/// Whether line `row` is the `<<<<<<<` line of one of `blocks`, where the links to settle the
/// conflict are written.
pub(crate) fn opens_conflict(blocks: &[Conflict], row: usize) -> bool {
    blocks
        .binary_search_by_key(&row, |block| block.start)
        .is_ok()
}

/// Whether line `row` is the line of a marker of one of `blocks`.
fn is_marker_line(blocks: &[Conflict], row: usize) -> bool {
    conflict_at(blocks, row).is_some_and(|index| {
        let block = &blocks[index];
        [
            Some(block.start),
            block.ancestor,
            Some(block.separator),
            Some(block.end),
        ]
        .contains(&Some(row))
    })
}

/// The conflict that holds line `row`, markers included.
fn conflict_at(blocks: &[Conflict], row: usize) -> Option<usize> {
    let index = blocks.partition_point(|block| block.end < row);
    blocks
        .get(index)
        .filter(|block| block.start <= row)
        .map(|_| index)
}

/// The conflict the next or previous conflict command goes to from `row`: the first one that
/// starts below it, or the last one that starts above it, wrapping around the ends.
fn step(blocks: &[Conflict], row: usize, forward: bool) -> Option<usize> {
    if forward {
        blocks
            .iter()
            .position(|block| block.start > row)
            .or_else(|| (!blocks.is_empty()).then_some(0))
    } else {
        blocks
            .iter()
            .rposition(|block| block.start < row)
            .or_else(|| blocks.len().checked_sub(1))
    }
}

/// What names a side in a comparison: the label git wrote, else `fallback`.
fn side_label(label: &str, fallback: &str) -> String {
    if label.is_empty() {
        fallback.to_owned()
    } else {
        format!("{fallback} ({label})")
    }
}

#[cfg(test)]
mod tests;
