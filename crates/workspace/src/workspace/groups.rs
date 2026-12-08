//! The editor groups of the window: which tabs each holds and which has the
//! focus, and the commands that split, move, focus and close them.
//!
//! A tab shows one view of a document, and a document can have a view in
//! each group (see [`views`](super::views)): splitting shows the active
//! tab in the new group too, while opening a file that is open elsewhere
//! brings that tab forward where it is.

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::PathBuf;
use std::rc::Rc;

use vireo_editor_view::EditorView;
use vireo_ui::gpui::{
    Bounds, Context, Div, Entity, EntityId, InteractiveElement as _, Pixels, WeakEntity, Window,
};

use super::Workspace;
use super::tab_groups::TabGroupRename;
use crate::group::{
    ClosedTabs, Group, GroupId, Groups, History, Shape, Side, TabGroupId, TabGroups, Zone,
};
use crate::group_actions::{
    CloseGroup, FocusGroup1, FocusGroup2, FocusGroup3, FocusNextGroup, FocusPreviousGroup,
    JoinAllGroups, MoveEditorToNextGroup, MoveEditorToPreviousGroup, SplitDown, SplitRight,
};
use crate::session::{Page, page_index};
use crate::tab_bar::TabStrip;

/// Where tabs land: in editor group `group`, before its tab at `index`, in
/// the tab group `join` when that is next to the place.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Place {
    pub group: GroupId,
    pub index: usize,
    pub join: Option<TabGroupId>,
}

impl Place {
    /// The place before tab `index` of `group`, in no tab group.
    pub(crate) fn at(group: GroupId, index: usize) -> Self {
        Self {
            group,
            index,
            join: None,
        }
    }
}

/// A tab of a group.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TabKey {
    Editor(EntityId),
    Settings,
    /// The history of the repository as a graph.
    Commits,
    /// The keyboard shortcuts editor.
    Shortcuts,
    /// A todo list or a drawing of the scratchpad, by the view that shows it.
    Scratch(EntityId),
    /// A web page; there may be any number of them.
    Browser(EntityId),
    /// A request being composed, with its answer; there may be any number of them.
    Request(EntityId),
    /// The page of an extension; there may be any number of them.
    Extension(EntityId),
    /// A page an extension fills, or a file it edits; there may be any number of them.
    Page(EntityId),
}

/// A place in the editor area whose size is measured as it is drawn.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(super) enum Spot {
    /// The branch at the end of a path of child indexes.
    Split(Vec<usize>),
    /// The body of a group, below its tabs.
    Group(GroupId),
    /// The list of tabs down the side of a group.
    TabList(GroupId),
}

/// The sizes found while drawing, which dragging needs to turn pointer
/// positions into shares.
#[derive(Clone, Default)]
pub(super) struct Measured(Rc<RefCell<HashMap<Spot, Bounds<Pixels>>>>);

impl Measured {
    pub(super) fn set(&self, spot: Spot, bounds: Bounds<Pixels>) {
        self.0.borrow_mut().insert(spot, bounds);
    }

    pub(super) fn get(&self, spot: &Spot) -> Option<Bounds<Pixels>> {
        self.0.borrow().get(spot).copied()
    }
}

/// A divider being dragged.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Divider {
    /// The branch it belongs to.
    pub(super) split: Vec<usize>,
    /// Its place among the dividers of the branch.
    pub(super) index: usize,
    pub(super) horizontal: bool,
}

/// Where a drag would drop, while it is over a group.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct DropTarget {
    pub(super) group: GroupId,
    pub(super) zone: Zone,
    /// Whether files are dragged rather than a tab.
    pub(super) files: bool,
    /// Whether Alt is held, so the tab dragged is copied rather than moved.
    pub(super) copy: bool,
}

/// Where files dragged out of the file tree last were over an editor group,
/// to aim the drag again when Alt is pressed or let go with the pointer still.
#[derive(Debug, Clone, Copy)]
pub(super) struct FileDrag {
    pub(super) group: GroupId,
    pub(super) bounds: Bounds<Pixels>,
    /// How many files the drag carries.
    pub(super) count: usize,
}

/// Everything the editor area keeps besides the tabs' editors.
#[derive(Default)]
pub(super) struct EditorArea {
    pub(super) groups: Groups<TabKey>,
    /// The scroll of each group's tab strip.
    pub(super) strips: HashMap<GroupId, TabStrip>,
    pub(super) divider: Option<Divider>,
    pub(super) drop: Option<DropTarget>,
    /// The editor that shows where files dragged over it with Alt held
    /// would write their paths.
    pub(super) path_drop: Option<WeakEntity<EditorView>>,
    /// The files being dragged over a group, while they are.
    pub(super) file_drag: Option<FileDrag>,
    /// The tab being dragged, which stays in its strip, dimmed.
    pub(super) dragging: Option<TabKey>,
    /// Tabs picked together with the keyboard modifier, within one group.
    pub(super) marked: Vec<TabKey>,
    /// The tab group whose name is being typed.
    pub(super) rename: Option<TabGroupRename>,
    /// The last change made to a tab group, which can be taken back.
    pub(super) history: History<TabKey>,
    /// The tabs closed lately, which can be opened again.
    pub(super) closed: ClosedTabs,
    /// The tab group a file asked for in the quick open panel joins.
    pub(super) joining: Option<(GroupId, TabGroupId)>,
    pub(super) measured: Measured,
    /// The lists of tabs down the side of groups.
    pub(super) list: super::tab_list::TabList,
}

impl EditorArea {
    /// Forgets what a drag that is over was aiming at.
    pub(super) fn end_drag(&mut self) {
        self.drop = None;
        self.file_drag = None;
        self.dragging = None;
        for strip in self.strips.values() {
            strip.point(None);
        }
    }

    /// Keeps a tab strip for each group, and no others.
    pub(super) fn sync_strips(&mut self) {
        let ids = self.groups.ids();
        self.strips.retain(|id, _| ids.contains(id));
        for id in ids {
            self.strips.entry(id).or_default();
        }
    }
}

impl Workspace {
    pub(crate) fn focused_group(&self) -> GroupId {
        self.area.groups.focused()
    }

    pub(crate) fn group(&self, id: GroupId) -> Option<&Group<TabKey>> {
        self.area.groups.get(id)
    }

    /// The scroll of a group's tab strip.
    pub(crate) fn tab_strip(&self, id: GroupId) -> Option<&TabStrip> {
        self.area.strips.get(&id)
    }

    /// How many groups there are.
    pub(crate) fn group_count(&self) -> usize {
        self.area.groups.len()
    }

    /// The editor of a tab; `None` for the settings and the commits.
    pub(crate) fn editor_for(&self, key: TabKey) -> Option<&Entity<EditorView>> {
        let TabKey::Editor(id) = key else {
            return None;
        };
        self.items
            .iter()
            .map(|item| &item.editor)
            .find(|editor| editor.entity_id() == id)
    }

    /// The editor showing in `group`.
    pub(crate) fn group_editor(&self, id: GroupId) -> Option<&Entity<EditorView>> {
        self.editor_for(*self.group(id)?.active_tab()?)
    }

    /// The editors in the tabs of `group`, in order.
    pub(crate) fn group_editors(&self, id: GroupId) -> Vec<Entity<EditorView>> {
        self.group(id)
            .into_iter()
            .flat_map(|group| &group.tabs)
            .filter_map(|key| self.editor_for(*key).cloned())
            .collect()
    }

    /// The group whose tabs hold `editor`.
    pub(crate) fn group_of(&self, editor: &Entity<EditorView>) -> Option<GroupId> {
        let (group, _) = self
            .area
            .groups
            .locate(&TabKey::Editor(editor.entity_id()))?;
        Some(group)
    }

    // --- Tabs ------------------------------------------------------------

    /// Shows tab `index` of `group` and gives the group the focus.
    pub(crate) fn activate_tab(
        &mut self,
        group: GroupId,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(target) = self.area.groups.get_mut(group) else {
            return;
        };
        let Some(&key) = target.tabs.get(index) else {
            return;
        };
        target.activate(index);
        self.reveal_editor_area(cx);
        match key {
            TabKey::Settings => self.show_settings(window, cx),
            TabKey::Commits => self.show_commit_graph_tab(window, cx),
            TabKey::Shortcuts => self.show_shortcuts(window, cx),
            TabKey::Scratch(id) => self.show_scratch_tab(id, window, cx),
            TabKey::Browser(_) => self.show_browser(group, window, cx),
            TabKey::Request(id) => self.show_request_tab(id, window, cx),
            TabKey::Extension(id) => self.show_extension_tab(id, window, cx),
            TabKey::Page(id) => self.show_surface_tab(id, window, cx),
            TabKey::Editor(_) => self.focus_group(group, window, cx),
        }
    }

    /// Brings the tab of `editor` forward, wherever it is.
    pub(crate) fn activate_editor(
        &mut self,
        editor: &Entity<EditorView>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let key = TabKey::Editor(editor.entity_id());
        if let Some((group, index)) = self.area.groups.locate(&key) {
            self.activate_tab(group, index, window, cx);
        }
    }

    /// Gives `id` the focus, and the window to its active tab.
    pub(crate) fn focus_group(&mut self, id: GroupId, window: &mut Window, cx: &mut Context<Self>) {
        if self.area.groups.focus(id) {
            self.groups_changed(window, cx);
        }
    }

    /// Brings everything that follows the focused group and its tab in
    /// line: the preview, the title, the focus and the session.
    pub(super) fn groups_changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.reveal_editor_area(cx);
        self.sync_preview(window, cx);
        self.focus_active(window, cx);
        self.sync_window_title(window, cx);
        self.save_session(cx);
        self.track_visit(cx);
        cx.notify();
    }

    /// Gives a group the focus because the pointer went down in it: its
    /// editor takes the keyboard, and nothing else moves.
    pub(super) fn pointer_focus(
        &mut self,
        id: GroupId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.area.groups.focused() != id {
            self.focus_group(id, window, cx);
        }
    }

    /// Puts the tab of a new editor in the focused group, after the active
    /// one, or after the tab group that has it: an opened file joins none.
    pub(super) fn add_tab(&mut self, key: TabKey) {
        self.area.groups.open(self.area.groups.focused(), key);
    }

    /// Takes a tab out of its group, which goes too when that was its last
    /// tab and other groups remain.
    pub(super) fn remove_tab(&mut self, key: TabKey) {
        if let Some((group, _)) = self.area.groups.take(&key) {
            self.close_group_if_empty(group);
        }
    }

    /// Closes `group` when it has no tabs and is not the only one.
    pub(super) fn close_group_if_empty(&mut self, id: GroupId) {
        if self.group(id).is_some_and(|group| group.tabs.is_empty()) && self.area.groups.len() > 1 {
            self.area.groups.remove(id);
            self.area.strips.remove(&id);
        }
    }

    /// Moves a tab to `to` before the tab at `index`, closing the group it
    /// leaves when it is left empty, and gives `to` the focus.
    pub(crate) fn move_tab(
        &mut self,
        key: TabKey,
        to: GroupId,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.place_tab(key, to, index, None, window, cx);
    }

    /// Places several tabs at once, as [`Self::place_tab`] does one: `keys`
    /// are tabs of one group in strip order, which land together in the
    /// order they have, and `showing` is the one that is shown after.
    pub(crate) fn place_tabs(
        &mut self,
        keys: &[TabKey],
        showing: TabKey,
        place: Place,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Place {
            group: to,
            index,
            join,
        } = place;
        let placed: Vec<(TabKey, GroupId, usize)> = keys
            .iter()
            .filter_map(|key| {
                let (group, at) = self.area.groups.locate(key)?;
                Some((*key, group, at))
            })
            .collect();
        let Some(&(_, from, _)) = placed.first() else {
            return;
        };
        if self.group(to).is_none() {
            return;
        }
        let placed: Vec<_> = placed.into_iter().filter(|(_, g, _)| *g == from).collect();
        if from == to {
            let positions: Vec<usize> = placed.iter().map(|&(_, _, at)| at).collect();
            if let Some(group) = self.area.groups.get_mut(to) {
                let landed = group.move_tabs(&positions, index, join);
                let shown = placed.iter().position(|(key, ..)| *key == showing);
                group.activate(landed[shown.unwrap_or(0)]);
            }
        } else {
            // A pinned tab dropped among the pinned tabs of another group is pinned there too.
            let was_pinned: Vec<bool> = placed
                .iter()
                .map(|(key, ..)| self.area.groups.is_pinned(key))
                .collect();
            for (offset, (key, ..)) in placed.iter().enumerate() {
                self.remove_tab_keeping(*key, to);
                self.area.groups.insert_keeping_pin(
                    to,
                    index + offset,
                    *key,
                    (join, was_pinned[offset]),
                );
            }
            // Each tab inserted showed in turn: the one asked for shows.
            if let Some(group) = self.area.groups.get_mut(to)
                && let Some(at) = group.tabs.iter().position(|tab| *tab == showing)
            {
                group.activate(at);
            }
        }
        if placed.len() > 1 {
            self.area.marked.clear();
        }
        self.area.groups.focus(to);
        self.groups_changed(window, cx);
    }

    /// As [`Self::move_tab`], into the tab group `join` of `to` when that is
    /// next to the place. A tab that moves within its group keeps its tab
    /// group unless the place is outside of it; one that moves to another
    /// group leaves its tab group.
    pub(crate) fn place_tab(
        &mut self,
        key: TabKey,
        to: GroupId,
        index: usize,
        join: Option<TabGroupId>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let place = Place {
            group: to,
            index,
            join,
        };
        self.place_tabs(&[key], key, place, window, cx);
    }

    /// Takes a tab out as [`Self::remove_tab`] does, unless it is the one
    /// group about to receive something.
    fn remove_tab_keeping(&mut self, key: TabKey, keep: GroupId) {
        if let Some((group, _)) = self.area.groups.take(&key)
            && group != keep
        {
            self.close_group_if_empty(group);
        }
    }

    // --- Commands --------------------------------------------------------

    /// Opens a group on `side` of the focused one that shows the same
    /// document as the active tab, in a view of its own. With no editor to
    /// show, as when the settings are, the active tab moves there instead,
    /// unless it is the only one: then the new group is left empty for a
    /// file to be opened in.
    pub(crate) fn split_editor(&mut self, side: Side, window: &mut Window, cx: &mut Context<Self>) {
        let from = self.focused_group();
        let Some(to) = self.area.groups.split(from, side) else {
            return;
        };
        if let Some(source) = self.group_editor(from).cloned() {
            self.show_in_group(&source, to, 0, window, cx);
            return;
        }
        let group = self.area.groups.focused_group();
        if group.tabs.len() > 1
            && let Some(&key) = group.active_tab()
        {
            self.area.groups.take(&key);
            self.area.groups.insert(to, 0, key);
        }
        self.area.groups.focus(to);
        self.groups_changed(window, cx);
    }

    /// Registers the group commands on the workspace's root element.
    pub(super) fn group_actions(root: Div, cx: &mut Context<Self>) -> Div {
        root.on_action(cx.listener(Self::split_right))
            .on_action(cx.listener(Self::split_down))
            .on_action(cx.listener(Self::focus_next_group))
            .on_action(cx.listener(Self::focus_previous_group))
            .on_action(cx.listener(Self::focus_group_1))
            .on_action(cx.listener(Self::focus_group_2))
            .on_action(cx.listener(Self::focus_group_3))
            .on_action(cx.listener(Self::move_editor_to_next_group))
            .on_action(cx.listener(Self::move_editor_to_previous_group))
            .on_action(cx.listener(Self::close_group))
            .on_action(cx.listener(Self::join_all_groups))
            .on_action(cx.listener(Self::add_tab_to_new_group))
            .on_action(cx.listener(Self::remove_tab_from_group))
            .on_action(cx.listener(Self::toggle_tab_group_command))
            .on_action(cx.listener(Self::toggle_pin_tab))
            .on_action(cx.listener(Self::reopen_saved_group))
            .on_action(cx.listener(Self::reopen_closed_tab))
            .on_action(cx.listener(Self::show_recently_closed))
            .on_action(cx.listener(Self::cancel_tab_group_rename))
    }

    pub(super) fn split_right(
        &mut self,
        _: &SplitRight,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.split_editor(Side::Right, window, cx);
    }

    pub(super) fn split_down(
        &mut self,
        _: &SplitDown,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.split_editor(Side::Bottom, window, cx);
    }

    /// Focuses the group after or before the focused one, wrapping around.
    fn step_group(&mut self, forward: bool, window: &mut Window, cx: &mut Context<Self>) {
        let next = self.area.groups.step(self.focused_group(), forward);
        self.focus_group(next, window, cx);
    }

    pub(super) fn focus_next_group(
        &mut self,
        _: &FocusNextGroup,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.step_group(true, window, cx);
    }

    pub(super) fn focus_previous_group(
        &mut self,
        _: &FocusPreviousGroup,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.step_group(false, window, cx);
    }

    /// Focuses the `n`th group, counting from zero; nothing when there are
    /// not that many.
    fn focus_nth_group(&mut self, n: usize, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(id) = self.area.groups.nth(n) {
            self.focus_group(id, window, cx);
        }
    }

    pub(super) fn focus_group_1(
        &mut self,
        _: &FocusGroup1,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.focus_nth_group(0, window, cx);
    }

    pub(super) fn focus_group_2(
        &mut self,
        _: &FocusGroup2,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.focus_nth_group(1, window, cx);
    }

    pub(super) fn focus_group_3(
        &mut self,
        _: &FocusGroup3,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.focus_nth_group(2, window, cx);
    }

    /// Moves the active tab into the next or previous group, wrapping
    /// around.
    fn move_active_tab(&mut self, forward: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.group_count() < 2 {
            return;
        }
        let from = self.focused_group();
        let Some(&key) = self.area.groups.focused_group().active_tab() else {
            return;
        };
        let to = self.area.groups.step(from, forward);
        self.move_tab(key, to, usize::MAX, window, cx);
    }

    pub(super) fn move_editor_to_next_group(
        &mut self,
        _: &MoveEditorToNextGroup,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.move_active_tab(true, window, cx);
    }

    pub(super) fn move_editor_to_previous_group(
        &mut self,
        _: &MoveEditorToPreviousGroup,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.move_active_tab(false, window, cx);
    }

    /// Closes the focused group's tabs, asking once about the unsaved ones, and the group with
    /// them. Cancelling the question closes nothing.
    pub(super) fn close_group(
        &mut self,
        _: &CloseGroup,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let id = self.focused_group();
        let tabs = self
            .group(id)
            .map(|group| group.tabs.clone())
            .unwrap_or_default();
        let closable = |key: &TabKey| tabs.contains(key) && !self.area.groups.is_locked(key);
        let (settings, commits, shortcuts) = (
            closable(&TabKey::Settings),
            closable(&TabKey::Commits),
            closable(&TabKey::Shortcuts),
        );
        let scratch: Vec<TabKey> = tabs
            .iter()
            .copied()
            .filter(|key| matches!(key, TabKey::Scratch(_)) && !self.area.groups.is_locked(key))
            .collect();
        let editors = self.without_locked(self.group_editors(id));
        let items = self.dirty_of(&editors, &tabs, cx);
        self.resolve_unsaved(
            items,
            window,
            cx,
            Box::new(move |this, window, cx| {
                let batch = this.area.closed.begin();
                if settings {
                    this.close_settings_in(batch, window, cx);
                }
                if commits {
                    this.close_commit_graph_in(batch, window, cx);
                }
                if shortcuts {
                    this.close_shortcuts_in(batch, window, cx);
                }
                this.close_scratch_tabs(batch, &scratch, window, cx);
                this.close_request_tabs(batch, &tabs, window, cx);
                this.close_extension_pages(batch, &tabs, window, cx);
                this.close_surfaces(batch, &tabs, window, cx);
                this.close_browsers_in(batch, &tabs, window, cx);
                this.close_group_if_empty(id);
                if editors.is_empty() {
                    this.groups_changed(window, cx);
                } else {
                    this.close_editors_in(batch, &editors, window, cx);
                }
            }),
        );
    }

    pub(super) fn join_all_groups(
        &mut self,
        _: &JoinAllGroups,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.area.groups.join_all();
        let groups = &self.area.groups;
        self.area.strips.retain(|id, _| groups.get(*id).is_some());
        // Views of one document that now share a group are one tab too many.
        let joined = self.focused_group();
        let mut shown = std::collections::HashSet::new();
        let extra: Vec<_> = self
            .group_editors_ref(joined)
            .filter(|view| !shown.insert(self.doc_id(view)))
            .cloned()
            .collect();
        for view in &extra {
            self.remove_item(view, window, cx);
        }
        self.groups_changed(window, cx);
    }
}

impl Workspace {
    /// Where each of `files` is among the tabs of group `id`, for those that
    /// are open there.
    pub(super) fn positions_of_files(
        &self,
        id: GroupId,
        files: &[PathBuf],
        cx: &Context<Self>,
    ) -> Vec<Option<usize>> {
        let Some(group) = self.group(id) else {
            return vec![None; files.len()];
        };
        files
            .iter()
            .map(|file| {
                let editor = self.view_of_path_in_group(id, file, cx)?;
                let key = TabKey::Editor(editor.entity_id());
                group.tabs.iter().position(|tab| *tab == key)
            })
            .collect()
    }

    /// Opens the files of `shape` in groups laid out as it says, and the
    /// `pages` its markers stand for. A file that cannot be opened leaves
    /// its place, and a group left without tabs goes.
    pub(super) fn reopen_groups(
        &mut self,
        shape: &Shape<PathBuf>,
        pages: &[Page],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.area.groups = Groups::from_shape(shape.skeleton());
        self.area.strips.clear();
        let focused = self.focused_group();
        let ids = self.area.groups.ids();
        // The web pages and requests, which open at once, with where each was among the tabs of
        // its group.
        let mut opened: Vec<(GroupId, usize, TabKey)> = Vec::new();
        for (id, (files, _)) in ids.iter().zip(shape.groups()) {
            for (at, file) in files.iter().enumerate() {
                let Some(page) = page_index(file) else {
                    self.reopen_file(file, *id, window, cx);
                    continue;
                };
                // A todo list or a drawing is read before it has a tab, so it opens further on.
                let key = match pages.get(page) {
                    Some(Page::Browser { url }) => {
                        self.area.groups.focus(*id);
                        TabKey::Browser(self.open_browser(Some(url.clone()), window, cx))
                    }
                    Some(Page::Request(snapshot)) => {
                        self.area.groups.focus(*id);
                        TabKey::Request(self.reopen_request(snapshot, window, cx))
                    }
                    Some(Page::Surface(surface)) => {
                        self.area.groups.focus(*id);
                        TabKey::Page(self.reopen_surface(surface, window, cx))
                    }
                    _ => continue,
                };
                opened.push((*id, at, key));
            }
        }
        let tab_groups = shape.tab_groups();
        let pins = shape.pins();
        for (at, (id, (files, active))) in ids.iter().zip(shape.groups()).enumerate() {
            let mut positions = self.positions_of_files(*id, files, cx);
            if let Some(group) = self.area.groups.get_mut(*id) {
                for (_, written, key) in opened.iter().filter(|(group, ..)| group == id) {
                    positions[*written] = group.tabs.iter().position(|tab| tab == key);
                }
                group.restore_order(&mut positions);
                group.restore_pins(&mut positions, pins.get(at).copied().unwrap_or(0));
            }
            let written = tab_groups.get(at).copied().unwrap_or_default();
            if let Some(group) = self.area.groups.get_mut(*id) {
                group.tab_groups = TabGroups::from_positions(group.tabs.len(), written, &positions);
                group.keep_pins_out_of_tab_groups();
                // Tabs that did not open moved the others from where the shape counted them.
                let showing = opened
                    .iter()
                    .find(|(group, shown, _)| group == id && *shown == active)
                    .and_then(|(.., key)| group.tabs.iter().position(|tab| tab == key))
                    .or_else(|| positions.get(active).copied().flatten())
                    .unwrap_or(active);
                group.active = showing.min(group.tabs.len().saturating_sub(1));
                group.activate(group.active);
            }
            // A todo list or a drawing is read before it has a tab, which joins the tab group it
            // was in, as the tabs next to it were put back in it.
            for (at_written, file) in files.iter().enumerate() {
                let Some(Page::Scratch(item)) = page_index(file).and_then(|page| pages.get(page))
                else {
                    continue;
                };
                let join =
                    self.area.groups.get(*id).and_then(|group| {
                        group.tab_groups.of_written(written, &positions, at_written)
                    });
                let place = (*id, at_written, at_written == active);
                self.reopen_scratch(item, place, join, window, cx);
            }
            // A todo list or a drawing takes a moment to be read, so its group is not empty yet.
            let waiting = files.iter().any(|file| {
                page_index(file)
                    .is_some_and(|page| matches!(pages.get(page), Some(Page::Scratch(_))))
            });
            if !waiting {
                self.close_group_if_empty(*id);
            }
        }
        if !self.area.groups.focus(focused) {
            let first = self.area.groups.ids()[0];
            self.area.groups.focus(first);
        }
    }
}

impl Workspace {
    /// Opens `file` in `group` as the layout of an earlier run had it. A
    /// file that a group before this one showed is shown here in a view of
    /// its own.
    fn reopen_file(
        &mut self,
        file: &std::path::Path,
        group: GroupId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.view_of_path_in_group(group, file, cx).is_some() {
            return;
        }
        if let Some(source) = self.open_editor(file, cx) {
            self.show_in_group(&source, group, usize::MAX, window, cx);
            return;
        }
        self.area.groups.focus(group);
        // The file of a host that is not connected yet is a tab that waits for it.
        if self.open_offline_tab(file, window, cx) {
            return;
        }
        self.open_path(file.to_path_buf(), window, cx);
    }
}
