//! Explaining diagnostics: from a hover, a row of the problems list or the cursor, the panel
//! beside the editor shows what the tool that reported one says about its code.

use std::path::Path;

use vireo_editor_view::{Diagnostic, EditorView, Severity};
use vireo_explain::Subject;
use vireo_ui::gpui::component::WindowExt as _;
use vireo_ui::gpui::{AppContext as _, Context, Entity, Focusable as _, Subscription, Window};
use vireo_ui::toast::Toast;

use super::Workspace;
use crate::actions::ExplainError;
use crate::explain_panel::{ExplainEvent, ExplainPanel, Place, Target};
use crate::problems_panel::{Level, Problem};

/// The open explanation panel and what it tells the workspace.
pub(super) struct ExplainState {
    pub(super) panel: Entity<ExplainPanel>,
    _events: Subscription,
}

fn level_of(severity: Severity) -> Level {
    match severity {
        Severity::Error => Level::Error,
        Severity::Warning => Level::Warning,
        Severity::Information | Severity::Hint => Level::Info,
    }
}

impl Workspace {
    /// Explains the diagnostic at the cursor of the active editor.
    pub(super) fn explain_error(
        &mut self,
        _: &ExplainError,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(editor) = self.active_editor().cloned() else {
            return;
        };
        let Some(diagnostic) = editor.read(cx).diagnostic_at_cursor() else {
            window.push_notification(Toast::info("There is no problem at the cursor."), cx);
            return;
        };
        self.explain_diagnostic(&editor, &diagnostic, window, cx);
    }

    /// Explains a diagnostic that `editor` shows, as asked from its hover.
    pub(super) fn explain_diagnostic(
        &mut self,
        editor: &Entity<EditorView>,
        diagnostic: &Diagnostic,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let view = editor.read(cx);
        let place = view.path().map(|path| {
            let buffer = view.editor().buffer();
            let at = buffer.offset_to_point(diagnostic.range.start);
            // Columns count characters, as people read them.
            let line = buffer.line(at.row).to_string();
            let column = line
                .get(..at.column)
                .map_or(at.column, |before| before.chars().count());
            Place {
                path: path.to_path_buf(),
                line: u32::try_from(at.row + 1).unwrap_or(u32::MAX),
                column: u32::try_from(column + 1).unwrap_or(u32::MAX),
            }
        });
        let target = Target {
            subject: Subject {
                message: diagnostic.message.clone(),
                source: diagnostic.source.clone(),
                code: diagnostic.code.clone(),
                docs_url: diagnostic.code_url.clone(),
            },
            level: level_of(diagnostic.severity),
            place,
        };
        self.show_explanation(target, window, cx);
    }

    /// Explains a row of the problems list, showing where it was reported.
    pub(super) fn explain_problem(
        &mut self,
        path: &Path,
        problem: &Problem,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_lsp_location(path, problem.range, problem.encoding, window, cx);
        let target = Target {
            subject: Subject {
                message: problem.message.clone(),
                source: problem.source.clone(),
                code: problem.code.clone(),
                docs_url: problem.code_url.clone(),
            },
            level: problem.level,
            place: Some(Place {
                path: path.to_path_buf(),
                line: problem.range.start.line + 1,
                column: problem.range.start.character + 1,
            }),
        };
        self.show_explanation(target, window, cx);
    }

    /// Shows the panel with the explanation of `target` and gives it the keyboard, so that Escape
    /// closes it.
    fn show_explanation(&mut self, target: Target, window: &mut Window, cx: &mut Context<Self>) {
        // Remote folders have no toolchain on this machine to ask; the tools of the machine
        // answer from where the application runs. So do they for a folder that is not trusted,
        // whose `rust-toolchain.toml` could name a toolchain of its own to run.
        let dir = self.active_root(cx).filter(|root| {
            tools_run_in(
                vireo_remote::is_remote_path(root),
                crate::trust::standing(cx, root).is_trusted(),
            )
        });
        let panel = if let Some(state) = &self.explain {
            let panel = state.panel.clone();
            panel.update(cx, |panel, cx| panel.explain(target, dir, cx));
            panel
        } else {
            let panel = cx.new(|cx| ExplainPanel::new(target, dir, cx));
            let events = cx.subscribe_in(&panel, window, Self::explain_event);
            self.explain = Some(ExplainState {
                panel: panel.clone(),
                _events: events,
            });
            panel
        };
        // A panel that has never been drawn does not take focus, so it is focused once it is on
        // screen.
        window.on_next_frame(move |window, cx| {
            let handle = panel.focus_handle(cx);
            window.focus(&handle, cx);
        });
        cx.notify();
    }

    fn explain_event(
        &mut self,
        _: &Entity<ExplainPanel>,
        event: &ExplainEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            ExplainEvent::Close => self.close_explanation(window, cx),
            ExplainEvent::Open(place) => {
                self.open_file_at(
                    &place.path,
                    Some(place.line),
                    Some(place.column),
                    window,
                    cx,
                );
            }
        }
    }

    /// Closes the panel and returns the keyboard to the editor.
    fn close_explanation(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.explain.take().is_some() {
            self.focus_active(window, cx);
            cx.notify();
        }
    }
}

/// Whether the tools that explain a diagnostic run in the project's folder, where the toolchain
/// the project pins answers: for a folder on this machine that is trusted. For any other the
/// tools of the machine answer from where the application runs.
fn tools_run_in(remote: bool, trusted: bool) -> bool {
    !remote && trusted
}

#[cfg(test)]
mod tests {
    use super::tools_run_in;

    #[test]
    fn the_tools_run_in_the_project_only_when_it_is_here_and_trusted() {
        assert!(tools_run_in(false, true));
        assert!(
            !tools_run_in(false, false),
            "a restricted folder pins no toolchain"
        );
        assert!(
            !tools_run_in(true, true),
            "a host has no toolchain on this machine"
        );
        assert!(!tools_run_in(true, false));
    }
}
