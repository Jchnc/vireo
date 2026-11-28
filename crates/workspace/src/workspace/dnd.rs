//! Dropping tabs and files on the editor groups: onto a group's body to
//! open there or split at an edge. Dropping on a tab strip is in
//! [`tab_drag`](super::tab_drag).

use std::path::{Path, PathBuf};

use vireo_editor_view::EditorView;
use vireo_ui::gpui::{Bounds, Context, DragMoveEvent, Entity, Pixels, Point, WeakEntity, Window};

use super::Workspace;
use super::groups::{DropTarget, FileDrag, Place, TabKey};
use crate::drag::{DraggedFile, DraggedTab};
use crate::group::{GroupId, Zone};
use crate::path_drop::{self, Spot};

/// What is dragged over the body of a group.
#[derive(Debug, Clone, Copy)]
pub(super) enum Payload {
    /// A tab, from the same group when `own`. `splittable` is false when
    /// splitting would leave it alone in a group of its own, which is what
    /// it already is. A `copy` shows its document where it drops and leaves
    /// the tab where it is.
    Tab {
        own: bool,
        splittable: bool,
        copy: bool,
    },
    /// Files, from the file tree or the system.
    Files,
}

impl Workspace {
    /// Notes where a drag is over the body of group `id`, which is `bounds`
    /// big, so the zone it would drop in lights up. A tab dragged over its
    /// own group's middle would stay where it is, so nothing lights up.
    pub(super) fn drag_over_group(
        &mut self,
        id: GroupId,
        bounds: Bounds<Pixels>,
        position: Point<Pixels>,
        payload: Payload,
        cx: &mut Context<Self>,
    ) {
        let (own, splittable, files, copy) = match payload {
            Payload::Tab {
                own,
                splittable,
                copy,
            } => (own, splittable, false, copy),
            Payload::Files => (false, true, true, false),
        };
        let target = bounds
            .contains(&position)
            .then(|| {
                let zone = Zone::at(
                    (position.x - bounds.origin.x).as_f32(),
                    (position.y - bounds.origin.y).as_f32(),
                    bounds.size.width.as_f32(),
                    bounds.size.height.as_f32(),
                );
                DropTarget {
                    group: id,
                    zone: if splittable { zone } else { Zone::Center },
                    files,
                    copy,
                }
            })
            .filter(|target| !(own && target.zone == Zone::Center));
        let ours = self.area.drop.is_some_and(|drop| drop.group == id);
        if target.is_some() && self.area.drop != target || target.is_none() && ours {
            self.area.drop = target;
            cx.notify();
        }
    }

    /// What a tab dragged over the body of `group` would do there.
    pub(super) fn tab_payload(&self, tab: &DraggedTab, group: GroupId, copy: bool) -> Payload {
        Payload::Tab {
            own: tab.group == group,
            // A copy of a lone tab can split its own group: both stay.
            splittable: copy || self.splits_for(tab, group),
            copy,
        }
    }

    /// Whether a tab dragged over `group` could split it.
    pub(super) fn splits_for(&self, tab: &DraggedTab, group: GroupId) -> bool {
        !(tab.group == group && self.group(group).is_some_and(|group| group.tabs.len() == 1))
    }

    /// The zone a drag dropped on `group` is in, which is over once it drops.
    fn dropped_zone(&mut self, group: GroupId) -> Zone {
        self.area
            .drop
            .take()
            .filter(|drop| drop.group == group)
            .map_or(Zone::Center, |drop| drop.zone)
    }

    /// The group a drop on `group` in `zone` goes to: itself, or a new
    /// one beside it.
    fn drop_group(&mut self, group: GroupId, zone: Zone) -> Option<GroupId> {
        match zone {
            Zone::Center => Some(group),
            Zone::Edge(side) => self.area.groups.split(group, side),
        }
    }

    /// A tab dropped on the body of `group`. In its own group's middle it
    /// stays where it is. With Alt held its document is shown there as
    /// well, and the tab stays where it came from.
    pub(crate) fn drop_tab_on_group(
        &mut self,
        tab: &DraggedTab,
        group: GroupId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let zone = self.dropped_zone(group);
        if self.area.groups.locate(&tab.key).is_none() {
            return;
        }
        let copy = window.modifiers().alt;
        let zone = if copy || self.splits_for(tab, group) {
            zone
        } else {
            Zone::Center
        };
        if tab.group == group && zone == Zone::Center {
            return;
        }
        let Some(target) = self.drop_group(group, zone) else {
            return;
        };
        let place = Place::at(target, usize::MAX);
        if copy {
            self.copy_tabs(&tab.keys, place, window, cx);
        } else {
            self.place_tabs(&tab.keys, tab.key, place, window, cx);
        }
    }

    /// A file dragged over the body of `group`. With Alt held over the text
    /// of the editor in front, the drop writes the paths there, and a caret
    /// shows where; anywhere else it opens the files, in the zone that lights
    /// up.
    pub(super) fn drag_file_over_group(
        &mut self,
        id: GroupId,
        event: &DragMoveEvent<DraggedFile>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let drag = FileDrag {
            group: id,
            bounds: event.bounds,
            count: event.drag(cx).files.len(),
        };
        self.aim_file_drag(
            drag,
            event.event.position,
            event.event.modifiers.alt,
            window,
            cx,
        );
    }

    /// Aims files dragged over a group at the pointer, with Alt `held` or not.
    fn aim_file_drag(
        &mut self,
        drag: FileDrag,
        position: Point<Pixels>,
        held: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        self.area.file_drag = Some(drag);
        let aimed = held
            && drag.bounds.contains(&position)
            && self.show_path_drop(drag.group, drag.count, position, window, cx);
        if held {
            // Alt held for a drag is no tap on Alt.
            self.menu_bar_alt_used(cx);
        }
        if aimed {
            if self.area.drop.is_some_and(|drop| drop.group == drag.group) {
                self.area.drop = None;
                cx.notify();
            }
        } else {
            self.hide_path_drop(cx);
            self.drag_over_group(drag.group, drag.bounds, position, Payload::Files, cx);
        }
    }

    /// Aims files being dragged again when Alt is pressed or let go, which
    /// moves nothing but changes what a drop would do.
    pub(super) fn file_drag_modifiers_changed(
        &mut self,
        held: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(drag) = self.area.file_drag.filter(|_| cx.has_active_drag()) {
            self.aim_file_drag(drag, window.mouse_position(), held, window, cx);
        }
    }

    /// The editor that files dropped on `group` write their paths in: the
    /// one in front, unless it is showing its comparison with the last
    /// commit instead of the text.
    fn path_drop_editor(&self, group: GroupId, cx: &Context<Self>) -> Option<Entity<EditorView>> {
        let key = *self.group(group)?.active_tab()?;
        let editor = self.editor_for(key)?;
        self.diff_of(editor, cx).is_none().then(|| editor.clone())
    }

    /// Shows the caret of a drop of paths at `position` in the editor of
    /// `group`; whether the pointer is over its text.
    fn show_path_drop(
        &mut self,
        group: GroupId,
        count: usize,
        position: Point<Pixels>,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(editor) = self.path_drop_editor(group, cx) else {
            return false;
        };
        let hint = match count {
            0 | 1 => "Insert path".to_owned(),
            count => format!("Insert {count} paths"),
        };
        let over = editor.update(cx, |view, cx| {
            view.show_drop_caret(position, hint.into(), window, cx)
        });
        let shown = self.area.path_drop.as_ref().and_then(WeakEntity::upgrade);
        if shown.is_some_and(|shown| shown != editor) {
            self.hide_path_drop(cx);
        }
        self.area.path_drop = over.then(|| editor.downgrade());
        over
    }

    /// Takes the caret of a drop of paths away.
    pub(super) fn hide_path_drop(&mut self, cx: &mut Context<Self>) {
        let Some(shown) = self.area.path_drop.take() else {
            return;
        };
        // The editors are not touched in the middle of drawing the window.
        cx.defer(move |cx| {
            if let Some(editor) = shown.upgrade() {
                editor.update(cx, EditorView::hide_drop_caret);
            }
        });
    }

    /// A file dropped on the body of `group`: its path is written in the
    /// text under the pointer when Alt is held over it, else it is opened.
    pub(super) fn drop_file_on_group(
        &mut self,
        file: &DraggedFile,
        group: GroupId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if window.modifiers().alt && self.insert_dropped_paths(&file.files, group, window, cx) {
            self.area.drop = None;
            cx.notify();
            return;
        }
        self.hide_path_drop(cx);
        self.drop_files_on_group(vec![file.path.clone()], group, window, cx);
    }

    /// Writes the paths of `files` where the pointer is over the text of the
    /// editor of `group`, as the text around it asks for them, as one undo
    /// step. Returns whether there was text there to write them in.
    fn insert_dropped_paths(
        &mut self,
        files: &[PathBuf],
        group: GroupId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        self.area.path_drop = None;
        let Some(editor) = self.path_drop_editor(group, cx) else {
            return false;
        };
        let roots: Vec<PathBuf> = self
            .projects
            .iter()
            .map(|project| project.root.clone())
            .collect();
        let position = window.mouse_position();
        editor.update(cx, |view, cx| {
            let Some(point) = view.drop_point(position, window) else {
                view.hide_drop_caret(cx);
                return false;
            };
            let file = view.path().map(Path::to_path_buf);
            let language = view.language().map(|language| language.name().to_owned());
            let spot = Spot {
                file: file.as_deref(),
                roots: &roots,
                language: language.as_deref(),
                before: &point.before,
                after: &point.after,
                above: &point.above,
                below: &point.below,
            };
            let written = path_drop::text_for(files, &spot);
            let offset = point.offset + written.past;
            view.insert_dropped(offset, &written.text, written.comma_back, window, cx)
        })
    }

    /// Files dropped on the body of `group`.
    pub(super) fn drop_files_on_group(
        &mut self,
        paths: Vec<PathBuf>,
        group: GroupId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let zone = self.dropped_zone(group);
        if let Some(target) = self.drop_group(group, zone) {
            self.open_files_in(paths, target, window, cx);
        }
    }

    /// Opens files in `group`, bringing one that is open elsewhere over.
    pub(crate) fn open_files_in(
        &mut self,
        paths: Vec<PathBuf>,
        group: GroupId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        for path in paths.into_iter().filter(|path| !path.is_dir()) {
            if let Some(shown) = self.view_of_path_in_group(group, &path, cx).cloned() {
                self.activate_editor(&shown, window, cx);
            } else if let Some(editor) = self.open_editor(&path, cx) {
                let key = TabKey::Editor(editor.entity_id());
                self.move_tab(key, group, usize::MAX, window, cx);
            } else {
                self.area.groups.focus(group);
                self.open_path(path, window, cx);
            }
        }
        self.area.drop = None;
        cx.notify();
    }
}
