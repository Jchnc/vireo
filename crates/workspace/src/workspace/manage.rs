//! The gear at the end of the title bar and the menu it opens: the settings, the keyboard
//! shortcuts, the themes and the check for updates.
//!
//! The settings are not a view of the sidebar, so they have no icon among the views; the gear
//! sits beside the window controls, which is where the commands about the whole application
//! are, and stays where it is whether the view rail is shown or not.

use vireo_ui::form::{FieldSize, IconButton};
use vireo_ui::gpui::assets::IconName as Lucide;
use vireo_ui::gpui::{InteractiveElement as _, IntoElement, ParentElement as _, Styled as _, div};
use vireo_ui::menu::{DropdownMenuExt as _, Menu, MenuItem};
use vireo_ui::title_bar::TitleBarControl as _;
use vireo_ui::zoom::zoomed;

use crate::actions::{
    CheckForUpdates, OpenSettings, SelectIconTheme, SelectTheme, ShowKeybindings,
};

/// The gap between the gear and the window controls beside it, at a zoom of one.
const END_GAP: f32 = 4.0;

/// The gear and its menu, for the end of the title bar.
pub(super) fn manage_button() -> impl IntoElement {
    div()
        .id("manage")
        .flex_none()
        .mr(zoomed(END_GAP))
        .in_title_bar()
        .child(
            IconButton::new("manage-button", Lucide::Settings)
                .size(FieldSize::Small)
                .tooltip("Manage"),
        )
        .dropdown_menu(|_, _| manage_menu())
}

/// What the gear offers.
fn manage_menu() -> Menu {
    Menu::new()
        .item(MenuItem::action("Settings", OpenSettings).icon(Lucide::Settings))
        .item(MenuItem::action("Keyboard Shortcuts", ShowKeybindings).icon(Lucide::Keyboard))
        .separator()
        .item(MenuItem::action("Color Theme…", SelectTheme).icon(Lucide::Palette))
        .item(MenuItem::action("File Icon Theme…", SelectIconTheme).icon(Lucide::Shapes))
        .separator()
        .item(MenuItem::action("Check for Updates…", CheckForUpdates).icon(Lucide::RefreshCw))
}
