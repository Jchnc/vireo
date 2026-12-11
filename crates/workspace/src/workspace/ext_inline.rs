//! What providers of extensions show inside the editor: the suggestion of text after the cursor,
//! which Tab writes, the code lenses above declarations and the rows scripts leave between lines.
//!
//! A suggestion is asked for when typing pauses, or at once when the person asks with a key, and
//! only of providers that registered for typing; the question is withdrawn as soon as the text or
//! the cursor moves. Lenses are asked for when a document opens and when edits settle.

use std::collections::{HashMap, HashSet};
use std::time::Duration;

use serde_json::Value;
use vireo_editor_view::{
    Block, BlockRow, BlockSegment, BlockSide, BlockTone, CodeLens, EditorEvent, EditorView,
};
use vireo_extensions::{
    Decoration, DecorationKind, Provided, ProviderInfo, ProviderKind, Query, RowsSide, Tone,
    ViewUpdate,
};
use vireo_ui::gpui::component::WindowExt as _;
use vireo_ui::gpui::{
    AnyView, AppContext as _, Context, Entity, EntityId, FocusHandle, Focusable as _, Task, Window,
};
use vireo_ui::toast::Toast;

use super::Workspace;
use super::ext_language::{Answer, Round, position_at, providers_for};
use super::extension_requests::command_context;
use crate::extension_views::{ExtensionView, ViewId};
use crate::extensions;

/// What a click on a lens or a row does: the command of the extension that drew it, and what it
/// gets as `ctx.args`. Only that extension's own commands run, since the arguments are its own.
#[derive(Debug, Clone, PartialEq)]
struct Click {
    extension: String,
    command: String,
    args: Option<Value>,
}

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
    /// The widgets extensions draw in each editor, by the id of the editor and of the view.
    widgets: HashMap<(EntityId, String), Widget>,
    /// The editors, with the extension, whose widgets changed height and wait to be laid out
    /// again, which is done once for all of them.
    due: HashSet<(EntityId, String)>,
    refresh: Option<Task<()>>,
    /// What each widget was last drawn as, by the id of its view, for editors that open after
    /// the extension drew it.
    drawn: HashMap<String, ViewUpdate>,
}

/// A widget of an editor, and the rows it was last given.
struct Widget {
    view: Entity<ExtensionView>,
    rows: usize,
}

/// What stands between the id of an extension and the number in the id of its widgets' views.
const WIDGET_MARK: &str = ".widget#";

/// How tall a row of the editor is, at a zoom of one, as far as widgets guess it before they are
/// measured.
const ROW_GUESS: f32 = 20.0;

/// How long updates of widgets are gathered before the rows they take are set again.
const REFRESH: Duration = Duration::from_millis(16);

/// How many rows a widget is given until it is measured: what its tree is estimated to take, or
/// what its script said, or a few.
fn rows_for(view: &ExtensionView, hint: usize) -> usize {
    match view.widget_height() {
        Some(height) => {
            // A handful of rows, a whole number.
            #[expect(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
            let rows = (height / ROW_GUESS).ceil() as usize;
            rows.max(1)
        }
        None if hint > 0 => hint,
        None => 2,
    }
}

/// A widget as the editor lays it out: its view, the rows to give it for now and what holds the
/// focus when something in it does.
struct Seat {
    view: AnyView,
    rows: usize,
    focus: Option<(FocusHandle, FocusHandle)>,
}

/// The block rows among `marks`, and what each clickable piece of each block does. `widget`
/// gives the seat of a widget, by its id and the rows its script asked for.
fn rows_of(
    owner: &str,
    marks: &[Decoration],
    mut widget: impl FnMut(&str, usize) -> Option<Seat>,
) -> (Vec<Block>, Vec<Vec<Click>>) {
    let mut blocks = Vec::new();
    let mut clicks = Vec::new();
    for mark in marks {
        if let DecorationKind::Widget { side, view, rows } = &mark.kind {
            if let Some(seat) = widget(view, *rows) {
                let block = Block::widget(
                    clicks.len(),
                    mark.start.line as usize,
                    block_side(*side),
                    seat.view,
                    seat.rows,
                );
                blocks.push(match seat.focus {
                    Some((focus, end)) => block.focusable(focus, end),
                    None => block,
                });
                clicks.push(Vec::new());
            }
            continue;
        }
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
                        mine.push(Click {
                            extension: owner.to_owned(),
                            command: command.clone(),
                            args: piece.args.clone(),
                        });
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
        blocks.push(Block::text(
            clicks.len(),
            mark.start.line as usize,
            block_side(*side),
            shown,
        ));
        clicks.push(mine);
    }
    (blocks, clicks)
}

fn block_side(side: RowsSide) -> BlockSide {
    match side {
        RowsSide::Above => BlockSide::Above,
        RowsSide::Below => BlockSide::Below,
    }
}

/// The lenses providers gave, one entry for each line, and what each title does when clicked.
fn lens_entries(answers: Vec<Answer>) -> (Vec<CodeLens>, Vec<Vec<Option<Click>>>) {
    let mut lines: std::collections::BTreeMap<u32, Vec<(String, Option<Click>)>> =
        std::collections::BTreeMap::new();
    for answer in answers {
        let extension = answer.extension;
        if let Provided::Lenses(lenses) = answer.provided {
            for lens in lenses {
                let click = lens.command.map(|command| Click {
                    extension: extension.clone(),
                    command,
                    args: lens.args,
                });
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
        self.widgets.retain(|(document, _), _| *document != id);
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
        click: Click,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let context = command_context(editor, cx);
        let Click {
            extension,
            command,
            args,
        } = click;
        if let Err(message) = extensions::run_own_command(&extension, &command, args, context, cx) {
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
        let (blocks, clicks) = self.widget_blocks(editor, owner, marks, cx);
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

    /// The blocks of `marks`: rows of text and the widgets, whose views are made when the editor
    /// has none yet and dropped when a mark no longer names them.
    fn widget_blocks(
        &mut self,
        editor: &Entity<EditorView>,
        owner: &str,
        marks: &[Decoration],
        cx: &mut Context<Self>,
    ) -> (Vec<Block>, Vec<Vec<Click>>) {
        let id = editor.entity_id();
        let prefix = format!("{owner}{WIDGET_MARK}");
        let wanted: HashSet<&str> = marks
            .iter()
            .filter_map(|mark| match &mark.kind {
                DecorationKind::Widget { view, .. } => Some(view.as_str()),
                _ => None,
            })
            .collect();
        self.ext_inline.widgets.retain(|(document, view), _| {
            *document != id || !view.starts_with(&prefix) || wanted.contains(view.as_str())
        });
        if wanted.is_empty() {
            return rows_of(owner, marks, |_, _| None);
        }
        let home = editor.read(cx).focus_handle(cx);
        let project = self.active_project(cx).map(|project| project.root.clone());
        let owner = owner.to_owned();
        let (widgets, drawn) = (&mut self.ext_inline.widgets, &self.ext_inline.drawn);
        rows_of(&owner, marks, |view, hint| {
            let entry = widgets.entry((id, view.to_owned())).or_insert_with(|| {
                let made = cx.new(|cx| {
                    ExtensionView::new_widget(
                        ViewId::new(view),
                        owner.clone(),
                        project.clone(),
                        home.clone(),
                        cx,
                    )
                });
                if let Some(update) = drawn.get(view) {
                    made.update(cx, |made, cx| made.apply(update, cx));
                }
                Widget {
                    view: made,
                    rows: 0,
                }
            });
            entry.rows = rows_for(entry.view.read(cx), hint);
            Some(Seat {
                view: entry.view.clone().into(),
                rows: entry.rows,
                focus: entry.view.read(cx).widget_focus(),
            })
        })
    }

    /// Takes in what an extension drew of a widget. A widget that is taller or shorter than it
    /// was thought to be is given other rows, once for everything that changed in a moment.
    pub(crate) fn apply_widget_update(&mut self, update: &ViewUpdate, cx: &mut Context<Self>) {
        if !update.view.contains(WIDGET_MARK) {
            return;
        }
        self.ext_inline
            .drawn
            .insert(update.view.clone(), update.clone());
        let mut moved = Vec::new();
        for ((editor, view), widget) in &mut self.ext_inline.widgets {
            if *view != update.view {
                continue;
            }
            widget.view.update(cx, |view, cx| view.apply(update, cx));
            let rows = rows_for(widget.view.read(cx), 0);
            if rows != widget.rows {
                moved.push((*editor, update.extension.clone()));
            }
        }
        if moved.is_empty() {
            return;
        }
        self.ext_inline.due.extend(moved);
        if self.ext_inline.refresh.is_none() {
            self.ext_inline.refresh = Some(cx.spawn(async move |this, cx| {
                cx.background_executor().timer(REFRESH).await;
                this.update(cx, Self::refresh_widget_rows).ok();
            }));
        }
    }

    /// Forgets what was drawn of the widgets of `extension` that no mark of it names any more.
    pub(super) fn prune_widget_updates(&mut self, extension: &str) {
        let prefix = format!("{extension}{WIDGET_MARK}");
        let named: HashSet<&str> = self
            .extensions
            .marks
            .iter()
            .filter(|((owner, _), _)| owner == extension)
            .flat_map(|(_, marks)| marks.iter())
            .filter_map(|mark| match &mark.kind {
                DecorationKind::Widget { view, .. } => Some(view.as_str()),
                _ => None,
            })
            .collect();
        self.ext_inline
            .drawn
            .retain(|view, _| !view.starts_with(&prefix) || named.contains(view.as_str()));
    }

    /// Sets the rows of the editors whose widgets changed height.
    fn refresh_widget_rows(&mut self, cx: &mut Context<Self>) {
        self.ext_inline.refresh = None;
        for (editor, owner) in std::mem::take(&mut self.ext_inline.due) {
            let Some(editor) = self
                .items
                .iter()
                .map(|item| item.editor.clone())
                .find(|candidate| candidate.entity_id() == editor)
            else {
                continue;
            };
            self.draw_extension_marks(&editor, Some(&owner), cx);
        }
    }

    /// Takes the rows of `owner` away from every document.
    pub(super) fn clear_extension_rows(&mut self, owner: &str, cx: &mut Context<Self>) {
        self.ext_inline
            .row_clicks
            .retain(|(_, name), _| name != owner);
        let prefix = format!("{owner}{WIDGET_MARK}");
        self.ext_inline
            .widgets
            .retain(|(_, view), _| !view.starts_with(&prefix));
        self.ext_inline
            .drawn
            .retain(|view, _| !view.starts_with(&prefix));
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
        assert_eq!(
            clicks[0][0].as_ref().map(|c| c.command.as_str()),
            Some("a.run")
        );
        assert_eq!(clicks[1][0], None);
        assert_eq!(
            clicks[1][1].as_ref().map(|c| c.command.as_str()),
            Some("a.docs")
        );
        assert!(
            clicks
                .iter()
                .flatten()
                .flatten()
                .all(|c| c.extension == "a.b")
        );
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
