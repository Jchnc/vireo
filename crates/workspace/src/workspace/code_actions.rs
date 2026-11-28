//! Code actions: the list of fixes and refactorings under the cursor, which Ctrl+. offers.

use std::ops::Range;
use std::sync::Arc;

use vireo_editor_view::{CodeActionItem, EditorView, Fix};
use vireo_lsp::{LanguageServer, LspError, lsp_types};
use vireo_ui::gpui::component::WindowExt as _;
use vireo_ui::gpui::{Context, Entity, EntityId, Window};
use vireo_ui::toast::Toast;

use super::Workspace;

/// The actions in the list under the cursor of an editor, until one is chosen.
pub(super) struct Offered {
    editor: EntityId,
    actions: Vec<lsp_types::CodeAction>,
    fixes: Vec<Fix>,
    server: Option<Arc<LanguageServer>>,
}

/// The server's answer to a question about the actions in a range.
type Answer = Vec<lsp_types::CodeAction>;

impl Workspace {
    /// Offers the fixes and refactorings for `range` of `editor`: the language server's, and the
    /// fixes that tasks suggested.
    pub(super) fn lsp_code_actions(
        &mut self,
        editor: &Entity<EditorView>,
        range: Range<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Tasks suggest fixes of their own, which need no language server.
        let fixes = editor.read(cx).fixes_in(&range);
        let Some((server, request)) = self.code_actions_request(editor, &range, cx) else {
            if fixes.is_empty() {
                window.push_notification(
                    Toast::warning("No language server offers actions for this file."),
                    cx,
                );
            } else {
                self.offer_code_actions(Vec::new(), fixes, None, editor, cx);
            }
            return;
        };
        let editor = editor.clone();
        cx.spawn_in(window, async move |this, cx| {
            let actions = request.await.unwrap_or_default();
            let _ = this.update_in(cx, |this, window, cx| {
                if actions.is_empty() && fixes.is_empty() {
                    window.push_notification(Toast::info("No code actions available here."), cx);
                } else {
                    this.offer_code_actions(actions, fixes, Some(server), &editor, cx);
                }
            });
        })
        .detach();
    }

    /// Asks the server of `editor`'s document for the actions in `range`, given the diagnostics
    /// on its lines; `None` when no server has the document. The server has the text first.
    fn code_actions_request(
        &mut self,
        editor: &Entity<EditorView>,
        range: &Range<usize>,
        cx: &mut Context<Self>,
    ) -> Option<(
        Arc<LanguageServer>,
        impl Future<Output = Result<Answer, LspError>> + Send + use<>,
    )> {
        self.lsp_changed(editor, cx);
        let (path, server) = self.document_server(editor)?;
        let buffer = editor.read(cx).editor().buffer();
        let (from, to) = (
            buffer.offset_to_point(range.start),
            buffer.offset_to_point(range.end),
        );
        // The diagnostics on the selected lines tell the server what to fix.
        let rows = from.row..=to.row;
        let diagnostics: Vec<lsp_types::Diagnostic> = self
            .lsp
            .raw_diagnostics
            .get(&path)
            .map(|all| {
                all.iter()
                    .filter(|d| {
                        let (start, end) = (d.range.start.line as usize, d.range.end.line as usize);
                        start <= *rows.end() && *rows.start() <= end
                    })
                    .cloned()
                    .collect()
            })
            .unwrap_or_default();
        let request = server.code_actions(&path, buffer.rope(), from..to, diagnostics);
        Some((server, request))
    }

    /// Lists what the language server offered and the fixes tasks suggested under the cursor of
    /// `editor`, preferred fixes first, then quick fixes, then the rest.
    fn offer_code_actions(
        &mut self,
        mut actions: Answer,
        fixes: Vec<Fix>,
        server: Option<Arc<LanguageServer>>,
        editor: &Entity<EditorView>,
        cx: &mut Context<Self>,
    ) {
        actions.retain(|action| action.disabled.is_none());
        actions.sort_by_key(|action| (!is_preferred(action), !is_quick_fix(action)));
        let items: Vec<CodeActionItem> = actions
            .iter()
            .map(|action| CodeActionItem {
                title: action.title.clone(),
                kind: action
                    .kind
                    .as_ref()
                    .map(|kind| kind_label(kind.as_str()))
                    .unwrap_or_default()
                    .to_owned(),
            })
            .chain(fixes.iter().map(|fix| CodeActionItem {
                title: fix.title.clone(),
                kind: "quick fix".to_owned(),
            }))
            .collect();
        self.lsp.offered = Some(Offered {
            editor: editor.entity_id(),
            actions,
            fixes,
            server,
        });
        editor.update(cx, |view, cx| view.show_code_actions(items, cx));
    }

    /// Carries out the entry `index` of the list that `editor` showed.
    pub(super) fn code_action_chosen(
        &mut self,
        editor: &Entity<EditorView>,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(offered) = self.lsp.offered.take() else {
            return;
        };
        if offered.editor != editor.entity_id() {
            return;
        }
        let Offered {
            mut actions,
            fixes,
            server,
            ..
        } = offered;
        if let Some(fix) = index
            .checked_sub(actions.len())
            .and_then(|index| fixes.get(index))
        {
            editor.update(cx, |view, cx| view.apply_fix(fix, window, cx));
            return;
        }
        if index >= actions.len() {
            return;
        }
        let action = actions.swap_remove(index);
        let Some(server) = server else {
            return;
        };
        let encoding = server.position_encoding();
        let resolve = (action.edit.is_none() && action.data.is_some())
            .then(|| server.resolve_code_action(action.clone()));
        cx.spawn_in(window, async move |this, cx| {
            let action = match resolve {
                Some(request) => request.await.unwrap_or(action),
                None => action,
            };
            let command = action.command.clone();
            let _ = this.update_in(cx, |this, window, cx| {
                if let Some(edit) = action.edit
                    && let Err(err) =
                        this.apply_workspace_edit(vireo_lsp::file_edits(edit), encoding, window, cx)
                {
                    window.push_notification(Toast::error(err), cx);
                }
            });
            if let Some(command) = command {
                let _ = server.execute_command(command).await;
            }
        })
        .detach();
    }
}

/// Whether the server prefers `action` over the others that fix the same.
fn is_preferred(action: &lsp_types::CodeAction) -> bool {
    action.is_preferred.unwrap_or(false)
}

fn is_quick_fix(action: &lsp_types::CodeAction) -> bool {
    action
        .kind
        .as_ref()
        .is_some_and(|kind| kind.as_str().starts_with("quickfix"))
}

/// A short name for a code action kind, shown beside its title.
fn kind_label(kind: &str) -> &'static str {
    match kind.split('.').next().unwrap_or_default() {
        "quickfix" => "quick fix",
        "refactor" => "refactor",
        "source" => "source",
        _ => "",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kinds_are_named_by_their_first_part() {
        assert_eq!(kind_label("quickfix"), "quick fix");
        assert_eq!(kind_label("refactor.extract.function"), "refactor");
        assert_eq!(kind_label("source.organizeImports"), "source");
        assert_eq!(kind_label("other"), "");
    }
}
