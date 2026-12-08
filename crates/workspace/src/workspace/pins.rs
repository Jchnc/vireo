//! Pinned tabs from the window's side: pinning and unpinning, what is
//! pinned, and which tabs a command that closes many leaves open.
//!
//! A pinned tab stays at the start of its group's strip, shows compactly,
//! and is left open by the commands that close several tabs. It is in no tab
//! group: pinning a tab takes it out of its tab group, and the tabs of a
//! tab group cannot be pinned while they are in it.

use vireo_editor_view::EditorView;
use vireo_ui::gpui::{Context, Entity, Window};

use super::Workspace;
use super::groups::TabKey;
use crate::group_actions::TogglePinTab;

impl Workspace {
    /// Whether `key` is a pinned tab.
    pub(crate) fn is_pinned(&self, key: TabKey) -> bool {
        self.area.groups.is_pinned(&key)
    }

    /// Whether every one of `keys` is pinned: what a menu decides between
    /// offering to pin them and to unpin them by.
    pub(crate) fn all_pinned(&self, keys: &[TabKey]) -> bool {
        !keys.is_empty() && keys.iter().all(|key| self.is_pinned(*key))
    }

    /// Pins `keys`, or unpins them when they all are pinned already. Pinned
    /// tabs keep their order among themselves, and so do the ones that are
    /// unpinned.
    pub(crate) fn toggle_pin(
        &mut self,
        keys: &[TabKey],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let unpin = self.all_pinned(keys);
        let mut ordered: Vec<(TabKey, usize)> = keys
            .iter()
            .filter_map(|key| Some((*key, self.area.groups.locate(key)?.1)))
            .collect();
        // Each tab goes to the end of the pinned ones or to the start of the others, so the
        // order they were in is kept by taking them first to last when pinning, and last to
        // first when unpinning.
        ordered.sort_by_key(|(_, at)| *at);
        if unpin {
            ordered.reverse();
        }
        for (key, _) in ordered {
            let Some((id, at)) = self.area.groups.locate(&key) else {
                continue;
            };
            if let Some(group) = self.area.groups.get_mut(id) {
                if unpin {
                    group.unpin(at);
                } else {
                    group.pin(at);
                }
            }
        }
        self.tab_groups_changed(window, cx);
    }

    pub(super) fn toggle_pin_tab(
        &mut self,
        _: &TogglePinTab,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let keys = self.command_tabs();
        self.toggle_pin(&keys, window, cx);
    }

    /// `editors` without the ones in a locked tab group or pinned, which the
    /// commands that close several tabs leave open.
    pub(crate) fn without_kept(&self, editors: Vec<Entity<EditorView>>) -> Vec<Entity<EditorView>> {
        self.without_kept_by(Keeping::Pinned, editors)
    }
}

/// Which tabs a sweep over all of them leaves open, besides those of locked
/// tab groups.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Keeping {
    /// Only the locked ones: closing the folder takes the pinned tabs with it.
    Locked,
    /// The pinned ones too, as Close All does.
    Pinned,
}

impl Workspace {
    /// `editors` without the ones that a sweep over all tabs leaves open, as `keeping` says.
    pub(super) fn without_kept_by(
        &self,
        keeping: Keeping,
        editors: Vec<Entity<EditorView>>,
    ) -> Vec<Entity<EditorView>> {
        let pins = keeping == Keeping::Pinned;
        editors
            .into_iter()
            .filter(|editor| {
                let key = TabKey::Editor(editor.entity_id());
                !self.area.groups.is_spared(&key, pins)
            })
            .collect()
    }
}
