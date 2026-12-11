//! The card that imports connections: from a `.vireo-remote` file, the SSH config, PuTTY, WinSCP
//! or FileZilla. It lists what is found with a box to tick for each, says which are saved
//! already and what is to be done with those, and asks for the passphrase of a file whose
//! passwords are encrypted.
//!
//! [`ask`] opens it over the window and resolves with what was chosen, or with nothing when it
//! was cancelled. Saving is the caller's: the card only decides what is taken.

use std::collections::HashMap;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;

use vireo_remote::Connections;
use vireo_remote::exchange::archive::{Locked, Secrets, UnlockError};
use vireo_remote::exchange::sources::{Candidate, Format, Source};
use vireo_remote::exchange::{OnDuplicate, open_file};
use vireo_ui::focus::FocusRing as _;
use vireo_ui::form::{
    Button, ButtonKind, CheckField, FieldSize, Segment, SegmentedControl, TextField,
};
use vireo_ui::gpui;
use vireo_ui::gpui::assets::IconName;
use vireo_ui::gpui::component::input::{InputEvent, InputState};
use vireo_ui::gpui::component::{ActiveTheme as _, Icon, WindowExt as _, h_flex, v_flex};
use vireo_ui::gpui::prelude::FluentBuilder as _;
use vireo_ui::gpui::{
    AnyElement, App, AppContext as _, Context, Div, Entity, FocusHandle, Focusable as _,
    FontWeight, InteractiveElement as _, IntoElement, KeyBinding, ParentElement as _,
    PathPromptOptions, Render, ScrollHandle, SharedString, Stateful,
    StatefulInteractiveElement as _, Styled as _, Subscription, Task, Window, actions, div,
};
use vireo_ui::loading::Spinner;
use vireo_ui::popup_scrollbar;
use vireo_ui::tip::{Tip, Tipped};
use vireo_ui::zoom::zoomed;

use crate::card::{self, Answer, INSET};
use crate::secret_field;

/// Width of the card.
const WIDTH: f32 = 640.0;

const KEY_CONTEXT: &str = "ImportSources";

/// How many lines the first step lists to choose from: a file, then each program.
const CHOICES: usize = 1 + Source::ALL.len();

actions!(connection_import, [SelectNext, SelectPrevious, Choose]);

/// Registers the key bindings of the list of sources. Call once at startup.
pub(crate) fn init(cx: &mut App) {
    let context = Some(KEY_CONTEXT);
    cx.bind_keys([
        KeyBinding::new("down", SelectNext, context),
        KeyBinding::new("up", SelectPrevious, context),
        KeyBinding::new("space", Choose, context),
    ]);
}

/// Height from which the list of connections scrolls.
const LIST_MAX_HEIGHT: f32 = 260.0;

/// The most reasons an entry was left out that are listed.
const REASONS_SHOWN: usize = 8;

/// What was chosen to be imported.
pub(crate) struct Outcome {
    /// The connections that were ticked, with the secrets that came with them.
    pub candidates: Vec<Candidate>,
    /// What to do with those that are saved already.
    pub on_duplicate: OnDuplicate,
}

/// Opens the card over the window; `saved` are the connections there are now.
pub(crate) fn ask(window: &mut Window, cx: &mut App, saved: Connections) -> Task<Option<Outcome>> {
    let (answer, receiver) = Answer::channel();
    let body = cx.new(|cx| Body::new(saved, answer.clone(), window, cx));
    let accept = {
        let body = body.clone();
        move |window: &mut Window, cx: &mut App| {
            body.update(cx, |body, cx| body.accept(window, cx));
        }
    };
    let cancel = {
        let body = body.clone();
        move |window: &mut Window, cx: &mut App| {
            body.update(cx, |body, cx| body.dismiss(window, cx))
        }
    };
    card::open(window, cx, WIDTH, &body, accept, cancel);
    cx.spawn(async move |_| receiver.await.unwrap_or(None))
}

/// How many connections a source has, as far as is known.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Count {
    Reading,
    Found(usize),
}

/// Where what is listed was read from.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Origin {
    Source(Source),
    File(PathBuf),
}

/// What a read of an origin gave.
struct Read {
    candidates: Vec<Candidate>,
    skipped: Vec<String>,
    locked: Option<Locked>,
    /// What kind of file it was, when it was one the person chose.
    format: Option<Format>,
}

/// One connection that may be imported.
struct Item {
    candidate: Candidate,
    /// The name of the saved connection that is the same machine and user, if there is one.
    duplicate: Option<String>,
    chosen: bool,
}

/// Where the card is.
enum Step {
    /// Which source to read.
    Sources,
    /// Reading one.
    Reading(SharedString),
    /// The file has encrypted passwords, and waits for the passphrase.
    Locked {
        locked: Arc<Locked>,
        error: Option<SharedString>,
        opening: bool,
    },
    /// What was found, to tick.
    Preview,
    /// Nothing could be read.
    Failed(SharedString),
}

impl Step {
    /// Whether the card waits for the passphrase of the file `source`.
    fn waits_for(&self, source: &Arc<Locked>) -> bool {
        matches!(self, Self::Locked { locked, .. } if Arc::ptr_eq(locked, source))
    }
}

struct Body {
    saved: Connections,
    step: Step,
    counts: HashMap<Source, Count>,
    origin: Option<(Origin, SharedString)>,
    /// What kind of file was read, when it was one the person chose.
    format: Option<Format>,
    items: Vec<Item>,
    skipped: Vec<String>,
    /// Whether the passwords of a program that keeps them as plain text are asked for.
    passwords: bool,
    on_duplicate: OnDuplicate,
    passphrase: Entity<InputState>,
    answer: Rc<Answer<Outcome>>,
    list: ScrollHandle,
    reading: Option<Task<()>>,
    /// The passphrase being tried on the file shown, dropped with the file so that its answer
    /// does not reach another one.
    unlocking: Option<Task<()>>,
    /// Whether the passphrase field is to be given the focus when next drawn.
    focus_passphrase: bool,
    /// The lines of the first step, which the arrow keys move between.
    choices: Vec<FocusHandle>,
    /// Whether the first line that can be chosen is to be given the focus when next drawn.
    focus_choices: bool,
    _typing: Subscription,
}

impl Body {
    fn new(
        saved: Connections,
        answer: Rc<Answer<Outcome>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let passphrase = secret_field::new("The passphrase the file was exported with", window, cx);
        let typing = cx.subscribe_in(
            &passphrase,
            window,
            |this, _, event: &InputEvent, window, cx| {
                if matches!(event, InputEvent::PressEnter { .. }) {
                    this.accept(window, cx);
                }
            },
        );
        let body = Self {
            saved,
            step: Step::Sources,
            counts: Source::ALL
                .into_iter()
                .map(|source| (source, Count::Reading))
                .collect(),
            origin: None,
            format: None,
            items: Vec::new(),
            skipped: Vec::new(),
            passwords: false,
            on_duplicate: OnDuplicate::default(),
            passphrase,
            answer,
            list: ScrollHandle::new(),
            reading: None,
            unlocking: None,
            focus_passphrase: false,
            choices: (0..CHOICES).map(|_| cx.focus_handle()).collect(),
            focus_choices: true,
            _typing: typing,
        };
        Self::count_sources(cx);
        body
    }

    /// Finds out how much each source has, without holding up the card.
    fn count_sources(cx: &mut Context<Self>) {
        for source in Source::ALL {
            cx.spawn(async move |this, cx| {
                let found = cx
                    .background_spawn(async move { source.find(false).candidates.len() })
                    .await;
                let _ = this.update(cx, |this, cx| {
                    this.counts.insert(source, Count::Found(found));
                    cx.notify();
                });
            })
            .detach();
        }
    }

    // --- Reading -------------------------------------------------------------

    fn read(&mut self, origin: Origin, label: SharedString, cx: &mut Context<Self>) {
        let passwords = self.passwords;
        self.step = Step::Reading(label.clone());
        self.unlocking = None;
        self.origin = Some((origin.clone(), label));
        self.reading = Some(cx.spawn(async move |this, cx| {
            let read = cx
                .background_spawn(async move { read_origin(&origin, passwords) })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.reading = None;
                this.arrive(read, cx);
            });
        }));
        cx.notify();
    }

    /// What was read is here: it is listed, or the passphrase of it is asked for.
    fn arrive(&mut self, read: Result<Read, String>, cx: &mut Context<Self>) {
        match read {
            Err(message) => self.step = Step::Failed(message.into()),
            Ok(read) => {
                self.format = read.format;
                self.skipped = read.skipped;
                self.set_items(read.candidates);
                self.focus_passphrase = read.locked.is_some();
                self.step = match read.locked {
                    Some(locked) => Step::Locked {
                        locked: Arc::new(locked),
                        error: None,
                        opening: false,
                    },
                    None => Step::Preview,
                };
            }
        }
        cx.notify();
    }

    fn set_items(&mut self, candidates: Vec<Candidate>) {
        self.items = candidates
            .into_iter()
            .map(|candidate| {
                let connection = &candidate.connection;
                let duplicate = self
                    .saved
                    .find_machine(&connection.host, connection.port, &connection.user)
                    .map(|saved| saved.name.clone());
                Item {
                    candidate,
                    duplicate,
                    chosen: true,
                }
            })
            .collect();
    }

    fn pick_file(window: &mut Window, cx: &mut Context<Self>) {
        let paths = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Open".into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(paths))) = paths.await else {
                return;
            };
            let Some(path) = paths.into_iter().next() else {
                return;
            };
            let label = path
                .file_name()
                .map_or_else(String::new, |name| name.to_string_lossy().into_owned());
            let _ = this.update(cx, |this, cx| {
                this.read(Origin::File(path), label.into(), cx);
            });
        })
        .detach();
    }

    /// Opens the encrypted passwords of the file with the passphrase typed.
    fn unlock(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Step::Locked {
            locked, opening, ..
        } = &mut self.step
        else {
            return;
        };
        if *opening {
            return;
        }
        *opening = true;
        let (locked, typed) = (
            Arc::clone(locked),
            secret_field::typed(&self.passphrase, cx),
        );
        let source = Arc::clone(&locked);
        // Opening takes a moment on purpose, and is done off the interface thread.
        let secrets = cx.background_spawn(async move { locked.unlock(&typed) });
        self.unlocking = Some(cx.spawn_in(window, async move |this, cx| {
            let result = secrets.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.unlocked(&source, result, window, cx);
            });
        }));
        cx.notify();
    }

    /// The passphrase was tried on the file `source`. Its secrets belong to the connections of that
    /// file, so they are given to nothing else.
    fn unlocked(
        &mut self,
        source: &Arc<Locked>,
        result: Result<Secrets, UnlockError>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.unlocking = None;
        if !self.step.waits_for(source) {
            return;
        }
        match result {
            Ok(mut secrets) => {
                self.wipe(window, cx);
                for item in &mut self.items {
                    item.candidate.receive(&mut secrets);
                }
                self.step = Step::Preview;
            }
            Err(error) => {
                if let Step::Locked {
                    error: shown,
                    opening,
                    ..
                } = &mut self.step
                {
                    *opening = false;
                    *shown = Some(sentence(&error.to_string()).into());
                }
            }
        }
        cx.notify();
    }

    // --- Answering -----------------------------------------------------------

    /// Whether `item` is imported, given what is to be done with those saved already.
    fn takes(&self, item: &Item) -> bool {
        item.chosen && !(item.duplicate.is_some() && self.on_duplicate == OnDuplicate::Skip)
    }

    /// Whether `item` is ticked and left out all the same, being saved already.
    fn skipped_as_saved(&self, item: &Item) -> bool {
        item.chosen && !self.takes(item)
    }

    fn accept(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.step {
            Step::Sources => self.choose_focused(window, cx),
            Step::Locked { .. } => self.unlock(window, cx),
            Step::Preview => self.import(window, cx),
            _ => {}
        }
    }

    fn import(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let items = std::mem::take(&mut self.items);
        let on_duplicate = self.on_duplicate;
        let candidates: Vec<Candidate> = items
            .into_iter()
            .filter(|item| item.chosen)
            .map(|item| item.candidate)
            .collect();
        if candidates.is_empty() {
            return;
        }
        self.wipe(window, cx);
        if self.answer.send(Some(Outcome {
            candidates,
            on_duplicate,
        })) {
            window.close_dialog(cx);
        }
    }

    /// Gives up: what was typed is forgotten, and the answer is nothing. Whether the card may
    /// close, which it may unless it answered already.
    fn dismiss(&self, window: &mut Window, cx: &mut App) -> bool {
        self.wipe(window, cx);
        self.answer.send(None)
    }

    fn cancel(&self, window: &mut Window, cx: &mut App) {
        if self.dismiss(window, cx) {
            window.close_dialog(cx);
        }
    }

    /// Forgets the passphrase typed.
    fn wipe(&self, window: &mut Window, cx: &mut App) {
        secret_field::wipe(&[&self.passphrase], window, cx);
    }

    fn back(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.wipe(window, cx);
        self.unlocking = None;
        self.step = Step::Sources;
        self.items.clear();
        self.skipped.clear();
        self.origin = None;
        self.format = None;
        self.focus_choices = true;
        cx.notify();
    }

    // --- The keyboard on the first step ----------------------------------------

    /// Whether line `at` of the first step can be chosen: the file always, a program once it
    /// was found to have connections.
    fn choosable(&self, at: usize) -> bool {
        at == 0
            || matches!(
                self.counts.get(&Source::ALL[at - 1]),
                Some(Count::Found(found)) if *found > 0
            )
    }

    /// The line of the first step that has the focus.
    fn focused_choice(&self, window: &Window) -> Option<usize> {
        self.choices
            .iter()
            .position(|handle| handle.is_focused(window))
    }

    /// Moves the focus to the next line that can be chosen, or the previous one.
    fn step_choice(&mut self, forward: bool, window: &mut Window, cx: &mut Context<Self>) {
        let choosable: Vec<usize> = (0..CHOICES).filter(|&at| self.choosable(at)).collect();
        if let Some(at) = next_choice(&choosable, self.focused_choice(window), forward) {
            window.focus(&self.choices[at], cx);
        }
    }

    fn select_next(&mut self, _: &SelectNext, window: &mut Window, cx: &mut Context<Self>) {
        self.step_choice(true, window, cx);
    }

    fn select_previous(&mut self, _: &SelectPrevious, window: &mut Window, cx: &mut Context<Self>) {
        self.step_choice(false, window, cx);
    }

    fn choose_action(&mut self, _: &Choose, window: &mut Window, cx: &mut Context<Self>) {
        self.choose_focused(window, cx);
    }

    /// Takes the line that has the focus.
    fn choose_focused(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(at) = self.focused_choice(window) {
            self.choose(at, window, cx);
        }
    }

    /// Takes line `at` of the first step: asks for a file, or reads a program's connections.
    fn choose(&mut self, at: usize, window: &mut Window, cx: &mut Context<Self>) {
        if !self.choosable(at) {
            return;
        }
        match at.checked_sub(1) {
            None => Self::pick_file(window, cx),
            Some(program) => {
                let source = Source::ALL[program];
                self.read(Origin::Source(source), source.label().into(), cx);
            }
        }
    }

    // --- Rendering -----------------------------------------------------------

    /// Line `at` of the first step: an icon, what it is, where, and what it holds. The keyboard
    /// reaches it only when it can be chosen.
    fn choice(
        &self,
        at: usize,
        icon: IconName,
        title: &'static str,
        detail: &'static str,
        trailing: impl Into<SharedString>,
        cx: &App,
    ) -> Stateful<Div> {
        let enabled = self.choosable(at);
        let focus = &self.choices[at];
        let theme = cx.theme();
        let (foreground, muted, hover) =
            (theme.foreground, theme.muted_foreground, theme.list_hover);
        let ring = theme.ring;
        h_flex()
            .id(("import-choice", at))
            .when(enabled, |row| {
                row.track_focus(focus).tab_index(0).focus_ring(ring)
            })
            .gap_3()
            .items_center()
            .px_3()
            .py_2()
            .rounded(theme.radius)
            .border_1()
            .border_color(theme.border)
            .when(enabled, |row| {
                row.cursor_pointer().hover(move |style| style.bg(hover))
            })
            .when(!enabled, |row| row.opacity(0.55))
            .child(Icon::new(icon).size(zoomed(18.0)).text_color(if enabled {
                foreground
            } else {
                muted
            }))
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .child(
                        div()
                            .text_size(zoomed(13.0))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(foreground)
                            .child(title),
                    )
                    .child(
                        div()
                            .text_size(zoomed(12.0))
                            .text_color(muted)
                            .child(detail),
                    ),
            )
            .child(
                div()
                    .flex_none()
                    .text_size(zoomed(12.0))
                    .text_color(muted)
                    .child(trailing.into()),
            )
    }

    fn sources(&self, cx: &mut Context<Self>) -> AnyElement {
        let file = self
            .choice(
                0,
                IconName::FileKey,
                "A Vireo file",
                "A .vireo-remote file exported from Vireo, or the file of another program",
                "Choose…",
                cx,
            )
            .on_click(cx.listener(|this, _, window, cx| this.choose(0, window, cx)));
        let mut list = v_flex()
            .gap_2()
            .key_context(KEY_CONTEXT)
            .on_action(cx.listener(Self::select_next))
            .on_action(cx.listener(Self::select_previous))
            .on_action(cx.listener(Self::choose_action))
            .child(file);
        for (at, source) in Source::ALL.into_iter().enumerate() {
            let count = self.counts.get(&source).copied().unwrap_or(Count::Reading);
            let trailing = match count {
                Count::Reading => "Looking…".to_owned(),
                Count::Found(0) => "Nothing found".to_owned(),
                Count::Found(1) => "1 found".to_owned(),
                Count::Found(n) => format!("{n} found"),
            };
            let mut row = self.choice(
                at + 1,
                source_icon(source),
                source.label(),
                source.place(),
                trailing,
                cx,
            );
            if self.choosable(at + 1) {
                row = row.on_click(cx.listener(move |this, _, window, cx| {
                    this.choose(at + 1, window, cx);
                }));
            }
            list = list.child(row);
        }
        list.into_any_element()
    }

    fn reading(label: &SharedString, cx: &App) -> AnyElement {
        h_flex()
            .gap_2()
            .items_center()
            .py_6()
            .justify_center()
            .text_size(zoomed(13.0))
            .text_color(cx.theme().muted_foreground)
            .child(Spinner::new().size(14.0))
            .child(format!("Reading {label}…"))
            .into_any_element()
    }

    fn failed(message: &SharedString, cx: &App) -> AnyElement {
        card::finding(IconName::CircleX, cx.theme().danger, message.clone(), cx)
    }

    fn locked(
        &self,
        error: Option<&SharedString>,
        opening: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = cx.theme();
        v_flex()
            .gap_3()
            .child(card::finding(
                IconName::Lock,
                theme.warning,
                "The passwords and key passphrases in this file are encrypted. Type the \
                 passphrase it was exported with to import them too, or import the connections \
                 without them.",
                cx,
            ))
            .child(card::labeled(
                "Passphrase",
                None,
                TextField::new("import-passphrase", &self.passphrase)
                    .size(FieldSize::Medium)
                    .error(error.cloned()),
                cx,
            ))
            .when(opening, |column| {
                column.child(
                    h_flex()
                        .gap_2()
                        .text_size(zoomed(12.5))
                        .text_color(theme.muted_foreground)
                        .child(Spinner::new().size(13.0))
                        .child("Opening…"),
                )
            })
            .into_any_element()
    }

    /// The line that tells what a connection is: where it is and how it signs in.
    fn item_row(&self, at: usize, cx: &mut Context<Self>) -> AnyElement {
        let item = &self.items[at];
        let theme = cx.theme().clone();
        let connection = &item.candidate.connection;
        let mut marks = h_flex()
            .flex_none()
            .w(zoomed(104.0))
            .justify_end()
            .gap_2()
            .items_center();
        if let Some(saved) = &item.duplicate {
            marks = marks.child(Tipped::new(
                ("import-duplicate", at),
                Tip::new(format!("Saved already as {saved}")).detail(self.on_duplicate.outcome()),
                div()
                    .id(("import-same", at))
                    .text_size(zoomed(11.5))
                    .text_color(theme.warning)
                    .child("Saved already"),
            ));
        }
        if !item.candidate.kept.is_empty() {
            marks = marks.child(Tipped::new(
                ("import-secret", at),
                Tip::new("Its password goes to your keychain"),
                div().id(("import-key", at)).child(
                    Icon::new(IconName::KeyRound)
                        .size(zoomed(12.0))
                        .text_color(theme.muted_foreground),
                ),
            ));
        }
        if let Some(note) = &item.candidate.note {
            marks = marks.child(Tipped::new(
                ("import-note", at),
                Tip::new(note.clone()),
                div().id(("import-info", at)).child(
                    Icon::new(IconName::Info)
                        .size(zoomed(12.0))
                        .text_color(theme.muted_foreground),
                ),
            ));
        }
        h_flex()
            .gap_2()
            .items_center()
            .h(zoomed(28.0))
            .when(self.skipped_as_saved(item), |row| row.opacity(0.6))
            .child(
                div().flex_1().min_w_0().child(
                    CheckField::new(("import-row", at), item.chosen)
                        .label(connection.name.clone())
                        .on_change(cx.listener(move |this, on: &bool, _, cx| {
                            this.items[at].chosen = *on;
                            cx.notify();
                        })),
                ),
            )
            .child(marks)
            .child(
                div()
                    .flex_none()
                    .min_w(zoomed(150.0))
                    .text_size(zoomed(12.0))
                    .text_color(theme.muted_foreground)
                    .child(connection.address()),
            )
            .child(
                div()
                    .flex_none()
                    .w(zoomed(34.0))
                    .text_size(zoomed(10.5))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(theme.muted_foreground.opacity(0.85))
                    .child(connection.kind.label()),
            )
            .into_any_element()
    }

    fn preview(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let link = |id: &'static str, label: &'static str, on: bool, cx: &mut Context<Self>| {
            div()
                .id(id)
                .cursor_pointer()
                .text_size(zoomed(12.0))
                .text_color(theme.muted_foreground)
                .hover(|style| style.text_color(theme.foreground))
                .child(label)
                .on_click(cx.listener(move |this, _, _, cx| {
                    for item in &mut this.items {
                        item.chosen = on;
                    }
                    cx.notify();
                }))
        };
        let source = self
            .origin
            .as_ref()
            .map(|(origin, label)| (origin.clone(), label.clone()));
        let heading = h_flex()
            .justify_between()
            .items_center()
            .child(
                div()
                    .text_size(zoomed(12.0))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(theme.muted_foreground)
                    .child(match (&source, self.format) {
                        (Some((_, label)), Some(format)) => {
                            format!("From {}", format_label(format, label))
                        }
                        (Some((_, label)), None) => format!("From {label}"),
                        (None, _) => "Connections".to_owned(),
                    }),
            )
            .child(
                h_flex()
                    .gap_3()
                    .child(link("import-all", "All", true, cx))
                    .child(link("import-none", "None", false, cx)),
            );
        let rows = v_flex()
            .gap_0p5()
            .children((0..self.items.len()).map(|at| self.item_row(at, cx)));
        let list = div()
            .relative()
            .rounded(theme.radius)
            .border_1()
            .border_color(theme.border)
            .child(
                div()
                    .id("import-list")
                    .max_h(zoomed(LIST_MAX_HEIGHT))
                    .overflow_y_scroll()
                    .track_scroll(&self.list)
                    .px_2()
                    .py_1p5()
                    .child(rows),
            )
            .child(popup_scrollbar("import-list-bar", &self.list));
        let duplicates = self.items.iter().any(|item| item.duplicate.is_some());
        let keeps_passwords = matches!(&source, Some((Origin::Source(source), _)) if source.has_passwords())
            || self.format == Some(Format::FileZilla);
        v_flex()
            .gap_3()
            .child(heading)
            .child(list)
            .when(self.items.is_empty(), |column| {
                column.child(card::finding(
                    IconName::Info,
                    theme.muted_foreground,
                    "There are no connections to import here.",
                    cx,
                ))
            })
            .when(duplicates, |column| column.child(self.duplicate_choice(cx)))
            .when(keeps_passwords, |column| {
                column.child(self.password_choice(cx))
            })
            .children(self.left_out(cx))
            .into_any_element()
    }

    /// What to do with the connections that are saved already.
    fn duplicate_choice(&self, cx: &mut Context<Self>) -> AnyElement {
        let selected = OnDuplicate::ALL
            .iter()
            .position(|choice| *choice == self.on_duplicate)
            .unwrap_or(0);
        let control = SegmentedControl::new(
            "import-duplicates",
            OnDuplicate::ALL.map(|choice| Segment::new(choice.label())),
        )
        .selected(selected)
        .size(FieldSize::Medium)
        .on_select(cx.listener(|this, index: &usize, _, cx| {
            this.on_duplicate = OnDuplicate::ALL[(*index).min(OnDuplicate::ALL.len() - 1)];
            cx.notify();
        }));
        card::labeled(
            "Connections that are saved already (same host, port and user)",
            Some(self.on_duplicate.outcome().into()),
            div().child(control),
            cx,
        )
    }

    /// FileZilla keeps passwords as plain text, which comes along only when it is asked for.
    fn password_choice(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        v_flex()
            .gap_0p5()
            .child(
                CheckField::new("import-passwords", self.passwords)
                    .label("Also import the saved passwords")
                    .on_change(cx.listener(|this, on: &bool, _, cx| {
                        this.passwords = *on;
                        if let Some((origin, label)) = this.origin.clone() {
                            this.read(origin, label, cx);
                        }
                    })),
            )
            .child(
                div()
                    .pl(zoomed(24.0))
                    .text_size(zoomed(12.0))
                    .text_color(theme.muted_foreground)
                    .child(
                        "FileZilla keeps them as plain text. They are put in your keychain and \
                         not in any file.",
                    ),
            )
            .into_any_element()
    }

    /// A line about the entries that could not be read, with the reasons on hover.
    fn left_out(&self, cx: &App) -> Option<AnyElement> {
        if self.skipped.is_empty() {
            return None;
        }
        let theme = cx.theme();
        let mut reasons: Vec<String> = self.skipped.iter().take(REASONS_SHOWN).cloned().collect();
        if self.skipped.len() > REASONS_SHOWN {
            reasons.push(format!("and {} more", self.skipped.len() - REASONS_SHOWN));
        }
        let text = match self.skipped.len() {
            1 => "1 entry was left out.".to_owned(),
            n => format!("{n} entries were left out."),
        };
        Some(
            Tipped::new(
                "import-left-out",
                Tip::new("Left out").detail(reasons.join("\n")),
                div().id("import-skipped").child(card::finding(
                    IconName::TriangleAlert,
                    theme.warning,
                    format!("{text} Hover for why."),
                    cx,
                )),
            )
            .into_any_element(),
        )
    }

    fn content(&self, cx: &mut Context<Self>) -> AnyElement {
        match &self.step {
            Step::Sources => self.sources(cx),
            Step::Reading(label) => Self::reading(label, cx),
            Step::Failed(message) => Self::failed(message, cx),
            Step::Locked { error, opening, .. } => self.locked(error.as_ref(), *opening, cx),
            Step::Preview => self.preview(cx),
        }
    }

    fn footer(&self, cx: &mut Context<Self>) -> AnyElement {
        let cancel = Button::new("import-cancel", "Cancel")
            .size(FieldSize::Large)
            .on_click(cx.listener(|this, _, window, cx| this.cancel(window, cx)));
        let back = || {
            Button::new("import-back", "Back")
                .size(FieldSize::Large)
                .icon(IconName::ArrowLeft)
                .on_click(cx.listener(|this, _, window, cx| this.back(window, cx)))
        };
        match &self.step {
            Step::Sources | Step::Reading(_) => card::footer(
                "Passwords of other programs are never imported unless you ask.",
                cancel,
                cx,
            ),
            Step::Failed(_) => card::footer("", h_flex().gap_2().child(back()).child(cancel), cx),
            Step::Locked { opening, .. } => {
                let skip = Button::new("import-without", "Import Without Passwords")
                    .size(FieldSize::Large)
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.wipe(window, cx);
                        this.unlocking = None;
                        this.step = Step::Preview;
                        cx.notify();
                    }));
                let open = Button::new("import-unlock", "Unlock")
                    .kind(ButtonKind::Primary)
                    .size(FieldSize::Large)
                    .busy(*opening)
                    .disabled(*opening)
                    .on_click(cx.listener(|this, _, window, cx| this.unlock(window, cx)));
                card::footer(
                    "",
                    h_flex().gap_2().child(back()).child(skip).child(open),
                    cx,
                )
            }
            Step::Preview => {
                let taken = self.items.iter().filter(|item| self.takes(item)).count();
                let note = match taken {
                    0 if self.items.iter().any(|item| item.chosen) => {
                        "What is ticked is saved already, so it is skipped.".to_owned()
                    }
                    0 => "Nothing is ticked to import.".to_owned(),
                    1 => "1 connection will be imported.".to_owned(),
                    n => format!("{n} connections will be imported."),
                };
                let go = Button::new("import-go", "Import")
                    .kind(ButtonKind::Primary)
                    .size(FieldSize::Large)
                    .icon(IconName::Import)
                    .disabled(taken == 0)
                    .on_click(cx.listener(|this, _, window, cx| this.import(window, cx)));
                card::footer(
                    note,
                    h_flex().gap_2().child(back()).child(cancel).child(go),
                    cx,
                )
            }
        }
    }
}

/// `text` as a sentence: the first letter a capital.
fn sentence(text: &str) -> String {
    let mut letters = text.chars();
    letters.next().map_or_else(String::new, |first| {
        first.to_uppercase().chain(letters).collect()
    })
}

/// What a program's file is called once it is known which program it is of.
fn format_label(format: Format, file: &SharedString) -> SharedString {
    let program = match format {
        Format::Vireo => return file.clone(),
        Format::FileZilla => "FileZilla",
        Format::WinScp => "WinSCP",
        Format::SshConfig => "an SSH config",
    };
    format!("{program} ({file})").into()
}

fn source_icon(source: Source) -> IconName {
    match source {
        Source::SshConfig => IconName::SquareTerminal,
        Source::Putty => IconName::Terminal,
        Source::WinScp => IconName::FolderSync,
        Source::FileZilla => IconName::HardDriveUpload,
    }
}

/// Reads what `origin` has. Blocks, so it is run off the interface thread.
fn read_origin(origin: &Origin, passwords: bool) -> Result<Read, String> {
    match origin {
        Origin::Source(source) => {
            let found = source.find(passwords);
            Ok(Read {
                candidates: found.candidates,
                skipped: found.skipped,
                locked: None,
                format: None,
            })
        }
        Origin::File(path) => {
            let opening = open_file(path, passwords)?;
            Ok(Read {
                candidates: opening.found.candidates,
                skipped: opening.found.skipped,
                locked: opening.locked,
                format: Some(opening.format),
            })
        }
    }
}

impl Render for Body {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if std::mem::take(&mut self.focus_passphrase) {
            let field = self.passphrase.focus_handle(cx);
            window.focus(&field, cx);
        }
        if matches!(self.step, Step::Sources) && std::mem::take(&mut self.focus_choices) {
            window.focus(&self.choices[0], cx);
        }
        let hint = match self.step {
            Step::Sources | Step::Reading(_) | Step::Failed(_) => {
                "Bring in machines from a file or from another program."
            }
            Step::Locked { .. } => "This file has encrypted passwords.",
            Step::Preview => "Tick what to import. Nothing is saved until you press Import.",
        };
        v_flex()
            .w_full()
            .child(card::header("Import Connections", hint, cx))
            .child(v_flex().px(zoomed(INSET)).pb_4().child(self.content(cx)))
            .child(self.footer(cx))
    }
}

/// The line of `choosable` that the arrow key moves to from the `focused` line, which wraps
/// around the ends; with no line focused, the first one going down and the last going up.
fn next_choice(choosable: &[usize], focused: Option<usize>, forward: bool) -> Option<usize> {
    let count = choosable.len();
    let place = focused.and_then(|at| choosable.iter().position(|&line| line == at));
    let to = match (place, forward) {
        (_, _) if count == 0 => return None,
        (Some(place), true) => (place + 1) % count,
        (Some(place), false) => (place + count - 1) % count,
        (None, true) => 0,
        (None, false) => count - 1,
    };
    Some(choosable[to])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_arrows_skip_lines_that_cannot_be_chosen_and_wrap_around() {
        let lines = [0, 2, 4];
        assert_eq!(next_choice(&lines, Some(0), true), Some(2));
        assert_eq!(next_choice(&lines, Some(2), true), Some(4));
        assert_eq!(next_choice(&lines, Some(4), true), Some(0));
        assert_eq!(next_choice(&lines, Some(0), false), Some(4));
        assert_eq!(next_choice(&lines, Some(4), false), Some(2));
        // A line that is no longer choosable has no place: start from an end.
        assert_eq!(next_choice(&lines, Some(3), true), Some(0));
        assert_eq!(next_choice(&lines, None, true), Some(0));
        assert_eq!(next_choice(&lines, None, false), Some(4));
        assert_eq!(next_choice(&[], None, true), None);
    }

    /// The locked secrets of a file of ours with one connection.
    fn locked_file() -> Arc<Locked> {
        use vireo_remote::exchange::archive;
        use vireo_remote::{Auth, Connection, Secret};
        let connection = Connection {
            id: "a".into(),
            name: "A".into(),
            host: "a.example.com".into(),
            user: "ana".into(),
            auth: Auth::Password,
            ..Connection::default()
        };
        let mut secrets = Secrets::default();
        secrets.entry("a").set(Secret::Password, "hunter2");
        let text = archive::write(&[&connection], Some((secrets, "a good passphrase")))
            .expect("the file is written");
        let opened = archive::read(&text).expect("the file is read");
        Arc::new(opened.locked.expect("the secrets are locked"))
    }

    #[test]
    fn an_answer_is_for_the_file_it_was_asked_of_and_for_no_other() {
        let asked = locked_file();
        let other = locked_file();
        let waiting = |locked: &Arc<Locked>| Step::Locked {
            locked: Arc::clone(locked),
            error: None,
            opening: true,
        };
        assert!(waiting(&asked).waits_for(&asked));
        // Another file with the same connections, as when the first was left and a copy opened.
        assert!(!waiting(&other).waits_for(&asked));
        assert!(!Step::Preview.waits_for(&asked));
        assert!(!Step::Sources.waits_for(&asked));
    }

    #[test]
    fn a_sentence_starts_with_a_capital() {
        assert_eq!(
            sentence("the passphrase is wrong"),
            "The passphrase is wrong"
        );
        assert_eq!(sentence("Already"), "Already");
        assert_eq!(sentence(""), "");
        assert_eq!(sentence("élan"), "Élan");
    }

    #[test]
    fn a_program_file_is_named_after_the_program_once_known() {
        let file: SharedString = "sitemanager.xml".into();
        assert_eq!(
            format_label(Format::FileZilla, &file),
            "FileZilla (sitemanager.xml)"
        );
        assert_eq!(format_label(Format::Vireo, &file), "sitemanager.xml");
    }
}
