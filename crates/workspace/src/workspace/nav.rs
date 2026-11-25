//! Back and Forward: keeping the places the user has been (see [`NavHistory`]) and going
//! back to them, from the keyboard, the mouse buttons or the arrows in the title bar.
//!
//! The window says nothing when the user moves: after each change that may have moved them, a
//! note of where they are is made once the change is done (see [`Workspace::request_nav_sync`]),
//! and the history decides whether that is a new place. The note is made after the change, not
//! during it, so that opening a file and then jumping to a line in it is one place, and a
//! comparison opened from the Commits tab does not leave the file behind it as a place.

use std::path::{Path, PathBuf};

use vireo_editor_view::EditorView;
use vireo_ui::form::{FieldSize, IconButton};
use vireo_ui::gpui::assets::IconName;
use vireo_ui::gpui::component::h_flex;
use vireo_ui::gpui::{
    App, Context, Div, Entity, InteractiveElement as _, IntoElement, MouseButton, MouseDownEvent,
    NavigationDirection, ParentElement as _, SharedString, Styled as _, Window, div,
};
use vireo_ui::menu::{ContextMenuExt as _, Menu, MenuItem};
use vireo_ui::title_bar::TitleBarControl as _;

use super::Workspace;
use crate::actions::{NavigateBack, NavigateForward, NewFile};
use crate::go_to::query::Jump;
use crate::keybindings::with_shortcut;
use crate::nav_history::{Location, NavHistory};

use super::groups::TabKey;
use super::{is_dirty, is_large, is_pristine};

/// How many places the menu of a button lists.
const MENU_PLACES: usize = 14;

/// What the window keeps for Back and Forward.
#[derive(Default)]
pub(super) struct NavState {
    history: NavHistory,
    /// Whether a note of where the user is has been asked for and not made yet.
    pending: bool,
    /// Whether the next note is where Back or Forward led, which is the place that was
    /// asked for however near it landed.
    settling: bool,
    /// The file that Back or Forward asked for while it is read in the background.
    arrival: Option<Arrival>,
    /// How many tabs were open at the last note, to tell that one was closed since.
    tabs: usize,
    /// Whether a tab was closed since the last note: where the user is then is what the tab
    /// underneath shows, not a place they went to.
    closed: bool,
}

/// A file that a navigation opens in the background, and where to land in it once it is open.
struct Arrival {
    path: PathBuf,
    jump: Jump,
}

impl NavState {
    /// Whether a navigation still waits for its file. Where the user is meanwhile is the file
    /// that was open before, which is no place to note: it would take the place of the one
    /// that was asked for, and the file arriving would then count as a new place.
    fn awaits_file(&self) -> bool {
        self.arrival.is_some()
    }

    /// Takes the wait for `path`, which was opened or could not be: where to land in it, when it
    /// is the file that was asked for.
    fn arrived(&mut self, path: &Path) -> Option<Jump> {
        self.arrival
            .take_if(|arrival| arrival.path == path)
            .map(|arrival| arrival.jump)
    }
}

/// Where Back and Forward move to.
#[derive(Clone, Copy)]
pub(super) enum Move {
    /// One place back, or forward.
    Step { forward: bool },
    /// The place at this position of the history, as the menus list them.
    To(usize),
}

impl Workspace {
    /// Asks for a note of where the user is, once what is going on now is done.
    pub(super) fn request_nav_sync(&mut self, cx: &mut Context<Self>) {
        if self.nav.pending {
            return;
        }
        self.nav.pending = true;
        let this = cx.entity().downgrade();
        cx.defer(move |cx| {
            let _ = this.update(cx, |this, cx| {
                this.nav.pending = false;
                this.sync_nav(cx);
            });
        });
    }

    /// Notes where the user is, as a new place or the current one moved.
    fn sync_nav(&mut self, cx: &mut Context<Self>) {
        // A picker moves the cursor to show what it would go to: the user is still where they
        // were. The session being reopened is not the user going anywhere either.
        let tabs = self
            .area
            .groups
            .groups()
            .iter()
            .map(|group| group.tabs.len())
            .sum();
        self.nav.closed |= tabs < std::mem::replace(&mut self.nav.tabs, tabs);
        if self.restoring || self.go_to_preview.is_some() || self.nav.awaits_file() {
            return;
        }
        let Some(here) = self.current_location(cx) else {
            return;
        };
        // The Commits tab is left as it is now, not as it was when it was last the place.
        let live = self.commit_graph_view().map(|view| {
            let view = view.read(cx);
            (view.place(), view.filter_text().to_owned())
        });
        if let (Some(Location::Commits { place, filter }), Some(live)) =
            (self.nav.history.current_mut(), live)
        {
            (*place, *filter) = live;
        }
        let settling = std::mem::take(&mut self.nav.settling);
        let closed = std::mem::take(&mut self.nav.closed);
        let changed = if settling {
            self.nav.history.settle(here);
            true
        } else if closed {
            self.nav.history.adopt(here);
            true
        } else if self.saved_untitled(&here) {
            true
        } else {
            self.nav.history.visit(here)
        };
        if changed {
            self.remember_soon(cx);
            cx.notify();
        }
    }

    /// Whether the user is where `here` says because the file without a name they were at was
    /// saved with one: that is the same place, so what lies ahead stays.
    fn saved_untitled(&mut self, here: &Location) -> bool {
        let Some(editor) = self.active_editor().map(Entity::entity_id) else {
            return false;
        };
        self.nav.history.name_untitled(editor, here)
    }

    /// Notes that the user closes the tab of `editor`: if it has no name it is not coming back,
    /// not even when nothing was typed in it.
    pub(super) fn forget_untitled(&mut self, editor: &Entity<EditorView>) {
        self.nav.history.close_untitled(editor.entity_id());
    }

    /// Takes the history of the folder that was open as it leaves, to be written soon, and
    /// brings back the one of `next`, the folder that opens, when there is one.
    pub(super) fn change_nav_folder(&mut self, next: Option<&Path>, cx: &mut Context<Self>) {
        self.store_nav();
        self.remember_soon(cx);
        self.nav.arrival = None;
        self.nav.history = next.map_or_else(NavHistory::default, |folder| {
            self.remembered_state().navs.get(folder)
        });
        // The window may show nothing but the welcome page, which is a place too.
        self.request_nav_sync(cx);
    }

    /// Takes the history of the open folder into what is remembered.
    pub(super) fn store_nav(&mut self) {
        let Some(key) = self.nav_key() else {
            return;
        };
        let history = std::mem::take(&mut self.nav.history);
        self.remember_nav(&key, &history);
        self.nav.history = history;
    }

    /// Lands in the file that Back or Forward asked for, which has been read now, or could not
    /// be.
    pub(super) fn file_arrived(
        &mut self,
        path: &Path,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(jump) = self.nav.arrived(path) else {
            return;
        };
        if let Some(editor) = self
            .active_editor()
            .filter(|editor| editor.read(cx).path() == Some(path))
            .cloned()
        {
            Self::jump_in(&editor, jump, window, cx);
        }
        self.request_nav_sync(cx);
    }

    /// Where the user is, when the window shows a place the history keeps: whatever fills the
    /// editor area.
    fn current_location(&self, cx: &App) -> Option<Location> {
        if self.commit_graph_active() {
            let view = self.commit_graph_view()?.read(cx);
            return Some(Location::Commits {
                place: view.place(),
                filter: view.filter_text().to_owned(),
            });
        }
        if let Some(settings) = self.active_settings() {
            let (page, search) = settings.read(cx).place(cx);
            return Some(Location::Settings { page, search });
        }
        if let Some(shortcuts) = self.active_shortcuts() {
            return Some(Location::Shortcuts {
                search: shortcuts.read(cx).search(cx),
            });
        }
        let Some(editor) = self.active_editor() else {
            return self.shows_welcome().then_some(Location::Welcome);
        };
        if let Some(spot) = self
            .diff_of(editor, cx)
            .and_then(|diff| diff.read(cx).spot())
        {
            return Some(Location::Diff(spot));
        }
        Some(editor_location(editor, cx))
    }

    /// Whether the user can be taken to `location`: the file is still there or open, and the
    /// commits can be read.
    fn is_reachable(&self, location: &Location, cx: &Context<Self>) -> bool {
        match location {
            Location::Commits { .. } => self.git_root(cx).is_some(),
            // A commit's change of a file can be shown whatever became of the file.
            Location::Diff(spot) if spot.revision.is_some() => self.git_root(cx).is_some(),
            Location::File { path, .. } => self.file_is_there(path, cx),
            Location::Diff(spot) => self.file_is_there(&spot.path, cx),
            // A file that has no name is its tab. Closed, it is gone for good, unless there was
            // nothing in it: a new one is as good.
            Location::Untitled { id, empty } => {
                *empty || self.editor_for(TabKey::Editor(*id)).is_some()
            }
            Location::Settings { .. } | Location::Shortcuts { .. } => true,
            Location::Welcome => self.can_show_welcome(cx),
        }
    }

    /// Whether the welcome page can be shown without losing anything: it shows already, or the
    /// one tab that hides it can be closed, as it holds no unsaved changes and is not pinned.
    fn can_show_welcome(&self, cx: &App) -> bool {
        if self.group_count() != 1 {
            return false;
        }
        match self.area.groups.focused_group().tabs.as_slice() {
            [] => true,
            [key] => {
                !self.area.groups.is_locked(key)
                    && !self
                        .editor_for(*key)
                        .is_some_and(|editor| is_dirty(editor, cx))
            }
            _ => false,
        }
    }

    /// Shows the welcome page by closing the one tab that hides it, which Forward opens again.
    fn show_welcome_page(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(&key) = self.area.groups.focused_group().tabs.first() else {
            return;
        };
        match key {
            TabKey::Settings => self.close_settings(window, cx),
            TabKey::Commits => self.close_commit_graph(window, cx),
            TabKey::Shortcuts => self.close_shortcuts(window, cx),
            TabKey::Editor(_) => {
                if let Some(editor) = self.editor_for(key).cloned() {
                    self.close_item(&editor, window, cx);
                }
            }
        }
    }

    fn file_is_there(&self, path: &Path, cx: &Context<Self>) -> bool {
        // Files on a remote host are not looked up from here; opening them says if they are gone.
        Self::is_remote_file(path) || self.open_editor(path, cx).is_some() || path.exists()
    }

    /// Takes the user to the place `to` says, and the window to it.
    pub(super) fn navigate(&mut self, to: Move, window: &mut Window, cx: &mut Context<Self>) {
        // What the user did last is part of the history before they leave it.
        self.sync_nav(cx);
        let anchored = self.current_location(cx).is_some();
        let mut history = std::mem::take(&mut self.nav.history);
        let reachable = |place: &Location| self.is_reachable(place, cx);
        let target = match to {
            Move::Step { forward } => history.step(forward, anchored, reachable),
            Move::To(index) => history.go_to(index, reachable),
        };
        self.nav.history = history;
        if let Some(target) = target {
            self.show_location(target, window, cx);
        }
        cx.notify();
    }

    /// Shows `location` as the user left it.
    fn show_location(&mut self, location: Location, window: &mut Window, cx: &mut Context<Self>) {
        self.nav.settling = true;
        self.nav.arrival = None;
        match location {
            Location::File { path, line, column } => {
                // A comparison stands in for its file: going to the file leaves it, and the file
                // stays when it was opened for the comparison.
                self.keep_diff_tab_of(&path, cx);
                self.close_diff(None, window, cx);
                let jump = Jump {
                    line: line as usize,
                    column: column as usize,
                };
                self.open_jump(&path, Some(jump), window, cx);
                // A large or remote file is read in the background: it is not the place the user
                // is at before it arrives, and the line is for it to take then.
                if self.open_editor(&path, cx).is_none()
                    && (self.remote_fs(&path).is_some() || is_large(&path))
                {
                    self.nav.arrival = Some(Arrival { path, jump });
                }
            }
            Location::Diff(spot) => self.open_diff_spot(&spot, window, cx),
            Location::Commits { place, filter } => {
                self.close_diff(None, window, cx);
                self.show_commits_at(&place, &filter, window, cx);
            }
            Location::Untitled { id, .. } => match self.editor_for(TabKey::Editor(id)).cloned() {
                Some(editor) => self.activate_editor(&editor, window, cx),
                None => self.new_file(&NewFile, window, cx),
            },
            Location::Settings { page, search } => {
                self.show_settings(window, cx);
                if let Some(view) = self.settings_view().cloned() {
                    view.update(cx, |view, cx| view.show_page(page, &search, window, cx));
                }
            }
            Location::Shortcuts { search } => {
                self.show_shortcuts(window, cx);
                if let Some(view) = self.shortcuts_view().cloned() {
                    view.update(cx, |view, cx| view.show_search(&search, window, cx));
                }
            }
            Location::Welcome => self.show_welcome_page(window, cx),
        }
        self.request_nav_sync(cx);
    }

    pub(super) fn navigate_back(
        &mut self,
        _: &NavigateBack,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.navigate(Move::Step { forward: false }, window, cx);
    }

    pub(super) fn navigate_forward(
        &mut self,
        _: &NavigateForward,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.navigate(Move::Step { forward: true }, window, cx);
    }

    /// Goes back or forward when the mouse button for it is pressed, wherever in the window.
    pub(super) fn navigation_buttons(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let MouseButton::Navigate(direction) = event.button {
            let forward = direction == NavigationDirection::Forward;
            self.navigate(Move::Step { forward }, window, cx);
            cx.stop_propagation();
        }
    }

    /// The arrows of the title bar: back and forward, each with a menu of the places they lead
    /// to on a right click.
    pub(super) fn render_nav_buttons(&self, cx: &mut Context<Self>) -> Div {
        h_flex()
            .gap_0p5()
            .child(self.nav_button(false, cx))
            .child(self.nav_button(true, cx))
            .in_title_bar()
    }

    fn nav_button(&self, forward: bool, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let history = &self.nav.history;
        let (id, icon, tip, enabled, places) = if forward {
            (
                "nav-forward",
                IconName::ArrowRight,
                with_shortcut("Go Forward", &NavigateForward, cx),
                history.can_go_forward(),
                menu_places(history.ahead()),
            )
        } else {
            (
                "nav-back",
                IconName::ArrowLeft,
                with_shortcut("Go Back", &NavigateBack, cx),
                history.can_go_back(),
                menu_places(history.behind()),
            )
        };
        let view = cx.entity().downgrade();
        let heading = if forward {
            "Go forward to"
        } else {
            "Go back to"
        };
        let button = IconButton::new(id, icon)
            .size(FieldSize::Small)
            .disabled(!enabled)
            .tooltip(tip)
            .on_click(cx.listener(move |this, _, window, cx| {
                this.navigate(Move::Step { forward }, window, cx);
            }));
        div().id(id).child(button).context_menu(move |_, _| {
            places
                .iter()
                .fold(Menu::new().header(heading), |menu, (index, label, icon)| {
                    let index = *index;
                    menu.item(MenuItem::new(label.clone()).icon(*icon).on_view(
                        &view,
                        move |this, window, cx| {
                            this.navigate(Move::To(index), window, cx);
                        },
                    ))
                })
        })
    }
}

/// The places a menu lists, with the icon of what each is.
fn menu_places<'a>(
    places: impl Iterator<Item = (usize, &'a Location)>,
) -> Vec<(usize, SharedString, IconName)> {
    places
        .take(MENU_PLACES)
        .map(|(index, place)| {
            let icon = match place {
                Location::File { .. } => IconName::FileText,
                Location::Diff(_) => IconName::GitCompare,
                Location::Commits { .. } => IconName::GitGraph,
                Location::Untitled { .. } => IconName::FilePlus,
                Location::Settings { .. } => IconName::Settings,
                Location::Shortcuts { .. } => IconName::Keyboard,
                Location::Welcome => IconName::Compass,
            };
            (index, place.label().into(), icon)
        })
        .collect()
}

/// The file `editor` shows, with its cursor; a file that has no name yet is told by its editor.
fn editor_location(editor: &Entity<EditorView>, cx: &App) -> Location {
    let view = editor.read(cx);
    let Some(path) = view.path() else {
        return Location::Untitled {
            id: editor.entity_id(),
            empty: is_pristine(editor, cx),
        };
    };
    let point = view.editor().cursor_point();
    Location::File {
        path: path.to_path_buf(),
        line: u32::try_from(point.row).unwrap_or(u32::MAX),
        column: u32::try_from(point.column).unwrap_or(u32::MAX),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn awaiting(path: &str) -> NavState {
        NavState {
            arrival: Some(Arrival {
                path: PathBuf::from(path),
                jump: Jump {
                    line: 40,
                    column: 2,
                },
            }),
            ..NavState::default()
        }
    }

    #[test]
    fn nothing_is_noted_while_the_file_asked_for_is_read() {
        let mut nav = awaiting("big.log");
        assert!(nav.awaits_file());
        // Another file opening does not end the wait.
        assert_eq!(nav.arrived(Path::new("other.rs")), None);
        assert!(nav.awaits_file());
        assert_eq!(
            nav.arrived(Path::new("big.log")),
            Some(Jump {
                line: 40,
                column: 2
            })
        );
        assert!(!nav.awaits_file());
        assert_eq!(nav.arrived(Path::new("big.log")), None);
    }

    /// The history of the bug: the place went back to was a large file, the file before it was
    /// noted in its stead, and the file arriving then cut what lay ahead.
    #[test]
    fn a_place_that_is_read_in_the_background_is_not_replaced_before_it_arrives() {
        let place = |name: &str, line| Location::File {
            path: PathBuf::from(name),
            line,
            column: 0,
        };
        let mut history = NavHistory::default();
        for (name, line) in [("big.log", 400), ("a.rs", 1), ("b.rs", 1)] {
            history.visit(place(name, line));
        }
        history.step(false, true, |_| true);
        let to = history.step(false, true, |_| true);
        assert_eq!(to, Some(place("big.log", 400)));
        // The file is not open yet, and b.rs is still the one shown: waiting, nothing is noted.
        let nav = awaiting("big.log");
        assert!(nav.awaits_file());
        // Once it is open, the place it landed on settles the current one and cuts nothing.
        history.settle(place("big.log", 400));
        assert!(history.can_go_forward());
        assert_eq!(history.ahead().count(), 2);
    }
}
