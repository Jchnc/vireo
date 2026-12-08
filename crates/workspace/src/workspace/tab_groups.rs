//! Tab groups from the window's side: picking several tabs, grouping and
//! ungrouping them, naming a group and closing it.

use std::path::{Path, PathBuf};

use vireo_editor_view::EditorView;
use vireo_ui::gpui::component::input::{InputEvent, InputState};
use vireo_ui::gpui::{AppContext as _, Context, Entity, Focusable as _, Subscription, Window};

use super::Workspace;
use super::groups::{Place, TabKey};
use crate::actions::GoToFile;
use crate::go_to::query::Jump;
use crate::group::{Change, GroupIcon, GroupId, Kept, Side, TabGroup, TabGroupColor, TabGroupId};
use crate::group_actions::{
    AddTabToNewGroup, CancelTabGroupRename, RemoveTabFromGroup, ToggleTabGroup,
};

/// The key context while a tab group's name is typed.
pub(crate) const RENAME_CONTEXT: &str = "TabGroupRename";

/// The inline editor of a tab group's name.
pub(super) struct TabGroupRename {
    pub(super) group: GroupId,
    pub(super) id: TabGroupId,
    pub(super) input: Entity<InputState>,
    _subscriptions: [Subscription; 2],
}

impl Workspace {
    /// The tab group `id` of editor group `group`.
    pub(crate) fn tab_group(&self, group: GroupId, id: TabGroupId) -> Option<&TabGroup> {
        self.group(group)?.tab_groups.get(id)
    }

    /// The input a tab group's name is being typed in, if it is.
    pub(crate) fn tab_group_input(
        &self,
        group: GroupId,
        id: TabGroupId,
    ) -> Option<&Entity<InputState>> {
        self.area
            .rename
            .as_ref()
            .filter(|rename| rename.group == group && rename.id == id)
            .map(|rename| &rename.input)
    }

    // --- Picking tabs ------------------------------------------------------

    /// Whether `key` is one of the tabs picked together.
    pub(crate) fn is_marked(&self, key: TabKey) -> bool {
        self.area.marked.contains(&key)
    }

    /// The tabs a command from the tab `key` applies to: the ones picked
    /// together if it is one of them, else only it.
    pub(crate) fn tabs_for(&self, key: TabKey) -> Vec<TabKey> {
        if self.is_marked(key) {
            self.area.marked.clone()
        } else {
            vec![key]
        }
    }

    /// The tabs a drag that picks up `key` carries, in strip order: the ones
    /// picked together if it is one of them, else only it.
    pub(crate) fn drag_keys(&self, key: TabKey) -> Vec<TabKey> {
        let mut keys = self.tabs_for(key);
        keys.sort_by_key(|key| self.area.groups.locate(key).map(|(_, at)| at));
        keys
    }

    /// Whether `key` is lifted out of its strip by the drag under way: it
    /// is the tab dragged, or picked together with it.
    pub(crate) fn is_picked_up(&self, key: TabKey) -> bool {
        self.area.dragging.is_some_and(|dragging| {
            dragging == key || (self.is_marked(dragging) && self.is_marked(key))
        })
    }

    /// Adds `key` to the tabs picked together, or takes it out. Picking
    /// starts from the tab showing, and is limited to one group's tabs.
    pub(crate) fn toggle_mark(&mut self, group: GroupId, key: TabKey, cx: &mut Context<Self>) {
        let same_group = self
            .area
            .marked
            .first()
            .and_then(|first| self.area.groups.locate(first))
            .is_some_and(|(marked, _)| marked == group);
        if !same_group {
            self.area.marked.clear();
            let showing = self.group(group).and_then(|group| group.active_tab());
            self.area.marked.extend(showing.copied());
        }
        if let Some(at) = self.area.marked.iter().position(|marked| *marked == key) {
            self.area.marked.remove(at);
        } else {
            self.area.marked.push(key);
        }
        if self.area.marked.len() < 2 {
            self.area.marked.clear();
        }
        cx.notify();
    }

    /// Puts the tabs back to being picked one at a time.
    pub(crate) fn clear_marks(&mut self, cx: &mut Context<Self>) {
        if !self.area.marked.is_empty() {
            self.area.marked.clear();
            cx.notify();
        }
    }

    // --- Grouping ----------------------------------------------------------

    /// The group whose tabs `keys` are in and their positions there; tabs
    /// of other groups are left out.
    fn positions_of(&self, keys: &[TabKey]) -> Option<(GroupId, Vec<usize>)> {
        let (group, _) = self.area.groups.locate(keys.first()?)?;
        let positions = keys
            .iter()
            .filter_map(|key| match self.area.groups.locate(key) {
                Some((other, at)) if other == group => Some(at),
                _ => None,
            })
            .collect();
        Some((group, positions))
    }

    /// Brings what follows the tabs in line after they changed.
    pub(super) fn tab_groups_changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.area.marked.clear();
        self.groups_changed(window, cx);
    }

    /// The tab groups of the group `keys` are in, for a menu to offer, with
    /// the tabs of `keys` that are not already in them.
    pub(crate) fn tab_groups_for(&self, keys: &[TabKey]) -> Vec<TabGroup> {
        let Some((group, positions)) = self.positions_of(keys) else {
            return Vec::new();
        };
        let Some(group) = self.group(group) else {
            return Vec::new();
        };
        group
            .tab_groups
            .spans()
            .into_iter()
            .filter(|(id, _)| {
                positions
                    .iter()
                    .any(|at| group.tab_groups.of(*at) != Some(*id))
            })
            .filter_map(|(id, _)| group.tab_groups.get(id).cloned())
            .collect()
    }

    /// Whether any of `keys` is in a tab group.
    pub(crate) fn any_in_tab_group(&self, keys: &[TabKey]) -> bool {
        let Some((group, positions)) = self.positions_of(keys) else {
            return false;
        };
        self.group(group).is_some_and(|group| {
            positions
                .iter()
                .any(|at| group.tab_groups.of(*at).is_some())
        })
    }

    /// Puts `keys` in a tab group of their own, and asks for its name.
    pub(crate) fn add_to_new_tab_group(
        &mut self,
        keys: &[TabKey],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((group, positions)) = self.positions_of(keys) else {
            return;
        };
        let id = self
            .area
            .groups
            .get_mut(group)
            .and_then(|group| group.group_tabs(&positions, None));
        self.tab_groups_changed(window, cx);
        if let Some(id) = id {
            self.begin_rename_tab_group(group, id, window, cx);
        }
    }

    /// Puts `keys` in the tab group `id`.
    pub(crate) fn add_to_tab_group(
        &mut self,
        keys: &[TabKey],
        id: TabGroupId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((group, positions)) = self.positions_of(keys) else {
            return;
        };
        if let Some(group) = self.area.groups.get_mut(group) {
            group.group_tabs(&positions, Some(id));
        }
        self.tab_groups_changed(window, cx);
    }

    /// Takes `keys` out of their tab groups.
    pub(crate) fn remove_from_tab_group(
        &mut self,
        keys: &[TabKey],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((group, positions)) = self.positions_of(keys) else {
            return;
        };
        if let Some(group) = self.area.groups.get_mut(group) {
            group.ungroup_tabs(&positions);
        }
        self.tab_groups_changed(window, cx);
    }

    /// Hides the tabs of a tab group, or shows them.
    pub(crate) fn toggle_tab_group(
        &mut self,
        group: GroupId,
        id: TabGroupId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(collapsed) = self
            .tab_group(group, id)
            .map(|tab_group| tab_group.collapsed)
        else {
            return;
        };
        if let Some(group) = self.area.groups.get_mut(group) {
            group.set_collapsed(id, !collapsed);
        }
        self.tab_groups_changed(window, cx);
    }

    /// Whether a tab group can move to a group of its own: its group has
    /// tabs besides its.
    pub(crate) fn can_split_tab_group(&self, group: GroupId, id: TabGroupId) -> bool {
        self.group(group)
            .is_some_and(|group| group.tab_group_tabs(id).len() < group.tabs.len())
    }

    /// Moves the tabs of a tab group into a new group beside its own, with
    /// the tab group intact.
    pub(crate) fn split_tab_group(
        &mut self,
        group: GroupId,
        id: TabGroupId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.can_split_tab_group(group, id) {
            return;
        }
        let Some(to) = self.area.groups.split(group, Side::Right) else {
            return;
        };
        self.move_tab_group_between(group, id, Place::at(to, 0), window, cx);
    }

    /// Moves tab group `id` of editor group `from`, with its tabs, to the
    /// editor group of `place`, intact. It never lands inside a tab group
    /// there: it goes to that group's nearer end. The editor group it leaves
    /// goes when it is left without tabs.
    pub(crate) fn move_tab_group_between(
        &mut self,
        from: GroupId,
        id: TabGroupId,
        place: Place,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(kept) = self.tab_group(from, id).map(TabGroup::kept) else {
            return;
        };
        let keys = self
            .group(from)
            .map(|group| group.tab_group_tabs(id).to_vec())
            .unwrap_or_default();
        let (Some(&first), Some(target)) = (keys.first(), self.group(place.group)) else {
            return;
        };
        let place = Place {
            index: target.tab_groups.outside(place.index),
            join: None,
            ..place
        };
        self.place_tabs(&keys, first, place, window, cx);
        self.group_again(&keys, kept);
        self.tab_groups_changed(window, cx);
    }

    /// Asks for a file in the quick open panel and adds its tab to the tab
    /// group.
    pub(crate) fn new_tab_in_group(
        &mut self,
        group: GroupId,
        id: TabGroupId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.area.joining = (!self.projects.is_empty()).then_some((group, id));
        self.go_to_file(&GoToFile, window, cx);
    }

    /// Opens the file at `path`, going to `jump`, in the tab group `id` of editor group `group`,
    /// for a file picked after "New Tab in Group". Tab groups belong to their editor group, so
    /// the file is shown there, in a view of its own when it is open in another group, whichever
    /// group has the focus.
    pub(super) fn open_in_tab_group(
        &mut self,
        path: &Path,
        jump: Option<Jump>,
        (group, id): (GroupId, TabGroupId),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.view_of_path_in_group(group, path, cx).is_none() {
            if let Some(source) = self.open_editor(path, cx) {
                self.show_in_group(&source, group, usize::MAX, window, cx);
            } else {
                self.area.groups.focus(group);
                self.open_path(path.to_path_buf(), window, cx);
            }
        }
        let Some(view) = self.view_of_path_in_group(group, path, cx).cloned() else {
            return;
        };
        self.add_to_tab_group(&[TabKey::Editor(view.entity_id())], id, window, cx);
        self.activate_editor(&view, window, cx);
        if let Some(jump) = jump {
            Self::jump_in(&view, jump, window, cx);
        }
    }

    /// Makes a tab group an ordinary run of tabs again.
    pub(crate) fn ungroup_tab_group(
        &mut self,
        group: GroupId,
        id: TabGroupId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(kept) = self.tab_group(group, id).map(TabGroup::kept) else {
            return;
        };
        let tabs = self
            .group(group)
            .map(|group| group.tab_group_tabs(id).to_vec())
            .unwrap_or_default();
        self.area
            .history
            .record(Change::Ungrouped { group, tabs, kept });
        if let Some(group) = self.area.groups.get_mut(group) {
            group.dissolve(id);
        }
        self.tab_groups_changed(window, cx);
    }

    /// Changes how tab group `id` looks, and remembers it for an undo.
    /// Returns whether it looks different.
    fn restyle(
        &mut self,
        group: GroupId,
        id: TabGroupId,
        change: impl FnOnce(&mut TabGroup),
    ) -> bool {
        let Some(tab_group) = self
            .area
            .groups
            .get_mut(group)
            .and_then(|group| group.tab_groups.get_mut(id))
        else {
            return false;
        };
        let before = tab_group.look();
        change(tab_group);
        let after = tab_group.look();
        let changed = before != after;
        self.area.history.restyled(group, id, before, &after);
        changed
    }

    pub(crate) fn set_tab_group_color(
        &mut self,
        group: GroupId,
        id: TabGroupId,
        color: TabGroupColor,
        cx: &mut Context<Self>,
    ) {
        if self.restyle(group, id, |tab_group| tab_group.color = color) {
            self.save_session(cx);
            cx.notify();
        }
    }

    /// Gives a tab group an icon, or none.
    pub(crate) fn set_tab_group_icon(
        &mut self,
        group: GroupId,
        id: TabGroupId,
        icon: Option<GroupIcon>,
        cx: &mut Context<Self>,
    ) {
        if self.restyle(group, id, |tab_group| tab_group.icon = icon) {
            self.save_session(cx);
            cx.notify();
        }
    }

    /// Names a tab group; the name is trimmed.
    pub(crate) fn set_tab_group_name(
        &mut self,
        group: GroupId,
        id: TabGroupId,
        name: &str,
        cx: &mut Context<Self>,
    ) {
        let name = name.trim().to_owned();
        if self.restyle(group, id, |tab_group| tab_group.name = name) {
            self.save_session(cx);
            cx.notify();
        }
    }

    /// Locks a tab group, so the commands that close tabs in bulk leave its
    /// tabs open, or unlocks it.
    pub(crate) fn toggle_tab_group_lock(
        &mut self,
        group: GroupId,
        id: TabGroupId,
        cx: &mut Context<Self>,
    ) {
        let tab_group = self
            .area
            .groups
            .get_mut(group)
            .and_then(|group| group.tab_groups.get_mut(id));
        if let Some(tab_group) = tab_group {
            tab_group.locked = !tab_group.locked;
            self.save_session(cx);
            cx.notify();
        }
    }

    /// `editors` without those in locked tab groups, which bulk closing
    /// leaves open.
    pub(crate) fn without_locked(
        &self,
        editors: Vec<Entity<EditorView>>,
    ) -> Vec<Entity<EditorView>> {
        editors
            .into_iter()
            .filter(|editor| {
                !self
                    .area
                    .groups
                    .is_locked(&TabKey::Editor(editor.entity_id()))
            })
            .collect()
    }

    /// Whether there is a change to a tab group to take back.
    pub(crate) fn can_undo_group_change(&self) -> bool {
        self.area.history.can_undo()
    }

    /// Takes back the last change to a tab group: its look, its dissolving
    /// or its closing, which opens its files again.
    pub(crate) fn undo_group_change(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.area.history.take() {
            Some(Change::Restyled { group, id, before }) => {
                let tab_group = self
                    .area
                    .groups
                    .get_mut(group)
                    .and_then(|group| group.tab_groups.get_mut(id));
                if let Some(tab_group) = tab_group {
                    tab_group.dress(before);
                }
                self.save_session(cx);
                cx.notify();
            }
            Some(Change::Ungrouped { tabs, kept, .. }) => {
                let tabs: Vec<TabKey> = tabs
                    .into_iter()
                    .filter(|key| self.area.groups.locate(key).is_some())
                    .collect();
                self.group_again(&tabs, kept);
                self.tab_groups_changed(window, cx);
            }
            Some(Change::Closed { group, files, kept }) => {
                self.reopen_tab_group(group, &files, kept, window, cx);
            }
            None => {}
        }
    }

    /// Puts `tabs` back in a tab group made as `kept` says; returns it.
    pub(super) fn group_again(&mut self, tabs: &[TabKey], kept: Kept) -> Option<TabGroupId> {
        let (group, positions) = self.positions_of(tabs)?;
        let group = self.area.groups.get_mut(group)?;
        let id = group.group_tabs(&positions, None)?;
        group.tab_groups.get_mut(id)?.restore(kept);
        group.settle_active();
        Some(id)
    }

    /// Opens `files` in `group` (or the focused one when that is gone) and
    /// groups their tabs as `kept` says.
    pub(super) fn reopen_tab_group(
        &mut self,
        group: GroupId,
        files: &[PathBuf],
        kept: Kept,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.group(group).is_some() {
            self.area.groups.focus(group);
        }
        let target = self.focused_group();
        for file in files {
            self.open_path(file.clone(), window, cx);
        }
        let positions = self.positions_of_files(target, files, cx);
        let tabs = self
            .group(target)
            .map(|group| group.tabs.clone())
            .unwrap_or_default();
        let keys: Vec<TabKey> = positions
            .into_iter()
            .flatten()
            .filter_map(|at| tabs.get(at).copied())
            .collect();
        self.group_again(&keys, kept);
        self.tab_groups_changed(window, cx);
    }

    /// Closes the tabs of a tab group, asking about unsaved changes first.
    pub(crate) fn close_tab_group(
        &mut self,
        group: GroupId,
        id: TabGroupId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(tab_group) = self
            .tab_group(group, id)
            .filter(|tab_group| !tab_group.locked)
        else {
            return;
        };
        let kept = tab_group.kept();
        let keys: Vec<TabKey> = self
            .group(group)
            .map(|group| group.tab_group_tabs(id).to_vec())
            .unwrap_or_default();
        let files: Vec<PathBuf> = keys
            .iter()
            .filter_map(|key| self.editor_for(*key))
            .filter_map(|editor| editor.read(cx).path().map(ToOwned::to_owned))
            .collect();
        self.area
            .history
            .record(Change::Closed { group, files, kept });
        let editors: Vec<_> = keys
            .iter()
            .filter_map(|key| self.editor_for(*key).cloned())
            .collect();
        let items = self.dirty_of(&editors, &keys, cx);
        self.resolve_unsaved(
            items,
            window,
            cx,
            Box::new(move |this, window, cx| {
                let batch = this.area.closed.begin();
                if keys.contains(&TabKey::Settings) {
                    this.close_settings_in(batch, window, cx);
                }
                if keys.contains(&TabKey::Commits) {
                    this.close_commit_graph_in(batch, window, cx);
                }
                if keys.contains(&TabKey::Shortcuts) {
                    this.close_shortcuts_in(batch, window, cx);
                }
                this.close_scratch_tabs(batch, &keys, window, cx);
                this.close_request_tabs(batch, &keys, window, cx);
                this.close_extension_pages(batch, &keys, window, cx);
                this.close_surfaces(batch, &keys, window, cx);
                this.close_browsers_in(batch, &keys, window, cx);
                if editors.is_empty() {
                    this.tab_groups_changed(window, cx);
                } else {
                    this.close_editors_in(batch, &editors, window, cx);
                }
            }),
        );
    }

    // --- Naming ------------------------------------------------------------

    /// Starts typing the name of a tab group in its label.
    pub(crate) fn begin_rename_tab_group(
        &mut self,
        group: GroupId,
        id: TabGroupId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(name) = self
            .tab_group(group, id)
            .map(|tab_group| tab_group.name.clone())
        else {
            return;
        };
        let input = cx.new(|cx| {
            let mut state = InputState::new(window, cx);
            state.set_value(name.clone(), window, cx);
            state.set_selected_range(0..name.len(), cx);
            state
        });
        let typed = cx.subscribe_in(&input, window, |this, _, event: &InputEvent, window, cx| {
            if matches!(event, InputEvent::PressEnter { .. }) {
                this.end_rename(true, window, cx);
            }
        });
        let blurred = cx.on_focus_out(&input.focus_handle(cx), window, |this, _, window, cx| {
            this.end_rename(true, window, cx);
        });
        self.area.rename = Some(TabGroupRename {
            group,
            id,
            input: input.clone(),
            _subscriptions: [typed, blurred],
        });
        // After the menu that started this has given the focus back, or the
        // input would lose it right away.
        window.defer(cx, move |window, cx| {
            input.update(cx, |state, cx| state.focus(window, cx));
        });
        cx.notify();
    }

    /// Stops typing the name, keeping what was typed when `keep`.
    fn end_rename(&mut self, keep: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(rename) = self.area.rename.take() else {
            return;
        };
        if keep {
            let name = rename.input.read(cx).value().trim().to_owned();
            self.restyle(rename.group, rename.id, |tab_group| tab_group.name = name);
        }
        self.groups_changed(window, cx);
    }

    // --- Commands ----------------------------------------------------------

    /// The tabs a command applies to: those picked together, or the tab
    /// showing in the focused group.
    pub(super) fn command_tabs(&self) -> Vec<TabKey> {
        self.area
            .groups
            .focused_group()
            .active_tab()
            .map(|key| self.tabs_for(*key))
            .unwrap_or_default()
    }

    pub(super) fn add_tab_to_new_group(
        &mut self,
        _: &AddTabToNewGroup,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let keys = self.command_tabs();
        self.add_to_new_tab_group(&keys, window, cx);
    }

    pub(super) fn remove_tab_from_group(
        &mut self,
        _: &RemoveTabFromGroup,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let keys = self.command_tabs();
        self.remove_from_tab_group(&keys, window, cx);
    }

    /// Collapses the tab group of the tab showing. With none, opens the
    /// collapsed tab groups of the focused group, which is how a group
    /// collapsed over the tab showing is brought back from the keyboard.
    pub(super) fn toggle_tab_group_command(
        &mut self,
        _: &ToggleTabGroup,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let group = self.area.groups.focused_group();
        let (focused, in_group) = (group.id, group.tab_groups.of(group.active));
        if let Some(id) = in_group {
            self.toggle_tab_group(focused, id, window, cx);
            return;
        }
        let collapsed: Vec<TabGroupId> = group
            .tab_groups
            .spans()
            .into_iter()
            .filter(|(id, _)| group.tab_groups.get(*id).is_some_and(|tab| tab.collapsed))
            .map(|(id, _)| id)
            .collect();
        if let Some(group) = self.area.groups.get_mut(focused) {
            for id in collapsed {
                group.set_collapsed(id, false);
            }
        }
        self.tab_groups_changed(window, cx);
    }

    pub(super) fn cancel_tab_group_rename(
        &mut self,
        _: &CancelTabGroupRename,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.end_rename(false, window, cx);
    }
}
