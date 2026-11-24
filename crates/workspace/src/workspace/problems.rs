//! Next Problem and Previous Problem: walking through the diagnostics of the file in the editor
//! and then of the other files, in the order the Problems panel lists them.

use std::path::{Path, PathBuf};

use vireo_ui::gpui::component::WindowExt as _;
use vireo_ui::gpui::{Context, Window};
use vireo_ui::toast::Toast;

use super::Workspace;
use crate::actions::{NextProblem, PreviousProblem};
use crate::problems_panel::{Problem, in_order};

/// Which of `count` files comes after (or before, when not `forward`) the one at `at`, and
/// whether getting there went around the end of the list. With no file at hand, the walk starts
/// from the first or the last.
fn file_after(at: Option<usize>, count: usize, forward: bool) -> (usize, bool) {
    match (at, forward) {
        (None, true) => (0, false),
        (None, false) => (count - 1, false),
        (Some(at), true) if at + 1 < count => (at + 1, false),
        (Some(_), true) => (0, true),
        (Some(at), false) if at > 0 => (at - 1, false),
        (Some(_), false) => (count - 1, true),
    }
}

/// The problem that stands first in its file, or last when not `forward`.
fn end_of(problems: &[Problem], forward: bool) -> Option<&Problem> {
    let key = |problem: &&Problem| (problem.range.start.line, problem.range.start.character);
    if forward {
        problems.iter().min_by_key(key)
    } else {
        problems.iter().max_by_key(key)
    }
}

impl Workspace {
    pub(super) fn next_problem(
        &mut self,
        _: &NextProblem,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.step_problem(true, window, cx);
    }

    pub(super) fn previous_problem(
        &mut self,
        _: &PreviousProblem,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.step_problem(false, window, cx);
    }

    /// Goes to the next problem of the file in the editor, or when that has no more in this
    /// direction, to the first of the next file that has any. A toast says when it came round
    /// the end of the list.
    fn step_problem(&mut self, forward: bool, window: &mut Window, cx: &mut Context<Self>) {
        let editor = self.active_editor().cloned();
        if let Some(editor) = &editor
            && editor.update(cx, |view, cx| view.go_to_problem(forward, window, cx))
        {
            return;
        }
        let files = in_order(self.all_problems());
        if files.is_empty() {
            window.push_notification(Toast::info("There are no problems in the workspace."), cx);
            return;
        }
        let active: Option<PathBuf> = editor
            .as_ref()
            .and_then(|editor| editor.read(cx).path().map(Path::to_path_buf));
        let at = active.and_then(|path| files.iter().position(|(file, _)| *file == path));
        let (index, wrapped) = file_after(at, files.len(), forward);
        let (path, problems) = &files[index];
        let Some(problem) = end_of(problems, forward) else {
            return;
        };
        self.open_lsp_location(path, problem.range, problem.encoding, window, cx);
        if let Some(editor) = self.active_editor().cloned() {
            editor.update(cx, |view, cx| {
                let at = view.editor().selections().newest().head;
                view.show_problem_near(at, window, cx);
            });
        }
        if wrapped {
            let message = if forward {
                "Reached the last problem. Continuing from the first."
            } else {
                "Reached the first problem. Continuing from the last."
            };
            window.push_notification(Toast::info(message), cx);
        }
    }
}

#[cfg(test)]
mod tests {
    use vireo_lsp::PositionEncoding;
    use vireo_lsp::lsp_types::{Position, Range};

    use super::*;
    use crate::problems_panel::Level;

    fn problem(line: u32, character: u32) -> Problem {
        Problem {
            level: Level::Error,
            message: String::new(),
            source: None,
            code: None,
            code_url: None,
            range: Range::new(
                Position::new(line, character),
                Position::new(line, character + 1),
            ),
            encoding: PositionEncoding::Utf16,
            related: Vec::new(),
        }
    }

    #[test]
    fn files_are_walked_in_order_and_come_round() {
        assert_eq!(file_after(Some(0), 3, true), (1, false));
        assert_eq!(file_after(Some(2), 3, true), (0, true));
        assert_eq!(file_after(Some(2), 3, false), (1, false));
        assert_eq!(file_after(Some(0), 3, false), (2, true));
        assert_eq!(file_after(Some(0), 1, true), (0, true));
        assert_eq!(file_after(Some(0), 1, false), (0, true));
    }

    #[test]
    fn a_file_that_has_no_problems_starts_the_walk_at_an_end() {
        assert_eq!(file_after(None, 3, true), (0, false));
        assert_eq!(file_after(None, 3, false), (2, false));
    }

    #[test]
    fn a_file_is_entered_at_its_first_problem_or_its_last() {
        let problems = [problem(9, 0), problem(2, 7), problem(2, 3), problem(5, 1)];
        let line_and_column =
            |found: Option<&Problem>| found.map(|p| (p.range.start.line, p.range.start.character));
        assert_eq!(line_and_column(end_of(&problems, true)), Some((2, 3)));
        assert_eq!(line_and_column(end_of(&problems, false)), Some((9, 0)));
        assert_eq!(line_and_column(end_of(&[], true)), None);
    }
}
