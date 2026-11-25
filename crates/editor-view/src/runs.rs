//! Run buttons: the play icons in the gutter beside the programs and tests
//! a file declares, and what they do when clicked.
//!
//! The view only knows what the language finds ([`Runnable`]) and how the
//! last run of each item ended. Running is up to the window around it:
//! clicking asks through [`EditorEvent::RunRequested`], and the window
//! answers the outcome with [`EditorView::set_run_states`].

use std::collections::HashMap;

use vireo_editor_core::TextChange;
use vireo_language::{Runnable, RunnableKind};
use vireo_ui::gpui::{Bounds, Context, Pixels, Point};

use crate::rows::Visible;
use crate::view::{EditorEvent, EditorView};

/// What a click on a run button, or a choice in its menu, asks for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RunAction {
    /// Run the item.
    Run,
    /// Run it under the debugger.
    Debug,
    /// Put the command that runs it on the clipboard.
    CopyCommand,
}

/// How the last run of an item went, which its button shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RunState {
    /// It is running now.
    Running,
    /// It ended well.
    Passed,
    /// It ended badly.
    Failed,
}

/// What the view keeps about run buttons.
#[derive(Default)]
pub(crate) struct Runs {
    /// What the language found, as of buffer `version`, by line.
    items: Vec<Runnable>,
    version: u64,
    /// How the last run of each went, by [`Runnable::key`].
    states: HashMap<String, RunState>,
    /// Where each button was drawn last frame, with the index of its item.
    pub hits: Vec<(Bounds<Pixels>, usize)>,
    /// The item whose button the pointer is over.
    pub hovered: Option<usize>,
}

/// An item to draw a button for: where it is now, and how its last run went.
pub(crate) struct Shown {
    /// Index among the items, which a click names.
    pub index: usize,
    /// The line of the item in the text now.
    pub line: usize,
    pub state: Option<RunState>,
}

impl Runs {
    /// Takes the items found in the text at `version`.
    pub(crate) fn set(&mut self, items: Vec<Runnable>, version: u64) {
        self.items = items;
        self.version = version;
        self.hits.clear();
        self.hovered = None;
    }

    pub(crate) fn item(&self, index: usize) -> Option<&Runnable> {
        self.items.get(index)
    }

    /// The items on the visible lines, with the lines they have in the text
    /// as of `changes`, the edits made since they were found.
    pub(crate) fn shown(&self, rows: &Visible, changes: &[TextChange]) -> Vec<Shown> {
        let Some((first, last)) = rows.bounds() else {
            return Vec::new();
        };
        let wanted = |line: usize| line >= first && line <= last && rows.contains(line);
        let shown = |index: usize, line: usize| Shown {
            index,
            line,
            state: self.state_of(index),
        };
        if changes.is_empty() {
            // Items are in file order: skip those above the viewport unseen.
            let above = self.items.partition_point(|item| item.line < first);
            return self.items[above..]
                .iter()
                .enumerate()
                .take_while(|(_, item)| item.line <= last)
                .filter(|(_, item)| wanted(item.line))
                .map(|(at, item)| shown(above + at, item.line))
                .collect();
        }
        self.items
            .iter()
            .enumerate()
            .filter_map(|(index, item)| {
                let line = map_line(item.line, changes).filter(|line| wanted(*line))?;
                Some(shown(index, line))
            })
            .collect()
    }

    /// How the last runs of the item at `index` went. A group of tests is
    /// as bad as its worst test: it failed when one of its tests did, it
    /// runs while one does, and it passed when it was run and nothing in it
    /// failed or when each of its tests passed, whichever of them ran last.
    fn state_of(&self, index: usize) -> Option<RunState> {
        let item = self.items.get(index)?;
        let own = self.states.get(&item.key()).copied();
        if item.kind != RunnableKind::Group {
            return own;
        }
        // The tests inside a group follow it in the file.
        let mut tests = self.items[index + 1..]
            .iter()
            .take_while(|inner| inner.path.starts_with(&item.path))
            .filter(|inner| inner.kind == RunnableKind::Test)
            .map(|inner| self.states.get(&inner.key()).copied())
            .peekable();
        let has_tests = tests.peek().is_some();
        let mut all_passed = has_tests;
        let (mut running, mut failed) = (false, false);
        for state in tests {
            running |= state == Some(RunState::Running);
            failed |= state == Some(RunState::Failed);
            all_passed &= state == Some(RunState::Passed);
        }
        if failed {
            Some(RunState::Failed)
        } else if running {
            Some(RunState::Running)
        } else if own.is_some() {
            own
        } else {
            all_passed.then_some(RunState::Passed)
        }
    }

    /// Replaces how the last runs went.
    pub(crate) fn set_states(&mut self, states: HashMap<String, RunState>) -> bool {
        let changed = self.states != states;
        self.states = states;
        changed
    }

    /// The items, the version they were found in and their states, for
    /// another view of the document.
    pub(crate) fn shared(&self) -> (Vec<Runnable>, u64, HashMap<String, RunState>) {
        (self.items.clone(), self.version, self.states.clone())
    }

    /// The version of the text the items were found in.
    pub(crate) fn version(&self) -> u64 {
        self.version
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.items.is_empty()
    }
}

/// Where line `line` of the text before `changes` is after them, or `None`
/// when an edit rewrote it: the line an edit starts on stays, the lines
/// below it follow, the others it covered are gone.
pub(crate) fn map_line(line: usize, changes: &[TextChange]) -> Option<usize> {
    let mut line = line;
    for change in changes {
        let (start, old_end) = (change.start_point.row, change.old_end_point.row);
        if line <= start {
            continue;
        }
        if line <= old_end {
            return None;
        }
        line = line - old_end + change.new_end_point.row;
    }
    Some(line)
}

/// What a button's tip says about `item`, and how its last run went.
pub(crate) fn describe(item: &Runnable, state: Option<RunState>) -> (String, Option<&'static str>) {
    let name = item.path.join("::");
    let label = match item.kind {
        RunnableKind::Main => "Run the program".to_owned(),
        RunnableKind::Test => format!("Run test {}", leaf(item)),
        RunnableKind::Group => format!("Run the tests of {name}"),
        RunnableKind::Request => format!("Send {name}"),
    };
    let detail = state.map(|state| match (state, item.kind) {
        (RunState::Running, RunnableKind::Request) => "Sending now",
        (RunState::Running, _) => "Running now",
        (RunState::Passed, RunnableKind::Request) => "Answered well the last time",
        (RunState::Passed, _) => "Passed the last time",
        (RunState::Failed, RunnableKind::Request) => "Had no good answer the last time",
        (RunState::Failed, _) => "Failed the last time",
    });
    (label, detail)
}

/// The item's own name, the last of its path.
fn leaf(item: &Runnable) -> &str {
    item.path.last().map_or("", String::as_str)
}

impl EditorView {
    /// Takes the programs and tests the language found in the text at
    /// buffer `version`.
    pub(crate) fn set_runnables(&mut self, items: Vec<Runnable>, version: u64) {
        self.runs.set(items, version);
    }

    /// Whether the file has anything to run.
    pub fn has_runnables(&self) -> bool {
        !self.runs.is_empty()
    }

    /// Tells how the last runs of the file's items went, by
    /// [`Runnable::key`]; items not named have not run.
    pub fn set_run_states(&mut self, states: HashMap<String, RunState>, cx: &mut Context<Self>) {
        self.tell_peers(cx, {
            let states = states.clone();
            move |peer, cx| {
                if peer.runs.set_states(states.clone()) {
                    cx.notify();
                }
            }
        });
        if self.runs.set_states(states) {
            cx.notify();
        }
    }

    /// The edits made to the text since the items were found, or none when
    /// they are not known any more.
    pub(crate) fn changes_since_runnables(&self) -> Option<Vec<TextChange>> {
        self.editor.buffer().changes_since(self.runs.version())
    }

    /// The line of the item `index` in the text now, when it is known.
    pub(crate) fn run_item_line(&self, index: usize) -> Option<usize> {
        let item = self.runs.item(index)?;
        map_line(item.line, &self.changes_since_runnables()?)
    }

    /// The item whose button is at `position`.
    pub(crate) fn run_hit(&self, position: Point<Pixels>) -> Option<usize> {
        self.runs
            .hits
            .iter()
            .find(|(bounds, _)| bounds.contains(&position))
            .map(|(_, index)| *index)
    }

    /// Remembers which button the pointer is over, to light it.
    pub(crate) fn track_run_hover(&mut self, position: Point<Pixels>, cx: &mut Context<Self>) {
        let over = self.run_hit(position);
        if over != self.runs.hovered {
            self.runs.hovered = over;
            cx.notify();
        }
    }

    /// Asks the window to do `action` with the item at `index`.
    pub(crate) fn run_item(&mut self, index: usize, action: RunAction, cx: &mut Context<Self>) {
        if let Some(runnable) = self.runs.item(index).cloned() {
            self.dismiss_popups(cx);
            cx.emit(EditorEvent::RunRequested { runnable, action });
        }
    }
}

#[cfg(test)]
mod tests {
    use vireo_editor_core::Point;

    use super::*;

    fn runnable(kind: RunnableKind, line: usize, path: &[&str]) -> Runnable {
        Runnable {
            kind,
            line,
            path: path.iter().map(|name| (*name).to_owned()).collect(),
        }
    }

    /// Replaces lines `from..=to` (before) with text that ends on line `end`.
    fn edit(from: usize, to: usize, end: usize) -> TextChange {
        let at = |row| Point { row, column: 0 };
        TextChange {
            start: 0,
            old_end: 0,
            new_end: 0,
            start_point: at(from),
            old_end_point: at(to),
            new_end_point: at(end),
        }
    }

    #[test]
    fn lines_follow_edits_above_them() {
        // Two lines inserted at line 3 (an empty range that ends on line 5).
        assert_eq!(map_line(10, &[edit(3, 3, 5)]), Some(12));
        // Lines removed above.
        assert_eq!(map_line(10, &[edit(2, 6, 2)]), Some(6));
        assert_eq!(map_line(1, &[edit(3, 3, 5)]), Some(1));
    }

    #[test]
    fn the_line_an_edit_starts_on_stays_and_the_ones_it_rewrote_go() {
        assert_eq!(map_line(3, &[edit(3, 3, 3)]), Some(3));
        assert_eq!(map_line(4, &[edit(3, 6, 3)]), None);
        assert_eq!(map_line(6, &[edit(3, 6, 3)]), None);
        assert_eq!(map_line(7, &[edit(3, 6, 3)]), Some(4));
    }

    #[test]
    fn edits_are_followed_in_order() {
        let changes = [edit(0, 0, 1), edit(5, 5, 7)];
        assert_eq!(map_line(4, &changes), Some(5));
        assert_eq!(map_line(9, &changes), Some(12));
    }

    #[test]
    fn the_items_on_screen_are_those_in_view_with_their_states() {
        let mut runs = Runs::default();
        runs.set(
            vec![
                runnable(RunnableKind::Test, 2, &["a"]),
                runnable(RunnableKind::Test, 8, &["b"]),
                runnable(RunnableKind::Test, 40, &["c"]),
            ],
            1,
        );
        runs.set_states(HashMap::from([("test:b".to_owned(), RunState::Failed)]));
        let rows = Visible::new((5..20).collect());

        let shown = runs.shown(&rows, &[]);

        assert_eq!(shown.len(), 1);
        assert_eq!((shown[0].index, shown[0].line), (1, 8));
        assert_eq!(shown[0].state, Some(RunState::Failed));
    }

    /// A module of two tests, and a test outside it.
    fn module_of_two_tests() -> Runs {
        let mut runs = Runs::default();
        runs.set(
            vec![
                runnable(RunnableKind::Group, 0, &["tests"]),
                runnable(RunnableKind::Test, 1, &["tests", "adds"]),
                runnable(RunnableKind::Test, 3, &["tests", "subtracts"]),
                runnable(RunnableKind::Test, 9, &["other"]),
            ],
            1,
        );
        runs
    }

    fn states(runs: &mut Runs, states: &[(&str, RunState)]) {
        runs.set_states(
            states
                .iter()
                .map(|(key, state)| ((*key).to_owned(), *state))
                .collect(),
        );
    }

    #[test]
    fn a_group_passes_when_each_of_its_tests_did() {
        let mut runs = module_of_two_tests();
        assert_eq!(runs.state_of(0), None);

        states(&mut runs, &[("test:tests::adds", RunState::Passed)]);
        assert_eq!(runs.state_of(0), None, "one test of two is not the group");

        states(
            &mut runs,
            &[
                ("test:tests::adds", RunState::Passed),
                ("test:tests::subtracts", RunState::Passed),
                ("test:other", RunState::Failed),
            ],
        );
        assert_eq!(runs.state_of(0), Some(RunState::Passed));
    }

    #[test]
    fn a_group_fails_or_runs_with_its_worst_test() {
        let mut runs = module_of_two_tests();
        states(
            &mut runs,
            &[
                ("test:tests::adds", RunState::Passed),
                ("test:tests::subtracts", RunState::Failed),
            ],
        );
        assert_eq!(runs.state_of(0), Some(RunState::Failed));

        states(
            &mut runs,
            &[
                ("test:tests::adds", RunState::Running),
                ("test:tests::subtracts", RunState::Passed),
            ],
        );
        assert_eq!(runs.state_of(0), Some(RunState::Running));
    }

    #[test]
    fn a_group_that_was_run_keeps_how_it_went_unless_a_test_says_worse() {
        let mut runs = module_of_two_tests();
        states(&mut runs, &[("group:tests", RunState::Passed)]);
        assert_eq!(runs.state_of(0), Some(RunState::Passed));

        states(
            &mut runs,
            &[
                ("group:tests", RunState::Passed),
                ("test:tests::adds", RunState::Failed),
            ],
        );
        assert_eq!(runs.state_of(0), Some(RunState::Failed));
        assert_eq!(
            runs.state_of(3),
            None,
            "a test outside takes nothing from it"
        );
    }

    #[test]
    fn items_move_with_the_text_and_hidden_lines_have_no_button() {
        let mut runs = Runs::default();
        runs.set(vec![runnable(RunnableKind::Main, 8, &["main"])], 1);
        let rows = Visible::new((5..20).collect());

        // A line was added above: the item is on line 9 now.
        let shown = runs.shown(&rows, &[edit(0, 0, 1)]);
        assert_eq!(shown[0].line, 9);

        // Line 9 is folded away.
        let folded = Visible::new((5..9).chain(12..20).collect());
        assert!(runs.shown(&folded, &[edit(0, 0, 1)]).is_empty());
    }

    #[test]
    fn tips_say_what_a_click_runs_and_how_it_went() {
        let test = runnable(RunnableKind::Test, 0, &["tests", "adds"]);
        assert_eq!(describe(&test, None), ("Run test adds".to_owned(), None));
        assert_eq!(
            describe(&test, Some(RunState::Failed)).1,
            Some("Failed the last time")
        );
        let group = runnable(RunnableKind::Group, 0, &["tests"]);
        assert_eq!(describe(&group, None).0, "Run the tests of tests");
        let main = runnable(RunnableKind::Main, 0, &["main"]);
        assert_eq!(
            describe(&main, Some(RunState::Running)).1,
            Some("Running now")
        );
    }
}
