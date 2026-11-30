//! The views the sidebar switches between, the button that picks one, and what the user can do
//! with the row of them: put views away and bring them back, and drag them into another order.
//!
//! The same buttons are drawn by the view rail and, with the rail turned off, by the header of
//! the sidebar; both open the same menu on a right click.

use vireo_ui::form::{FieldSize, IconButton};
use vireo_ui::gpui::assets::IconName as Lucide;
use vireo_ui::gpui::component::ActiveTheme as _;
use vireo_ui::gpui::{
    Action, AppContext as _, Context, Div, ElementId, InteractiveElement, IntoElement,
    ParentElement, SharedString, Stateful, StatefulInteractiveElement as _, Styled as _,
    WeakEntity, Window,
};
use vireo_ui::menu::{ContextMenu, ContextMenuExt as _, Menu, MenuItem};
use vireo_ui::zoom::zoomed;

use super::{SidebarView, Workspace};
use crate::actions::{
    ShowBookmarks, ShowDebug, ShowExplorer, ShowExtensions, ShowRemote, ShowRequests,
    ShowScratchpad, ShowSearch, ShowSourceControl, ShowTesting,
};
use crate::drag::DragChip;
use crate::keybindings::with_shortcut;
use crate::sidebar_views::ViewPrefs;
use crate::view_state::SidebarPane;

/// A view the sidebar switches to.
pub(super) struct Switch {
    id: &'static str,
    icon: Lucide,
    pub(super) target: SidebarView,
    tip: &'static str,
    action: fn() -> Box<dyn Action>,
}

/// The views, in the order they are offered until the user arranges them.
pub(super) const SWITCHES: [Switch; 10] = [
    Switch {
        id: "view-explorer",
        icon: Lucide::FolderClosed,
        target: SidebarView::Explorer,
        tip: "Explorer",
        action: || Box::new(ShowExplorer),
    },
    Switch {
        id: "view-search",
        icon: Lucide::Search,
        target: SidebarView::Search,
        tip: "Search",
        action: || Box::new(ShowSearch),
    },
    Switch {
        id: "view-source-control",
        icon: Lucide::GitBranch,
        target: SidebarView::SourceControl,
        tip: "Source Control",
        action: || Box::new(ShowSourceControl),
    },
    Switch {
        id: "view-testing",
        icon: Lucide::FlaskConical,
        target: SidebarView::Testing,
        tip: "Testing",
        action: || Box::new(ShowTesting),
    },
    Switch {
        id: "view-debug",
        icon: Lucide::Bug,
        target: SidebarView::Debug,
        tip: "Run and Debug",
        action: || Box::new(ShowDebug),
    },
    Switch {
        id: "view-requests",
        icon: Lucide::SendHorizontal,
        target: SidebarView::Requests,
        tip: "Requests",
        action: || Box::new(ShowRequests),
    },
    Switch {
        id: "view-bookmarks",
        icon: Lucide::Bookmark,
        target: SidebarView::Bookmarks,
        tip: "Bookmarks",
        action: || Box::new(ShowBookmarks),
    },
    Switch {
        id: "view-scratchpad",
        icon: Lucide::NotebookPen,
        target: SidebarView::Scratchpad,
        tip: "Scratchpad",
        action: || Box::new(ShowScratchpad),
    },
    Switch {
        id: "view-remote",
        icon: Lucide::Server,
        target: SidebarView::Remote,
        tip: "Remote",
        action: || Box::new(ShowRemote),
    },
    Switch {
        id: "view-extensions",
        icon: Lucide::Blocks,
        target: SidebarView::Extensions,
        tip: "Extensions",
        action: || Box::new(ShowExtensions),
    },
];

/// The switch of `pane`.
fn switch_of(pane: SidebarPane) -> &'static Switch {
    let view = SidebarView::from(pane);
    SWITCHES
        .iter()
        .find(|switch| switch.target == view)
        .unwrap_or(&SWITCHES[0])
}

/// A view being dragged by its icon, to take the place of another.
#[derive(Clone)]
struct DraggedView {
    pane: SidebarPane,
    name: SharedString,
}

impl Switch {
    /// A plain icon button for this view: muted until the pointer is over
    /// it, and in the foreground color while its view `shows`. Pressing it
    /// shows the view, or closes the sidebar when that is the view showing.
    pub(super) fn button(
        &self,
        size: FieldSize,
        shows: bool,
        cx: &mut Context<Workspace>,
    ) -> IconButton {
        let target = self.target;
        let button = IconButton::new(self.id, self.icon)
            .size(size)
            .tooltip(with_shortcut(self.tip, &*(self.action)(), cx))
            .on_click(cx.listener(move |this, _, window, cx| {
                this.press_view(target, window, cx);
            }));
        if shows {
            button.text_color(cx.theme().foreground)
        } else {
            button
        }
    }

    /// `slot`, the cell of this view's button, as something to pick up by and to drop another
    /// view on: the view dragged takes this one's place.
    pub(super) fn arrangeable(&self, slot: Div, cx: &mut Context<Workspace>) -> Stateful<Div> {
        let dragged = DraggedView {
            pane: self.target.into(),
            name: self.tip.into(),
        };
        let onto = dragged.pane;
        let highlight = cx.theme().list_active;
        slot.id(ElementId::from(SharedString::from(format!(
            "{}-slot",
            self.id
        ))))
        .on_drag(dragged, |dragged, _, _, cx| {
            cx.new(|_| DragChip::new(dragged.name.clone()))
        })
        .drag_over::<DraggedView>(move |style, _, _, _| style.bg(highlight).rounded(zoomed(6.0)))
        .on_drop(cx.listener(move |this, dragged: &DraggedView, _, cx| {
            this.move_view(dragged.pane, onto, cx);
        }))
    }
}

impl Workspace {
    /// The switches of the views the rail shows, in the order the user gave.
    pub(super) fn shown_switches(&self) -> Vec<&'static Switch> {
        self.remembered_views()
            .shown()
            .into_iter()
            .map(switch_of)
            .collect()
    }

    /// Puts `view` away from the rail, or brings it back. The view showing goes to the one
    /// next to it when it is put away; the views themselves stay reachable from the command
    /// palette, the View menu and their shortcuts.
    fn toggle_view_shown(
        &mut self,
        view: SidebarView,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let pane = SidebarPane::from(view);
        // Said before the view leaves the rail, which is how it is found.
        let fallback = self.remembered_views().neighbour(pane);
        if !self.change_views(|prefs| prefs.toggle(pane), cx) {
            return;
        }
        if self.sidebar.view == view
            && self.remembered_views().is_hidden(pane)
            && let Some(next) = fallback.map(SidebarView::from)
        {
            if self.sidebar.visible {
                self.show_sidebar_view(next, window, cx);
            } else {
                self.sidebar.view = next;
            }
        }
        cx.notify();
    }

    /// Shows every view again, in the order they come in.
    fn reset_views(&mut self, cx: &mut Context<Self>) {
        self.change_views(
            |prefs| {
                let changed = !prefs.is_default();
                prefs.reset();
                changed
            },
            cx,
        );
        cx.notify();
    }

    /// Takes the view `pane` to where `onto` is on the rail.
    fn move_view(&mut self, pane: SidebarPane, onto: SidebarPane, cx: &mut Context<Self>) {
        if self.change_views(|prefs| prefs.move_onto(pane, onto), cx) {
            cx.notify();
        }
    }

    /// `row`, the row of view buttons, with the menu that says which views it shows.
    pub(super) fn with_views_menu<E>(row: E, cx: &mut Context<Self>) -> ContextMenu<E>
    where
        E: InteractiveElement + ParentElement + IntoElement + 'static,
    {
        let workspace = cx.weak_entity();
        row.context_menu(move |_, cx| {
            let prefs = workspace
                .read_with(cx, |this, _| this.remembered_views())
                .unwrap_or_default();
            views_menu(&workspace, &prefs)
        })
    }
}

/// The menu of the row of views: each view with a tick while it is on the rail, and a way back
/// to how it was.
fn views_menu(workspace: &WeakEntity<Workspace>, prefs: &ViewPrefs) -> Menu {
    let shown = prefs.shown();
    let menu = prefs
        .arranged()
        .into_iter()
        .fold(Menu::new(), |menu, pane| {
            let switch = switch_of(pane);
            let on = !prefs.is_hidden(pane);
            let target = switch.target;
            menu.item(
                MenuItem::new(switch.tip)
                    .icon(switch.icon)
                    .marked(on)
                    // The last view left stays: a rail with none would have no way back.
                    .disabled(on && shown.len() == 1)
                    .on_view(workspace, move |this, window, cx| {
                        this.toggle_view_shown(target, window, cx);
                    }),
            )
        });
    menu.separator().item(
        MenuItem::new("Reset")
            .icon(Lucide::RotateCcw)
            .disabled(prefs.is_default())
            .on_view(workspace, |this, _, cx| this.reset_views(cx)),
    )
}
