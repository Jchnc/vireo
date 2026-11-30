//! Opening closed tabs again: "Reopen Closed Tab" and the list of recently
//! closed tabs.
//!
//! Every tab the user closes is noted with the place it had, which is a
//! group, an index and maybe a tab group (see [`ClosedTabs`]). What a file
//! showed, where its cursors were and how far it was scrolled is kept by
//! file already (see [`state`](super::state)) and comes back with it.
//!
//! [`ClosedTabs`]: crate::group::ClosedTabs

use std::fmt::Write as _;
use std::path::Path;

use vireo_editor_view::EditorView;
use vireo_ui::gpui::assets::IconName as Lucide;
use vireo_ui::gpui::component::WindowExt as _;
use vireo_ui::gpui::{App, Context, Entity, Window};
use vireo_ui::toast::Toast;

use super::groups::{Place, TabKey};
use super::{Workspace, file_name};
use crate::file_icons;
use crate::group::{Batch, ClosedTab, Closure, GroupId, Kept, Membership, Page, TabGroupId};
use crate::group_actions::{ReopenClosedTab, ShowRecentlyClosed};
use crate::local_history::{self, ago};
use crate::quick_input::{QuickColumn, QuickInputOptions, QuickItem};

/// The names a row of a list spells out before it says how many more.
const SHOWN_NAMES: usize = 3;

/// The width of the cell that says which folder the file of a row is in, or how many tabs it
/// closed, in pixels.
const FOLDER_WIDTH: f32 = 150.0;

/// The width of the cell that says which groups the tabs of a row were in, in pixels.
const PLACE_WIDTH: f32 = 110.0;

/// The width of the cell that says how long ago they closed, in pixels.
const AGE_WIDTH: f32 = 64.0;

/// What reopening a closed tab came to.
enum Step {
    /// The tab is open again, in its own place.
    Placed(TabKey),
    /// The tab is showing, but not by this step: it was open already, or it
    /// opens in the background.
    Shown,
    /// It cannot be opened: its file is gone.
    Gone,
}

/// Tabs of one tab group that is gone, to make again.
struct Remade {
    group: GroupId,
    id: TabGroupId,
    kept: Kept,
    tabs: Vec<TabKey>,
}

impl Workspace {
    /// Closes `editor` after noting it as closed in `batch`.
    pub(super) fn close_remembering(
        &mut self,
        batch: Batch,
        editor: &Entity<EditorView>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.remember_closed(batch, TabKey::Editor(editor.entity_id()), cx);
        self.remove_item(editor, window, cx);
    }

    /// Notes the tab `key`, which is about to close, as closed in `batch`.
    /// A tab of a document that has no file is not kept.
    pub(super) fn remember_closed(&mut self, batch: Batch, key: TabKey, cx: &Context<Self>) {
        let page = match key {
            TabKey::Settings => Page::Settings,
            TabKey::Commits => Page::Commits,
            TabKey::Shortcuts => Page::Shortcuts,
            // A list or a drawing is opened again from the scratchpad's list.
            TabKey::Scratch(_) | TabKey::Request(_) | TabKey::Extension(_) | TabKey::Page(_) => {
                return;
            }
            TabKey::Browser(_) => match self.browser_for(key) {
                Some(view) if !view.read(cx).url().is_empty() => {
                    Page::Browser(view.read(cx).url().to_owned())
                }
                _ => return,
            },
            TabKey::Editor(_) => {
                let path = self
                    .editor_for(key)
                    .and_then(|editor| editor.read(cx).path().map(Path::to_path_buf));
                match path {
                    Some(path) => Page::File(path),
                    None => return,
                }
            }
        };
        let Some((group, index)) = self.area.groups.locate(&key) else {
            return;
        };
        let membership = self
            .group(group)
            .and_then(|group| Membership::of(&group.tab_groups, index));
        let ids = self.area.groups.ids();
        let group_number = ids
            .iter()
            .position(|id| *id == group)
            .filter(|_| ids.len() > 1)
            .map(|at| at + 1);
        self.area.closed.record(
            batch,
            ClosedTab {
                page,
                group,
                index,
                membership,
                group_number,
                closed_at: local_history::now(),
            },
        );
    }

    /// Whether there are closed tabs to open again.
    pub(crate) fn has_closed_tabs(&self) -> bool {
        !self.area.closed.is_empty()
    }

    // --- Reopening ---------------------------------------------------------

    /// Opens the tabs of the latest closing step that can still be opened,
    /// each in the place it had.
    pub(super) fn reopen_closed_tab(
        &mut self,
        _: &ReopenClosedTab,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut skipped = false;
        while let Some(closure) = self.area.closed.take(0) {
            if self.reopen_closure(&closure, window, cx) {
                return;
            }
            skipped = true;
        }
        let message = if skipped {
            "The closed tabs cannot be reopened: their files are gone."
        } else {
            "No closed tabs to reopen."
        };
        window.push_notification(Toast::info(message), cx);
    }

    /// Opens the `nth` latest closing step, whatever came after it.
    fn reopen_nth(&mut self, nth: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(closure) = self.area.closed.take(nth) else {
            return;
        };
        if !self.reopen_closure(&closure, window, cx) {
            let message = "The closed tabs cannot be reopened: their files are gone.";
            window.push_notification(Toast::warning(message), cx);
        }
    }

    /// Opens the tabs of `closure` again; whether any of them shows.
    fn reopen_closure(
        &mut self,
        closure: &Closure,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let mut shown = false;
        let mut placed = Vec::new();
        for tab in closure.reopening() {
            match self.reopen_tab(tab, window, cx) {
                Step::Placed(key) => {
                    shown = true;
                    placed.push((key, tab));
                }
                Step::Shown => shown = true,
                Step::Gone => {}
            }
        }
        self.remake_tab_groups(&placed, window, cx);
        shown
    }

    /// Opens `tab` in the group it was in, or the focused one when that is
    /// gone, before the tab that has its index now, and in its tab group
    /// when that is next to the place.
    fn reopen_tab(&mut self, tab: &ClosedTab, window: &mut Window, cx: &mut Context<Self>) -> Step {
        if !self.can_reopen(&tab.page, cx) {
            return Step::Gone;
        }
        let kept_group = self.group(tab.group).is_some();
        let group = if kept_group {
            tab.group
        } else {
            self.focused_group()
        };
        // Tab groups belong to their editor group: another one has others.
        let join = tab
            .membership
            .as_ref()
            .filter(|_| kept_group)
            .map(|membership| membership.id)
            .filter(|id| self.tab_group(group, *id).is_some());
        let place = Place {
            group,
            index: tab.index,
            join,
        };
        match &tab.page {
            Page::File(path) => self.reopen_closed_file(path, place, window, cx),
            Page::Settings => {
                self.reopen_view(TabKey::Settings, place, Self::show_settings, window, cx)
            }
            Page::Commits => {
                self.reopen_view(TabKey::Commits, place, Self::open_commit_graph, window, cx)
            }
            Page::Shortcuts => {
                self.reopen_view(TabKey::Shortcuts, place, Self::show_shortcuts, window, cx)
            }
            Page::Browser(url) => {
                self.area.groups.focus(place.group);
                let key = TabKey::Browser(self.open_browser(Some(url.clone()), window, cx));
                self.put_back(key, place, window, cx);
                Step::Placed(key)
            }
        }
    }

    /// Whether what `page` showed can be opened: its file is still there, or
    /// there is a repository to show.
    fn can_reopen(&self, page: &Page, cx: &Context<Self>) -> bool {
        match page {
            Page::File(path) => still_there(path),
            Page::Settings | Page::Shortcuts | Page::Browser(_) => true,
            Page::Commits => self.commit_graph.is_some() || self.git_root(cx).is_some(),
        }
    }

    /// Opens the file at `path` in `place`.
    fn reopen_closed_file(
        &mut self,
        path: &Path,
        place: Place,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Step {
        if let Some(view) = self.view_of_path_in_group(place.group, path, cx).cloned() {
            self.activate_editor(&view, window, cx);
            return Step::Shown;
        }
        // Open in another group: it shows here in a view of its own.
        if let Some(source) = self.open_editor(path, cx) {
            return match self.show_in_place(&source, place, window, cx) {
                Some(view) => Step::Placed(TabKey::Editor(view.entity_id())),
                None => Step::Gone,
            };
        }
        self.area.groups.focus(place.group);
        self.open_path(path.to_path_buf(), window, cx);
        // A large or remote file opens when it has been read, wherever the
        // focused group puts it.
        let opened = self
            .view_of_path_in_group(place.group, path, cx)
            .map(|view| TabKey::Editor(view.entity_id()));
        match opened {
            Some(key) => {
                self.put_back(key, place, window, cx);
                Step::Placed(key)
            }
            None => Step::Shown,
        }
    }

    /// Shows the tab `key` of a view that is not a file, which `open` opens
    /// when it is not open, and puts it in `place` then.
    fn reopen_view(
        &mut self,
        key: TabKey,
        place: Place,
        open: impl FnOnce(&mut Self, &mut Window, &mut Context<Self>),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Step {
        let was_open = self.area.groups.locate(&key).is_some();
        if !was_open {
            self.area.groups.focus(place.group);
        }
        open(self, window, cx);
        if was_open {
            return Step::Shown;
        }
        if self.area.groups.locate(&key).is_none() {
            return Step::Gone;
        }
        self.put_back(key, place, window, cx);
        Step::Placed(key)
    }

    /// Moves the tab `key`, which just opened in the focused group, to
    /// `place`.
    fn put_back(&mut self, key: TabKey, place: Place, window: &mut Window, cx: &mut Context<Self>) {
        let Some((group, from)) = self.area.groups.locate(&key) else {
            return;
        };
        // A gap counts the tab that moves when it is in the same group.
        let gap = if group == place.group && place.index > from {
            place.index + 1
        } else {
            place.index
        };
        self.place_tab(key, place.group, gap, place.join, window, cx);
    }

    /// Makes the tab groups of tabs that just opened again, for those whose
    /// group is gone because all its tabs were closed. The history then
    /// names the new group where it named the old one.
    fn remake_tab_groups(
        &mut self,
        placed: &[(TabKey, &ClosedTab)],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut remade: Vec<Remade> = Vec::new();
        for (key, tab) in placed {
            let Some(membership) = &tab.membership else {
                continue;
            };
            let in_place = self
                .area
                .groups
                .locate(key)
                .is_some_and(|(group, _)| group == tab.group);
            if !in_place || self.tab_group(tab.group, membership.id).is_some() {
                continue;
            }
            match remade
                .iter_mut()
                .find(|other| other.group == tab.group && other.id == membership.id)
            {
                Some(other) => other.tabs.push(*key),
                None => remade.push(Remade {
                    group: tab.group,
                    id: membership.id,
                    kept: membership.kept.clone(),
                    tabs: vec![*key],
                }),
            }
        }
        if remade.is_empty() {
            return;
        }
        for Remade {
            group,
            id,
            kept,
            tabs,
        } in remade
        {
            if let Some(new) = self.group_again(&tabs, kept) {
                self.area.closed.rebind(group, id, new);
            }
        }
        self.tab_groups_changed(window, cx);
    }

    // --- The list ----------------------------------------------------------

    /// Lists the closed tabs, the latest first, and opens the one chosen.
    pub(super) fn show_recently_closed(
        &mut self,
        _: &ShowRecentlyClosed,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let now = local_history::now();
        // Steps whose files are all gone are not offered.
        let (places, items): (Vec<usize>, Vec<QuickItem>) = self
            .area
            .closed
            .recent()
            .enumerate()
            .filter(|(_, closure)| {
                closure
                    .tabs()
                    .iter()
                    .any(|tab| self.can_reopen(&tab.page, cx))
            })
            .map(|(nth, closure)| (nth, self.closed_item(closure, now, cx)))
            .unzip();
        if items.is_empty() {
            window.push_notification(Toast::info("No closed tabs to reopen."), cx);
            return;
        }
        let options = QuickInputOptions {
            placeholder: "Select a closed tab to reopen".into(),
            items,
            empty_text: Some("No matching tabs".into()),
            ..QuickInputOptions::default()
        };
        self.show_quick_input(
            options,
            window,
            cx,
            move |this, _, chosen, _, window, cx| {
                if let Some(&nth) = chosen.and_then(|at| places.get(at)) {
                    this.reopen_nth(nth, window, cx);
                }
            },
        );
    }

    /// A closing step as a row: the file it closed, or the files together.
    fn closed_item(&self, closure: &Closure, now: u64, cx: &App) -> QuickItem {
        let tabs = closure.tabs();
        let names: Vec<String> = tabs.iter().map(|tab| page_name(&tab.page)).collect();
        let tooltip = tabs
            .iter()
            .map(|tab| match &tab.page {
                Page::File(path) => path.display().to_string(),
                page => page_name(page),
            })
            .collect::<Vec<_>>()
            .join("\n");
        let mut item = QuickItem {
            label: listing(&names).into(),
            tooltip: Some(tooltip.into()),
            columns: vec![
                QuickColumn::new(self.closed_folder(tabs), FOLDER_WIDTH),
                QuickColumn::new(closure.places(), PLACE_WIDTH),
                QuickColumn::new(ago(now, closure.closed_at()), AGE_WIDTH).end(),
            ],
            ..QuickItem::default()
        };
        match tabs.first().map(|tab| &tab.page) {
            Some(Page::File(path)) => {
                let name = file_name(Some(path));
                item.file_icon = Some(file_icons::of_name(&name, Lucide::File, cx));
            }
            Some(Page::Settings) => item.icon = Some(Lucide::Settings),
            Some(Page::Commits) => item.icon = Some(Lucide::GitGraph),
            Some(Page::Shortcuts) => item.icon = Some(Lucide::Keyboard),
            Some(Page::Browser(_)) => item.icon = Some(Lucide::Globe),
            None => {}
        }
        item
    }

    /// Where the file of a row is, or how many tabs the row closed. The cells of a row line up
    /// only when the row has no detail of its own.
    fn closed_folder(&self, tabs: &[ClosedTab]) -> String {
        match tabs {
            [
                ClosedTab {
                    page: Page::File(path),
                    ..
                },
            ] => self.folder_text(path),
            [_] => String::new(),
            _ => format!("{} tabs", tabs.len()),
        }
    }

    /// The folder of `path` as the lists show it: relative to the open
    /// folder when it is in it.
    fn folder_text(&self, path: &Path) -> String {
        let Some(parent) = path.parent() else {
            return String::new();
        };
        self.relative_to_project(parent)
            .unwrap_or_else(|| parent.display().to_string())
    }
}

/// Whether the file at `path` can be opened: it exists, or is on a remote
/// host, which is only known by trying.
pub(super) fn still_there(path: &Path) -> bool {
    vireo_remote::is_remote_path(path) || path.is_file()
}

/// The name a list calls what a tab showed by.
fn page_name(page: &Page) -> String {
    match page {
        Page::File(path) => file_name(Some(path)).to_string(),
        Page::Settings => "Settings".to_owned(),
        Page::Commits => "Commits".to_owned(),
        Page::Shortcuts => "Keyboard Shortcuts".to_owned(),
        Page::Browser(url) => vireo_webview::address::fallback_title(url),
    }
}

/// The first of `names` spelled out, and how many more there are.
pub(super) fn listing(names: &[String]) -> String {
    let shown = names.iter().take(SHOWN_NAMES).cloned().collect::<Vec<_>>();
    let mut text = shown.join(", ");
    if let Some(more) = names
        .len()
        .checked_sub(SHOWN_NAMES)
        .filter(|more| *more > 0)
    {
        let _ = write!(text, " and {more} more");
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(count: usize) -> Vec<String> {
        (1..=count).map(|n| format!("f{n}.rs")).collect()
    }

    #[test]
    fn a_list_of_names_is_cut_after_three() {
        assert_eq!(listing(&names(0)), "");
        assert_eq!(listing(&names(1)), "f1.rs");
        assert_eq!(listing(&names(3)), "f1.rs, f2.rs, f3.rs");
        assert_eq!(listing(&names(4)), "f1.rs, f2.rs, f3.rs and 1 more");
        assert_eq!(listing(&names(9)), "f1.rs, f2.rs, f3.rs and 6 more");
    }

    #[test]
    fn a_missing_file_is_not_there() {
        assert!(!still_there(Path::new("no/such/dir/missing.rs")));
        let manifest = Path::new(env!("CARGO_MANIFEST_DIR")).join("Cargo.toml");
        assert!(still_there(&manifest));
    }
}
