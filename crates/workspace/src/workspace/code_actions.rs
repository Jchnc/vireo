//! Code actions: the list of fixes and refactorings under the cursor, which Ctrl+. and the
//! lightbulb in the gutter open, and the lightbulb itself, which the language server's answer to
//! a question asked once the cursor has rested lights.

use std::ops::Range;
use std::sync::Arc;
use std::time::Duration;

use vireo_editor_view::{CodeActionItem, EditorView, Fix, LightbulbKind};
use vireo_lsp::{LanguageServer, LspError, lsp_types};
use vireo_ui::gpui::component::WindowExt as _;
use vireo_ui::gpui::{Context, Entity, EntityId, Window};
use vireo_ui::toast::Toast;

use super::Workspace;

/// How long the cursor rests before the lightbulb asks what can be done where it is, so that
/// moving or typing does not ask at every step.
const BULB_DELAY: Duration = Duration::from_millis(350);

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

    /// Asks what can be done at the cursor of `editor` once it has rested, in place of any
    /// question still waiting, and lights the lightbulb of its line when something can. The bulb
    /// stays as it is until the answer is in, so that it does not blink as the line is typed.
    pub(super) fn schedule_lightbulb(
        &mut self,
        editor: &Entity<EditorView>,
        cx: &mut Context<Self>,
    ) {
        let id = self.doc_id(editor);
        if !self.window_settings.editor.lightbulb {
            self.lsp.bulb_tasks.remove(&id);
            return;
        }
        let editor = editor.clone();
        let task = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(BULB_DELAY).await;
            let asked = this.update(cx, |this, cx| {
                let view = editor.read(cx);
                let (range, version) = (
                    view.editor().selections().newest().range(),
                    view.editor().buffer().version(),
                );
                let head = view.editor().selections().newest().head;
                let line = view.editor().buffer().offset_to_point(head).row;
                let fixes = view.fixes_in(&range).len();
                let request = this
                    .code_actions_request(&editor, &range, cx)
                    .map(|(_, request)| request);
                (line, (range, version), fixes, request)
            });
            let Ok((line, place, fixes, request)) = asked else {
                return;
            };
            let actions = match request {
                Some(request) => request.await.unwrap_or_default(),
                None => Vec::new(),
            };
            let _ = this.update(cx, |this, cx| {
                this.lsp.bulb_tasks.remove(&this.doc_id(&editor));
                editor.update(cx, |view, cx| {
                    // What was asked is not what is under the cursor now: another question is
                    // on its way.
                    let now = (
                        view.editor().selections().newest().range(),
                        view.editor().buffer().version(),
                    );
                    if now == place {
                        view.set_lightbulb(bulb_kind(&actions, fixes).map(|kind| (line, kind)), cx);
                    }
                });
            });
        });
        self.lsp.bulb_tasks.insert(id, task);
    }
}

/// What the lightbulb says of the `actions` the server offered and the `fixes` tasks suggested:
/// a fix when there is a quick fix or a preferred action, a refactoring when there is only
/// other actions, and nothing when there is none.
fn bulb_kind(actions: &[lsp_types::CodeAction], fixes: usize) -> Option<LightbulbKind> {
    let mut offered = actions.iter().filter(|action| action.disabled.is_none());
    let first = offered.next();
    if fixes > 0 || first.is_some_and(is_fix) || offered.any(is_fix) {
        Some(LightbulbKind::Fix)
    } else {
        first.map(|_| LightbulbKind::Refactor)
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

/// Whether `action` is what the lightbulb calls a fix.
fn is_fix(action: &lsp_types::CodeAction) -> bool {
    is_preferred(action) || is_quick_fix(action)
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

    fn action(
        kind: Option<&'static str>,
        preferred: bool,
        disabled: bool,
    ) -> lsp_types::CodeAction {
        lsp_types::CodeAction {
            title: "an action".into(),
            kind: kind.map(lsp_types::CodeActionKind::new),
            is_preferred: preferred.then_some(true),
            disabled: disabled.then(|| lsp_types::CodeActionDisabled {
                reason: "no".into(),
            }),
            ..lsp_types::CodeAction::default()
        }
    }

    #[test]
    fn the_bulb_is_lit_by_what_can_be_done() {
        assert_eq!(bulb_kind(&[], 0), None);
        let refactor = action(Some("refactor.extract"), false, false);
        assert_eq!(
            bulb_kind(std::slice::from_ref(&refactor), 0),
            Some(LightbulbKind::Refactor)
        );
        let fix = action(Some("quickfix"), false, false);
        assert_eq!(
            bulb_kind(&[refactor.clone(), fix], 0),
            Some(LightbulbKind::Fix)
        );
        // The action the server prefers is a fix whatever its kind.
        let preferred = action(None, true, false);
        assert_eq!(
            bulb_kind(&[refactor, preferred], 0),
            Some(LightbulbKind::Fix)
        );
    }

    #[test]
    fn the_fixes_of_tasks_light_the_bulb_without_a_server() {
        assert_eq!(bulb_kind(&[], 1), Some(LightbulbKind::Fix));
    }

    #[test]
    fn an_action_that_cannot_be_done_lights_nothing() {
        let off = action(Some("quickfix"), true, true);
        assert_eq!(bulb_kind(&[off], 0), None);
    }

    #[test]
    fn kinds_are_named_by_their_first_part() {
        assert_eq!(kind_label("quickfix"), "quick fix");
        assert_eq!(kind_label("refactor.extract.function"), "refactor");
        assert_eq!(kind_label("source.organizeImports"), "source");
        assert_eq!(kind_label("other"), "");
    }
}
