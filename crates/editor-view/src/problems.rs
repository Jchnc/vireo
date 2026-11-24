//! Moving between the problems of the text and showing what each one says.

use std::ops::Range;

use vireo_ui::gpui::{Context, Window};

use crate::features::{Diagnostic, Severity};
use crate::view::{EditorEvent, EditorView};

/// The problems, in the order they stand in the text. Hints are suggestions, not problems.
fn problems(diagnostics: &[Diagnostic]) -> Vec<&Diagnostic> {
    let mut found: Vec<&Diagnostic> = diagnostics
        .iter()
        .filter(|diagnostic| diagnostic.severity != Severity::Hint)
        .collect();
    found.sort_by_key(|diagnostic| (diagnostic.range.start, diagnostic.severity));
    found
}

/// The first problem that starts after `from`, or the last that starts before it going
/// backward. `None` when there is none in that direction.
fn step(diagnostics: &[Diagnostic], from: usize, forward: bool) -> Option<&Diagnostic> {
    let found = problems(diagnostics);
    if forward {
        found
            .into_iter()
            .find(|diagnostic| diagnostic.range.start > from)
    } else {
        found
            .into_iter()
            .rev()
            .find(|diagnostic| diagnostic.range.start < from)
    }
}

/// The problem that starts nearest to `offset`, the earlier one when two are as near.
fn nearest(diagnostics: &[Diagnostic], offset: usize) -> Option<&Diagnostic> {
    problems(diagnostics)
        .into_iter()
        .min_by_key(|diagnostic| diagnostic.range.start.abs_diff(offset))
}

impl EditorView {
    /// Goes to the next problem after the cursor, or the previous one before it, selects it
    /// and shows what it says. Returns whether there was one in that direction.
    pub fn go_to_problem(
        &mut self,
        forward: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let range = {
            let buffer = self.editor.buffer();
            let current = self.features.current(&buffer);
            let from = self.editor.selections().newest().head;
            step(&current, from, forward).map(|diagnostic| diagnostic.range.clone())
        };
        let found = range.is_some();
        if let Some(range) = range {
            self.show_problem(range, window, cx);
        }
        found
    }

    /// Selects the problem that starts nearest to `offset` and shows what it says; the
    /// cursor goes to `offset` when there is no problem in the text.
    pub fn show_problem_near(
        &mut self,
        offset: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let range = {
            let buffer = self.editor.buffer();
            let current = self.features.current(&buffer);
            nearest(&current, offset).map(|diagnostic| diagnostic.range.clone())
        };
        self.show_problem(range.unwrap_or(offset..offset), window, cx);
    }

    /// Selects `range`, with the cursor at its start, brings it into view and opens the popup
    /// that tells what is wrong there, without moving the keyboard focus into it.
    fn show_problem(&mut self, range: Range<usize>, window: &mut Window, cx: &mut Context<Self>) {
        let len = self.editor.buffer().len();
        let (start, end) = (range.start.min(len), range.end.min(len));
        self.apply(window, cx, |editor| {
            editor.set_cursor(end, false);
            editor.set_cursor(start, true);
        });
        cx.emit(EditorEvent::Revealed);
        self.show_hover_at_cursor(false, window, cx);
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn diagnostic(start: usize, severity: Severity) -> Diagnostic {
        Diagnostic {
            range: start..start + 2,
            severity,
            message: format!("at {start}"),
            source: None,
            code: None,
            code_url: None,
            details: crate::features::DiagnosticDetails::default(),
        }
    }

    fn starts(found: Option<&Diagnostic>) -> Option<usize> {
        found.map(|diagnostic| diagnostic.range.start)
    }

    fn some() -> Vec<Diagnostic> {
        vec![
            diagnostic(30, Severity::Warning),
            diagnostic(10, Severity::Error),
            diagnostic(20, Severity::Hint),
            diagnostic(40, Severity::Information),
        ]
    }

    #[test]
    fn going_forward_takes_the_next_problem_in_the_text() {
        let all = some();
        assert_eq!(starts(step(&all, 0, true)), Some(10));
        assert_eq!(starts(step(&all, 10, true)), Some(30));
        assert_eq!(starts(step(&all, 31, true)), Some(40));
        assert_eq!(starts(step(&all, 40, true)), None);
    }

    #[test]
    fn going_back_takes_the_previous_problem_and_skips_hints() {
        let all = some();
        assert_eq!(starts(step(&all, 100, false)), Some(40));
        assert_eq!(starts(step(&all, 30, false)), Some(10));
        assert_eq!(starts(step(&all, 10, false)), None);
    }

    #[test]
    fn a_cursor_inside_a_problem_goes_back_to_its_start() {
        let all = some();
        assert_eq!(starts(step(&all, 31, false)), Some(30));
    }

    #[test]
    fn no_problems_means_nowhere_to_go() {
        assert_eq!(starts(step(&[], 0, true)), None);
        assert_eq!(starts(nearest(&[], 0)), None);
        let hints = [diagnostic(5, Severity::Hint)];
        assert_eq!(starts(step(&hints, 0, true)), None);
    }

    #[test]
    fn the_nearest_problem_is_the_one_that_starts_closest() {
        let all = some();
        assert_eq!(starts(nearest(&all, 12)), Some(10));
        assert_eq!(starts(nearest(&all, 26)), Some(30));
        assert_eq!(starts(nearest(&all, 20)), Some(10));
    }
}
