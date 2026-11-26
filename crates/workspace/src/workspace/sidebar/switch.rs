//! The views the sidebar switches between, and the button that picks one.
//!
//! The same buttons are drawn by the view rail and, with the rail
//! turned off, by the header of the sidebar.

use vireo_ui::form::{FieldSize, IconButton};
use vireo_ui::gpui::assets::IconName as Lucide;
use vireo_ui::gpui::component::ActiveTheme as _;
use vireo_ui::gpui::{Action, Context, Styled as _};

use super::{SidebarView, Workspace};
use crate::actions::{
    OpenSettings, ShowBookmarks, ShowDebug, ShowExplorer, ShowRequests, ShowScratchpad, ShowSearch,
    ShowSourceControl, ShowTesting,
};
use crate::keybindings::with_shortcut;

/// A view the sidebar switches to.
pub(super) struct Switch {
    id: &'static str,
    icon: Lucide,
    pub(super) target: SidebarView,
    tip: &'static str,
    action: fn() -> Box<dyn Action>,
}

/// The button that opens the settings, drawn at the foot of the rail and,
/// without a rail, at the end of the header's switcher.
pub(super) fn settings_button(size: FieldSize, cx: &mut Context<Workspace>) -> IconButton {
    IconButton::new("view-settings", Lucide::Settings)
        .size(size)
        .tooltip(with_shortcut("Settings", &OpenSettings, cx))
        .on_click(cx.listener(|this, _, window, cx| {
            this.open_settings(&OpenSettings, window, cx);
        }))
}

/// The views, in the order they are offered.
pub(super) const SWITCHES: [Switch; 8] = [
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
];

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
}
