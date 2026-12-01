//! What providers of extensions show inside the editor: the suggestion of text after the cursor,
//! which Tab writes, the code lenses above declarations and the rows scripts leave between lines.
//!
//! A suggestion is asked for when typing pauses, or at once when the person asks with a key, and
//! only of providers that registered for typing; the question is withdrawn as soon as the text or
//! the cursor moves. Lenses are asked for when a document opens and when edits settle.

use std::collections::HashMap;
use std::time::Duration;

use serde_json::Value;
use vireo_editor_view::{
    Block, BlockRow, BlockSegment, BlockSide, BlockTone, CodeLens, EditorEvent, EditorView,
};
use vireo_extensions::{
    Decoration, DecorationKind, Provided, ProviderInfo, ProviderKind, Query, RowsSide, Tone,
};
use vireo_ui::gpui::component::WindowExt as _;
use vireo_ui::gpui::{Context, Entity, EntityId, Task, Window};
use vireo_ui::toast::Toast;

use super::Workspace;
use super::ext_language::{Answer, Round, position_at, providers_for};
use super::extension_requests::command_context;
use crate::extensions;

/// What a click on a lens does: the command of an extension and what it gets as `ctx.args`.
type Click = (String, Option<Value>);

/// What the window keeps of the suggestions and lenses.
#[derive(Default)]
pub(super) struct Inline {
    /// The question for a suggestion, for each document, while it waits or is answered.
    suggestions: HashMap<EntityId, Task<()>>,
    /// The question for lenses, for each document.
    lens_tasks: HashMap<EntityId, Task<()>>,
    /// What a click does, for each document with lenses: what the lenses of each entry do,
    /// title by title.
    clicks: HashMap<EntityId, Vec<Vec<Option<Click>>>>,
    /// What a click does on the rows an extension left in a document: for each document and
    /// extension, the clickable pieces of each block, in order.
    row_clicks: HashMap<(EntityId, String), Vec<Vec<Click>>>,
}

/// The block rows among `marks`, and what each clickable piece of each block does.
fn rows_of(marks: &[Decoration]) -> (Vec<Block>, Vec<Vec<Click>>) {
    let mut blocks = Vec::new();
    let mut clicks = Vec::new();
    for mark in marks {
        let DecorationKind::Rows { side, rows } = &mark.kind else {
            continue;
        };
        let mut mine = Vec::new();
        let mut shown = Vec::with_capacity(rows.len());
        for row in rows {
            let mut segments = Vec::with_capacity(row.len());
            for piece in row {
                let tone = match piece.tone {
                    Tone::Accent => BlockTone::Accent,
                    Tone::Info => BlockTone::Info,
                    Tone::Success => BlockTone::Success,
                    Tone::Warning => BlockTone::Warning,
                    Tone::Error => BlockTone::Error,
                    Tone::Muted => BlockTone::Muted,
                };
                segments.push(match &piece.command {
                    Some(command) => {
                        mine.push((command.clone(), piece.args.clone()));
                        BlockSegment {
                            action: Some(mine.len() - 1),
                            ..BlockSegment::text(piece.text.clone(), tone)
                        }
                    }
                    None => BlockSegment::text(piece.text.clone(), tone),
                });
            }
            shown.push(BlockRow {
                segments,
                indented: true,
            });
        }
        blocks.push(Block {
            id: clicks.len(),
            line: mark.start.line as usize,
            side: match side {
                RowsSide::Above => BlockSide::Above,
                RowsSide::Below => BlockSide::Below,
            },
            rows: shown,
        });
        clicks.push(mine);
    }
    (blocks, clicks)
}

/// The lenses providers gave, one entry for each line, and what each title does when clicked.
fn lens_entries(answers: Vec<Answer>) -> (Vec<CodeLens>, Vec<Vec<Option<Click>>>) {
    let mut lines: std::collections::BTreeMap<u32, Vec<(String, Option<Click>)>> =
        std::collections::BTreeMap::new();
    for answer in answers {
        if let Provided::Lenses(lenses) = answer.provided {
            for lens in lenses {
                let click = lens.command.map(|command| (command, lens.args));
                lines
                    .entry(lens.line)
                    .or_default()
                    .push((lens.title, click));
            }
        }
    }
    let mut entries = Vec::new();
    let mut clicks = Vec::new();
    for (line, titles) in lines {
        entries.push(CodeLens {
            line: line as usize,
            titles: titles.iter().map(|(title, _)| title.clone()).collect(),
        });
        clicks.push(titles.into_iter().map(|(_, click)| click).collect());
    }
    (entries, clicks)
}

/// The first suggestion among the answers.
fn first_suggestion(answers: Vec<Answer>) -> Option<String> {
    answers
        .into_iter()
        .find_map(|answer| match answer.provided {
            Provided::Inline(Some(text)) => Some(text),
            _ => None,
        })
}

impl Inline {
    /// Forgets what is kept for the document `id`, which is closed.
    pub(super) fn forget(&mut self, id: EntityId) {
        self.suggestions.remove(&id);
        self.lens_tasks.remove(&id);
        self.clicks.remove(&id);
        self.row_clicks.retain(|(document, _), _| *document != id);
    }
}

impl Workspace {
    /// What the editor asks about suggestions and lenses: a suggestion with a key, or what a
    /// click on a lens says. Whether `event` was one of them.
    pub(super) fn inline_event(
        &mut self,
        editor: &Entity<EditorView>,
        event: &EditorEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        match *event {
            EditorEvent::InlineSuggestionRequested => {
                self.schedule_inline_suggestion(editor, false, window, cx);
            }
            EditorEvent::CodeLensClicked { entry, item } => {
                self.code_lens_clicked(editor, (entry, item), window, cx);
            }
            EditorEvent::BlockClicked {
                ref owner,
                block,
                action,
            } => {
                let key = (self.doc_id(editor), owner.to_string());
                let click = self
                    .ext_inline
                    .row_clicks
                    .get(&key)
                    .and_then(|blocks| blocks.get(block))
                    .and_then(|actions| actions.get(action))
                    .cloned();
                if let Some(click) = click {
                    Self::run_click(editor, click, window, cx);
                }
            }
            _ => return false,
        }
        true
    }

    /// Asks for a suggestion at the cursor of `editor`: after `delay` and only of providers that
    /// registered for typing when `automatic`, else at once of every provider. Takes the place of
    /// the question still waiting.
    pub(super) fn schedule_inline_suggestion(
        &mut self,
        editor: &Entity<EditorView>,
        automatic: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let id = self.doc_id(editor);
        let providers: Vec<ProviderInfo> =
            providers_for(ProviderKind::InlineCompletion, editor, cx)
                .into_iter()
                .filter(|provider| provider.typing || !automatic)
                .collect();
        if providers.is_empty() {
            self.ext_inline.suggestions.remove(&id);
            if !automatic {
                window.push_notification(
                    Toast::info("No extension suggests text for this file."),
                    cx,
                );
            }
            return;
        }
        let delay = if automatic {
            providers
                .iter()
                .map(|provider| provider.delay)
                .min()
                .unwrap_or(Duration::ZERO)
        } else {
            Duration::ZERO
        };
        let editor = editor.clone();
        let task = cx.spawn_in(window, async move |this, cx| {
            if !delay.is_zero() {
                cx.background_executor().timer(delay).await;
            }
            let asked = this.update(cx, |_, cx| {
                let view = editor.read(cx);
                let selections = view.editor().selections();
                if selections.len() != 1
                    || !selections.newest().is_empty()
                    || view.completion_open()
                {
                    return None;
                }
                let head = selections.newest().head;
                let buffer = view.editor().buffer();
                let (version, at) = (buffer.version(), position_at(buffer.rope(), head));
                let query = Query::Inline {
                    position: at,
                    automatic,
                };
                let round = Round::ask_providers(providers, &editor, (query, None), cx)?;
                Some((round, version, head))
            });
            let Ok(Some((round, version, head))) = asked else {
                return;
            };
            let collected = round.collect(None, cx.background_executor()).await;
            let _ = this.update(cx, |this, cx| {
                let text = first_suggestion(collected.into_answers(cx));
                this.ext_inline.suggestions.remove(&editor.entity_id());
                editor.update(cx, |view, cx| {
                    // What was asked is not what is here now: another question is on its way.
                    let now = (
                        view.editor().buffer().version(),
                        view.editor().selections().newest().head,
                    );
                    if now == (version, head) {
                        view.set_inline_suggestion(text, cx);
                    }
                });
            });
        });
        self.ext_inline.suggestions.insert(id, task);
    }

    /// The text of `editor` changed: a suggestion shown is gone, and the question for another
    /// is asked again once typing pauses; the lenses are asked for again when edits settle.
    pub(super) fn ext_inline_text_changed(
        &mut self,
        editor: &Entity<EditorView>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if extensions::has_providers(ProviderKind::InlineCompletion, cx) {
            self.schedule_inline_suggestion(editor, true, window, cx);
        }
        self.schedule_code_lens(editor, super::inlays::SETTLE_DELAY, window, cx);
    }

    /// Asks the providers of extensions for the lenses of `editor`'s document after `delay`, in
    /// place of any question still waiting. A document that has no provider has no lenses.
    pub(super) fn schedule_code_lens(
        &mut self,
        editor: &Entity<EditorView>,
        delay: Duration,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let id = self.doc_id(editor);
        if providers_for(ProviderKind::CodeLens, editor, cx).is_empty() {
            self.ext_inline.lens_tasks.remove(&id);
            if self.ext_inline.clicks.remove(&id).is_some() {
                let version = editor.read(cx).editor().buffer().version();
                editor.update(cx, |view, cx| view.set_code_lenses(version, &[], cx));
            }
            return;
        }
        let editor = editor.clone();
        let task = cx.spawn_in(window, async move |this, cx| {
            if !delay.is_zero() {
                cx.background_executor().timer(delay).await;
            }
            let asked = this.update(cx, |_, cx| {
                let version = editor.read(cx).editor().buffer().version();
                let round =
                    Round::ask(ProviderKind::CodeLens, &editor, (Query::Document, None), cx);
                (round, version)
            });
            let Ok((round, version)) = asked else {
                return;
            };
            let collected = Round::gather(round, None, cx.background_executor()).await;
            let _ = this.update(cx, |this, cx| {
                let (lenses, clicks) = lens_entries(collected.into_answers(cx));
                this.ext_inline.lens_tasks.remove(&editor.entity_id());
                this.ext_inline.clicks.insert(editor.entity_id(), clicks);
                editor.update(cx, |view, cx| view.set_code_lenses(version, &lenses, cx));
            });
        });
        self.ext_inline.lens_tasks.insert(id, task);
    }

    /// Does what the lens title `item` of entry `entry` of `editor` says: runs its command.
    fn code_lens_clicked(
        &mut self,
        editor: &Entity<EditorView>,
        (entry, item): (usize, usize),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let click = self
            .ext_inline
            .clicks
            .get(&self.doc_id(editor))
            .and_then(|entries| entries.get(entry))
            .and_then(|titles| titles.get(item))
            .cloned()
            .flatten();
        if let Some(click) = click {
            Self::run_click(editor, click, window, cx);
        }
    }

    /// Runs the command a click on a lens or a row asks for.
    fn run_click(
        editor: &Entity<EditorView>,
        (command, args): Click,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let context = command_context(editor, cx);
        if let Err(message) = extensions::run_command_with(&command, args, context, cx) {
            window.push_notification(Toast::error(message), cx);
        }
    }

    /// Shows the rows among `marks`, which `owner` set for the document of `editor`, between
    /// its lines in place of the rows it showed.
    pub(super) fn draw_extension_rows(
        &mut self,
        editor: &Entity<EditorView>,
        owner: &str,
        marks: &[Decoration],
        cx: &mut Context<Self>,
    ) {
        let (blocks, clicks) = rows_of(marks);
        let key = (editor.entity_id(), owner.to_owned());
        if clicks.is_empty() {
            self.ext_inline.row_clicks.remove(&key);
        } else {
            self.ext_inline.row_clicks.insert(key, clicks);
        }
        editor.update(cx, |view, cx| {
            let version = view.editor().buffer().version();
            view.set_blocks(owner.to_owned().into(), version, blocks, cx);
        });
    }

    /// Takes the rows of `owner` away from every document.
    pub(super) fn clear_extension_rows(&mut self, owner: &str, cx: &mut Context<Self>) {
        self.ext_inline
            .row_clicks
            .retain(|(_, name), _| name != owner);
        let owner = owner.to_owned().into();
        for editor in self.items.iter().map(|item| item.editor.clone()) {
            editor.update(cx, |view, cx| view.clear_blocks(&owner, cx));
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;
    use vireo_extensions::Lens;

    use super::*;

    fn lens(line: u32, title: &str, command: Option<&str>) -> Lens {
        Lens {
            line,
            title: title.to_owned(),
            command: command.map(str::to_owned),
            args: Some(json!({ "line": line })),
        }
    }

    #[test]
    fn lenses_of_one_line_are_one_entry_with_a_click_for_each_title() {
        let answers = vec![
            Answer {
                extension: "a.b".to_owned(),
                provided: Provided::Lenses(vec![
                    lens(4, "2 uses", None),
                    lens(1, "Run", Some("a.run")),
                ]),
            },
            Answer {
                extension: "a.b".to_owned(),
                provided: Provided::Lenses(vec![lens(4, "Docs", Some("a.docs"))]),
            },
        ];
        let (entries, clicks) = lens_entries(answers);
        assert_eq!(
            entries,
            [
                CodeLens {
                    line: 1,
                    titles: vec!["Run".to_owned()]
                },
                CodeLens {
                    line: 4,
                    titles: vec!["2 uses".to_owned(), "Docs".to_owned()]
                },
            ]
        );
        assert_eq!(clicks[0][0].as_ref().map(|c| c.0.as_str()), Some("a.run"));
        assert_eq!(clicks[1][0], None);
        assert_eq!(clicks[1][1].as_ref().map(|c| c.0.as_str()), Some("a.docs"));
    }

    #[test]
    fn the_first_suggestion_wins() {
        let answers = vec![
            Answer {
                extension: "a.b".to_owned(),
                provided: Provided::Inline(None),
            },
            Answer {
                extension: "a.b".to_owned(),
                provided: Provided::Inline(Some("one".to_owned())),
            },
            Answer {
                extension: "a.b".to_owned(),
                provided: Provided::Inline(Some("two".to_owned())),
            },
        ];
        assert_eq!(first_suggestion(answers).as_deref(), Some("one"));
    }
}
