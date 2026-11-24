//! Folding in the view: the ranges that can fold, the commands that fold
//! and unfold them, and keeping the cursors out of folded lines.

use std::ops::Range;
use std::time::Duration;

use ropey::Rope;
use vireo_editor_core::{Buffer, Point, display_column, offset_at_display_column};
use vireo_language::{FoldRange, Syntax, from_indentation};
use vireo_ui::gpui::{
    Bounds, Context, Div, InteractiveElement as _, Pixels, Point as ScreenPoint, Stateful, Task,
    Window,
};

use crate::actions::{
    Fold, FoldAll, FoldAllBlockComments, FoldAllExceptCursor, FoldLevel1, FoldLevel2, FoldLevel3,
    FoldLevel4, FoldLevel5, FoldLevel6, FoldLevel7, ToggleFold, Unfold, UnfoldAll,
};
use crate::folds::{Folded, Folds};
use crate::view::{EditorEvent, EditorView};

/// Pause after the last edit before the ranges that can fold are worked
/// out again.
const SETTLE: Duration = Duration::from_millis(200);

/// How the ranges that can fold are worked out.
enum Job {
    /// From the nodes of a syntax tree.
    Tree(Syntax),
    /// From the indentation, with tabs this wide.
    Indentation(usize),
}

impl Job {
    fn run(self, rope: &Rope) -> Vec<FoldRange> {
        match self {
            Self::Tree(syntax) => syntax.fold_ranges(rope),
            Self::Indentation(tab_width) => from_indentation(rope, tab_width),
        }
    }
}

/// What the fold commands could do now, which a menu shows as available or not.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
// A flag for each fold command.
#[allow(clippy::struct_excessive_bools)]
pub(crate) struct FoldOptions {
    /// A cursor is in a range that is not folded yet.
    pub fold: bool,
    /// A cursor is on the first line of a fold.
    pub unfold: bool,
    /// The document has ranges to fold.
    pub fold_all: bool,
    /// Something is folded.
    pub unfold_all: bool,
}

/// What a view keeps of folding besides the folds: where to click, whether
/// the gutter is hovered, and what to do once edits settle.
pub(crate) struct FoldUi {
    /// Where a click folds or unfolds, as of the last frame.
    pub hits: Vec<(Bounds<Pixels>, usize)>,
    /// Whether the pointer is over the gutter, which shows the chevrons.
    pub hovered: bool,
    /// The line to keep at the top of the view after the rows change.
    pub anchor: Option<f32>,
    /// Waits for edits to settle before the ranges that can fold are
    /// worked out again.
    pub task: Task<()>,
}

impl Default for FoldUi {
    fn default() -> Self {
        Self {
            hits: Vec::new(),
            hovered: false,
            anchor: None,
            task: Task::ready(()),
        }
    }
}

/// Whether `selection` covers all of `fold`, header line and hidden lines.
fn takes_in(buffer: &Buffer, selection: &Range<usize>, fold: Folded) -> bool {
    let last = fold.end.min(buffer.line_count().saturating_sub(1));
    selection.start <= buffer.rope().line_to_byte(fold.start)
        && selection.end
            >= buffer.point_to_offset(Point {
                row: last,
                column: usize::MAX,
            })
}

impl EditorView {
    /// Whether code can fold.
    pub fn folding(&self) -> bool {
        self.appearance.folding
    }

    /// Whether the ranges that can fold are wanted, for folding itself or
    /// for the scopes sticky scroll pins.
    pub(crate) fn wants_fold_ranges(&self) -> bool {
        self.appearance.folding || self.appearance.sticky_scroll
    }

    /// Takes `ranges` that a language server gave for the text at buffer
    /// `version` as the ranges that can fold, in place of the ones worked
    /// out from the text. Edits since `version` move them along.
    pub fn set_fold_ranges(
        &mut self,
        version: u64,
        ranges: Vec<FoldRange>,
        cx: &mut Context<Self>,
    ) {
        self.install_fold_ranges(ranges, version, true, cx);
    }

    /// Takes `ranges` for the text at `version`, here and in the other views
    /// of the document, which do not work them out themselves.
    fn install_fold_ranges(
        &mut self,
        ranges: Vec<FoldRange>,
        version: u64,
        from_server: bool,
        cx: &mut Context<Self>,
    ) {
        self.tell_peers(cx, {
            let ranges = ranges.clone();
            move |peer, cx| peer.take_fold_ranges(ranges.clone(), version, from_server, cx)
        });
        self.take_fold_ranges(ranges, version, from_server, cx);
    }

    fn take_fold_ranges(
        &mut self,
        ranges: Vec<FoldRange>,
        version: u64,
        from_server: bool,
        cx: &mut Context<Self>,
    ) {
        if !self.wants_fold_ranges() {
            return;
        }
        self.folds
            .install(ranges, version, &self.editor.buffer(), from_server);
        cx.notify();
    }

    /// The folded stretches as `(first line, last line)`, the lines after
    /// the first being hidden.
    pub fn folded_lines(&mut self) -> Vec<(usize, usize)> {
        self.sync_folds();
        self.folds
            .folded()
            .iter()
            .map(|fold| (fold.start, fold.end))
            .collect()
    }

    /// Folds the stretches `(first line, last line)` that a former run left
    /// folded, those that no longer fit the text being skipped. Ranges that
    /// can fold are worked out later and take over the stretches that start
    /// on the same line.
    pub fn restore_folds(&mut self, stretches: &[(usize, usize)], cx: &mut Context<Self>) {
        if self.appearance.folding && self.folds.restore(&self.editor.buffer(), stretches) {
            self.reveal_cursors();
            cx.notify();
        }
    }

    /// Has the first frame show `line`, which may be fractional, at the top.
    pub fn restore_scroll(&mut self, line: f32, cx: &mut Context<Self>) {
        self.fold_ui.anchor = Some(line.max(0.0));
        cx.notify();
    }

    /// Puts the cursors back where a former run left them, as `(anchor,
    /// head)` offsets with the newest at index `newest`, without scrolling
    /// to them.
    pub fn restore_selections(
        &mut self,
        ranges: &[(usize, usize)],
        newest: usize,
        cx: &mut Context<Self>,
    ) {
        self.editor.restore_selections(ranges, newest);
        self.reveal_cursors();
        cx.notify();
    }

    /// Goes back to ranges worked out from the text, as when the server that
    /// gave the others is gone.
    pub fn clear_fold_ranges(&mut self, cx: &mut Context<Self>) {
        self.folds.clear_ranges();
        self.schedule_fold_ranges(cx);
        cx.notify();
    }

    /// Reacts to folding or sticky scroll being turned on or off: the
    /// ranges are worked out while either needs them, and nothing stays
    /// folded without folding.
    pub(crate) fn folding_changed(&mut self, cx: &mut Context<Self>) {
        if !self.appearance.folding {
            self.folds.unfold_all();
            self.fold_ui.hits.clear();
        }
        if self.wants_fold_ranges() {
            self.schedule_fold_ranges(cx);
        } else {
            self.folds = Folds::default();
            self.fold_ui.task = Task::ready(());
        }
    }

    /// Moves the folds along the edits made since the last call.
    pub(crate) fn sync_folds(&mut self) {
        self.folds.sync(&self.editor.buffer());
    }

    /// Works out the ranges that can fold once edits have settled, unless a
    /// language server provides them.
    pub(crate) fn schedule_fold_ranges(&mut self, cx: &mut Context<Self>) {
        if !self.wants_fold_ranges() || self.folds.has_server_ranges() || !self.leads() {
            self.fold_ui.task = Task::ready(());
            return;
        }
        self.fold_ui.task = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(SETTLE).await;
            let Ok(Some((job, rope, version))) = this.update(cx, |this, _| this.fold_job()) else {
                return;
            };
            let ranges = cx
                .background_executor()
                .spawn(async move { job.run(&rope) })
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.wants_fold_ranges() && !this.folds.has_server_ranges() {
                    this.install_fold_ranges(ranges, version, false, cx);
                }
            });
        });
    }

    /// What to work the ranges out from: the syntax tree, or the
    /// indentation when the text has none and none is on its way.
    fn fold_job(&self) -> Option<(Job, Rope, u64)> {
        if let Some((syntax, rope, version)) = self.syntax.snapshot() {
            return Some((Job::Tree(syntax), rope, version));
        }
        if self.syntax.parsing() {
            return None;
        }
        let buffer = self.editor.buffer();
        Some((
            Job::Indentation(self.editor.settings().tab_width),
            buffer.rope().clone(),
            buffer.version(),
        ))
    }

    /// Unfolds what hides a cursor, except the folds a selection takes in
    /// whole, so that selecting everything leaves them folded. Returns
    /// whether any opened.
    pub(crate) fn reveal_cursors(&mut self) -> bool {
        if self.folds.hidden().is_empty() {
            return false;
        }
        let buffer = self.editor.buffer();
        let mut opened = false;
        for selection in self.editor.selections() {
            let line = buffer.offset_to_point(selection.head).row;
            if self.folds.hidden().contains(line) {
                let range = selection.range();
                opened |= self
                    .folds
                    .reveal(line, |fold| takes_in(&buffer, &range, fold));
            }
        }
        opened
    }

    /// What the fold commands could do now; nothing while folding is off.
    pub(crate) fn fold_options(&self) -> FoldOptions {
        if !self.appearance.folding {
            return FoldOptions::default();
        }
        let lines = self.cursor_lines();
        FoldOptions {
            fold: lines.iter().any(|line| self.folds.can_fold(*line)),
            unfold: lines
                .iter()
                .any(|line| self.folds.folded_at(*line).is_some()),
            fold_all: self.folds.has_ranges(),
            unfold_all: self.folds.any_folded(),
        }
    }

    /// The lines of the cursors, in order and without repeats.
    fn cursor_lines(&self) -> Vec<usize> {
        let buffer = self.editor.buffer();
        let mut lines: Vec<usize> = self
            .editor
            .selections()
            .iter()
            .map(|selection| buffer.offset_to_point(selection.head).row)
            .collect();
        lines.dedup();
        lines
    }

    /// Changes the folds around the cursors with `change`, which says
    /// whether it did anything. Cursors the change hides move to the line
    /// that holds the fold, and the line at the top of the view stays there.
    fn change_folds(
        &mut self,
        window: &Window,
        cx: &mut Context<Self>,
        change: impl FnOnce(&mut Folds, &[usize]) -> bool,
    ) {
        if !self.appearance.folding {
            return;
        }
        self.sync_folds();
        let lines = self.cursor_lines();
        let top = self.top_line();
        if change(&mut self.folds, &lines) {
            self.fold_ui.anchor = Some(top);
            self.leave_folds(window, cx);
            cx.emit(EditorEvent::FoldsChanged);
            cx.notify();
        }
    }

    /// Moves the cursors that are in folded lines to the line of the fold.
    fn leave_folds(&mut self, window: &Window, cx: &mut Context<Self>) {
        let buffer = self.editor.buffer();
        let hidden = self.folds.hidden().clone();
        let hides_one = self
            .editor
            .selections()
            .iter()
            .any(|selection| hidden.contains(buffer.offset_to_point(selection.head).row));
        drop(buffer);
        if !hides_one {
            return;
        }
        let tab_width = self.editor.settings().tab_width;
        self.apply(window, cx, |editor| {
            editor.move_cursors_with(false, |rope, head, goal| {
                let line = rope.byte_to_line(head);
                let column = goal.unwrap_or_else(|| display_column(rope, head, tab_width));
                if !hidden.contains(line) {
                    return (head, column);
                }
                let header = hidden.prev_visible(line);
                (
                    offset_at_display_column(rope, header, column, tab_width),
                    column,
                )
            });
        });
    }

    pub(crate) fn fold(&mut self, _: &Fold, window: &mut Window, cx: &mut Context<Self>) {
        self.change_folds(window, cx, Folds::fold_lines);
    }

    pub(crate) fn unfold(&mut self, _: &Unfold, window: &mut Window, cx: &mut Context<Self>) {
        self.change_folds(window, cx, |folds, lines| {
            lines
                .iter()
                .fold(false, |any, line| folds.unfold_at(*line) | any)
        });
    }

    pub(crate) fn toggle_fold(
        &mut self,
        _: &ToggleFold,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.change_folds(window, cx, |folds, lines| {
            lines
                .iter()
                .fold(false, |any, line| folds.toggle(*line) | any)
        });
    }

    pub(crate) fn fold_all(&mut self, _: &FoldAll, window: &mut Window, cx: &mut Context<Self>) {
        self.change_folds(window, cx, |folds, _| folds.fold_all());
    }

    pub(crate) fn unfold_all(
        &mut self,
        _: &UnfoldAll,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.change_folds(window, cx, |folds, _| folds.unfold_all());
    }

    /// Folds the ranges at nesting `level`, the outermost being level 1.
    pub(crate) fn fold_level(&mut self, level: usize, window: &Window, cx: &mut Context<Self>) {
        self.change_folds(window, cx, |folds, _| folds.fold_level(level));
    }

    pub(crate) fn fold_block_comments(
        &mut self,
        _: &FoldAllBlockComments,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.change_folds(window, cx, |folds, _| folds.fold_comments());
    }

    pub(crate) fn fold_except_cursor(
        &mut self,
        _: &FoldAllExceptCursor,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.change_folds(window, cx, Folds::fold_except);
    }

    /// Folds the range that starts on `line`, or unfolds it.
    pub(crate) fn toggle_fold_at(&mut self, line: usize, window: &Window, cx: &mut Context<Self>) {
        self.change_folds(window, cx, |folds, _| folds.toggle(line));
    }

    /// The line whose chevron or pill is at `position`.
    pub(crate) fn fold_hit(&self, position: ScreenPoint<Pixels>) -> Option<usize> {
        self.fold_ui
            .hits
            .iter()
            .find(|(bounds, _)| Bounds::contains(bounds, &position))
            .map(|(_, line)| *line)
    }

    /// Remembers whether the pointer is over the gutter, where the chevrons
    /// of lines that can fold show.
    pub(crate) fn track_gutter_hover(
        &mut self,
        position: ScreenPoint<Pixels>,
        cx: &mut Context<Self>,
    ) {
        let over = self.appearance.folding
            && self.layout.is_some_and(|layout| {
                let x = (position.x - layout.bounds.left()).as_f32();
                (0.0..layout.gutter).contains(&x)
            });
        if over != self.fold_ui.hovered {
            self.fold_ui.hovered = over;
            cx.notify();
        }
    }
}

/// Registers the folding commands on the editor's root element.
pub(crate) fn fold_keys(root: Stateful<Div>, cx: &mut Context<EditorView>) -> Stateful<Div> {
    /// One handler for each action that folds a fixed level.
    macro_rules! levels {
        ($root:expr, $($action:ident => $level:literal),* $(,)?) => {
            $root$(.on_action(cx.listener(|this, _: &$action, window, cx| {
                this.fold_level($level, window, cx);
            })))*
        };
    }
    let root = root
        .on_action(cx.listener(EditorView::fold))
        .on_action(cx.listener(EditorView::unfold))
        .on_action(cx.listener(EditorView::toggle_fold))
        .on_action(cx.listener(EditorView::fold_all))
        .on_action(cx.listener(EditorView::unfold_all))
        .on_action(cx.listener(EditorView::fold_block_comments))
        .on_action(cx.listener(EditorView::fold_except_cursor));
    levels!(
        root,
        FoldLevel1 => 1,
        FoldLevel2 => 2,
        FoldLevel3 => 3,
        FoldLevel4 => 4,
        FoldLevel5 => 5,
        FoldLevel6 => 6,
        FoldLevel7 => 7,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn offset(buffer: &Buffer, row: usize, column: usize) -> usize {
        buffer.point_to_offset(Point { row, column })
    }

    #[test]
    fn a_selection_takes_in_a_fold_only_when_it_covers_every_line_of_it() {
        let buffer = Buffer::new(
            "a
bb
cc
d
",
        );
        let fold = Folded { start: 1, end: 2 };
        let all = 0..buffer.len();
        assert!(takes_in(&buffer, &all, fold));
        // From the start of the header to the end of the last hidden line.
        let exact = offset(&buffer, 1, 0)..offset(&buffer, 2, 2);
        assert!(takes_in(&buffer, &exact, fold));
        // Starting inside the header or stopping inside the hidden lines
        // does not.
        let inside = offset(&buffer, 1, 1)..buffer.len();
        assert!(!takes_in(&buffer, &inside, fold));
        let short = 0..offset(&buffer, 2, 1);
        assert!(!takes_in(&buffer, &short, fold));
    }
}
