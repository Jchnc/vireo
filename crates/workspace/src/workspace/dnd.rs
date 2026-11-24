//! Dropping tabs and files on the editor groups: onto a group's body to
//! open there or split at an edge. Dropping on a tab strip is in
//! [`tab_drag`](super::tab_drag).

use std::path::PathBuf;

use vireo_ui::gpui::{Bounds, Context, Pixels, Point, Window};

use super::Workspace;
use super::groups::{DropTarget, Place, TabKey};
use crate::drag::DraggedTab;
use crate::group::{GroupId, Zone};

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
        if copy {
            let place = Place {
                group: target,
                index: usize::MAX,
                join: None,
            };
            self.copy_tabs(&tab.keys, place, window, cx);
        } else {
            self.move_tab(tab.key, target, usize::MAX, window, cx);
        }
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
