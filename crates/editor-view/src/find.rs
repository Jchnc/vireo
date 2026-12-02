//! Find and replace within one editor: a bar over its top right corner.

use std::ops::Range;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, TryRecvError};
use std::time::Duration;

use ropey::Rope;
use vireo_editor_core::{FindQuery, Finder};
use vireo_ui::form::{FieldSize, IconButton, SearchField, TextField};
use vireo_ui::gpui::assets::IconName;
use vireo_ui::gpui::component::input::{InputEvent, InputState};
use vireo_ui::gpui::component::{ActiveTheme as _, h_flex, v_flex};
use vireo_ui::gpui::prelude::FluentBuilder as _;
use vireo_ui::gpui::{
    AnyElement, AppContext as _, Context, Entity, Focusable as _, InteractiveElement as _,
    IntoElement, ParentElement as _, SharedString, Styled as _, Subscription, Task, Window, div,
    px,
};

use crate::actions::{
    CloseFind, FindNext, FindPrevious, ReplaceAll, ReplaceNext, ToggleFindCase, ToggleFindRegex,
    ToggleFindWord,
};
use crate::edit_map::{Run as EditRun, Span};
use crate::found::Found;
use crate::inlays::map_offset;
use crate::view::EditorView;
use vireo_ui::loading::Spinner;
use vireo_ui::surface::{Surface, popover};
use vireo_ui::zoom::zoomed;

pub(crate) const FIND_CONTEXT: &str = "FindBar";
const WIDTH: f32 = 440.0;
/// Texts up to this size are searched on the spot, within a frame: their
/// matches are in place for the next one. Larger ones are searched in the
/// background and their matches stream in.
const SYNC_SEARCH_BYTES: usize = 256 * 1024;
/// How often the view looks for matches from the background.
const POLL: Duration = Duration::from_millis(8);
/// Side of the buttons beside the fields.
const BUTTON: f32 = 24.0;
/// What follows the find field (the summary and three buttons, with four
/// gaps of 4) less what follows the replace field (two buttons and three
/// gaps), so both fields end at the same place.
const REPLACE_SPACER: f32 = 74.0 + 3.0 * BUTTON + 4.0 * 4.0 - (2.0 * BUTTON + 3.0 * 4.0);

pub(crate) struct FindBar {
    query: Entity<InputState>,
    replacement: Entity<InputState>,
    options: FindQuery,
    show_replace: bool,
    found: Found,
    /// The version of the text the matches in `found` describe.
    version: u64,
    error: Option<String>,
    /// The search in the background, while there is one.
    run: Option<Run>,
    _subscriptions: [Subscription; 2],
}

/// A search that is delivering its matches from another thread.
struct Run {
    cancel: Arc<AtomicBool>,
    _poll: Task<()>,
}

impl Drop for Run {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}

/// What the thread of a search tells the view.
enum Message {
    Matches(Vec<Range<usize>>),
    Done,
}

impl FindBar {
    /// The matches to draw and which one is current.
    pub(crate) fn found(&self) -> &Found {
        &self.found
    }

    /// Whether a search is in progress.
    pub(crate) fn is_searching(&self) -> bool {
        !self.options.text.is_empty()
    }
}

/// "3 of 12", or what is wrong.
fn summary(bar: &FindBar) -> SharedString {
    if let Some(error) = &bar.error {
        return error.clone().into();
    }
    if bar.options.text.is_empty() {
        return "".into();
    }
    let total = bar.found.matches().len();
    if bar.found.is_searching() {
        return match total {
            0 => "".into(),
            _ => format!("{total} found").into(),
        };
    }
    match (bar.found.current(), total) {
        (_, 0) => "No results".into(),
        (Some(current), total) => format!("{} of {total}", current + 1).into(),
        (None, total) => format!("{total} found").into(),
    }
}

impl EditorView {
    /// Opens the find bar, seeded with the selection when it is a short
    /// single line, and focuses its query.
    pub(crate) fn open_find(&mut self, replace: bool, window: &mut Window, cx: &mut Context<Self>) {
        let selection = {
            let editor = self.editor();
            let range = editor.selections().newest().range();
            let text = editor.buffer().slice(range).to_string();
            (!text.is_empty() && !text.contains('\n') && text.len() <= 200).then_some(text)
        };
        if self.find.is_none() {
            let query = cx.new(|cx| InputState::new(window, cx).placeholder("Find"));
            let replacement = cx.new(|cx| InputState::new(window, cx).placeholder("Replace"));
            let query_events =
                cx.subscribe_in(&query, window, |this, _, event: &InputEvent, window, cx| {
                    match event {
                        InputEvent::Change => this.refresh_find(true, false, window, cx),
                        InputEvent::PressEnter { shift, .. } => {
                            this.step_match(!*shift, window, cx);
                        }
                        _ => {}
                    }
                });
            let replace_events = cx.subscribe_in(
                &replacement,
                window,
                |this, _, event: &InputEvent, window, cx| {
                    if let InputEvent::PressEnter { .. } = event {
                        this.replace_next(&ReplaceNext, window, cx);
                    }
                },
            );
            self.find = Some(FindBar {
                query,
                replacement,
                options: FindQuery::default(),
                show_replace: replace,
                found: Found::default(),
                version: 0,
                error: None,
                run: None,
                _subscriptions: [query_events, replace_events],
            });
        }
        let Some(bar) = self.find.as_mut() else {
            return;
        };
        bar.show_replace |= replace;
        let query = bar.query.clone();
        let replacement = bar.replacement.clone();
        query.update(cx, |state, cx| {
            if let Some(text) = &selection {
                state.set_value(text.clone(), window, cx);
            }
            state.select_all(window, cx);
        });
        let target = if replace && selection.is_some() {
            replacement
        } else {
            query
        };
        let handle = target.focus_handle(cx);
        window.focus(&handle, cx);
        self.refresh_find(true, false, window, cx);
    }

    pub(crate) fn close_find(
        &mut self,
        _: &CloseFind,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.find.take().is_some() {
            let handle = self.focus_handle(cx);
            window.focus(&handle, cx);
            cx.notify();
        }
    }

    /// Searches again after the query, an option or the text changed. With
    /// `follow`, the current match becomes the first one at or after the
    /// cursor; with `select`, the current match is selected as soon as it
    /// is known.
    pub(crate) fn refresh_find(
        &mut self,
        follow: bool,
        select: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let head = self.editor().selections().newest().range().start;
        let Some(options) = self.find.as_ref().map(|bar| FindQuery {
            text: bar.query.read(cx).value().to_string(),
            ..bar.options.clone()
        }) else {
            return;
        };
        let finder = options.finder();
        let buffer = self.editor.buffer();
        let rope = buffer.rope().clone();
        let version = buffer.version();
        // The matches of before the edit, to draw until the new ones come.
        let edits = self
            .find
            .as_ref()
            .filter(|_| !follow && rope.len_bytes() > SYNC_SEARCH_BYTES)
            .and_then(|bar| buffer.changes_since(bar.version));
        drop(buffer);
        let Some(bar) = self.find.as_mut() else {
            return;
        };
        bar.run = None;
        bar.options = options;
        bar.error = None;
        match finder {
            Ok(Some(finder)) => {
                if let Some(edits) = &edits {
                    let runs = EditRun::split(edits, Span::bytes);
                    bar.found.retire(|found| {
                        let (start, end) = (
                            map_offset(found.start, &runs)?,
                            map_offset(found.end, &runs)?,
                        );
                        Some(start..end)
                    });
                }
                bar.version = version;
                bar.found.begin(head, follow, select);
                if rope.len_bytes() > SYNC_SEARCH_BYTES {
                    self.search_in_background(finder, rope, window, cx);
                } else {
                    let mut all = Vec::new();
                    finder.scan(&rope, &AtomicBool::new(false), |group| all.extend(group));
                    let first = bar.found.extend(all);
                    let range = bar.found.finish().or(first);
                    if let Some(range) = range {
                        self.select_found(range, window, cx);
                    }
                }
            }
            Ok(None) => bar.found.clear(),
            Err(err) => {
                bar.error = Some(err.message);
                bar.found.clear();
            }
        }
        cx.notify();
    }

    /// Searches `rope` on another thread and has its matches delivered to
    /// the view as they come.
    fn search_in_background(
        &mut self,
        finder: Finder,
        rope: Rope,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let cancel = Arc::new(AtomicBool::new(false));
        let worker_cancel = Arc::clone(&cancel);
        let (sender, receiver) = mpsc::channel();
        cx.background_spawn(async move {
            let finished = finder.scan(&rope, &worker_cancel, |group| {
                let _ = sender.send(Message::Matches(group));
            });
            if finished {
                let _ = sender.send(Message::Done);
            }
        })
        .detach();
        // The scan has no async interface, so the view polls the channel.
        let poll = cx.spawn_in(window, async move |this, cx| {
            loop {
                cx.background_executor().timer(POLL).await;
                let mut groups = Vec::new();
                let mut done = false;
                loop {
                    match receiver.try_recv() {
                        Ok(Message::Matches(group)) => groups.push(group),
                        // A thread that died has nothing more to say.
                        Ok(Message::Done) | Err(TryRecvError::Disconnected) => {
                            done = true;
                            break;
                        }
                        Err(TryRecvError::Empty) => break,
                    }
                }
                let alive = this.update_in(cx, |this, window, cx| {
                    this.deliver_matches(groups, done, window, cx);
                });
                if done || alive.is_err() {
                    break;
                }
            }
        });
        if let Some(bar) = self.find.as_mut() {
            bar.run = Some(Run {
                cancel,
                _poll: poll,
            });
        }
    }

    /// Takes the matches the search found since the last time, and does
    /// what was waiting for them: selecting the current match, taking a step.
    fn deliver_matches(
        &mut self,
        groups: Vec<Vec<Range<usize>>>,
        done: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let Some(bar) = self.find.as_mut() else {
            return;
        };
        let mut selected = None;
        for group in groups {
            selected = bar.found.extend(group).or(selected);
        }
        if done {
            selected = bar.found.finish().or(selected);
            bar.run = None;
        }
        let stepped = bar.found.resume();
        for range in selected.into_iter().chain(stepped) {
            self.select_found(range, window, cx);
        }
        cx.notify();
    }

    fn select_found(&mut self, range: Range<usize>, window: &Window, cx: &mut Context<Self>) {
        self.apply(window, cx, |editor| editor.select_match(range));
    }

    /// Moves to the next or previous match and selects it. A match that the
    /// search has not reached yet is stepped to once it has.
    fn step_match(&mut self, forward: bool, window: &Window, cx: &mut Context<Self>) {
        let Some(bar) = self.find.as_mut() else {
            return;
        };
        let range = bar.found.step(forward);
        if let Some(range) = range {
            self.select_found(range, window, cx);
        }
        cx.notify();
    }

    pub(crate) fn find_next(&mut self, _: &FindNext, window: &mut Window, cx: &mut Context<Self>) {
        if self.find.is_none() {
            self.open_find(false, window, cx);
        }
        self.step_match(true, window, cx);
    }

    pub(crate) fn find_previous(
        &mut self,
        _: &FindPrevious,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.find.is_none() {
            self.open_find(false, window, cx);
        }
        self.step_match(false, window, cx);
    }

    fn toggle(
        &mut self,
        change: impl FnOnce(&mut FindQuery),
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(bar) = self.find.as_mut() {
            change(&mut bar.options);
            self.refresh_find(true, false, window, cx);
        }
    }

    pub(crate) fn toggle_case(
        &mut self,
        _: &ToggleFindCase,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.toggle(
            |options| options.case_sensitive = !options.case_sensitive,
            window,
            cx,
        );
    }

    pub(crate) fn toggle_word(
        &mut self,
        _: &ToggleFindWord,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.toggle(
            |options| options.whole_word = !options.whole_word,
            window,
            cx,
        );
    }

    pub(crate) fn toggle_regex(
        &mut self,
        _: &ToggleFindRegex,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.toggle(|options| options.regex = !options.regex, window, cx);
    }

    /// Replaces the current match and moves to the next one.
    pub(crate) fn replace_next(
        &mut self,
        _: &ReplaceNext,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(bar) = self.find.as_ref() else {
            return;
        };
        let Some(range) = bar.found.current_match() else {
            return;
        };
        let options = bar.options.clone();
        let replacement = bar.replacement.read(cx).value().to_string();
        self.apply(window, cx, |editor| {
            editor.replace(&options, range, &replacement)
        });
        // The edit started a search that keeps the current match's place in
        // the list; the match that took the replaced one's place is next.
        let next = self
            .find
            .as_mut()
            .and_then(|bar| bar.found.select_when_known());
        if let Some(range) = next {
            self.select_found(range, window, cx);
        }
    }

    pub(crate) fn replace_all(
        &mut self,
        _: &ReplaceAll,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(bar) = self.find.as_ref() else {
            return;
        };
        let options = bar.options.clone();
        let replacement = bar.replacement.read(cx).value().to_string();
        self.apply(window, cx, |editor| {
            editor.replace_all(&options, &replacement)
        });
        self.refresh_find(true, false, window, cx);
    }

    pub(crate) fn render_find(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let bar = self.find.as_ref()?;
        let theme = cx.theme().clone();
        let show_replace = bar.show_replace;
        let replacement = bar.replacement.clone();
        let find_row = self.render_find_row(cx)?;
        let replace_row = show_replace.then(|| {
            h_flex()
                .gap_1()
                // Lines the field up with the find field, past the chevron.
                .pl(zoomed(BUTTON + 4.0))
                .child(
                    TextField::new("replace-field", &replacement)
                        .size(FieldSize::Small)
                        .flex_1(),
                )
                .child(
                    bar_button("replace-next", IconName::Replace)
                        .tooltip("Replace")
                        .shortcut("Enter")
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.replace_next(&ReplaceNext, window, cx);
                        })),
                )
                .child(
                    bar_button("replace-all", IconName::ReplaceAll)
                        .tooltip("Replace All")
                        .shortcut(vireo_ui::primary("Ctrl+Alt+Enter"))
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.replace_all(&ReplaceAll, window, cx);
                        })),
                )
                // Keeps both fields the same width.
                .child(div().flex_none().w(zoomed(REPLACE_SPACER)))
        });

        Some(
            popover(v_flex().id("find-bar"), &theme, Surface::Large)
                .key_context(FIND_CONTEXT)
                .on_action(cx.listener(Self::close_find))
                .on_action(cx.listener(Self::find_next))
                .on_action(cx.listener(Self::find_previous))
                .on_action(cx.listener(Self::toggle_case))
                .on_action(cx.listener(Self::toggle_word))
                .on_action(cx.listener(Self::toggle_regex))
                .on_action(cx.listener(Self::replace_all))
                // Hides the editor beneath from clicks, hovers and the wheel.
                .occlude()
                .absolute()
                .top(zoomed(6.0))
                .right(px(18.0))
                .w(zoomed(WIDTH))
                .p_1()
                .gap_1()
                .text_size(zoomed(13.0))
                .child(find_row)
                .children(replace_row)
                .into_any_element(),
        )
    }

    /// The match case, whole word and regular expression switches.
    fn toggles(options: &FindQuery, cx: &mut Context<Self>) -> [IconButton; 3] {
        [
            IconButton::new("find-case", IconName::CaseSensitive)
                .tooltip("Match Case")
                .shortcut("Alt+C")
                .toggled(options.case_sensitive)
                .on_click(cx.listener(|this, _, window, cx| {
                    this.toggle_case(&ToggleFindCase, window, cx);
                })),
            IconButton::new("find-word", IconName::WholeWord)
                .tooltip("Match Whole Word")
                .shortcut("Alt+W")
                .toggled(options.whole_word)
                .on_click(cx.listener(|this, _, window, cx| {
                    this.toggle_word(&ToggleFindWord, window, cx);
                })),
            IconButton::new("find-regex", IconName::Regex)
                .tooltip("Use Regular Expression")
                .shortcut("Alt+R")
                .toggled(options.regex)
                .on_click(cx.listener(|this, _, window, cx| {
                    this.toggle_regex(&ToggleFindRegex, window, cx);
                })),
        ]
    }

    fn render_find_row(&self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let bar = self.find.as_ref()?;
        let theme = cx.theme().clone();
        let summary = summary(bar);
        let waiting =
            bar.found.is_searching() && bar.found.matches().is_empty() && bar.error.is_none();
        let failed = bar.error.is_some();
        let chevron = if bar.show_replace {
            IconName::ChevronDown
        } else {
            IconName::ChevronRight
        };
        let mut field = SearchField::new("find-field", &bar.query)
            .size(FieldSize::Small)
            .icon(false)
            .clearable(false)
            .invalid(failed)
            .flex_1();
        for toggle in Self::toggles(&bar.options, cx) {
            field = field.toggle(toggle);
        }
        Some(
            h_flex()
                .gap_1()
                .child(
                    bar_button("find-toggle-replace", chevron)
                        .tooltip("Toggle Replace")
                        .shortcut(REPLACE_KEYS)
                        .on_click(cx.listener(|this, _, _, cx| {
                            if let Some(bar) = this.find.as_mut() {
                                bar.show_replace = !bar.show_replace;
                                cx.notify();
                            }
                        })),
                )
                .child(field)
                .child(
                    div()
                        .flex_none()
                        .flex()
                        .items_center()
                        .w(zoomed(74.0))
                        .px_1()
                        .overflow_hidden()
                        .text_ellipsis()
                        .whitespace_nowrap()
                        .text_size(zoomed(12.0))
                        .text_color(if failed {
                            theme.danger
                        } else {
                            theme.muted_foreground
                        })
                        .when(waiting, |el| el.child(Spinner::new().size(12.0)))
                        .child(summary),
                )
                .child(
                    bar_button("find-previous", IconName::ArrowUp)
                        .tooltip("Previous Match")
                        .shortcut("Shift+Enter")
                        .on_click(
                            cx.listener(|this, _, window, cx| this.step_match(false, window, cx)),
                        ),
                )
                .child(
                    bar_button("find-next", IconName::ArrowDown)
                        .tooltip("Next Match")
                        .shortcut("Enter")
                        .on_click(
                            cx.listener(|this, _, window, cx| this.step_match(true, window, cx)),
                        ),
                )
                .child(
                    bar_button("find-close", IconName::X)
                        .tooltip("Close")
                        .shortcut("Escape")
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.close_find(&CloseFind, window, cx);
                        })),
                ),
        )
    }
}

/// A button of the bar, as tall as its fields.
/// The keys that open the replace row of the find bar, which are those of
/// [`FindReplace`](crate::actions::FindReplace): Cmd+H is the system's to hide the application.
const REPLACE_KEYS: &str = if cfg!(target_os = "macos") {
    "Cmd+Alt+F"
} else {
    "Ctrl+H"
};

fn bar_button(id: &'static str, icon: IconName) -> IconButton {
    IconButton::new(id, icon).size(FieldSize::Small)
}
