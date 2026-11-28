//! The scratchpad in the window: its list in the sidebar, its todo lists and drawings in tabs,
//! and the commands that make an item, jot down an idea and save a drawing as a picture.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::Instant;

use vireo_scratchpad::{Board, ItemRef, Kind, Scope, TodoList, export_png, is_note_path, slug};
use vireo_search::PathSearch;
use vireo_ui::gpui::assets::IconName;
use vireo_ui::gpui::component::WindowExt as _;
use vireo_ui::gpui::{
    AnyElement, App, AppContext as _, ClipboardItem, Context, Entity, EntityId, FocusHandle,
    Focusable as _, Image, ImageFormat, IntoElement as _, SharedString, Subscription, Window,
};
use vireo_ui::toast::Toast;

use super::project::ProjectSource;
use super::sidebar::SidebarView;
use super::{TabKey, Workspace};
use crate::actions::{
    AddScratchHere, CaptureIdea, NewScratchDrawing, NewScratchNote, NewScratchTodoList,
    ShowScratchpad,
};
use crate::group::{Batch, GroupId, TabGroupId};
use crate::quick_input::{QuickInputOptions, QuickItem};
use crate::scratchpad::{
    DrawEvent, DrawView, Library, Pick, RefTarget, RefTracker, ScratchEvent, ScratchpadPanel,
    TodoEvent, TodoView, TrackerEvent, global_dir,
};

/// What the scratchpad keeps in a window.
pub(super) struct ScratchState {
    pub(super) library: Entity<Library>,
    /// What is known of the files that references point at.
    pub(super) tracker: Entity<RefTracker>,
    /// Who the file the picker is choosing is for, when it is choosing one for a reference.
    pub(super) referencing: Option<RefTarget>,
    /// When the chips of each note that is open were last made from what the tracker knows.
    pub(super) chips_seen: HashMap<EntityId, Instant>,
    /// The version each note that is open had when it last changed, to tell what a change was.
    pub(super) edits_seen: HashMap<EntityId, u64>,
    /// The search that lists the files after an `@`, which goes on from the last query.
    pub(super) mention_search: PathSearch,
    pub(super) panel: Entity<ScratchpadPanel>,
    /// The todo lists and drawings that are open in tabs.
    tabs: Vec<ScratchTab>,
    /// Where the items that a session is opening again go once they are read.
    places: HashMap<ItemRef, Waiting>,
    _events: Subscription,
    _tracker_events: Subscription,
}

/// The place of a tab that a session reopens: the item takes a moment to read.
#[derive(Clone, Copy)]
pub(super) struct Waiting {
    group: GroupId,
    index: usize,
    /// Whether the group showed it.
    active: bool,
    /// The tab group it was in, which the tab joins even at its end.
    join: Option<TabGroupId>,
}

/// A todo list or a drawing in a tab.
struct ScratchTab {
    item: ItemRef,
    body: Body,
    _events: Subscription,
}

#[derive(Clone)]
enum Body {
    Todo(Entity<TodoView>),
    Draw(Entity<DrawView>),
}

impl Body {
    fn id(&self) -> EntityId {
        match self {
            Self::Todo(view) => view.entity_id(),
            Self::Draw(view) => view.entity_id(),
        }
    }

    fn focus_handle(&self, cx: &App) -> FocusHandle {
        match self {
            Self::Todo(view) => view.focus_handle(cx),
            Self::Draw(view) => view.focus_handle(cx),
        }
    }

    fn element(&self) -> AnyElement {
        match self {
            Self::Todo(view) => view.clone().into_any_element(),
            Self::Draw(view) => view.clone().into_any_element(),
        }
    }

    fn title(&self, cx: &App) -> SharedString {
        match self {
            Self::Todo(view) => view.read(cx).title(),
            Self::Draw(view) => view.read(cx).title(),
        }
    }

    fn icon(&self) -> IconName {
        match self {
            Self::Todo(_) => crate::scratchpad::kind_icon(Kind::Todo),
            Self::Draw(_) => crate::scratchpad::kind_icon(Kind::Drawing),
        }
    }

    fn flush(&self, cx: &mut App) {
        match self {
            Self::Todo(view) => view.update(cx, |view, _| view.flush()),
            Self::Draw(view) => view.update(cx, |view, _| view.flush()),
        }
    }
}

/// What was read of an item's file.
enum Read {
    Todo(TodoList),
    Draw(Board),
}

impl Workspace {
    /// Registers the scratchpad's commands on the workspace's root element.
    pub(super) fn scratch_actions(
        root: vireo_ui::gpui::Div,
        cx: &mut Context<Self>,
    ) -> vireo_ui::gpui::Div {
        use vireo_ui::gpui::InteractiveElement as _;
        Self::request_actions(
            root.on_action(cx.listener(Self::show_scratchpad))
                .on_action(cx.listener(Self::capture_idea))
                .on_action(cx.listener(|this, _: &NewScratchNote, window, cx| {
                    this.new_scratch_of(Kind::Note, window, cx);
                }))
                .on_action(cx.listener(|this, _: &NewScratchTodoList, window, cx| {
                    this.new_scratch_of(Kind::Todo, window, cx);
                }))
                .on_action(cx.listener(|this, _: &NewScratchDrawing, window, cx| {
                    this.new_scratch_of(Kind::Drawing, window, cx);
                }))
                .on_action(cx.listener(|this, _: &AddScratchHere, window, cx| {
                    this.add_scratch_here_command(window, cx);
                })),
            cx,
        )
    }

    pub(super) fn new_scratch(window: &mut Window, cx: &mut Context<Self>) -> ScratchState {
        let library = cx.new(|_| Library::new());
        let tracker = cx.new(RefTracker::new);
        // A file found gone or moved changes what the chips in the notes show.
        let tracker_events = cx.subscribe(&tracker, |this, _, _: &TrackerEvent, cx| {
            this.refresh_all_note_chips(cx);
        });
        let panel = cx.new(|cx| ScratchpadPanel::new(library.clone(), window, cx));
        let events = cx.subscribe_in(
            &panel,
            window,
            |this, _, event: &ScratchEvent, window, cx| {
                this.scratch_event(event, window, cx);
            },
        );
        ScratchState {
            library,
            tracker,
            referencing: None,
            chips_seen: HashMap::new(),
            edits_seen: HashMap::new(),
            mention_search: PathSearch::new(),
            panel,
            tabs: Vec::new(),
            places: HashMap::new(),
            _events: events,
            _tracker_events: tracker_events,
        }
    }

    /// The folder whose `.vireo/scratchpad` holds the project's items: the one the window works
    /// in, when it is on this computer.
    fn scratch_root(&self, cx: &Context<Self>) -> Option<PathBuf> {
        self.active_project(cx)
            .filter(|project| matches!(project.source, ProjectSource::Local))
            .map(|project| project.root.clone())
    }

    /// Points the library at the folder the window works in now.
    pub(super) fn sync_scratch_project(&self, cx: &mut Context<Self>) {
        let root = self.scratch_root(cx);
        self.scratch
            .library
            .update(cx, |library, cx| library.set_project(root.as_deref(), cx));
    }

    pub(super) fn show_scratchpad(
        &mut self,
        _: &ShowScratchpad,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.show_scratchpad_view(window, cx);
    }

    /// Shows the scratchpad in the sidebar, reading its files again.
    pub(super) fn show_scratchpad_view(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.show_sidebar_view(SidebarView::Scratchpad, window, cx);
    }

    // --- What the list asks --------------------------------------------------

    fn scratch_event(&mut self, event: &ScratchEvent, window: &mut Window, cx: &mut Context<Self>) {
        match event {
            ScratchEvent::Open(item) => self.open_scratch(item.clone(), false, window, cx),
            ScratchEvent::New { scope, kind } => self.new_scratch_item(*scope, *kind, window, cx),
            ScratchEvent::Capture => self.capture_idea(&CaptureIdea, window, cx),
            ScratchEvent::EditTags(item) => self.edit_scratch_tags(item.clone(), window, cx),
            ScratchEvent::Deleted(item) => {
                self.close_scratch_item(item, window, cx);
            }
            ScratchEvent::Moved { from, to } => {
                let was_open = self.close_scratch_item(from, window, cx);
                if was_open {
                    self.open_scratch(to.clone(), false, window, cx);
                }
            }
            ScratchEvent::Failed(message) => {
                window.push_notification(
                    Toast::error(message.clone()).title("The scratchpad could not do that"),
                    cx,
                );
            }
        }
    }

    /// Makes a new item of `kind`, asking where it lives when a project is open.
    fn new_scratch_of(&mut self, kind: Kind, window: &mut Window, cx: &mut Context<Self>) {
        self.sync_scratch_project(cx);
        if !self.scratch.library.read(cx).has_project() {
            self.new_scratch_item(Scope::Global, kind, window, cx);
            return;
        }
        let place = |scope: Scope, icon: IconName, detail: &'static str| QuickItem {
            icon: Some(icon),
            label: scope.label().into(),
            detail: detail.into(),
            ..QuickItem::default()
        };
        let options = QuickInputOptions {
            title: Some(format!("New {}", kind.label().to_lowercase()).into()),
            placeholder: "Where should it live?".into(),
            items: vec![
                place(Scope::Global, IconName::Globe, "Yours, in every window"),
                place(
                    Scope::Project,
                    IconName::FolderClosed,
                    "Kept in the project",
                ),
            ],
            ..QuickInputOptions::default()
        };
        self.show_quick_input(options, window, cx, move |this, _, item, _, window, cx| {
            let scope = if item == Some(1) {
                Scope::Project
            } else {
                Scope::Global
            };
            this.new_scratch_item(scope, kind, window, cx);
        });
    }

    /// Makes a new item, empty, and shows it; the title of a list or a drawing is asked for in
    /// the tab.
    fn new_scratch_item(
        &mut self,
        scope: Scope,
        kind: Kind,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.sync_scratch_project(cx);
        let store = self.scratch.library.read(cx).store().clone();
        cx.spawn_in(window, async move |this, cx| {
            let made = cx
                .background_spawn(async move { store.create(scope, kind, "") })
                .await;
            let _ = this.update_in(cx, |this, window, cx| match made {
                Ok(item) => {
                    this.scratch.library.update(cx, Library::refresh);
                    this.open_scratch(item, true, window, cx);
                }
                Err(err) => window.push_notification(
                    Toast::error(err.to_string()).title("The item could not be made"),
                    cx,
                ),
            });
        })
        .detach();
    }

    /// Asks for an idea in a small box and keeps it, in the project when the box says so.
    pub(super) fn capture_idea(
        &mut self,
        _: &CaptureIdea,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.sync_scratch_project(cx);
        let has_project = self.scratch.library.read(cx).has_project();
        let options = QuickInputOptions {
            title: Some("Capture an idea".into()),
            plain: true,
            placeholder: "What is on your mind?".into(),
            free_text: Some("Save the Idea".into()),
            remember: has_project.then_some(true),
            remember_label: Some("Keep it in this project".into()),
            ..QuickInputOptions::default()
        };
        self.show_quick_input(
            options,
            window,
            cx,
            |this, text, _, in_project, window, cx| {
                if text.trim().is_empty() {
                    return;
                }
                let scope = if in_project {
                    Scope::Project
                } else {
                    Scope::Global
                };
                let store = this.scratch.library.read(cx).store().clone();
                cx.spawn_in(window, async move |this, cx| {
                    let saved = cx
                        .background_spawn(async move { store.capture_idea(scope, &text) })
                        .await;
                    let _ = this.update_in(cx, |this, window, cx| {
                        this.scratch.library.update(cx, Library::refresh);
                        let toast = match saved {
                            Ok(_) => Toast::success(scope.label()).title("Idea saved"),
                            Err(err) => {
                                Toast::error(err.to_string()).title("The idea was not saved")
                            }
                        };
                        window.push_notification(toast, cx);
                    });
                })
                .detach();
            },
        );
    }

    /// Asks for the tags of an item, as words.
    fn edit_scratch_tags(&mut self, item: ItemRef, window: &mut Window, cx: &mut Context<Self>) {
        let current = self
            .scratch
            .library
            .read(cx)
            .entry(&item)
            .map(|entry| entry.meta.tags.join(" "))
            .unwrap_or_default();
        let options = QuickInputOptions {
            title: Some("Tags".into()),
            plain: true,
            placeholder: "Words that find it, such as parser idea".into(),
            initial: current,
            free_text: Some("Save the Tags".into()),
            ..QuickInputOptions::default()
        };
        self.show_quick_input(options, window, cx, move |this, text, _, _, _, cx| {
            let tags: Vec<String> = text.split_whitespace().map(str::to_owned).collect();
            this.scratch.library.update(cx, |library, cx| {
                library.run(
                    move |store| store.update_meta(&item, |meta| meta.tags = tags),
                    |_, _, _| {},
                    cx,
                );
            });
        });
    }

    // --- Tabs ----------------------------------------------------------------

    /// Shows an item: a note or an idea in an editor, a todo list or a drawing in a tab of its
    /// own. `fresh` is for an item just made, which asks for its title.
    pub(super) fn open_scratch(
        &mut self,
        item: ItemRef,
        fresh: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let store = self.scratch.library.read(cx).store().clone();
        let Some(path) = store.path(&item) else {
            return;
        };
        if item.kind.is_text() {
            self.open_path(path, window, cx);
            return;
        }
        if let Some(id) = self.scratch_tab_of(&item) {
            self.show_scratch_tab(id, window, cx);
            return;
        }
        cx.spawn_in(window, async move |this, cx| {
            let read = cx
                .background_spawn({
                    let item = item.clone();
                    async move {
                        match item.kind {
                            Kind::Todo => store.read_todos(&item).map(Read::Todo),
                            _ => store.read_board(&item).map(Read::Draw),
                        }
                    }
                })
                .await;
            let _ = this.update_in(cx, |this, window, cx| match read {
                Ok(read) => this.add_scratch_tab(item, path, read, fresh, window, cx),
                Err(err) => window.push_notification(
                    Toast::error(err.to_string()).title("The item could not be opened"),
                    cx,
                ),
            });
        })
        .detach();
    }

    fn add_scratch_tab(
        &mut self,
        item: ItemRef,
        path: PathBuf,
        read: Read,
        fresh: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Opened twice before the first read came back.
        if let Some(id) = self.scratch_tab_of(&item) {
            self.show_scratch_tab(id, window, cx);
            return;
        }
        let library = self.scratch.library.clone();
        let home = (item.scope == Scope::Project)
            .then(|| {
                library
                    .read(cx)
                    .store()
                    .project_root()
                    .map(Path::to_path_buf)
            })
            .flatten();
        let (body, events) = match read {
            Read::Todo(list) => {
                let tracker = self.scratch.tracker.clone();
                let view = cx.new(|cx| {
                    TodoView::new(
                        item.clone(),
                        path,
                        home,
                        list,
                        (library, tracker),
                        window,
                        cx,
                    )
                });
                let events = cx.subscribe_in(
                    &view,
                    window,
                    |this, view, event: &TodoEvent, window, cx| {
                        this.todo_event(view, event, window, cx);
                    },
                );
                (Body::Todo(view), events)
            }
            Read::Draw(board) => {
                let refs = (library, self.scratch.tracker.clone());
                let view =
                    cx.new(|cx| DrawView::new(item.clone(), path, board, refs, home, window, cx));
                let events = cx.subscribe_in(&view, window, Self::draw_event);
                (Body::Draw(view), events)
            }
        };
        let id = body.id();
        if fresh {
            let body = body.clone();
            window.on_next_frame(move |window, cx| match &body {
                Body::Todo(view) => view.update(cx, |view, cx| view.focus_new_item(window, cx)),
                Body::Draw(view) => view.update(cx, |view, cx| view.focus_title(window, cx)),
            });
        }
        self.scratch.tabs.push(ScratchTab {
            item,
            body,
            _events: events,
        });
        let key = TabKey::Scratch(id);
        let waiting = self
            .scratch
            .tabs
            .last()
            .and_then(|tab| self.scratch.places.remove(&tab.item))
            .filter(|waiting| self.group(waiting.group).is_some());
        let Some(waiting) = waiting else {
            self.area.groups.append(self.area.groups.focused(), key);
            self.show_scratch_tab(id, window, cx);
            return;
        };
        self.area.groups.append(waiting.group, key);
        let shown = self
            .group(waiting.group)
            .and_then(|group| group.tabs.get(group.active).copied());
        let index = waiting.index.min(
            self.group(waiting.group)
                .map_or(0, |group| group.tabs.len()),
        );
        self.place_tab(key, waiting.group, index, waiting.join, window, cx);
        if waiting.active {
            self.show_scratch_tab(id, window, cx);
            return;
        }
        // The group keeps showing what it showed.
        let back = shown.and_then(|shown| self.area.groups.locate(&shown));
        if let Some((group, at)) = back
            && let Some(group) = self.area.groups.get_mut(group)
        {
            group.activate(at);
        }
        self.groups_changed(window, cx);
    }

    /// The item of the todo list or drawing in the tab `key`.
    pub(super) fn scratch_item(&self, key: TabKey) -> Option<&ItemRef> {
        let TabKey::Scratch(id) = key else {
            return None;
        };
        self.scratch
            .tabs
            .iter()
            .find(|tab| tab.body.id() == id)
            .map(|tab| &tab.item)
    }

    /// Opens the todo list or drawing `item` again in `group`, at tab `index`, for a session: it
    /// is read first, and takes its place when it is there. An item that is gone leaves no tab.
    pub(super) fn reopen_scratch(
        &mut self,
        item: &ItemRef,
        place: (GroupId, usize, bool),
        join: Option<TabGroupId>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (group, index, active) = place;
        self.sync_scratch_project(cx);
        let store = self.scratch.library.read(cx).store().clone();
        if store.path(item).is_none_or(|path| !path.is_file()) {
            return;
        }
        self.scratch.places.insert(
            item.clone(),
            Waiting {
                group,
                index,
                active,
                join,
            },
        );
        self.open_scratch(item.clone(), false, window, cx);
    }

    fn scratch_tab_of(&self, item: &ItemRef) -> Option<EntityId> {
        self.scratch
            .tabs
            .iter()
            .find(|tab| &tab.item == item)
            .map(|tab| tab.body.id())
    }

    /// The tabs of the todo lists and drawings, in no order.
    pub(super) fn scratch_tab_keys(&self) -> Vec<TabKey> {
        self.scratch
            .tabs
            .iter()
            .map(|tab| TabKey::Scratch(tab.body.id()))
            .collect()
    }

    /// Brings the tab of a todo list or a drawing forward and gives it the keys.
    pub(super) fn show_scratch_tab(
        &mut self,
        id: EntityId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let key = TabKey::Scratch(id);
        if let Some((group, index)) = self.area.groups.locate(&key) {
            if let Some(group) = self.area.groups.get_mut(group) {
                group.activate(index);
            }
            self.area.groups.focus(group);
        }
        self.reveal_editor_area(cx);
        self.sync_diff(window, cx);
        self.focus_active(window, cx);
        self.request_nav_sync(cx);
        self.sync_window_title(window, cx);
        self.save_session(cx);
        cx.notify();
    }

    /// Closes the tab of a todo list or a drawing, writing what it still holds.
    pub(crate) fn close_scratch(
        &mut self,
        id: EntityId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(at) = self.scratch.tabs.iter().position(|tab| tab.body.id() == id) else {
            return;
        };
        let tab = self.scratch.tabs.remove(at);
        tab.body.flush(cx);
        self.remove_tab(TabKey::Scratch(id));
        self.groups_changed(window, cx);
    }

    /// As [`Self::close_scratch`] for every one of the tabs in `keys`, as part of closing a group
    /// or a window's tabs. Nothing is remembered for reopening: the tab is the list or drawing,
    /// which the sidebar opens again.
    pub(super) fn close_scratch_tabs(
        &mut self,
        _: Batch,
        keys: &[TabKey],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        for key in keys {
            if let TabKey::Scratch(id) = key {
                self.close_scratch(*id, window, cx);
            }
        }
    }

    /// Closes whatever shows `item`: its tab, or the editor of its file. Returns whether
    /// something was open.
    fn close_scratch_item(
        &mut self,
        item: &ItemRef,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if let Some(id) = self.scratch_tab_of(item) {
            self.close_scratch(id, window, cx);
            return true;
        }
        let path = self.scratch.library.read(cx).store().path(item);
        let editor = path.and_then(|path| {
            self.items
                .iter()
                .map(|item| &item.editor)
                .find(|editor| editor.read(cx).path() == Some(path.as_path()))
                .cloned()
        });
        match editor {
            Some(editor) => {
                self.close_item(&editor, window, cx);
                true
            }
            None => false,
        }
    }

    /// The body of the tab `key`, when it is a todo list or a drawing.
    pub(super) fn scratch_body(&self, key: TabKey) -> Option<AnyElement> {
        let TabKey::Scratch(id) = key else {
            return None;
        };
        self.scratch
            .tabs
            .iter()
            .find(|tab| tab.body.id() == id)
            .map(|tab| tab.body.element())
    }

    /// What the tab `key` is called and its icon, when it is a todo list or a drawing.
    pub(crate) fn scratch_label(&self, key: TabKey, cx: &App) -> Option<(SharedString, IconName)> {
        let TabKey::Scratch(id) = key else {
            return None;
        };
        let tab = self.scratch.tabs.iter().find(|tab| tab.body.id() == id)?;
        Some((tab.body.title(cx), tab.body.icon()))
    }

    /// Where the keys go when the tab showing is a todo list or a drawing.
    pub(super) fn active_scratch_focus(&self, cx: &App) -> Option<FocusHandle> {
        let Some(TabKey::Scratch(id)) = self.area.groups.focused_group().active_tab().copied()
        else {
            return None;
        };
        self.scratch
            .tabs
            .iter()
            .find(|tab| tab.body.id() == id)
            .map(|tab| tab.body.focus_handle(cx))
    }

    /// Tells the list which item the tab showing is, so that its row is marked.
    pub(super) fn sync_scratch_shown(&self, cx: &mut Context<Self>) {
        let shown = match self.area.groups.focused_group().active_tab().copied() {
            Some(TabKey::Scratch(id)) => self
                .scratch
                .tabs
                .iter()
                .find(|tab| tab.body.id() == id)
                .map(|tab| tab.item.clone()),
            Some(TabKey::Editor(_)) => self.active_editor().and_then(|editor| {
                let path = editor.read(cx).path()?;
                let library = self.scratch.library.read(cx);
                library
                    .loaded()
                    .entries
                    .iter()
                    .find(|entry| library.store().path(&entry.item).as_deref() == Some(path))
                    .map(|entry| entry.item.clone())
            }),
            _ => None,
        };
        self.scratch
            .panel
            .update(cx, |panel, cx| panel.set_shown(shown, cx));
    }

    /// Writes what the open lists and drawings still hold back, for a window that is closing.
    pub(super) fn flush_scratch(&self, cx: &mut Context<Self>) {
        for tab in &self.scratch.tabs {
            tab.body.flush(cx);
        }
    }

    /// A note or an idea was saved: its title may have changed, so the list reads it again.
    pub(super) fn scratch_note_saved(&mut self, path: &Path, cx: &mut Context<Self>) {
        if is_note_path(path, &global_dir()) {
            self.scratch.library.update(cx, Library::refresh);
        }
    }

    /// Whether the editor's file is a note or idea of the scratchpad, which is kept saved
    /// without being asked.
    pub(super) fn is_scratch_note(path: &Path) -> bool {
        is_note_path(path, &global_dir())
    }

    // --- Drawings with references in them ---------------------------------------

    fn draw_event(
        &mut self,
        view: &Entity<DrawView>,
        event: &DrawEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let home = view.read(cx).home().map(Path::to_path_buf);
        match event {
            DrawEvent::Export { .. } => Self::export_drawing(event, window, cx),
            DrawEvent::Chip { link, action } => {
                self.chip_action(link, home.as_deref(), *action, None, window, cx);
            }
            DrawEvent::Ask(ask) => {
                let items = self.candidates(&ask.asking, home.as_deref(), cx);
                view.update(cx, |view, cx| view.offer(ask, items, cx));
            }
            DrawEvent::Mentions { key, text } => {
                if let Some(linked) = self.linked_mentions(text, home.as_deref(), cx) {
                    view.update(cx, |view, cx| view.relink(*key, text, &linked, cx));
                }
            }
            DrawEvent::Typed { mention, words } => {
                if let Some(reference) = self.mention_reference(mention, home.as_deref(), cx) {
                    view.update(cx, |view, cx| {
                        view.link_typed((mention, words), &reference, window, cx);
                    });
                }
            }
            DrawEvent::AltUsed => self.menu_bar_alt_used(cx),
        }
    }

    // --- Todos linked to code ----------------------------------------------------

    fn todo_event(
        &mut self,
        view: &Entity<TodoView>,
        event: &TodoEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let weak = view.downgrade();
        match event {
            TodoEvent::OpenLink { id, link } => {
                let home = view.read(cx).home().map(Path::to_path_buf);
                let relink = RefTarget::Todo {
                    view: weak,
                    pick: Pick::Todo(*id),
                };
                self.open_file_ref(link, home.as_deref(), Some(relink), false, window, cx);
            }
            TodoEvent::Chip { link, action } => {
                let home = view.read(cx).home().map(Path::to_path_buf);
                self.chip_action(link, home.as_deref(), *action, None, window, cx);
            }
            TodoEvent::Ask { field, ask } => {
                let home = view.read(cx).home().map(Path::to_path_buf);
                let items = self.candidates(&ask.asking, home.as_deref(), cx);
                view.update(cx, |view, cx| view.offer(*field, ask, items, cx));
            }
            TodoEvent::PickFile(pick) => {
                let target = RefTarget::Todo {
                    view: weak,
                    pick: *pick,
                };
                self.pick_reference(target, window, cx);
            }
            TodoEvent::Mentions { id, text } => {
                let home = view.read(cx).home().map(Path::to_path_buf);
                if let Some(linked) = self.linked_mentions(text, home.as_deref(), cx) {
                    view.update(cx, |view, cx| view.relink(*id, text, &linked, cx));
                }
            }
            TodoEvent::Typed {
                field,
                mention,
                words,
            } => {
                let home = view.read(cx).home().map(Path::to_path_buf);
                if let Some(reference) = self.mention_reference(mention, home.as_deref(), cx) {
                    view.update(cx, |view, cx| {
                        view.link_typed(*field, (mention, words), &reference, window, cx);
                    });
                }
            }
        }
    }

    /// The view of the todo list `item` when it is open in a tab.
    pub(super) fn scratch_todo_view(&self, item: &ItemRef) -> Option<Entity<TodoView>> {
        self.scratch.tabs.iter().find_map(|tab| match &tab.body {
            Body::Todo(view) if &tab.item == item => Some(view.clone()),
            _ => None,
        })
    }

    // --- Pictures -------------------------------------------------------------

    /// Writes the drawing as a PNG, after asking where to save it, or to the clipboard.
    fn export_drawing(event: &DrawEvent, window: &mut Window, cx: &mut Context<Self>) {
        let DrawEvent::Export {
            drawing,
            palette,
            images,
            copy,
        } = event
        else {
            return;
        };
        let (drawing, palette, images, copy) = (drawing.clone(), *palette, images.clone(), *copy);
        let name = format!("{}.png", slug(&drawing.title, Kind::Drawing));
        let family = vireo_ui::gpui::component::ActiveTheme::theme(&**cx)
            .font_family
            .to_string();
        let chosen = (!copy).then(|| {
            let directory = vireo_platform::home_dir().unwrap_or_default();
            cx.prompt_for_new_path(&directory, Some(&name))
        });
        cx.spawn_in(window, async move |this, cx| {
            let path = match chosen {
                Some(chosen) => match chosen.await {
                    Ok(Ok(Some(path))) => Some(path),
                    _ => return,
                },
                None => None,
            };
            let written = cx
                .background_spawn(async move {
                    let font = vireo_platform::fonts::font_file(&family)
                        .and_then(|file| std::fs::read(file).ok());
                    let exported =
                        export_png(&drawing, &palette, font.as_deref(), 2.0, images.as_ref())?;
                    if let Some(path) = &path {
                        std::fs::write(path, &exported.png)?;
                    }
                    Ok::<_, std::io::Error>((path, exported))
                })
                .await;
            let _ = this.update_in(cx, |_, window, cx| {
                let toast = match written {
                    Ok((path, exported)) => {
                        if path.is_none() {
                            let image = Image::from_bytes(ImageFormat::Png, exported.png);
                            cx.write_to_clipboard(ClipboardItem::new_image(&image));
                        }
                        let done = match &path {
                            Some(path) => Toast::file(path),
                            None => Toast::info("Paste it into a chat, a document or a drawing."),
                        };
                        match (exported.text_skipped, exported.images_skipped) {
                            (true, _) => done.title("Exported without its text, which had no font"),
                            (false, skipped) if skipped > 0 => {
                                done.title("Exported without the pictures that could not be read")
                            }
                            _ if path.is_some() => done.title("Drawing exported"),
                            _ => done.title("Drawing copied"),
                        }
                    }
                    Err(err) => Toast::error(err.to_string()).title("The drawing was not exported"),
                };
                window.push_notification(toast, cx);
            });
        })
        .detach();
    }
}
