//! One document in several groups: views over the same text, each with its
//! own cursors and scroll.
//!
//! Opening a document makes its host view. Splitting an editor, opening it
//! to the side or dragging its tab with Alt held adds a view of the same
//! document to another group; the views share the text, the undo history
//! and the saved state, and the window keeps one language server copy, one
//! set of symbols and one git base for all of them, under the host.

use std::path::Path;

use vireo_editor_view::EditorView;
use vireo_ui::gpui::{AppContext as _, Context, Entity, EntityId, Subscription, Window};

use super::groups::{Place, TabKey};
use super::{Item, Workspace};
use crate::group::GroupId;

impl Workspace {
    /// Passes what `view` reports to [`Workspace::editor_event`].
    pub(super) fn watch_editor(
        view: &Entity<EditorView>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Subscription {
        cx.subscribe_in(view, window, |this, editor, event, window, cx| {
            this.editor_event(editor, event.clone(), window, cx);
        })
    }

    /// The name the window keeps what it knows of the document of `editor`
    /// under: the id of its host.
    pub(crate) fn doc_id(&self, editor: &Entity<EditorView>) -> EntityId {
        self.docs.host_of(editor.entity_id())
    }

    /// One view for each open document: its host, which a tab shows or
    /// not. For what is done once for a document, not for each view.
    pub(crate) fn hosts(&self) -> impl Iterator<Item = &Entity<EditorView>> {
        self.items
            .iter()
            .map(|item| &item.editor)
            .filter(|editor| self.docs.is_host(editor.entity_id()))
    }

    /// The editors in the tabs of `group`, in order.
    pub(crate) fn group_editors_ref(
        &self,
        id: GroupId,
    ) -> impl Iterator<Item = &Entity<EditorView>> {
        self.group(id)
            .into_iter()
            .flat_map(|group| &group.tabs)
            .filter_map(|key| self.editor_for(*key))
    }

    /// The view of the document of `editor` in the tabs of `group`.
    pub(crate) fn view_in_group(
        &self,
        group: GroupId,
        editor: &Entity<EditorView>,
    ) -> Option<&Entity<EditorView>> {
        let doc = self.doc_id(editor);
        self.group_editors_ref(group)
            .find(|view| self.doc_id(view) == doc)
    }

    /// The view of the file at `path` in the tabs of `group`.
    pub(crate) fn view_of_path_in_group(
        &self,
        group: GroupId,
        path: &Path,
        cx: &Context<Self>,
    ) -> Option<&Entity<EditorView>> {
        self.group_editors_ref(group)
            .find(|view| view.read(cx).path() == Some(path))
    }

    /// Shows the document of `source` in `group`, in a new view before the
    /// tab at `index`. A group that already shows it brings that view
    /// forward instead. Returns the view that shows.
    pub(crate) fn show_in_group(
        &mut self,
        source: &Entity<EditorView>,
        group: GroupId,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Entity<EditorView>> {
        self.show_in_place(source, Place::at(group, index), window, cx)
    }

    /// As [`Self::show_in_group`], joining the tab group of `place` when it is
    /// next to the place.
    pub(super) fn show_in_place(
        &mut self,
        source: &Entity<EditorView>,
        place: Place,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Entity<EditorView>> {
        let Place { group, index, join } = place;
        if let Some(shown) = self.view_in_group(group, source).cloned() {
            self.activate_editor(&shown, window, cx);
            return Some(shown);
        }
        self.group(group)?;
        let view = self.new_view(source, window, cx);
        self.area
            .groups
            .insert_joining(group, index, TabKey::Editor(view.entity_id()), join);
        self.area.groups.focus(group);
        self.groups_changed(window, cx);
        Some(view)
    }

    /// Makes another view of the document of `source`, in no tab yet.
    fn new_view(
        &mut self,
        source: &Entity<EditorView>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<EditorView> {
        let host = self.doc_id(source);
        let view = cx.new(|cx| EditorView::peer_of(source, window, cx));
        let events = Self::watch_editor(&view, window, cx);
        Self::install_menu_context(&view, cx);
        // Its settings, the indentation among them, are those of the view it was made from,
        // which the user may have changed for the document; they are not worked out again.
        let top = source.read(cx).top_line();
        view.update(cx, |view, cx| view.restore_scroll(top, cx));
        self.docs.add_view(host, view.entity_id());
        self.items.push(Item {
            editor: view.clone(),
            _events: events,
        });
        view
    }

    /// Shows the document of `editor` in the group beside its own, which a
    /// split makes when there is none.
    pub(crate) fn open_to_side(
        &mut self,
        editor: &Entity<EditorView>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(from) = self.group_of(editor) {
            self.area.groups.focus(from);
        }
        let beside = self.group_beside();
        let at = self.group(beside).map_or(0, |group| group.tabs.len());
        self.show_in_group(editor, beside, at, window, cx);
    }

    /// Shows the documents of the tabs `keys` in the place given, as copies
    /// of them, in the order they have; the tabs stay where they are.
    pub(crate) fn copy_tabs(
        &mut self,
        keys: &[TabKey],
        place: Place,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let sources: Vec<_> = keys
            .iter()
            .filter_map(|key| self.editor_for(*key).cloned())
            .collect();
        let mut index = place.index;
        for source in &sources {
            let before = self.group(place.group).map_or(0, |group| group.tabs.len());
            self.show_in_place(source, Place { index, ..place }, window, cx);
            // A view that was there already moves nothing.
            if self.group(place.group).map_or(0, |group| group.tabs.len()) > before {
                index = index.saturating_add(1);
            }
        }
    }
}
