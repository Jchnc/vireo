//! A todo list in a tab of its own: check, add, edit, drag to reorder, and point a todo at a
//! place in a file.

use std::ops::Range;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;

use vireo_scratchpad::{FileRef, Found, ItemRef, Mention, Piece, TodoList, find_mentions, pieces};
use vireo_ui::form::{Button, ButtonKind, FieldSize, IconButton, TextField};
use vireo_ui::gpui::assets::IconName;
use vireo_ui::gpui::component::input::{InputEvent, InputState};
use vireo_ui::gpui::component::{ActiveTheme as _, Icon, Sizable as _, h_flex, v_flex};
use vireo_ui::gpui::prelude::FluentBuilder as _;
use vireo_ui::gpui::{
    AnyElement, App, AppContext as _, Context, Entity, EventEmitter, FocusHandle, Focusable,
    FontWeight, Hsla, InteractiveElement as _, IntoElement, KeyDownEvent, ParentElement as _,
    Render, SharedString, StatefulInteractiveElement as _, Styled, Subscription, Task, WeakEntity,
    Window, div, px, relative,
};
use vireo_ui::scrolled;
use vireo_ui::zoom::{crisp, zoomed};

use super::chip::chip;
use super::chip_menu::{self, ChipAction, OnAction, removal};
use super::library::Library;
use super::ref_field::{Ask, Candidate, OnChip, RefField};
use super::tracker::{RefTracker, TrackerEvent};
use crate::drag::DragChip;

/// How long the list waits for a pause in the typing before it is written.
const SAVE_DELAY: Duration = Duration::from_millis(400);
/// How wide the column of todos is, at a zoom of one.
const COLUMN_WIDTH: f32 = 720.0;
/// The height of a todo's row, at a zoom of one.
const ROW_HEIGHT: f32 = 34.0;
/// The height of the box a todo is written in, at a zoom of one.
const FIELD_HEIGHT: f32 = 28.0;

/// What a file chosen for a reference is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Pick {
    /// The todo that is being typed in the box at the bottom of the list.
    New,
    /// The todo with this id.
    Todo(u64),
}

/// Which of the list's two fields is meant.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Field {
    /// The box a new todo is typed in.
    Add,
    /// The box the todo being edited is in.
    Edit,
}

/// What the list asks of the window.
pub(crate) enum TodoEvent {
    /// Show the place the todo `id` is about.
    OpenLink { id: u64, link: FileRef },
    /// Do with the place of a chip, in a todo's words or the box they are typed in, what its
    /// menu offers or a click asks.
    Chip { link: FileRef, action: ChipAction },
    /// Choose a file for a todo, from the files of the folders that are open.
    PickFile(Pick),
    /// The menu of an `@` typed in a field is wanted; answer with [`TodoView::offer`].
    Ask { field: Field, ask: Ask },
    /// The words of the todo `id` were kept with `@file:line` mentions typed in them: answer
    /// with [`TodoView::relink`] when they name files, which makes them chips.
    Mentions { id: u64, text: String },
    /// A space was typed after the `mention`, which is written `words`, in a field: answer with
    /// [`TodoView::link_typed`] when it names a file, which makes it a chip.
    Typed {
        field: Field,
        mention: Mention,
        words: String,
    },
}

impl EventEmitter<TodoEvent> for TodoView {}

/// A todo being dragged to another place in its list.
#[derive(Clone)]
struct Dragged {
    from: usize,
    text: SharedString,
}

pub(crate) struct TodoView {
    item: ItemRef,
    file: PathBuf,
    /// The folder of the project the list belongs to, for a project's list.
    home: Option<PathBuf>,
    library: Entity<Library>,
    tracker: Entity<RefTracker>,
    list: TodoList,
    title: Entity<InputState>,
    add: RefField,
    /// The place chosen for the todo being typed.
    pending: Option<FileRef>,
    /// The input that edits one todo's text, and which todo it is on.
    edit: RefField,
    editing: Option<u64>,
    scroll: vireo_ui::gpui::ScrollHandle,
    save: Option<Task<()>>,
    _subscriptions: Vec<Subscription>,
}

impl Focusable for TodoView {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.add.input().focus_handle(cx)
    }
}

impl TodoView {
    pub(crate) fn new(
        item: ItemRef,
        file: PathBuf,
        home: Option<PathBuf>,
        list: TodoList,
        (library, tracker): (Entity<Library>, Entity<RefTracker>),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let title = cx.new(|cx| {
            let mut state = InputState::new(window, cx).placeholder("Untitled list");
            state.set_value(list.title.clone(), window, cx);
            state
        });
        let add = cx.new(|cx| InputState::new(window, cx).placeholder("Add a todo"));
        let edit = cx.new(|cx| InputState::new(window, cx));
        let subscriptions = vec![
            cx.subscribe_in(&title, window, |this, input, event: &InputEvent, _, cx| {
                if matches!(event, InputEvent::Change) {
                    let text = input.read(cx).value().to_string();
                    this.list.title = text;
                    this.changed(cx);
                }
            }),
            cx.subscribe_in(&add, window, Self::add_event),
            cx.subscribe_in(&edit, window, Self::edit_event),
            cx.subscribe(&tracker, |_, _, _: &TrackerEvent, cx| cx.notify()),
        ];
        Self {
            item,
            file,
            home,
            library,
            tracker,
            list,
            title,
            add: RefField::new(add),
            pending: None,
            edit: RefField::new(edit),
            editing: None,
            scroll: vireo_ui::gpui::ScrollHandle::new(),
            save: None,
            _subscriptions: subscriptions,
        }
    }

    /// What happened in the box for a new todo.
    fn add_event(
        &mut self,
        _: &Entity<InputState>,
        event: &InputEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            InputEvent::PressEnter { .. } if self.add.just_taken() => {}
            InputEvent::PressEnter { .. } => {
                let text = self.add.text(cx);
                if let Some(id) = self.list.add_linked(&text, self.pending.take()) {
                    self.add.set_text("", window, cx);
                    self.changed(cx);
                    Self::mentioned(id, &text, cx);
                }
            }
            InputEvent::Change => self.field_changed(Field::Add, cx),
            InputEvent::Focus => self.add.focused_again(),
            InputEvent::Blur => {}
        }
    }

    /// What happened in the box of the todo being edited.
    fn edit_event(
        &mut self,
        _: &Entity<InputState>,
        event: &InputEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            InputEvent::PressEnter { .. } if self.edit.just_taken() => {}
            InputEvent::PressEnter { .. } => self.commit_edit(window, cx),
            // The menu of a chip in the box has the focus while it is open.
            InputEvent::Blur if self.edit.blur_ends_typing() => self.commit_edit(window, cx),
            InputEvent::Blur => {}
            InputEvent::Change => self.field_changed(Field::Edit, cx),
            InputEvent::Focus => self.edit.focused_again(),
        }
    }

    fn field(&mut self, field: Field) -> &mut RefField {
        match field {
            Field::Add => &mut self.add,
            Field::Edit => &mut self.edit,
        }
    }

    /// The menu of the chip `chip` typed in a field was used: the words change, or it is for
    /// the window to do.
    fn field_acted(
        &mut self,
        field: Field,
        (link, range): (FileRef, Range<usize>),
        action: ChipAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(action) = self.field(field).act((&link, range), action, window, cx) {
            cx.emit(TodoEvent::Chip { link, action });
        } else {
            self.field_changed(field, cx);
        }
    }

    /// The text of a field changed: asks the window for the menu of an `@` typed in it.
    fn field_changed(&mut self, field: Field, cx: &mut Context<Self>) {
        if let Some(mention) = self.field(field).finished(cx) {
            let words = self.field(field).text(cx)[mention.range.clone()].to_owned();
            cx.emit(TodoEvent::Typed {
                field,
                mention,
                words,
            });
        }
        if let Some(ask) = self.field(field).changed(cx) {
            cx.emit(TodoEvent::Ask { field, ask });
        }
        cx.notify();
    }

    /// Makes the mention that was typed in a field the chip for the place it names.
    pub(crate) fn link_typed(
        &mut self,
        field: Field,
        (mention, words): (&Mention, &str),
        reference: &FileRef,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.field(field)
            .link_typed((mention, words), reference, window, cx);
        cx.notify();
    }

    /// Shows the menu the window made for what a field asked.
    pub(crate) fn offer(
        &mut self,
        field: Field,
        ask: &Ask,
        items: Vec<Candidate>,
        cx: &mut Context<Self>,
    ) {
        self.field(field).offer(ask, items);
        cx.notify();
    }

    /// What the tab is called.
    pub(crate) fn title(&self) -> SharedString {
        if self.list.title.trim().is_empty() {
            "Todo list".into()
        } else {
            self.list.title.clone().into()
        }
    }

    /// Puts the cursor in the box for the first todo, for a list that was just made: what is
    /// typed there is the list, and the title above it can be clicked when it is wanted.
    pub(crate) fn focus_new_item(&self, window: &mut Window, cx: &mut Context<Self>) {
        self.add
            .input()
            .update(cx, |input, cx| input.focus(window, cx));
    }

    /// The folder of the project the list belongs to, which its references are kept inside of.
    pub(crate) fn home(&self) -> Option<&Path> {
        self.home.as_deref()
    }

    /// Points a todo at the place `reference` names: one that is being typed waits for the
    /// text, one that is in the list is changed at once.
    pub(crate) fn set_reference(
        &mut self,
        pick: Pick,
        reference: FileRef,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match pick {
            Pick::New => {
                self.pending = Some(reference);
                self.add
                    .input()
                    .update(cx, |input, cx| input.focus(window, cx));
            }
            Pick::Todo(id) => {
                self.list.set_link(id, Some(reference));
                self.changed(cx);
            }
        }
        cx.notify();
    }

    /// Adds a todo about a place, as when one is made from the editor.
    pub(crate) fn add_todo(&mut self, text: &str, link: Option<FileRef>, cx: &mut Context<Self>) {
        if self.list.add_linked(text, link).is_some() {
            self.changed(cx);
        }
    }

    /// The list changed: tells the library and writes the file once the typing pauses.
    fn changed(&mut self, cx: &mut Context<Self>) {
        let (title, counts) = (self.list.title.clone(), self.list.counts());
        let item = self.item.clone();
        self.library.update(cx, |library, cx| {
            library.patch(&item, &title, Some(counts), cx);
        });
        self.save = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(SAVE_DELAY).await;
            let _ = this.update(cx, |this, _| this.write());
        }));
        cx.notify();
    }

    /// Queues the file to be written with the list as it is.
    fn write(&mut self) {
        self.save = None;
        let list = self.list.clone();
        crate::persist::write(self.file.clone(), move || list.to_bytes());
    }

    /// Writes what is still waiting for the typing to pause.
    pub(crate) fn flush(&mut self) {
        if self.save.is_some() {
            self.write();
        }
    }

    fn begin_edit(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        let Some(todo) = self.list.items.iter().find(|todo| todo.id == id) else {
            return;
        };
        let text = todo.text.clone();
        self.editing = Some(id);
        self.edit.set_text(&text, window, cx);
        self.edit.input().update(cx, |input, cx| {
            input.select_all(window, cx);
            input.focus(window, cx);
        });
        cx.notify();
    }

    fn commit_edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self.editing.take() else {
            return;
        };
        let text = self.edit.text(cx);
        let blurred = !self.edit.input().focus_handle(cx).is_focused(window);
        self.edit.dismiss();
        if self.list.set_text(id, &text) {
            self.changed(cx);
            Self::mentioned(id, &text, cx);
        }
        if !blurred {
            let handle = self.add.input().focus_handle(cx);
            window.focus(&handle, cx);
        }
        cx.notify();
    }

    /// Asks for the `@file:line` mentions in the words of the todo `id`, as they were kept, to
    /// be made chips if they name files.
    fn mentioned(id: u64, words: &str, cx: &mut Context<Self>) {
        let words = words.trim();
        if !find_mentions(words).is_empty() {
            cx.emit(TodoEvent::Mentions {
                id,
                text: words.to_owned(),
            });
        }
    }

    /// Writes `linked` over the words `typed` of the todo `id`, which have chips in place of the
    /// mentions in them, unless the words changed since.
    pub(crate) fn relink(&mut self, id: u64, typed: &str, linked: &str, cx: &mut Context<Self>) {
        let unchanged = self
            .list
            .items
            .iter()
            .any(|todo| todo.id == id && todo.text == typed);
        if unchanged && self.list.set_text(id, linked) {
            self.changed(cx);
        }
    }

    fn cancel_edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.editing.take().is_some() {
            self.edit.dismiss();
            let handle = self.add.input().focus_handle(cx);
            window.focus(&handle, cx);
            cx.notify();
        }
    }

    fn move_todo(&mut self, dragged: &Dragged, to: usize, cx: &mut Context<Self>) {
        self.list.move_to(dragged.from, to);
        self.changed(cx);
    }

    /// The text of a todo, or the box it is being edited in.
    fn render_text(&self, index: usize, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let todo = &self.list.items[index];
        let (id, done) = (todo.id, todo.done);
        if self.editing == Some(id) {
            return div()
                .flex_1()
                .min_w_0()
                .h(crisp(FIELD_HEIGHT))
                .child(self.field_element(Field::Edit, ("todo-edit", id), cx))
                .capture_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                    if this.edit.key(event, window, cx) {
                        cx.stop_propagation();
                        cx.notify();
                    } else if event.keystroke.key == "escape" {
                        this.cancel_edit(window, cx);
                    }
                }))
                .into_any_element();
        }
        let words = self.render_words(index, done, cx);
        div()
            .id(("todo-text", id))
            .flex_1()
            .min_w_0()
            .py_1()
            .cursor_text()
            .text_color(if done {
                theme.muted_foreground
            } else {
                theme.foreground
            })
            .when(done, Styled::line_through)
            .child(words)
            .on_click(cx.listener(move |this, _, window, cx| this.begin_edit(id, window, cx)))
            .into_any_element()
    }

    /// The text of a todo as it reads: its words, and its references as chips between them.
    fn render_words(&self, index: usize, done: bool, cx: &mut Context<Self>) -> AnyElement {
        let todo = &self.list.items[index];
        let id = todo.id;
        let cut = pieces(&todo.text);
        // Words that hold no reference are one text, which wraps as text does.
        if let [Piece::Words(only)] = cut.as_slice() {
            return div().child((*only).to_owned()).into_any_element();
        }
        let view = cx.entity().downgrade();
        let mut parts: Vec<AnyElement> = Vec::new();
        for (at, piece) in cut.into_iter().enumerate() {
            match piece {
                Piece::Words(text) => {
                    // Each word on its own so that the line breaks between them, with the
                    // chips among them.
                    parts.extend(
                        text.split_inclusive(' ').map(|word| {
                            div().flex_none().child(word.to_owned()).into_any_element()
                        }),
                    );
                }
                Piece::Place(found) => {
                    let state = self.tracker.update(cx, |tracker, cx| {
                        tracker.state(&found.reference, self.home.as_deref(), cx)
                    });
                    let on = Self::words_actions(&view, id, &found);
                    let (view, link) = (view.clone(), found.reference.clone());
                    let menu_state = state.clone();
                    parts.push(
                        div()
                            .flex_none()
                            .px_0p5()
                            .opacity(if done { 0.7 } else { 1.0 })
                            .child(
                                chip(("todo-ref", id * 1000 + at as u64), &found.reference, state)
                                    .on_click(move |event, _, cx| {
                                        let action = ChipAction::opening(vireo_ui::primary_held(
                                            &event.modifiers(),
                                        ));
                                        let _ = view.update(cx, |_, cx| {
                                            cx.emit(TodoEvent::Chip {
                                                link: link.clone(),
                                                action,
                                            });
                                        });
                                        cx.stop_propagation();
                                    })
                                    .menu(move |_, _| chip_menu::menu(&menu_state, &on)),
                            )
                            .into_any_element(),
                    );
                }
            }
        }
        h_flex()
            .flex_wrap()
            .items_center()
            .children(parts)
            .into_any_element()
    }

    /// One of the two boxes of the list, with its references as chips and its menu.
    fn field_element(
        &self,
        field: Field,
        id: impl Into<vireo_ui::gpui::ElementId>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let view = cx.entity().downgrade();
        let (acting, telling, picker) = (view.clone(), view.clone(), view);
        let which = match field {
            Field::Add => &self.add,
            Field::Edit => &self.edit,
        };
        let open = move |link, _: &mut Window, cx: &mut App| {
            let _ = acting.update(cx, |_, cx| {
                cx.emit(TodoEvent::Chip {
                    link,
                    action: ChipAction::Open,
                });
            });
        };
        let act: OnChip = Rc::new(move |link, range, action, window, cx| {
            let _ = telling.update(cx, |this, cx| {
                this.field_acted(field, (link, range), action, window, cx);
            });
        });
        which.render(
            id,
            (&self.tracker, self.home.clone()),
            zoomed(14.0),
            (open, act),
            move |index, window, cx| {
                let _ = picker.update(cx, |this, cx| {
                    this.field(field).pick(index, window, cx);
                    cx.notify();
                });
            },
            cx,
        )
    }

    /// The chip of the place a todo is about: it opens the file there, or, when the file is
    /// gone, asks for another. The menu of the chip has the rest.
    fn render_link(
        &self,
        id: u64,
        link: &FileRef,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let state = self.tracker.update(cx, |tracker, cx| {
            tracker.state(link, self.home.as_deref(), cx)
        });
        let open = link.clone();
        let on = Self::link_actions(&cx.entity().downgrade(), Pick::Todo(id), link);
        let menu_state = state.clone();
        chip(("todo-link", id), link, state)
            .on_click(cx.listener(move |_, _, _, cx| {
                cx.emit(TodoEvent::OpenLink {
                    id,
                    link: open.clone(),
                });
            }))
            .menu(move |_, _| chip_menu::menu(&menu_state, &on))
    }

    /// What the menu of a chip that holds no words does, as the link of a todo or the one waiting
    /// to be added is: it is the todo that is changed.
    fn link_actions(view: &WeakEntity<Self>, pick: Pick, link: &FileRef) -> OnAction {
        let (view, link) = (view.clone(), link.clone());
        Rc::new(move |action, _, cx| {
            let _ = view.update(cx, |this, cx| this.link_acted(pick, &link, action, cx));
        })
    }

    /// The menu of the chip of the link of `pick` was used.
    fn link_acted(
        &mut self,
        pick: Pick,
        link: &FileRef,
        action: ChipAction,
        cx: &mut Context<Self>,
    ) {
        match (action, pick) {
            (ChipAction::Edit, pick) => cx.emit(TodoEvent::PickFile(pick)),
            (ChipAction::Remove, Pick::Todo(id)) => {
                self.list.set_link(id, None);
                self.changed(cx);
            }
            (ChipAction::Remove, Pick::New) => {
                self.pending = None;
                cx.notify();
            }
            // A todo whose file is gone asks for another where it is opened.
            (ChipAction::Open, Pick::Todo(id)) => cx.emit(TodoEvent::OpenLink {
                id,
                link: link.clone(),
            }),
            _ => cx.emit(TodoEvent::Chip {
                link: link.clone(),
                action,
            }),
        }
    }

    /// What the menu of a chip in the words of the todo `id` does, the chip being `found`.
    fn words_actions(view: &WeakEntity<Self>, id: u64, found: &Found) -> OnAction {
        let (view, found) = (view.clone(), found.clone());
        Rc::new(move |action, window, cx| {
            let _ = view.update(cx, |this, cx| {
                this.words_acted(id, &found, action, window, cx);
            });
        })
    }

    /// The menu of the chip `found` in the words of the todo `id` was used.
    fn words_acted(
        &mut self,
        id: u64,
        found: &Found,
        action: ChipAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match action {
            ChipAction::Edit => self.reopen_reference(id, found, window, cx),
            ChipAction::Remove => {
                let Some(todo) = self.list.items.iter().find(|todo| todo.id == id) else {
                    return;
                };
                let mut text = todo.text.clone();
                if let Some(cut) = removal(&text, found.range.clone()) {
                    text.replace_range(cut, "");
                    if self.list.set_text(id, &text) {
                        self.changed(cx);
                    }
                }
            }
            _ => cx.emit(TodoEvent::Chip {
                link: found.reference.clone(),
                action,
            }),
        }
    }

    /// Changes where a reference in the words of a todo points: the todo is edited, with the
    /// reference written out as it is typed, which the menu of `@` then completes.
    fn reopen_reference(
        &mut self,
        id: u64,
        found: &Found,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(link) = self
            .list
            .items
            .iter()
            .find(|todo| todo.id == id)
            .and_then(|todo| todo.text.get(found.range.clone()))
            .map(str::to_owned)
        else {
            return;
        };
        self.begin_edit(id, window, cx);
        self.edit.rewrite(
            (found.range.clone(), &link),
            &found.reference.mention(),
            window,
            cx,
        );
        self.field_changed(Field::Edit, cx);
    }

    /// The buttons that show while the pointer is on a todo: point it at a file, or take the
    /// reference away, and delete.
    fn render_row_buttons(
        id: u64,
        linked: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let side = |item: &'static str, icon: IconName, tip: &'static str| {
            IconButton::new((item, id), icon).row().tooltip(tip)
        };
        let link = if linked {
            side("todo-unlink", IconName::Unlink, "Remove the Reference").on_click(cx.listener(
                move |this, _, _, cx| {
                    this.list.set_link(id, None);
                    this.changed(cx);
                },
            ))
        } else {
            side("todo-link-here", IconName::AtSign, "Reference a File").on_click(cx.listener(
                move |_, _, _, cx| {
                    cx.emit(TodoEvent::PickFile(Pick::Todo(id)));
                },
            ))
        };
        h_flex()
            .flex_none()
            .gap_0p5()
            .invisible()
            .group_hover("todo-row", Styled::visible)
            .child(link)
            .child(
                side("todo-delete", IconName::Trash, "Delete").on_click(cx.listener(
                    move |this, _, _, cx| {
                        this.list.remove(id);
                        this.changed(cx);
                    },
                )),
            )
    }

    fn render_row(&self, index: usize, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let todo = &self.list.items[index];
        let (id, done) = (todo.id, todo.done);
        let dragged = Dragged {
            from: index,
            text: todo.text.clone().into(),
        };
        let check = IconButton::new(
            ("todo-check", index),
            if done {
                IconName::CircleCheck
            } else {
                IconName::Circle
            },
        )
        .size(FieldSize::Small)
        .text_color(if done {
            theme.primary
        } else {
            theme.muted_foreground
        })
        .tooltip(if done {
            "Mark as Not Done"
        } else {
            "Mark as Done"
        })
        .on_click(cx.listener(move |this, _, _, cx| {
            this.list.toggle(id);
            this.changed(cx);
        }));
        let link = todo
            .link
            .as_ref()
            .map(|link| self.render_link(id, link, cx));
        let linked = link.is_some();
        h_flex()
            .id(("todo-row", id))
            .group("todo-row")
            .w_full()
            .min_h(crisp(ROW_HEIGHT))
            .px_1()
            .gap_1()
            .items_center()
            .rounded(theme.radius)
            .border_t_2()
            .border_color(Hsla::transparent_black())
            .hover(|style| style.bg(theme.list_hover))
            .drag_over::<Dragged>({
                let accent = theme.primary;
                move |style, from, _, _| {
                    if from.from < index {
                        style.border_t_0().border_b_2().border_color(accent)
                    } else {
                        style.border_color(accent)
                    }
                }
            })
            .on_drop(
                cx.listener(move |this, from: &Dragged, _, cx| this.move_todo(from, index, cx)),
            )
            .on_drag(dragged, |dragged, _, _, cx| {
                cx.new(|_| DragChip::new(dragged.text.clone()))
            })
            .child(check)
            .child(self.render_text(index, cx))
            .children(link)
            .child(Self::render_row_buttons(id, linked, cx))
            .into_any_element()
    }

    /// The line under the title: how many are done, the bar that shows it and what clears them.
    fn render_summary(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let (done, total) = self.list.counts();
        let share = if total == 0 {
            0.0
        } else {
            #[expect(clippy::cast_precision_loss, reason = "a list has a few dozen todos")]
            let share = done as f32 / total as f32;
            share
        };
        let summary = match total {
            0 => "Nothing to do yet".to_owned(),
            _ if done == total => "All done".to_owned(),
            _ => format!("{done} of {total} done"),
        };
        v_flex()
            .gap_2()
            .child(
                h_flex()
                    .h(zoomed(24.0))
                    .items_center()
                    .justify_between()
                    .text_size(zoomed(12.0))
                    .text_color(theme.muted_foreground)
                    .child(summary)
                    .when(done > 0, |row| {
                        row.child(
                            Button::new("todo-clear-done", "Clear done")
                                .kind(ButtonKind::Ghost)
                                .size(FieldSize::Small)
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.list.clear_done();
                                    this.changed(cx);
                                })),
                        )
                    }),
            )
            .child(
                div()
                    .h(px(2.0))
                    .w_full()
                    .rounded(px(1.0))
                    .bg(theme.border)
                    .child(
                        div()
                            .h_full()
                            .w(relative(share))
                            .rounded(px(1.0))
                            .bg(theme.primary),
                    ),
            )
            .into_any_element()
    }
}

impl Render for TodoView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let rows: Vec<AnyElement> = (0..self.list.items.len())
            .map(|at| self.render_row(at, cx))
            .collect();
        let pending = self.pending.clone().map(|reference| {
            let state = self.tracker.update(cx, |tracker, cx| {
                tracker.state(&reference, self.home.as_deref(), cx)
            });
            let on = Self::link_actions(&cx.entity().downgrade(), Pick::New, &reference);
            let menu_state = state.clone();
            h_flex()
                .flex_none()
                .gap_0p5()
                .child(
                    chip("todo-pending", &reference, state)
                        .menu(move |_, _| chip_menu::menu(&menu_state, &on)),
                )
                .child(
                    IconButton::new("todo-pending-clear", IconName::X)
                        .size(FieldSize::Small)
                        .tooltip("Remove the Reference")
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.pending = None;
                            cx.notify();
                        })),
                )
        });
        div()
            .id("todo-view")
            .size_full()
            .bg(theme.background)
            .text_color(theme.foreground)
            .text_size(zoomed(14.0))
            .child(scrolled(
                div()
                    .id("todo-scroll")
                    .size_full()
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll)
                    .child(
                        v_flex()
                            .w_full()
                            .max_w(zoomed(COLUMN_WIDTH))
                            .mx_auto()
                            .px_6()
                            .pt_8()
                            .pb_12()
                            .gap_4()
                            .child(
                                div().ml(px(-8.0)).font_weight(FontWeight::SEMIBOLD).child(
                                    TextField::new("todo-title", &self.title)
                                        .bare(true)
                                        .text_size(zoomed(24.0)),
                                ),
                            )
                            .child(self.render_summary(cx))
                            .child(v_flex().gap_0p5().children(rows))
                            .child(
                                h_flex()
                                    .items_center()
                                    .gap_1()
                                    .px_1()
                                    .child(
                                        div()
                                            .w(zoomed(24.0))
                                            .flex()
                                            .justify_center()
                                            .text_color(theme.muted_foreground)
                                            .child(Icon::new(IconName::Plus).small()),
                                    )
                                    .child(
                                        div()
                                            .flex_1()
                                            .h(crisp(FIELD_HEIGHT))
                                            .child(self.field_element(Field::Add, "todo-add", cx))
                                            .capture_key_down(cx.listener(
                                                |this, event: &KeyDownEvent, window, cx| {
                                                    if this.add.key(event, window, cx) {
                                                        cx.stop_propagation();
                                                        cx.notify();
                                                    }
                                                },
                                            )),
                                    )
                                    .children(pending)
                                    .child(
                                        IconButton::new("todo-add-reference", IconName::AtSign)
                                            .size(FieldSize::Small)
                                            .tooltip("Reference a File")
                                            .on_click(cx.listener(|_, _, _, cx| {
                                                cx.emit(TodoEvent::PickFile(Pick::New));
                                            })),
                                    ),
                            ),
                    ),
                &self.scroll,
            ))
    }
}
