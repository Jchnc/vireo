//! A todo list in a tab of its own: check, add, edit, drag to reorder, and point a todo at a
//! place in a file.

use std::path::{Path, PathBuf};
use std::time::Duration;

use vireo_scratchpad::{FileRef, ItemRef, TodoList};
use vireo_ui::form::{Button, ButtonKind, FieldSize, IconButton, TextField};
use vireo_ui::gpui::assets::IconName;
use vireo_ui::gpui::component::input::{InputEvent, InputState};
use vireo_ui::gpui::component::{ActiveTheme as _, Icon, Sizable as _, h_flex, v_flex};
use vireo_ui::gpui::prelude::FluentBuilder as _;
use vireo_ui::gpui::{
    AnyElement, App, AppContext as _, ClipboardItem, Context, Entity, EventEmitter, FocusHandle,
    Focusable, FontWeight, Hsla, InteractiveElement as _, IntoElement, KeyDownEvent,
    ParentElement as _, Render, SharedString, StatefulInteractiveElement as _, Styled,
    Subscription, Task, Window, div, px, relative,
};
use vireo_ui::menu::{Menu, MenuItem};
use vireo_ui::scrolled;
use vireo_ui::zoom::zoomed;

use super::chip::chip;
use super::library::Library;
use super::refs::typed_at;
use super::tracker::{RefTracker, TrackerEvent};
use crate::drag::DragChip;

/// How long the list waits for a pause in the typing before it is written.
const SAVE_DELAY: Duration = Duration::from_millis(400);
/// How wide the column of todos is, at a zoom of one.
const COLUMN_WIDTH: f32 = 720.0;
/// The height of a todo's row, at a zoom of one.
const ROW_HEIGHT: f32 = 34.0;

/// What a file chosen for a reference is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Pick {
    /// The todo that is being typed in the box at the bottom of the list.
    New,
    /// The todo with this id.
    Todo(u64),
}

/// What the list asks of the window.
pub(crate) enum TodoEvent {
    /// Show the place the todo `id` is about.
    OpenLink { id: u64, link: FileRef },
    /// Choose a file for a todo, from the files of the folders that are open.
    PickFile(Pick),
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
    add: Entity<InputState>,
    /// What was typed in `add` and `edit` last, to tell a `@` just typed from one that is left.
    typed: (String, String),
    /// The place chosen for the todo being typed.
    pending: Option<FileRef>,
    /// The input that edits one todo's text, and which todo it is on.
    edit: Entity<InputState>,
    editing: Option<u64>,
    scroll: vireo_ui::gpui::ScrollHandle,
    save: Option<Task<()>>,
    _subscriptions: Vec<Subscription>,
}

impl Focusable for TodoView {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.add.focus_handle(cx)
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
            cx.subscribe_in(
                &add,
                window,
                |this, input, event: &InputEvent, window, cx| match event {
                    InputEvent::PressEnter { .. } => {
                        let text = input.read(cx).value().to_string();
                        if this.list.add_linked(&text, this.pending.take()).is_some() {
                            input.update(cx, |input, cx| input.set_value("", window, cx));
                            this.changed(cx);
                        }
                    }
                    InputEvent::Change => {
                        let now = input.read(cx).value().to_string();
                        let before = std::mem::replace(&mut this.typed.0, now.clone());
                        if let Some(rest) = typed_at(&before, &now) {
                            this.typed.0.clone_from(&rest);
                            input.update(cx, |input, cx| input.set_value(rest, window, cx));
                            cx.emit(TodoEvent::PickFile(Pick::New));
                        }
                    }
                    _ => {}
                },
            ),
            cx.subscribe_in(
                &edit,
                window,
                |this, input, event: &InputEvent, window, cx| match event {
                    InputEvent::PressEnter { .. } | InputEvent::Blur => {
                        this.commit_edit(window, cx);
                    }
                    InputEvent::Change => {
                        let now = input.read(cx).value().to_string();
                        let before = std::mem::replace(&mut this.typed.1, now.clone());
                        if let (Some(rest), Some(id)) = (typed_at(&before, &now), this.editing) {
                            this.typed.1.clone_from(&rest);
                            input.update(cx, |input, cx| input.set_value(rest, window, cx));
                            cx.emit(TodoEvent::PickFile(Pick::Todo(id)));
                        }
                    }
                    InputEvent::Focus => {}
                },
            ),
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
            add,
            typed: (String::new(), String::new()),
            pending: None,
            edit,
            editing: None,
            scroll: vireo_ui::gpui::ScrollHandle::new(),
            save: None,
            _subscriptions: subscriptions,
        }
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
        self.add.update(cx, |input, cx| input.focus(window, cx));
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
                self.add.update(cx, |input, cx| input.focus(window, cx));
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
        self.edit.update(cx, |input, cx| {
            input.set_value(text, window, cx);
            input.select_all(window, cx);
            input.focus(window, cx);
        });
        cx.notify();
    }

    fn commit_edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self.editing.take() else {
            return;
        };
        let text = self.edit.read(cx).value().to_string();
        let blurred = !self.edit.focus_handle(cx).is_focused(window);
        if self.list.set_text(id, &text) {
            self.changed(cx);
        }
        if !blurred {
            let handle = self.add.focus_handle(cx);
            window.focus(&handle, cx);
        }
        cx.notify();
    }

    fn cancel_edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.editing.take().is_some() {
            let handle = self.add.focus_handle(cx);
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
                .child(TextField::new(("todo-edit", id), &self.edit).bare(true))
                .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                    if event.keystroke.key == "escape" {
                        this.cancel_edit(window, cx);
                    }
                }))
                .into_any_element();
        }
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
            .child(todo.text.clone())
            .on_click(cx.listener(move |this, _, window, cx| this.begin_edit(id, window, cx)))
            .into_any_element()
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
        let (open, view) = (link.clone(), cx.entity().downgrade());
        let menu_link = link.clone();
        chip(("todo-link", id), link, state)
            .on_click(cx.listener(move |_, _, _, cx| {
                cx.emit(TodoEvent::OpenLink {
                    id,
                    link: open.clone(),
                });
            }))
            .menu(move |_, cx| {
                view.update(cx, |_, cx| Self::link_menu(id, &menu_link, cx))
                    .unwrap_or_default()
            })
    }

    /// What a chip's menu offers.
    fn link_menu(id: u64, link: &FileRef, cx: &mut Context<Self>) -> Menu {
        let view = cx.entity().downgrade();
        let (open, path) = (link.clone(), link.path.clone());
        Menu::new()
            .item(MenuItem::new("Open").icon(IconName::ExternalLink).on_view(
                &view,
                move |_, _, cx| {
                    cx.emit(TodoEvent::OpenLink {
                        id,
                        link: open.clone(),
                    });
                },
            ))
            .item(
                MenuItem::new("Choose Another File\u{2026}")
                    .icon(IconName::Link)
                    .on_view(&view, move |_, _, cx| {
                        cx.emit(TodoEvent::PickFile(Pick::Todo(id)));
                    }),
            )
            .item(
                MenuItem::new("Copy Path")
                    .icon(IconName::Copy)
                    .on_click(move |_, cx| {
                        cx.write_to_clipboard(ClipboardItem::new_string(path.clone()));
                    }),
            )
            .separator()
            .item(
                MenuItem::new("Remove the Reference")
                    .icon(IconName::Unlink)
                    .danger()
                    .on_view(&view, move |this, _, cx| {
                        this.list.set_link(id, None);
                        this.changed(cx);
                    }),
            )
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
            .min_h(zoomed(ROW_HEIGHT))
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
            h_flex()
                .flex_none()
                .gap_0p5()
                .child(chip("todo-pending", &reference, state))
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
                                        div().flex_1().child(
                                            TextField::new("todo-add", &self.add).bare(true),
                                        ),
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
