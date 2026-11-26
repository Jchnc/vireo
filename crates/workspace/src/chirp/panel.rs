//! The Requests view of the sidebar: the collections of the folder, as a tree of the requests
//! they hold, and the history of what was sent, by day. Either is searched with one field.

use std::collections::HashSet;
use std::ops::Range;
use std::path::PathBuf;

use vireo_chirp::collection::{self, Collection, Saved, Source};
use vireo_chirp::history::History;
use vireo_chirp::{Request, curl};
// The derive inside `actions!` expands to `gpui::...` paths.
use vireo_ui::confirm::{Prompt, confirm};
use vireo_ui::form::{Button, ButtonKind, FieldSize, IconButton, SearchField};
use vireo_ui::gpui;
use vireo_ui::gpui::assets::IconName;
use vireo_ui::gpui::component::input::{InputEvent, InputState};
use vireo_ui::gpui::component::{
    ActiveTheme as _, Icon, Sizable as _, WindowExt as _, h_flex, v_flex,
};
use vireo_ui::gpui::prelude::FluentBuilder as _;
use vireo_ui::gpui::{
    AnyElement, App, AppContext as _, ClipboardItem, Context, Entity, EventEmitter, FocusHandle,
    Focusable, FontWeight, Hsla, InteractiveElement as _, IntoElement, ParentElement as _, Render,
    ScrollStrategy, SharedString, StatefulInteractiveElement as _, Styled as _, Subscription,
    UniformListScrollHandle, Window, actions, div, uniform_list,
};
use vireo_ui::list::{Disclosure, ListRow, TabItem, TabShape};
use vireo_ui::loading::{Lead, SkeletonRows};
use vireo_ui::menu::{ContextMenuExt as _, Menu, MenuItem};
use vireo_ui::scrolled;
use vireo_ui::toast::Toast;
use vireo_ui::tool_strip::Tool;
use vireo_ui::zoom::zoomed;

use super::bar::method_color;
use super::hub::{Hub, HubEvent};
use super::response_pane::status_color;
use super::save::SavedAs;
use super::view::Origin;
use crate::local_history::now_seconds;

const KEY_CONTEXT: &str = "RequestsPanel";

actions!(
    requests_panel,
    [SelectNext, SelectPrevious, OpenSelected, ClearSearch]
);

/// Registers the panel's key bindings. Call once at startup.
pub(crate) fn init(cx: &mut App) {
    use vireo_ui::gpui::KeyBinding;
    let context = Some(KEY_CONTEXT);
    cx.bind_keys([
        KeyBinding::new("down", SelectNext, context),
        KeyBinding::new("up", SelectPrevious, context),
        KeyBinding::new("enter", OpenSelected, context),
        KeyBinding::new("escape", ClearSearch, context),
    ]);
}

/// A request to show in a tab.
#[derive(Clone)]
pub(crate) struct Opened {
    /// The request.
    pub request: Request,
    /// The `.http` file it is of, when it is of one.
    pub origin: Option<Origin>,
    /// What the tab is called.
    pub title: Option<String>,
    /// Where it is saved.
    pub saved_as: Option<SavedAs>,
    /// Whether to send it at once.
    pub send: bool,
}

/// What the panel cannot do without asking the person, which the window does.
#[derive(Clone)]
pub(crate) enum Ask {
    /// A name for a new collection.
    NewCollection,
    /// A name for a new request in the collection at the path.
    NewIn(PathBuf),
    /// A new name for a request.
    Rename(SavedAs),
    /// A new name for a collection, by its file.
    RenameCollection(PathBuf),
    /// Another collection for a request to go to.
    MoveTo(SavedAs),
    /// A name and a place for a request of the history.
    SaveFromHistory(Request),
}

/// What the panel asks of the window.
pub(crate) enum PanelEvent {
    /// Show a request in a tab.
    Open(Opened),
    /// Show a file, at a line counted from 0.
    OpenFile { path: PathBuf, line: usize },
    /// Make a request tab with nothing in it.
    New,
    /// Ask for a name or a place, and go on from there.
    Ask(Ask),
}

impl EventEmitter<PanelEvent> for RequestsPanel {}

/// Which list the panel shows.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Show {
    Collections,
    History,
}

/// A row of the list.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Row {
    /// The title of a group of rows.
    Heading(String),
    /// A collection, with how many of its requests are listed.
    Collection {
        at: usize,
        open: bool,
        listed: usize,
    },
    /// A request of a collection.
    Request { collection: usize, at: usize },
    /// An item of the history, by its place in it.
    Sent(usize),
}

pub(crate) struct RequestsPanel {
    hub: Entity<Hub>,
    search: Entity<InputState>,
    show: Show,
    rows: Vec<Row>,
    /// The collections whose state is not the one they start in: the saved ones start open and
    /// the files of the project closed.
    toggled: HashSet<PathBuf>,
    /// What the rows were worked out for, since clearing the field does not say so.
    searched: String,
    scroll: UniformListScrollHandle,
    focus: FocusHandle,
    /// The row the keys are on.
    selected: Option<usize>,
    /// What the tab that shows is saved as.
    shown: Option<SavedAs>,
    _subscriptions: [Subscription; 2],
}

impl Focusable for RequestsPanel {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

/// The tools of the sidebar's header.
pub(crate) fn tools(panel: &Entity<RequestsPanel>, cx: &App) -> Vec<Tool> {
    let history = panel.read(cx).show == Show::History;
    let mut tools = vec![
        Tool::new("requests-new", IconName::Plus, "New Request")
            .on_view(panel, |_, _, cx| cx.emit(PanelEvent::New)),
    ];
    if history {
        tools.push(
            Tool::new("requests-clear", IconName::Trash, "Clear the History")
                .disabled(panel.read(cx).hub.read(cx).history.items().is_empty())
                .on_view(panel, |this, _, cx| {
                    this.hub.update(cx, Hub::clear_history);
                }),
        );
    } else {
        tools.push(
            Tool::new(
                "requests-new-collection",
                IconName::FolderPlus,
                "New Collection…",
            )
            .on_view(panel, |_, _, cx| {
                cx.emit(PanelEvent::Ask(Ask::NewCollection));
            }),
        );
        tools.push(
            Tool::new(
                "requests-refresh",
                IconName::RefreshCw,
                "Read the Folder Again",
            )
            .on_view(panel, |this, _, cx| this.hub.update(cx, Hub::reload)),
        );
    }
    tools
}

/// The address without its scheme, which says nothing in a list.
fn short(url: &str) -> &str {
    url.split_once("://").map_or(url, |(_, rest)| rest)
}

/// A method in the short form a list can hold.
fn abbreviated(method: &str) -> &str {
    match method {
        "DELETE" => "DEL",
        "OPTIONS" => "OPT",
        other => other,
    }
}

/// Whether a saved request answers a search: each word is in its name, its method, its address
/// or the name of its collection.
fn saved_matches(collection: &Collection, saved: &Saved, query: &str) -> bool {
    let text = format!(
        "{} {} {} {} {}",
        saved.label, saved.request.method, saved.request.url, collection.name, collection.relative
    )
    .to_lowercase();
    query
        .split_whitespace()
        .all(|word| text.contains(&word.to_lowercase()))
}

/// The rows of the collections: the saved ones, then the files of the project. Searching lists
/// the collections that have a match, open, with only the requests that match.
fn collection_rows(
    collections: &[Collection],
    toggled: &HashSet<PathBuf>,
    query: &str,
) -> Vec<Row> {
    let searching = !query.trim().is_empty();
    let mut rows = Vec::new();
    for (source, heading) in [
        (Source::Saved, "Collections"),
        (Source::Project, "Project files"),
    ] {
        let mut group = Vec::new();
        for (at, collection) in collections.iter().enumerate() {
            if collection.source != source {
                continue;
            }
            let matching: Vec<usize> = collection
                .requests
                .iter()
                .enumerate()
                .filter(|(_, saved)| !searching || saved_matches(collection, saved, query))
                .map(|(index, _)| index)
                .collect();
            if searching && matching.is_empty() {
                continue;
            }
            let starts_open = source == Source::Saved;
            let open = searching || starts_open != toggled.contains(&collection.path);
            group.push(Row::Collection {
                at,
                open,
                listed: matching.len(),
            });
            if open {
                group.extend(matching.into_iter().map(|index| Row::Request {
                    collection: at,
                    at: index,
                }));
            }
        }
        if !group.is_empty() {
            rows.push(Row::Heading(heading.to_owned()));
            rows.extend(group);
        }
    }
    rows
}

/// The rows of the history: a heading for each day, then what was sent on it.
fn history_rows(history: &History, query: &str, now: i64, utc_offset: i64) -> Vec<Row> {
    let mut rows = Vec::new();
    for group in history.groups(query.trim(), now, utc_offset) {
        rows.push(Row::Heading(group.label));
        rows.extend(group.items.into_iter().map(Row::Sent));
    }
    rows
}

fn now() -> i64 {
    i64::try_from(now_seconds()).unwrap_or(i64::MAX)
}

impl RequestsPanel {
    pub(crate) fn new(hub: Entity<Hub>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("Search requests"));
        let typed = cx.subscribe(&search, |this, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                this.rebuild(cx);
            }
        });
        let changed = cx.subscribe(&hub, |this, _, _: &HubEvent, cx| this.rebuild(cx));
        let mut panel = Self {
            hub,
            search,
            show: Show::Collections,
            rows: Vec::new(),
            toggled: HashSet::new(),
            searched: String::new(),
            scroll: UniformListScrollHandle::new(),
            focus: cx.focus_handle(),
            selected: None,
            shown: None,
            _subscriptions: [typed, changed],
        };
        panel.work_out_rows(cx);
        panel
    }

    /// Tells what the tab that shows is saved as, so that its row is marked.
    pub(crate) fn set_shown(&mut self, shown: Option<SavedAs>, cx: &mut Context<Self>) {
        if self.shown != shown {
            self.shown = shown;
            self.selected = None;
            cx.notify();
        }
    }

    /// Puts the cursor in the search field.
    pub(crate) fn focus_search(&self, window: &mut Window, cx: &mut Context<Self>) {
        let handle = self.search.focus_handle(cx);
        window.focus(&handle, cx);
    }

    /// Shows the history, or the collections.
    pub(crate) fn show_history(&mut self, history: bool, cx: &mut Context<Self>) {
        self.show = if history {
            Show::History
        } else {
            Show::Collections
        };
        self.selected = None;
        self.rebuild(cx);
    }

    fn query(&self, cx: &App) -> String {
        self.search.read(cx).value().trim().to_owned()
    }

    fn rebuild(&mut self, cx: &mut Context<Self>) {
        self.work_out_rows(cx);
        cx.notify();
    }

    /// Works out the rows from the hub, the search and what is open.
    fn work_out_rows(&mut self, cx: &mut Context<Self>) {
        let query = self.query(cx);
        self.searched.clone_from(&query);
        let hub = self.hub.read(cx);
        self.rows = match self.show {
            Show::Collections => collection_rows(&hub.collections, &self.toggled, &query),
            Show::History => history_rows(
                &hub.history,
                &query,
                now(),
                vireo_platform::clock::local_utc_offset_seconds(),
            ),
        };
        if self.selected.is_some_and(|at| at >= self.rows.len()) {
            self.selected = None;
        }
    }

    fn is_item(&self, at: usize) -> bool {
        !matches!(self.rows.get(at), Some(Row::Heading(_)) | None)
    }

    fn select_next(&mut self, _: &SelectNext, _: &mut Window, cx: &mut Context<Self>) {
        self.step(true, cx);
    }

    fn select_previous(&mut self, _: &SelectPrevious, _: &mut Window, cx: &mut Context<Self>) {
        self.step(false, cx);
    }

    /// Moves the selection to the next row that is not a heading, or the previous one.
    fn step(&mut self, forward: bool, cx: &mut Context<Self>) {
        let count = self.rows.len();
        let from = self.selected;
        let candidates: Box<dyn Iterator<Item = usize>> = if forward {
            Box::new(from.map_or(0, |at| at + 1)..count)
        } else {
            Box::new((0..from.unwrap_or(count)).rev())
        };
        if let Some(next) = candidates.into_iter().find(|at| self.is_item(*at)) {
            self.selected = Some(next);
            self.scroll.scroll_to_item(next, ScrollStrategy::Nearest);
            cx.notify();
        }
    }

    fn open_selected(&mut self, _: &OpenSelected, window: &mut Window, cx: &mut Context<Self>) {
        let at = self
            .selected
            .or_else(|| (0..self.rows.len()).find(|at| self.is_item(*at)));
        if let Some(at) = at {
            self.activate(at, false, window, cx);
        }
    }

    fn clear_search(&mut self, _: &ClearSearch, window: &mut Window, cx: &mut Context<Self>) {
        if self.query(cx).is_empty() {
            return;
        }
        self.search
            .update(cx, |input, cx| input.set_value("", window, cx));
    }

    /// Does what a click on the row `at` does: open a request, or open or close a collection.
    fn activate(&mut self, at: usize, send: bool, _: &mut Window, cx: &mut Context<Self>) {
        self.selected = Some(at);
        match self.rows.get(at).cloned() {
            Some(Row::Collection { at, .. }) => self.toggle(at, cx),
            Some(Row::Request { collection, at }) => self.open_saved(collection, at, send, cx),
            Some(Row::Sent(index)) => self.open_sent(index, send, cx),
            Some(Row::Heading(_)) | None => {}
        }
        cx.notify();
    }

    /// Opens or closes the collection `at`.
    fn toggle(&mut self, at: usize, cx: &mut Context<Self>) {
        let Some(path) = self
            .hub
            .read(cx)
            .collections
            .get(at)
            .map(|c| c.path.clone())
        else {
            return;
        };
        if !self.toggled.remove(&path) {
            self.toggled.insert(path);
        }
        self.rebuild(cx);
    }

    fn open_saved(&mut self, collection: usize, at: usize, send: bool, cx: &mut Context<Self>) {
        let hub = self.hub.read(cx);
        let Some((collection, saved)) = hub
            .collections
            .get(collection)
            .and_then(|collection| Some((collection, collection.requests.get(at)?)))
        else {
            return;
        };
        let opened = Opened {
            request: saved.request.clone(),
            origin: Some(Origin {
                file: collection.path.clone(),
                key: saved.key.clone(),
                name: saved.name.clone(),
                variables: saved.variables.clone(),
            }),
            title: Some(saved.label.clone()),
            saved_as: Some(saved_as(collection, saved)),
            send,
        };
        cx.emit(PanelEvent::Open(opened));
    }

    fn open_sent(&mut self, index: usize, send: bool, cx: &mut Context<Self>) {
        let Some(item) = self.hub.read(cx).history.items().get(index) else {
            return;
        };
        cx.emit(PanelEvent::Open(Opened {
            request: item.request.clone(),
            origin: None,
            title: None,
            saved_as: None,
            send,
        }));
    }

    // ---- What the menus do ----------------------------------------------------------------

    /// Tells the window that the files changed, then does the editing `work` away from the
    /// thread that draws, and says how it went.
    fn edit<T: Send + 'static>(
        &mut self,
        work: impl FnOnce() -> std::io::Result<T> + Send + 'static,
        done: &'static str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let task = self.hub.update(cx, |_, cx| Hub::edit(work, cx));
        cx.spawn_in(window, async move |this, cx| {
            let result = task.await;
            let _ = this.update_in(cx, |_, window, cx| {
                let toast = match result {
                    Ok(_) => Toast::success(done),
                    Err(error) => Toast::error(error.to_string()).title("That was not done"),
                };
                window.push_notification(toast, cx);
            });
        })
        .detach();
    }

    fn duplicate(&mut self, from: SavedAs, window: &mut Window, cx: &mut Context<Self>) {
        self.edit(
            move || collection::duplicate(&from.path, from.at()),
            "The request was copied",
            window,
            cx,
        );
    }

    fn delete_request(from: SavedAs, window: &mut Window, cx: &mut Context<Self>) {
        let name = from.name().unwrap_or("this request").to_owned();
        let answer = confirm(
            window,
            cx,
            Prompt::new(format!("Delete \"{name}\"?"))
                .message("It is taken out of its file. The rest of the file stays as it is.")
                .destructive()
                .primary("Delete"),
        );
        cx.spawn_in(window, async move |this, cx| {
            if !answer.await.accepted() {
                return;
            }
            let _ = this.update_in(cx, |this, window, cx| {
                this.edit(
                    move || collection::remove(&from.path, from.at()),
                    "The request was deleted",
                    window,
                    cx,
                );
            });
        })
        .detach();
    }

    fn delete_collection(path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        let name = path
            .file_stem()
            .map(|stem| stem.to_string_lossy().into_owned())
            .unwrap_or_default();
        let answer = confirm(
            window,
            cx,
            Prompt::new(format!("Delete the collection \"{name}\"?"))
                .message("Its file and every request in it are deleted.")
                .destructive()
                .primary("Delete"),
        );
        cx.spawn_in(window, async move |this, cx| {
            if !answer.await.accepted() {
                return;
            }
            let _ = this.update_in(cx, |this, window, cx| {
                this.edit(
                    move || std::fs::remove_file(&path),
                    "The collection was deleted",
                    window,
                    cx,
                );
            });
        })
        .detach();
    }

    fn copy_curl(request: &Request, window: &mut Window, cx: &mut App) {
        cx.write_to_clipboard(ClipboardItem::new_string(curl::to_curl(request)));
        window.push_notification(
            Toast::success("The command is on the clipboard").title("Copied as cURL"),
            cx,
        );
    }

    /// The menu of a request of a collection.
    fn request_menu(&self, collection: usize, at: usize, cx: &mut Context<Self>) -> Menu {
        let panel = cx.entity().downgrade();
        let hub = self.hub.read(cx);
        let Some((owner, saved)) = hub
            .collections
            .get(collection)
            .and_then(|owner| Some((owner, owner.requests.get(at)?)))
        else {
            return Menu::new();
        };
        let from = saved_as(owner, saved);
        let request = saved.request.clone();
        let (open_from, line) = (from.path.clone(), saved.line);
        Menu::new()
            .item(MenuItem::new("Open").icon(IconName::ExternalLink).on_view(
                &panel,
                move |this, _, cx| {
                    this.open_saved(collection, at, false, cx);
                },
            ))
            .item(
                MenuItem::new("Open and Send")
                    .icon(IconName::SendHorizontal)
                    .on_view(&panel, move |this, _, cx| {
                        this.open_saved(collection, at, true, cx);
                    }),
            )
            .item(
                MenuItem::new("Show in the .http File")
                    .icon(IconName::FileCode)
                    .on_view(&panel, move |_, _, cx| {
                        cx.emit(PanelEvent::OpenFile {
                            path: open_from.clone(),
                            line,
                        });
                    }),
            )
            .separator()
            .item(
                MenuItem::new("Rename…")
                    .icon(IconName::Pencil)
                    .on_view(&panel, {
                        let from = from.clone();
                        move |_, _, cx| cx.emit(PanelEvent::Ask(Ask::Rename(from.clone())))
                    }),
            )
            .item(
                MenuItem::new("Duplicate")
                    .icon(IconName::CopyPlus)
                    .on_view(&panel, {
                        let from = from.clone();
                        move |this, window, cx| this.duplicate(from.clone(), window, cx)
                    }),
            )
            .item(
                MenuItem::new("Move to…")
                    .icon(IconName::FolderInput)
                    .on_view(&panel, {
                        let from = from.clone();
                        move |_, _, cx| cx.emit(PanelEvent::Ask(Ask::MoveTo(from.clone())))
                    }),
            )
            .item(
                MenuItem::new("Copy as cURL")
                    .icon(IconName::Copy)
                    .on_click(move |window, cx| Self::copy_curl(&request, window, cx)),
            )
            .separator()
            .item(
                MenuItem::new("Delete")
                    .icon(IconName::Trash)
                    .danger()
                    .on_view(&panel, move |_, window, cx| {
                        Self::delete_request(from.clone(), window, cx);
                    }),
            )
    }

    /// The menu of a collection.
    fn collection_menu(&self, at: usize, cx: &mut Context<Self>) -> Menu {
        let panel = cx.entity().downgrade();
        let Some(owner) = self.hub.read(cx).collections.get(at) else {
            return Menu::new();
        };
        let (path, saved) = (owner.path.clone(), owner.source == Source::Saved);
        let mut menu = Menu::new()
            .item(
                MenuItem::new("New Request Here…")
                    .icon(IconName::Plus)
                    .on_view(&panel, {
                        let path = path.clone();
                        move |_, _, cx| cx.emit(PanelEvent::Ask(Ask::NewIn(path.clone())))
                    }),
            )
            .item(
                MenuItem::new("Open as a .http File")
                    .icon(IconName::FileCode)
                    .on_view(&panel, {
                        let path = path.clone();
                        move |_, _, cx| {
                            cx.emit(PanelEvent::OpenFile {
                                path: path.clone(),
                                line: 0,
                            });
                        }
                    }),
            );
        if saved {
            menu = menu
                .separator()
                .item(
                    MenuItem::new("Rename…")
                        .icon(IconName::Pencil)
                        .on_view(&panel, {
                            let path = path.clone();
                            move |_, _, cx| {
                                cx.emit(PanelEvent::Ask(Ask::RenameCollection(path.clone())));
                            }
                        }),
                )
                .item(
                    MenuItem::new("Delete")
                        .icon(IconName::Trash)
                        .danger()
                        .on_view(&panel, move |_, window, cx| {
                            Self::delete_collection(path.clone(), window, cx);
                        }),
                );
        }
        menu
    }

    /// The menu of an item of the history.
    fn sent_menu(&self, index: usize, cx: &mut Context<Self>) -> Menu {
        let panel = cx.entity().downgrade();
        let Some(item) = self.hub.read(cx).history.items().get(index) else {
            return Menu::new();
        };
        let request = item.request.clone();
        let copied = request.clone();
        Menu::new()
            .item(
                MenuItem::new("Open")
                    .icon(IconName::ExternalLink)
                    .on_view(&panel, move |this, _, cx| this.open_sent(index, false, cx)),
            )
            .item(
                MenuItem::new("Open and Send")
                    .icon(IconName::SendHorizontal)
                    .on_view(&panel, move |this, _, cx| this.open_sent(index, true, cx)),
            )
            .item(
                MenuItem::new("Save to Collection…")
                    .icon(IconName::Save)
                    .on_view(&panel, move |_, _, cx| {
                        cx.emit(PanelEvent::Ask(Ask::SaveFromHistory(request.clone())));
                    }),
            )
            .item(
                MenuItem::new("Copy as cURL")
                    .icon(IconName::Copy)
                    .on_click(move |window, cx| Self::copy_curl(&copied, window, cx)),
            )
            .separator()
            .item(
                MenuItem::new("Remove from the History")
                    .icon(IconName::Trash)
                    .danger()
                    .on_view(&panel, move |this, _, cx| {
                        this.hub.update(cx, |hub, cx| hub.forget(index, cx));
                    }),
            )
    }

    // ---- Drawing ----------------------------------------------------------------------------

    fn is_shown(&self, owner: &Collection, saved: &Saved) -> bool {
        self.shown.as_ref().is_some_and(|shown| {
            shown.path == owner.path
                && shown.title == saved.title
                && (saved.title.is_some() || shown.line == saved.line)
        })
    }

    /// The row at `at`, drawn; none when it is not there any more.
    fn render_row(&self, at: usize, focused: bool, cx: &mut Context<Self>) -> Option<AnyElement> {
        let theme = cx.theme().clone();
        let selected = self.selected == Some(at);
        Some(match self.rows.get(at)? {
            Row::Heading(title) => ListRow::new(("requests-heading", at))
                .w_full()
                .passive()
                .label(
                    div()
                        .text_size(zoomed(10.5))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme.muted_foreground)
                        .child(title.to_uppercase()),
                )
                .into_any_element(),
            Row::Collection {
                at: index,
                open,
                listed,
            } => {
                self.render_collection_row(at, (*index, *open, *listed), (selected, focused), cx)?
            }
            Row::Request {
                collection,
                at: index,
            } => self.render_request_row(at, (*collection, *index), (selected, focused), cx)?,
            Row::Sent(index) => self.render_sent_row(at, *index, (selected, focused), cx)?,
        })
    }

    /// A collection: its name, how many requests it lists, and the button that adds one.
    fn render_collection_row(
        &self,
        at: usize,
        (index, open, listed): (usize, bool, usize),
        (selected, focused): (bool, bool),
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let theme = cx.theme().clone();
        let panel = cx.entity().downgrade();
        let owner = self.hub.read(cx).collections.get(index)?;
        let path = owner.path.clone();
        Some(
            ListRow::new(("requests-collection", at))
                .w_full()
                .disclosure(if open {
                    Disclosure::Expanded
                } else {
                    Disclosure::Collapsed
                })
                .icon(if owner.source == Source::Saved {
                    IconName::FolderOpen
                } else {
                    IconName::FileCode
                })
                .label(SharedString::from(owner.name.clone()))
                .when(owner.source == Source::Project, |row| {
                    row.detail(SharedString::from(parent_of(&owner.relative)))
                })
                .trailing(
                    div()
                        .text_size(zoomed(11.0))
                        .text_color(theme.muted_foreground)
                        .child(listed.to_string()),
                )
                .selected(selected)
                .focused(focused)
                .actions([IconButton::new(("requests-add-in", at), IconName::Plus)
                    .row()
                    .tooltip("New Request Here")
                    .on_click(cx.listener(move |_, _, _, cx| {
                        cx.emit(PanelEvent::Ask(Ask::NewIn(path.clone())));
                    }))])
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.activate(at, false, window, cx);
                }))
                .context_menu(move |_, cx| {
                    panel
                        .update(cx, |this, cx| this.collection_menu(index, cx))
                        .unwrap_or_default()
                })
                .into_any_element(),
        )
    }

    /// A request of a collection: its method and its name, and the button that sends it.
    fn render_request_row(
        &self,
        at: usize,
        (collection, index): (usize, usize),
        (selected, focused): (bool, bool),
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let panel = cx.entity().downgrade();
        let owner = self.hub.read(cx).collections.get(collection)?;
        let saved = owner.requests.get(index)?;
        let tint = method_color(&saved.request.method, cx);
        Some(
            ListRow::new(("requests-request", at))
                .w_full()
                .indent(1.0)
                .label(request_label(
                    &saved.request.method,
                    saved.label.clone(),
                    tint,
                ))
                .selected(selected || self.is_shown(owner, saved))
                .focused(focused)
                .actions([
                    IconButton::new(("requests-send", at), IconName::SendHorizontal)
                        .row()
                        .tooltip("Open and Send")
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.activate(at, true, window, cx);
                        })),
                ])
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.activate(at, false, window, cx);
                }))
                .context_menu(move |_, cx| {
                    panel
                        .update(cx, |this, cx| this.request_menu(collection, index, cx))
                        .unwrap_or_default()
                })
                .into_any_element(),
        )
    }

    /// An item of the history: its method and address, when it was sent, and how it went.
    fn render_sent_row(
        &self,
        at: usize,
        index: usize,
        (selected, focused): (bool, bool),
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let theme = cx.theme().clone();
        let panel = cx.entity().downgrade();
        let item = self.hub.read(cx).history.items().get(index)?;
        let tint = method_color(&item.request.method, cx);
        let status = match item.status {
            Some(status) => div()
                .text_size(zoomed(11.0))
                .text_color(status_color(status, cx))
                .child(status.to_string()),
            None => div().child(
                Icon::new(IconName::CircleX)
                    .small()
                    .text_color(theme.muted_foreground),
            ),
        };
        let when =
            vireo_chirp::day::clock(item.at, vireo_platform::clock::local_utc_offset_seconds());
        Some(
            ListRow::new(("requests-sent", at))
                .w_full()
                .label(request_label(
                    &item.request.method,
                    short(&item.request.url).to_owned(),
                    tint,
                ))
                .detail(SharedString::from(when))
                .detail_end()
                .trailing(status)
                .selected(selected)
                .focused(focused)
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.activate(at, false, window, cx);
                }))
                .context_menu(move |_, cx| {
                    panel
                        .update(cx, |this, cx| this.sent_menu(index, cx))
                        .unwrap_or_default()
                })
                .into_any_element(),
        )
    }

    /// What the list says when it has no rows: why, and what to do about it.
    fn render_empty(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let searching = !self.query(cx).is_empty();
        let hub = self.hub.read(cx);
        let (icon, title, about): (IconName, &'static str, &'static str) = if searching {
            (
                IconName::SearchX,
                "Nothing matches",
                "Try other words, or fewer.",
            )
        } else if self.show == Show::History {
            (
                IconName::Clock,
                "Nothing sent yet",
                "The requests you send are listed here, by day, so you can send them again or keep them.",
            )
        } else if hub.root.is_none() {
            (
                IconName::FolderOpen,
                "Keep requests with your project",
                "Open a folder, and the .http files in it are listed here with the requests you save.",
            )
        } else {
            (
                IconName::BookMarked,
                "No saved requests yet",
                "Save a request with Ctrl+S and it is kept here, in a .http file you can edit and commit.",
            )
        };
        let primary = !searching && self.show == Show::Collections;
        v_flex()
            .p_3()
            .gap_3()
            .child(
                v_flex()
                    .gap_1p5()
                    .child(Icon::new(icon).text_color(theme.muted_foreground))
                    .child(
                        div()
                            .text_size(zoomed(13.0))
                            .font_weight(FontWeight::MEDIUM)
                            .child(title),
                    )
                    .child(
                        div()
                            .text_size(zoomed(12.0))
                            .text_color(theme.muted_foreground)
                            .child(about),
                    ),
            )
            .when(primary, |column| {
                column.child(
                    h_flex()
                        .gap_2()
                        .child(
                            Button::new("requests-empty-new", "New Request")
                                .kind(ButtonKind::Primary)
                                .size(FieldSize::Small)
                                .icon(IconName::Plus)
                                .on_click(cx.listener(|_, _, _, cx| cx.emit(PanelEvent::New))),
                        )
                        .when(hub.root.is_some(), |row| {
                            row.child(
                                Button::new("requests-empty-collection", "New Collection")
                                    .kind(ButtonKind::Secondary)
                                    .size(FieldSize::Small)
                                    .on_click(cx.listener(|_, _, _, cx| {
                                        cx.emit(PanelEvent::Ask(Ask::NewCollection));
                                    })),
                            )
                        }),
                )
            })
            .into_any_element()
    }
}

/// Where a request is saved, as the tab that shows it keeps it.
fn saved_as(owner: &Collection, saved: &Saved) -> SavedAs {
    SavedAs {
        path: owner.path.clone(),
        title: saved.title.clone(),
        line: saved.line,
    }
}

/// The folders of a path of the project, without the file.
fn parent_of(relative: &str) -> String {
    relative
        .rsplit_once('/')
        .map(|(folder, _)| folder.to_owned())
        .unwrap_or_default()
}

/// The label of a request row: its method in its color, and its name.
fn request_label(method: &str, name: String, tint: Hsla) -> AnyElement {
    h_flex()
        .gap_2()
        .items_center()
        .min_w_0()
        .child(
            div()
                .w(zoomed(34.0))
                .flex_none()
                .text_size(zoomed(10.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(tint)
                .child(abbreviated(method).to_owned()),
        )
        .child(
            div()
                .min_w_0()
                .overflow_hidden()
                .text_ellipsis()
                .whitespace_nowrap()
                .child(name),
        )
        .into_any_element()
}

impl Render for RequestsPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let focused = self.focus.contains_focused(window, cx);
        if self.query(cx) != self.searched {
            self.work_out_rows(cx);
        }
        let loading = self.show == Show::Collections && {
            let hub = self.hub.read(cx);
            hub.root.is_some() && !hub.loaded
        };
        let pill = |cx: &mut Context<Self>, id: &'static str, label: &'static str, show: Show| {
            TabItem::new(id)
                .shape(TabShape::Pill)
                .label(label)
                .selected(self.show == show)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.show_history(show == Show::History, cx);
                }))
        };
        let body: AnyElement = if loading {
            SkeletonRows::new(7).lead(Lead::Icon).into_any_element()
        } else if self.rows.is_empty() {
            self.render_empty(cx)
        } else {
            scrolled(
                uniform_list(
                    "requests-rows",
                    self.rows.len(),
                    cx.processor(move |this, range: Range<usize>, _, cx| {
                        range
                            .filter_map(|at| this.render_row(at, focused, cx))
                            .collect::<Vec<_>>()
                    }),
                )
                .track_scroll(&self.scroll)
                .size_full()
                .px_1(),
                &self.scroll,
            )
            .into_any_element()
        };
        v_flex()
            .key_context(KEY_CONTEXT)
            .track_focus(&self.focus)
            .on_action(cx.listener(Self::select_next))
            .on_action(cx.listener(Self::select_previous))
            .on_action(cx.listener(Self::open_selected))
            .on_action(cx.listener(Self::clear_search))
            .size_full()
            .text_size(zoomed(13.0))
            .text_color(theme.sidebar_foreground)
            .child(
                div().px_2().pt_2().pb_1p5().child(
                    SearchField::new("requests-search", &self.search).size(FieldSize::Small),
                ),
            )
            .child(
                h_flex()
                    .px_2()
                    .pb_1p5()
                    .gap_1()
                    .child(pill(
                        cx,
                        "requests-collections",
                        "Collections",
                        Show::Collections,
                    ))
                    .child(pill(cx, "requests-history", "History", Show::History)),
            )
            .child(div().flex_1().min_h_0().child(body))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use vireo_chirp::history::Item;

    fn saved(title: &str, method: &str, url: &str) -> Saved {
        let mut request = Request::get(url);
        method.clone_into(&mut request.method);
        Saved {
            label: title.to_owned(),
            title: Some(title.to_owned()),
            line: 0,
            key: format!("request:{title}"),
            name: None,
            variables: Vec::new(),
            request,
        }
    }

    fn collection(name: &str, source: Source, requests: Vec<Saved>) -> Collection {
        Collection {
            path: PathBuf::from(format!("{name}.http")),
            name: name.to_owned(),
            source,
            relative: format!("api/{name}.http"),
            requests,
        }
    }

    fn sample() -> Vec<Collection> {
        vec![
            collection(
                "Users",
                Source::Saved,
                vec![
                    saved("list", "GET", "http://x/users"),
                    saved("create", "POST", "http://x/users"),
                ],
            ),
            collection(
                "legacy",
                Source::Project,
                vec![saved("ping", "GET", "http://x/ping")],
            ),
        ]
    }

    #[test]
    fn saved_collections_start_open_and_project_files_closed() {
        let rows = collection_rows(&sample(), &HashSet::new(), "");
        assert_eq!(
            rows,
            [
                Row::Heading("Collections".into()),
                Row::Collection {
                    at: 0,
                    open: true,
                    listed: 2
                },
                Row::Request {
                    collection: 0,
                    at: 0
                },
                Row::Request {
                    collection: 0,
                    at: 1
                },
                Row::Heading("Project files".into()),
                Row::Collection {
                    at: 1,
                    open: false,
                    listed: 1
                },
            ]
        );
    }

    #[test]
    fn a_toggled_collection_takes_the_other_state() {
        let toggled: HashSet<PathBuf> = ["Users.http", "legacy.http"].map(PathBuf::from).into();
        let rows = collection_rows(&sample(), &toggled, "");
        assert!(rows.contains(&Row::Collection {
            at: 0,
            open: false,
            listed: 2
        }));
        assert!(rows.contains(&Row::Request {
            collection: 1,
            at: 0
        }));
        assert!(!rows.contains(&Row::Request {
            collection: 0,
            at: 0
        }));
    }

    #[test]
    fn a_search_opens_what_matches_and_hides_the_rest() {
        let rows = collection_rows(&sample(), &HashSet::new(), "post users");
        assert_eq!(
            rows,
            [
                Row::Heading("Collections".into()),
                Row::Collection {
                    at: 0,
                    open: true,
                    listed: 1
                },
                Row::Request {
                    collection: 0,
                    at: 1
                },
            ]
        );
        let rows = collection_rows(&sample(), &HashSet::new(), "ping");
        assert!(rows.contains(&Row::Request {
            collection: 1,
            at: 0
        }));
        assert_eq!(collection_rows(&sample(), &HashSet::new(), "zzz"), []);
        // The name of the collection counts too.
        let rows = collection_rows(&sample(), &HashSet::new(), "legacy");
        assert_eq!(rows.len(), 3);
    }

    #[test]
    fn the_history_is_listed_by_day() {
        let mut history = History::default();
        let item = |url: &str, at: i64| Item {
            at,
            request: Request::get(url),
            environment: None,
            status: Some(200),
            elapsed_ms: 1,
            size: 1,
            error: None,
        };
        history.push(item("http://x/a", 100));
        history.push(item("http://x/b", 100 + 86_400));
        let rows = history_rows(&history, "", 100 + 86_400, 0);
        assert_eq!(
            rows,
            [
                Row::Heading("Today".into()),
                Row::Sent(0),
                Row::Heading("Yesterday".into()),
                Row::Sent(1),
            ]
        );
        assert_eq!(history_rows(&history, "nothing", 100, 0), []);
    }

    #[test]
    fn a_project_file_names_its_folder() {
        assert_eq!(parent_of("api/v1/users.http"), "api/v1");
        assert_eq!(parent_of("users.http"), "");
        assert_eq!(short("https://x.test/a"), "x.test/a");
        assert_eq!(abbreviated("DELETE"), "DEL");
    }
}
