//! The views the sidebar switches between, the button that picks one, and what the user can do
//! with the row of them: put views away and bring them back, and drag them into another order.
//!
//! The same buttons are drawn by the view rail and, with the rail turned off, by the header of
//! the sidebar; both open the same menu on a right click.

use vireo_ui::form::{FieldSize, IconButton};
use vireo_ui::gpui::assets::IconName as Lucide;
use vireo_ui::gpui::component::ActiveTheme as _;
use vireo_ui::gpui::{
    Action, App, AppContext as _, Context, Div, ElementId, FontWeight, InteractiveElement,
    IntoElement, ParentElement, SharedString, Stateful, StatefulInteractiveElement as _,
    Styled as _, WeakEntity, Window, div,
};
use vireo_ui::menu::{ContextMenu, ContextMenuExt as _, Menu, MenuItem};
use vireo_ui::zoom::zoomed;

use super::{SidebarView, Workspace};
use crate::actions::{
    ShowBookmarks, ShowDebug, ShowExplorer, ShowExtensions, ShowRemote, ShowRequests,
    ShowScratchpad, ShowSearch, ShowSourceControl, ShowTesting,
};
use crate::drag::DragChip;
use crate::extension_views::ViewId;
use crate::extensions;
use crate::keybindings::with_shortcut;
use crate::sidebar_views::ViewPrefs;
use crate::view_state::SidebarPane;

/// A view the sidebar switches to.
#[derive(Clone)]
pub(super) struct Switch {
    id: SharedString,
    icon: Lucide,
    pub(super) target: SidebarView,
    tip: SharedString,
    /// The action that shows the view, which has the shortcut the tip names. An extension's
    /// view has none.
    action: Option<fn() -> Box<dyn Action>>,
    /// The count an extension shows on the icon of its view.
    badge: Option<u32>,
}

impl Switch {
    const fn built_in(
        id: &'static str,
        icon: Lucide,
        target: SidebarView,
        tip: &'static str,
        action: fn() -> Box<dyn Action>,
    ) -> Self {
        Self {
            id: SharedString::new_static(id),
            icon,
            target,
            tip: SharedString::new_static(tip),
            action: Some(action),
            badge: None,
        }
    }

    /// The switch of a view an extension contributes.
    fn contributed(id: ViewId, icon: Lucide, title: SharedString, badge: Option<u32>) -> Self {
        Self {
            id: format!("view-{id:?}").into(),
            icon,
            target: SidebarView::ExtensionView(id),
            tip: title,
            action: None,
            badge,
        }
    }
}

/// The views, in the order they are offered until the user arranges them.
static SWITCHES: [Switch; 10] = [
    Switch::built_in(
        "view-explorer",
        Lucide::FolderClosed,
        SidebarView::Explorer,
        "Explorer",
        || Box::new(ShowExplorer),
    ),
    Switch::built_in(
        "view-search",
        Lucide::Search,
        SidebarView::Search,
        "Search",
        || Box::new(ShowSearch),
    ),
    Switch::built_in(
        "view-source-control",
        Lucide::GitBranch,
        SidebarView::SourceControl,
        "Source Control",
        || Box::new(ShowSourceControl),
    ),
    Switch::built_in(
        "view-testing",
        Lucide::FlaskConical,
        SidebarView::Testing,
        "Testing",
        || Box::new(ShowTesting),
    ),
    Switch::built_in(
        "view-debug",
        Lucide::Bug,
        SidebarView::Debug,
        "Run and Debug",
        || Box::new(ShowDebug),
    ),
    Switch::built_in(
        "view-requests",
        Lucide::SendHorizontal,
        SidebarView::Requests,
        "Requests",
        || Box::new(ShowRequests),
    ),
    Switch::built_in(
        "view-bookmarks",
        Lucide::Bookmark,
        SidebarView::Bookmarks,
        "Bookmarks",
        || Box::new(ShowBookmarks),
    ),
    Switch::built_in(
        "view-scratchpad",
        Lucide::NotebookPen,
        SidebarView::Scratchpad,
        "Scratchpad",
        || Box::new(ShowScratchpad),
    ),
    Switch::built_in(
        "view-remote",
        Lucide::Server,
        SidebarView::Remote,
        "Remote",
        || Box::new(ShowRemote),
    ),
    Switch::built_in(
        "view-extensions",
        Lucide::Blocks,
        SidebarView::Extensions,
        "Extensions",
        || Box::new(ShowExtensions),
    ),
];

/// The switch of `pane`.
fn switch_of(pane: SidebarPane, cx: &App) -> Switch {
    let view = SidebarView::from(pane);
    if let SidebarView::ExtensionView(id) = view
        && let Some(contributed) = extensions::view_decl(id, cx)
    {
        let icon = contributed
            .icon
            .as_deref()
            .and_then(vireo_ui::lucide)
            .unwrap_or(Lucide::Puzzle);
        let title = contributed.title.clone().into();
        return Switch::contributed(id, icon, title, extensions::view_badge(id, cx));
    }
    let mut switch = SWITCHES
        .iter()
        .find(|switch| switch.target == view)
        .unwrap_or(&SWITCHES[0])
        .clone();
    // The Extensions icon counts the extensions that have an update.
    if view == SidebarView::Extensions {
        switch.badge = u32::try_from(extensions::gallery::update_count(cx))
            .ok()
            .filter(|count| *count > 0);
    }
    switch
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
        let tip = match self.action {
            Some(action) => with_shortcut(&self.tip, &*action(), cx),
            None => self.tip.to_string(),
        };
        let button = IconButton::new(self.id.clone(), self.icon)
            .size(size)
            .tooltip(tip)
            .on_click(cx.listener(move |this, _, window, cx| {
                this.press_view(target, window, cx);
            }));
        if shows {
            button.text_color(cx.theme().foreground)
        } else {
            button
        }
    }

    /// `cell`, the cell of this view's button, with the count of the view on its corner when an
    /// extension shows one: a small pill in the accent, which never moves the icon.
    pub(super) fn with_badge<E: ParentElement>(&self, cell: E, cx: &App) -> E {
        let Some(count) = self.badge else {
            return cell;
        };
        let label = if count > 99 {
            "99+".to_owned()
        } else {
            count.to_string()
        };
        let theme = cx.theme();
        cell.child(
            div()
                .absolute()
                .top(zoomed(3.0))
                .right(zoomed(3.0))
                .px(zoomed(3.0))
                .h(zoomed(12.0))
                .min_w(zoomed(12.0))
                .flex()
                .items_center()
                .justify_center()
                .rounded(zoomed(6.0))
                .bg(theme.primary)
                .text_color(theme.primary_foreground)
                .text_size(zoomed(8.5))
                .font_weight(FontWeight::SEMIBOLD)
                .child(label),
        )
    }

    /// `slot`, the cell of this view's button, as something to pick up by and to drop another
    /// view on: the view dragged takes this one's place.
    pub(super) fn arrangeable(&self, slot: Div, cx: &mut Context<Workspace>) -> Stateful<Div> {
        let dragged = DraggedView {
            pane: self.target.into(),
            name: self.tip.clone(),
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
    pub(super) fn shown_switches(&self, cx: &App) -> Vec<Switch> {
        self.remembered_views()
            .shown()
            .into_iter()
            .map(|pane| switch_of(pane, cx))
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
            views_menu(&workspace, &prefs, cx)
        })
    }
}

/// The menu of the row of views: each view with a tick while it is on the rail, and a way back
/// to how it was.
fn views_menu(workspace: &WeakEntity<Workspace>, prefs: &ViewPrefs, cx: &App) -> Menu {
    let shown = prefs.shown();
    let menu = prefs
        .arranged()
        .into_iter()
        .fold(Menu::new(), |menu, pane| {
            let switch = switch_of(pane, cx);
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
