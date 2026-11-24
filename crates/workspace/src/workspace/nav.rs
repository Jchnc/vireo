//! Back and Forward: keeping the places the user has been (see [`NavHistory`]) and going
//! back to them, from the keyboard, the mouse buttons or the arrows in the title bar.
//!
//! The window says nothing when the user moves: after each change that may have moved them, a
//! note of where they are is made once the change is done (see [`Workspace::request_nav_sync`]),
//! and the history decides whether that is a new place. The note is made after the change, not
//! during it, so that opening a file and then jumping to a line in it is one place, and a
//! comparison opened from the Commits tab does not leave the file behind it as a place.

use vireo_editor_view::EditorView;
use vireo_ui::form::{FieldSize, IconButton};
use vireo_ui::gpui::assets::IconName;
use vireo_ui::gpui::component::h_flex;
use vireo_ui::gpui::{
    App, Context, Div, Entity, InteractiveElement as _, IntoElement, MouseButton, MouseDownEvent,
    NavigationDirection, ParentElement as _, SharedString, Styled as _, Window, div,
};
use vireo_ui::menu::{ContextMenuExt as _, Menu, MenuItem};

use super::Workspace;
use crate::actions::{NavigateBack, NavigateForward};
use crate::go_to::query::Jump;
use crate::keybindings::with_shortcut;
use crate::nav_history::{Location, NavHistory};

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
        if self.restoring || self.go_to_preview.is_some() {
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
        let changed = if settling {
            self.nav.history.settle(here);
            true
        } else {
            self.nav.history.visit(here)
        };
        if changed {
            cx.notify();
        }
    }

    /// Where the user is, when the window shows a place the history keeps.
    fn current_location(&self, cx: &App) -> Option<Location> {
        if self.commit_graph_active() {
            let view = self.commit_graph_view()?.read(cx);
            return Some(Location::Commits {
                place: view.place(),
                filter: view.filter_text().to_owned(),
            });
        }
        let editor = self.active_editor()?;
        if let Some(spot) = self
            .diff_of(editor, cx)
            .and_then(|diff| diff.read(cx).spot())
        {
            return Some(Location::Diff(spot));
        }
        file_location(editor, cx)
    }

    /// Whether the user can be taken to `location`: the file is still there or open, and the
    /// commits can be read.
    fn is_reachable(&self, location: &Location, cx: &Context<Self>) -> bool {
        match location {
            Location::Commits { .. } => self.git_root().is_some(),
            // A commit's change of a file can be shown whatever became of the file.
            Location::Diff(spot) if spot.revision.is_some() => self.git_root().is_some(),
            Location::File { path, .. } => self.file_is_there(path, cx),
            Location::Diff(spot) => self.file_is_there(&spot.path, cx),
        }
    }

    fn file_is_there(&self, path: &std::path::Path, cx: &Context<Self>) -> bool {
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
        match location {
            Location::File { path, line, column } => {
                // A comparison stands in for its file: going to the file leaves it.
                self.close_diff(None, window, cx);
                let jump = Jump {
                    line: line as usize,
                    column: column as usize,
                };
                self.open_jump(&path, Some(jump), window, cx);
            }
            Location::Diff(spot) => self.open_diff_spot(&spot, window, cx),
            Location::Commits { place, filter } => {
                self.show_commits_at(&place, &filter, window, cx);
            }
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
            };
            (index, place.label().into(), icon)
        })
        .collect()
}

/// The file `editor` shows, with its cursor.
fn file_location(editor: &Entity<EditorView>, cx: &App) -> Option<Location> {
    let view = editor.read(cx);
    let path = view.path()?.to_path_buf();
    let point = view.editor().cursor_point();
    Some(Location::File {
        path,
        line: u32::try_from(point.row).unwrap_or(u32::MAX),
        column: u32::try_from(point.column).unwrap_or(u32::MAX),
    })
}
