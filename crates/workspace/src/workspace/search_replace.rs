//! Replacing the matches of the project search: open files change in their
//! editors, the others on disk.

use vireo_editor_view::EditorView;
use vireo_search::{LineMatch, ReplaceError, Replacement};
use vireo_ui::gpui::component::WindowExt as _;
use vireo_ui::gpui::component::notification::Notification;
use vireo_ui::gpui::{Context, Entity, Window};

use super::Workspace;
use crate::search_panel::{ReplaceReport, ReplaceRequest, ReplaceScope, describe};

/// Replaces in the text of an open editor as one undo step, leaving the
/// file unsaved.
fn replace_in_editor(
    replacement: &Replacement,
    editor: &Entity<EditorView>,
    lines: &[LineMatch],
    window: &Window,
    cx: &mut Context<Workspace>,
) -> Result<usize, ReplaceError> {
    let rope = editor.read(cx).editor().buffer().rope().clone();
    let edits = replacement.plan(&rope, lines)?;
    let count = edits.len();
    if count > 0 && !editor.update(cx, |view, cx| view.apply_edits(edits, window, cx)) {
        return Err(ReplaceError::Changed);
    }
    Ok(count)
}

impl Workspace {
    /// Carries out a replacement the search panel asked for, then tells it
    /// how it went.
    pub(super) fn replace_in_files(
        &mut self,
        request: ReplaceRequest,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let ReplaceRequest {
            scope,
            replacement,
            files,
        } = request;
        let mut report = ReplaceReport::default();
        let mut on_disk = Vec::new();
        for file in files {
            match self.editor_for_path(&file.path, cx) {
                Some(editor) => {
                    let outcome = replace_in_editor(&replacement, &editor, &file.lines, window, cx);
                    report.push(file.path, outcome);
                }
                None => on_disk.push(file),
            }
        }

        cx.spawn_in(window, async move |this, cx| {
            let rewritten = cx
                .background_executor()
                .spawn(async move {
                    on_disk
                        .into_iter()
                        .map(|file| {
                            let outcome = replacement.replace_file(&file.path, &file.lines);
                            (file.path, outcome)
                        })
                        .collect::<Vec<_>>()
                })
                .await;
            report.extend(rewritten);
            let _ = this.update_in(cx, |this, window, cx| {
                this.search_panel
                    .update(cx, |panel, cx| panel.finish_replace(&scope, &report, cx));
                this.report_replacement(&scope, &report, window, cx);
            });
        })
        .detach();
    }

    // Tells what a replacement did: the total when everything was asked
    // for, and always the files that could not be replaced in.
    fn report_replacement(
        &self,
        scope: &ReplaceScope,
        report: &ReplaceReport,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (occurrences, files) = report.totals();
        if *scope == ReplaceScope::Everything && occurrences > 0 {
            window.push_notification(
                Notification::success(format!("Replaced {}.", describe(occurrences, files))),
                cx,
            );
        }
        let failed = report.failures();
        if failed > 0 {
            let name = |path: &std::path::Path| {
                self.relative_to_project(path)
                    .unwrap_or_else(|| path.display().to_string())
            };
            let title = if failed == 1 {
                "Replace skipped a file".to_owned()
            } else {
                format!("Replace skipped {failed} files")
            };
            window.push_notification(
                Notification::warning(report.problems(name)).title(title),
                cx,
            );
        } else if occurrences == 0 {
            window.push_notification(Notification::info("Nothing was replaced."), cx);
        }
    }
}
