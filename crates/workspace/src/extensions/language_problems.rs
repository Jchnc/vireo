//! What a language of an extension could not load: a grammar that is not one, a query that does
//! not compile. Tells the person once, calmly, which extension it is and what is wrong, and
//! keeps it with the extension's other failures, which its row and page show.
//!
//! An extension under development is not told about: its mistakes are checked after each save and
//! listed at their lines in the Problems panel.

use std::sync::atomic::{AtomicBool, Ordering};

use futures::StreamExt as _;
use futures::channel::mpsc;
use vireo_language::{LoadProblem, set_problem_sink};
use vireo_ui::gpui::App;

use super::{Origin, announce, state_mut};
use crate::extensions::Changes;
use crate::workspace::Workspace;

/// Starts listening to the language registry. Called once, before the extensions are applied.
pub(super) fn watch(cx: &mut App) {
    static STARTED: AtomicBool = AtomicBool::new(false);
    if STARTED.swap(true, Ordering::Relaxed) {
        return;
    }
    let (sender, mut problems) = mpsc::unbounded();
    set_problem_sink(move |problem| {
        let _ = sender.unbounded_send(problem);
    });
    cx.spawn(async move |cx| {
        while let Some(problem) = problems.next().await {
            cx.update(|cx| report(&problem, cx));
        }
    })
    .detach();
}

/// The line that says what is wrong, with its place in the extension, as in
/// `queries/highlights.scm:12:5: message`.
fn describe(problem: &LoadProblem, relative: &std::path::Path) -> String {
    let file = relative.display().to_string().replace('\\', "/");
    match (problem.line, problem.column) {
        (Some(line), Some(column)) => format!("{file}:{line}:{column}: {}", problem.message),
        (Some(line), None) => format!("{file}:{line}: {}", problem.message),
        _ => format!("{file}: {}", problem.message),
    }
}

fn report(problem: &LoadProblem, cx: &mut App) {
    let Some(state) = state_mut(cx) else {
        return;
    };
    let Some(entry) = state
        .entries
        .iter()
        .find(|entry| problem.file.starts_with(&entry.dir))
    else {
        return;
    };
    let (id, name, develop) = (entry.id(), entry.name(), entry.origin == Origin::Develop);
    let relative = problem
        .file
        .strip_prefix(&entry.dir)
        .unwrap_or(&problem.file);
    let message = describe(problem, relative);
    if state.failures.get(&id) == Some(&message) {
        return;
    }
    state.failures.insert(id, message.clone());
    announce(Changes::default(), cx);
    if develop {
        return;
    }
    let title = format!("{name}: {} did not load", problem.language);
    if let Some(target) = crate::windows::last_used(cx) {
        target.update(cx, move |_, window, cx| {
            Workspace::show_language_problem(title, message, window, cx);
        });
    }
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};

    use vireo_language::{ProblemKind, QueryKind};

    use super::*;

    fn problem(line: Option<usize>, column: Option<usize>) -> LoadProblem {
        LoadProblem {
            language: "KDL".to_owned(),
            kind: ProblemKind::Query(QueryKind::Highlights),
            file: PathBuf::from("ext/queries/highlights.scm"),
            line,
            column,
            message: "the grammar has no node `x`".to_owned(),
        }
    }

    #[test]
    fn a_problem_says_where_in_the_extension_it_is() {
        let relative = Path::new("queries").join("highlights.scm");
        assert_eq!(
            describe(&problem(Some(12), Some(5)), &relative),
            "queries/highlights.scm:12:5: the grammar has no node `x`"
        );
        assert_eq!(
            describe(&problem(Some(12), None), &relative),
            "queries/highlights.scm:12: the grammar has no node `x`"
        );
        assert_eq!(
            describe(&problem(None, None), &relative),
            "queries/highlights.scm: the grammar has no node `x`"
        );
    }
}
