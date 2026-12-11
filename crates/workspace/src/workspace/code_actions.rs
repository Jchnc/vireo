//! Code actions: the list of fixes and refactorings under the cursor, which Ctrl+. and the
//! lightbulb in the gutter open, and the lightbulb itself, which the language server's answer to
//! a question asked once the cursor has rested lights.

use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use serde_json::Value;
use vireo_editor_core::Edit;
use vireo_editor_view::{CodeActionItem, EditorView, Fix, LightbulbKind};
use vireo_extensions::{FileEdits, Permission, Provided, ProviderKind, Query};
use vireo_lsp::{LanguageServer, LspError, lsp_types};
use vireo_ui::gpui::component::WindowExt as _;
use vireo_ui::gpui::{Context, Entity, EntityId, Window};
use vireo_ui::toast::Toast;

use super::Workspace;
use super::ext_language::{Answer as Reply, GRACE, Round, offset_at, position_at};
use super::extension_edits::EditRequest;
use super::extension_requests::command_context;
use crate::extensions;
use crate::roots::lexical;

/// How long the cursor rests before the lightbulb asks what can be done where it is, so that
/// moving or typing does not ask at every step.
const BULB_DELAY: Duration = Duration::from_millis(350);

/// An action a provider of an extension offered, in the terms of the document it was asked
/// about.
pub(super) struct ProvidedAction {
    /// Id of the extension that offered it.
    extension: String,
    title: String,
    kind: String,
    preferred: bool,
    /// The edits, as byte ranges of the text at buffer `version`.
    edits: Vec<Edit>,
    /// Edits to other files, as the extension gave them.
    files: Vec<FileEdits>,
    version: u64,
    /// The command of the extension to run after the edits, with what it gets as `ctx.args`.
    command: Option<(String, Option<Value>)>,
}

impl ProvidedAction {
    /// Whether the lightbulb calls it a fix.
    fn is_fix(&self) -> bool {
        self.preferred || self.kind.starts_with("quickfix")
    }
}

/// The actions in the list under the cursor of an editor, until one is chosen.
pub(super) struct Offered {
    editor: EntityId,
    actions: Vec<lsp_types::CodeAction>,
    fixes: Vec<Fix>,
    provided: Vec<ProvidedAction>,
    server: Option<Arc<LanguageServer>>,
}

/// What providers offered, as actions of the document `editor` shows now. Edits are placed on the
/// text they were asked about.
fn provided_actions(answers: Vec<Reply>, rope: &ropey::Rope, version: u64) -> Vec<ProvidedAction> {
    answers
        .into_iter()
        .filter_map(|answer| match answer.provided {
            Provided::Actions(actions) => Some((answer.extension, actions)),
            _ => None,
        })
        .flat_map(|(extension, actions)| {
            actions
                .into_iter()
                .map(move |action| (extension.clone(), action))
        })
        .map(|(extension, action)| ProvidedAction {
            extension,
            files: action.files,
            title: action.title,
            kind: action.kind,
            preferred: action.preferred,
            edits: action
                .edits
                .iter()
                .map(|edit| Edit {
                    range: offset_at(rope, edit.start)..offset_at(rope, edit.end),
                    text: edit.text.clone(),
                })
                .collect(),
            version,
            command: action.command.map(|command| (command, action.args)),
        })
        .collect()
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
        let round = Self::ask_code_actions(editor, &range, cx);
        let Some((server, request)) = self.code_actions_request(editor, &range, cx) else {
            let Some((round, rope, version)) = round else {
                if fixes.is_empty() {
                    window.push_notification(
                        Toast::warning("No language server offers actions for this file."),
                        cx,
                    );
                } else {
                    self.offer_code_actions(Vec::new(), fixes, Vec::new(), None, editor, cx);
                }
                return;
            };
            let editor = editor.clone();
            cx.spawn_in(window, async move |this, cx| {
                let collected = round.collect(None, cx.background_executor()).await;
                let _ = this.update_in(cx, |this, window, cx| {
                    let provided = provided_actions(collected.into_answers(cx), &rope, version);
                    this.offer_or_say_none(Vec::new(), fixes, provided, None, &editor, window, cx);
                });
            })
            .detach();
            return;
        };
        let editor = editor.clone();
        cx.spawn_in(window, async move |this, cx| {
            let actions = request.await.unwrap_or_default();
            let (round, text) = match round {
                Some((round, rope, version)) => (Some(round), Some((rope, version))),
                None => (None, None),
            };
            let collected = Round::gather(round, Some(GRACE), cx.background_executor()).await;
            let _ = this.update_in(cx, |this, window, cx| {
                let provided = text.map_or_else(Vec::new, |(rope, version)| {
                    provided_actions(collected.into_answers(cx), &rope, version)
                });
                this.offer_or_say_none(actions, fixes, provided, Some(server), &editor, window, cx);
            });
        })
        .detach();
    }

    /// Asks the code action providers of extensions about `range` of `editor`, with the text
    /// and the buffer version the answer is placed on.
    fn ask_code_actions(
        editor: &Entity<EditorView>,
        range: &Range<usize>,
        cx: &mut Context<Self>,
    ) -> Option<(Round, ropey::Rope, u64)> {
        let (rope, version) = {
            let buffer = editor.read(cx).editor().buffer();
            (buffer.rope().clone(), buffer.version())
        };
        let query = Query::Range {
            from: position_at(&rope, range.start),
            to: position_at(&rope, range.end),
        };
        let round = Round::ask(ProviderKind::CodeActions, editor, (query, None), cx)?;
        Some((round, rope, version))
    }

    /// Lists what was offered, or says that nothing was.
    #[expect(
        clippy::too_many_arguments,
        reason = "what was offered, and where to show it"
    )]
    fn offer_or_say_none(
        &mut self,
        actions: Answer,
        fixes: Vec<Fix>,
        provided: Vec<ProvidedAction>,
        server: Option<Arc<LanguageServer>>,
        editor: &Entity<EditorView>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if actions.is_empty() && fixes.is_empty() && provided.is_empty() {
            window.push_notification(Toast::info("No code actions available here."), cx);
        } else {
            self.offer_code_actions(actions, fixes, provided, server, editor, cx);
        }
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
        provided: Vec<ProvidedAction>,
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
            .chain(provided.iter().map(|action| CodeActionItem {
                title: action.title.clone(),
                kind: kind_label(&action.kind).to_owned(),
            }))
            .collect();
        self.lsp.offered = Some(Offered {
            editor: editor.entity_id(),
            actions,
            fixes,
            provided,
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
            mut provided,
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
        if let Some(position) = index.checked_sub(actions.len() + fixes.len())
            && position < provided.len()
        {
            let action = provided.swap_remove(position);
            self.run_provided_action(editor, action, window, cx);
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

    /// Makes the edits of an action a provider offered, as one undo step, and runs its command.
    fn run_provided_action(
        &mut self,
        editor: &Entity<EditorView>,
        action: ProvidedAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Other files are changed only by an extension that may, and the person sees how.
        if !action.files.is_empty()
            && !extensions::has_permission(&action.extension, Permission::FilesWrite, cx)
        {
            let name = extensions::extension_name_of(&action.extension, cx);
            window.push_notification(
                Toast::error(format!(
                    "{name} needs the files:write permission to change other files."
                )),
                cx,
            );
            return;
        }
        if !action.edits.is_empty() {
            let applied = editor.update(cx, |view, cx| {
                view.editor().buffer().version() == action.version
                    && view.apply_edits(action.edits, window, cx)
            });
            if !applied {
                window.push_notification(
                    Toast::warning("The text changed since this action was offered."),
                    cx,
                );
                return;
            }
        }
        if !action.files.is_empty() {
            let current = editor.read(cx).path().map(Path::to_path_buf);
            let roots: Vec<PathBuf> = self
                .projects
                .iter()
                .map(|project| project.root.clone())
                .collect();
            let (files, skipped) = action_files(action.files, current.as_deref(), &roots);
            self.apply_extension_edits(
                EditRequest {
                    title: Some(action.title),
                    preview: true,
                    files,
                    extension: None,
                    skipped,
                    token: None,
                },
                window,
                cx,
            );
        }
        if let Some((command, args)) = action.command {
            let context = command_context(editor, cx);
            if let Err(message) = extensions::run_command_with(&command, args, context, cx) {
                window.push_notification(Toast::error(message), cx);
            }
        }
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
                let round = Self::ask_code_actions(&editor, &range, cx);
                (line, (range, version), fixes, (request, round))
            });
            let Ok((line, place, fixes, (request, round))) = asked else {
                return;
            };
            let actions = match request {
                Some(request) => request.await.unwrap_or_default(),
                None => Vec::new(),
            };
            let (round, text) = match round {
                Some((round, rope, version)) => (Some(round), Some((rope, version))),
                None => (None, None),
            };
            let collected = Round::gather(round, Some(GRACE), cx.background_executor()).await;
            let _ = this.update(cx, |this, cx| {
                this.lsp.bulb_tasks.remove(&this.doc_id(&editor));
                let provided = text.map_or_else(Vec::new, |(rope, version)| {
                    provided_actions(collected.into_answers(cx), &rope, version)
                });
                editor.update(cx, |view, cx| {
                    // What was asked is not what is under the cursor now: another question is
                    // on its way.
                    let now = (
                        view.editor().selections().newest().range(),
                        view.editor().buffer().version(),
                    );
                    if now == place {
                        let kind = bulb_kind(&actions, fixes, &provided);
                        view.set_lightbulb(kind.map(|kind| (line, kind)), cx);
                    }
                });
            });
        });
        self.lsp.bulb_tasks.insert(id, task);
    }
}

/// The files of an action as the edit machinery takes them, and those left out with the reason.
/// A relative path is of the first open folder; a path must lie in an open folder, and the
/// document the action was asked for is changed with `edits`, not here.
fn action_files(
    files: Vec<FileEdits>,
    current: Option<&Path>,
    roots: &[PathBuf],
) -> (Vec<FileEdits>, Vec<(PathBuf, String)>) {
    let mut kept = Vec::new();
    let mut skipped = Vec::new();
    for file in files {
        let mut path = PathBuf::from(&file.path);
        if path.is_relative()
            && let Some(root) = roots.first()
        {
            path = root.join(path);
        }
        // A `..` would let a path that starts in a folder end up outside it.
        let path = lexical(&path);
        if Some(path.as_path()) == current {
            skipped.push((
                path,
                "the document itself is changed with `edits`".to_owned(),
            ));
        } else if !roots.iter().any(|root| path.starts_with(root)) {
            skipped.push((path, "it is outside the open folders".to_owned()));
        } else {
            kept.push(FileEdits {
                path: path.display().to_string(),
                edits: file.edits,
            });
        }
    }
    (kept, skipped)
}

/// What the lightbulb says of the `actions` the server offered and the `fixes` tasks suggested:
/// a fix when there is a quick fix or a preferred action, a refactoring when there is only
/// other actions, and nothing when there is none.
fn bulb_kind(
    actions: &[lsp_types::CodeAction],
    fixes: usize,
    provided: &[ProvidedAction],
) -> Option<LightbulbKind> {
    let mut offered = actions.iter().filter(|action| action.disabled.is_none());
    let first = offered.next();
    if fixes > 0
        || first.is_some_and(is_fix)
        || offered.any(is_fix)
        || provided.iter().any(ProvidedAction::is_fix)
    {
        Some(LightbulbKind::Fix)
    } else {
        first
            .map(|_| LightbulbKind::Refactor)
            .or_else(|| (!provided.is_empty()).then_some(LightbulbKind::Refactor))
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
        assert_eq!(bulb_kind(&[], 0, &[]), None);
        let refactor = action(Some("refactor.extract"), false, false);
        assert_eq!(
            bulb_kind(std::slice::from_ref(&refactor), 0, &[]),
            Some(LightbulbKind::Refactor)
        );
        let fix = action(Some("quickfix"), false, false);
        assert_eq!(
            bulb_kind(&[refactor.clone(), fix], 0, &[]),
            Some(LightbulbKind::Fix)
        );
        // The action the server prefers is a fix whatever its kind.
        let preferred = action(None, true, false);
        assert_eq!(
            bulb_kind(&[refactor, preferred], 0, &[]),
            Some(LightbulbKind::Fix)
        );
    }

    fn provided(kind: &str, preferred: bool) -> ProvidedAction {
        ProvidedAction {
            extension: "a.b".into(),
            files: Vec::new(),
            title: "Do".into(),
            kind: kind.into(),
            preferred,
            edits: Vec::new(),
            version: 1,
            command: None,
        }
    }

    #[test]
    fn what_a_provider_offers_lights_the_bulb_by_its_kind() {
        let fix = [provided("quickfix", false)];
        assert_eq!(bulb_kind(&[], 0, &fix), Some(LightbulbKind::Fix));
        let preferred = [provided("refactor", true)];
        assert_eq!(bulb_kind(&[], 0, &preferred), Some(LightbulbKind::Fix));
        let refactor = [provided("refactor.extract", false)];
        assert_eq!(bulb_kind(&[], 0, &refactor), Some(LightbulbKind::Refactor));
    }

    #[test]
    fn provided_actions_are_placed_on_the_text_they_were_asked_about() {
        let rope = ropey::Rope::from_str(
            "a
bé c
",
        );
        let answer = Reply {
            extension: "a.b".to_owned(),
            provided: Provided::Actions(vec![vireo_extensions::CodeAction {
                title: "Fix".to_owned(),
                kind: "quickfix".to_owned(),
                files: Vec::new(),
                edits: vec![vireo_extensions::TextEdit {
                    start: vireo_extensions::Position::new(1, 2),
                    end: vireo_extensions::Position::new(1, 3),
                    text: "_".to_owned(),
                }],
                command: Some("a.b.run".to_owned()),
                args: None,
                preferred: false,
            }]),
        };
        let actions = provided_actions(vec![answer], &rope, 7);
        assert_eq!(actions[0].edits[0].range, 5..6);
        assert_eq!(actions[0].version, 7);
        assert!(actions[0].is_fix());
        assert_eq!(
            actions[0].command.as_ref().map(|c| c.0.as_str()),
            Some("a.b.run")
        );
    }

    #[test]
    fn the_files_of_an_action_are_of_the_open_folders_and_never_the_document() {
        let roots = [PathBuf::from("/work/app")];
        let file = |path: &str| FileEdits {
            path: path.to_owned(),
            edits: Vec::new(),
        };
        let (kept, skipped) = action_files(
            vec![
                file("src/lib.rs"),
                file("/work/app/src/main.rs"),
                file("/elsewhere/x.rs"),
                file("../../elsewhere/x.rs"),
                file("src/../../../.bashrc"),
                file("/work/app/src/../lib/ok.rs"),
                file("/work/app/src/current.rs"),
            ],
            Some(Path::new("/work/app/src/current.rs")),
            &roots,
        );
        let kept: Vec<_> = kept.iter().map(|file| Path::new(&file.path)).collect();
        assert_eq!(
            kept,
            [
                Path::new("/work/app/src/lib.rs"),
                Path::new("/work/app/src/main.rs"),
                Path::new("/work/app/lib/ok.rs"),
            ]
        );
        // A `..` is taken out before the folder is looked at: those that climb out are left out.
        assert_eq!(skipped.len(), 4);
        assert!(skipped[0].1.contains("outside"), "{skipped:?}");
        assert_eq!(skipped[0].0, Path::new("/elsewhere/x.rs"));
        assert_eq!(skipped[1].0, Path::new("/elsewhere/x.rs"));
        assert_eq!(skipped[2].0, Path::new("/.bashrc"));
        assert!(skipped[3].1.contains("`edits`"), "{skipped:?}");
    }

    #[test]
    fn the_fixes_of_tasks_light_the_bulb_without_a_server() {
        assert_eq!(bulb_kind(&[], 1, &[]), Some(LightbulbKind::Fix));
    }

    #[test]
    fn an_action_that_cannot_be_done_lights_nothing() {
        let off = action(Some("quickfix"), true, true);
        assert_eq!(bulb_kind(&[off], 0, &[]), None);
    }

    #[test]
    fn kinds_are_named_by_their_first_part() {
        assert_eq!(kind_label("quickfix"), "quick fix");
        assert_eq!(kind_label("refactor.extract.function"), "refactor");
        assert_eq!(kind_label("source.organizeImports"), "source");
        assert_eq!(kind_label("other"), "");
    }
}
