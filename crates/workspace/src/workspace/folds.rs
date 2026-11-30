//! Folding ranges from language servers: when they are asked for and how
//! the answers reach the editors.
//!
//! Requests wait for edits to settle, and a newer request for an editor
//! replaces the pending one. Answers are placed on the text the server had
//! when it was asked, which the view then moves along through later edits.
//! Documents without such a server fold by their syntax or indentation.

use std::time::Duration;

use vireo_editor_view::{EditorView, FoldKind, FoldRange};
use vireo_extensions::{Provided, ProviderKind, Query};
use vireo_ui::gpui::{Context, Entity, Window};

use super::Workspace;
use super::ext_language::{Answer, GRACE, Round, providers_for};
use super::lsp::ServerKey;

/// The ranges of a response as the editor takes them.
fn editor_ranges(ranges: Vec<vireo_lsp::FoldingRange>) -> Vec<FoldRange> {
    ranges
        .into_iter()
        .map(|range| FoldRange {
            start: range.start_line,
            end: range.end_line,
            kind: match range.kind {
                vireo_lsp::FoldingKind::Comment => FoldKind::Comment,
                vireo_lsp::FoldingKind::Imports => FoldKind::Imports,
                vireo_lsp::FoldingKind::Region => FoldKind::Region,
                vireo_lsp::FoldingKind::Other => FoldKind::Other,
            },
        })
        .collect()
}

/// The ranges providers of extensions gave.
fn provided_ranges(answers: Vec<Answer>) -> Vec<FoldRange> {
    answers
        .into_iter()
        .filter_map(|answer| match answer.provided {
            Provided::Folds(folds) => Some(folds),
            _ => None,
        })
        .flatten()
        .map(|fold| FoldRange {
            start: fold.start as usize,
            end: fold.end as usize,
            kind: FoldKind::Other,
        })
        .collect()
}

impl Workspace {
    /// Asks the server of `editor`'s document, and the providers of extensions, for folding ranges after
    /// `delay`, in place of any request still waiting.
    pub(super) fn schedule_fold_ranges(
        &mut self,
        editor: &Entity<EditorView>,
        delay: Duration,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let id = self.doc_id(editor);
        let config = &self.window_settings.editor;
        let wanted = config.folding || config.sticky_scroll;
        if !wanted
            || (self.document_language(editor).is_none()
                && providers_for(ProviderKind::Folding, editor, cx).is_empty())
        {
            self.fold_tasks.remove(&id);
            // What providers folded goes with them.
            if self.ext_language.note_folds(id, false) {
                editor.update(cx, EditorView::clear_fold_ranges);
            }
            return;
        }
        let editor = editor.clone();
        let task = cx.spawn_in(window, async move |this, cx| {
            if !delay.is_zero() {
                cx.background_executor().timer(delay).await;
            }
            let asked = this.update_in(cx, |this, _, cx| {
                // The server must have the text the ranges are asked for.
                this.lsp_changed(&editor, cx);
                let version = editor.read(cx).editor().buffer().version();
                let served = this
                    .document_server(&editor)
                    .filter(|(_, server)| server.supports_folding_ranges())
                    .map(|(path, server)| server.folding_ranges(&path));
                let round = Round::ask(ProviderKind::Folding, &editor, (Query::Document, None), cx);
                (served, round, version)
            });
            let Ok((served, round, version)) = asked else {
                return;
            };
            if served.is_none() && round.is_none() {
                return;
            }
            let grace = served.is_some().then_some(GRACE);
            let mut ranges = match served {
                Some(request) => request.await.map(editor_ranges).unwrap_or_default(),
                None => Vec::new(),
            };
            let collected = Round::gather(round, grace, cx.background_executor()).await;
            let _ = this.update_in(cx, |this, _, cx| {
                let provided = provided_ranges(collected.into_answers(cx));
                this.ext_language
                    .note_folds(this.doc_id(&editor), !provided.is_empty());
                ranges.extend(provided);
                this.fold_tasks.remove(&this.doc_id(&editor));
                editor.update(cx, |view, cx| view.set_fold_ranges(version, ranges, cx));
            });
        });
        self.fold_tasks.insert(id, task);
    }

    /// Asks again for the folding ranges of every open document of
    /// the server `key`.
    pub(super) fn refresh_fold_ranges(
        &mut self,
        key: &ServerKey,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        for editor in self.editors_of(key) {
            self.schedule_fold_ranges(&editor, Duration::ZERO, window, cx);
        }
    }

    /// Takes the server's ranges off the documents of the server `key`, whose
    /// server is gone; they fold by their syntax again.
    pub(super) fn clear_fold_ranges_of(&mut self, key: &ServerKey, cx: &mut Context<Self>) {
        for editor in self.editors_of(key) {
            self.fold_tasks.remove(&self.doc_id(&editor));
            editor.update(cx, EditorView::clear_fold_ranges);
        }
    }

    /// Asks every open document again, once folding was turned on or the
    /// settings changed.
    pub(super) fn apply_folding(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let editors: Vec<_> = self.hosts().cloned().collect();
        for editor in &editors {
            self.schedule_fold_ranges(editor, Duration::ZERO, window, cx);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ranges_keep_their_lines_and_kinds() {
        let ranges = editor_ranges(vec![
            vireo_lsp::FoldingRange {
                start_line: 2,
                end_line: 9,
                kind: vireo_lsp::FoldingKind::Imports,
            },
            vireo_lsp::FoldingRange {
                start_line: 4,
                end_line: 5,
                kind: vireo_lsp::FoldingKind::Other,
            },
        ]);
        assert_eq!(
            ranges,
            [
                FoldRange {
                    start: 2,
                    end: 9,
                    kind: FoldKind::Imports
                },
                FoldRange {
                    start: 4,
                    end: 5,
                    kind: FoldKind::Other
                },
            ]
        );
    }
}
