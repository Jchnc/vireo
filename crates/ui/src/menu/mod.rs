//! Menus that open at the pointer, drawn in one style everywhere.
//!
//! A [`Menu`] lists items, separators, headers and [`Section`]s of the caller's own, which
//! the Tab key stops at; [`ContextMenuExt`] opens
//! it on a right click and [`DropdownMenuExt`] below a button on a left one.
//! Items that dispatch an action show the keys the keymap currently gives
//! it, through the lookup installed with [`set_shortcut_lookup`]. An item made
//! with [`MenuItem::submenu`] opens a menu of its own beside it, to any depth.
//!
//! ```ignore
//! element.context_menu(|_, _| {
//!     Menu::new()
//!         .item(MenuItem::action("Close", CloseTab).icon(IconName::X))
//!         .item(MenuItem::submenu("Copy", |menu| {
//!             menu.item(MenuItem::new("Path").on_click(copy_path))
//!         }))
//!         .separator()
//!         .item(MenuItem::new("Delete").icon(IconName::Trash).danger().on_click(delete))
//! })
//! ```

use gpui_kit::{Action, App, Global, KeyBinding};

mod dropdown;
mod intent;
mod item;
mod trigger;
mod view;

pub use dropdown::{DropdownMenu, DropdownMenuExt};
pub use item::{Closer, Menu, MenuItem, Section, Swatch};
pub use trigger::{ContextMenu, ContextMenuExt};

const CONTEXT: &str = "VireoMenu";

/// The commands an open menu answers to.
mod commands {
    use gpui_kit::actions;

    actions!(
        vireo_menu,
        [
            SelectNext,
            SelectPrevious,
            SelectFirst,
            SelectLast,
            Confirm,
            Dismiss,
            OpenSubmenu,
            CloseSubmenu,
            NextStop,
            PreviousStop
        ]
    );
}

use commands::{
    CloseSubmenu, Confirm, Dismiss, NextStop, OpenSubmenu, PreviousStop, SelectFirst, SelectLast,
    SelectNext, SelectPrevious,
};

/// Finds the keys of an action, as `Ctrl+Shift+P`.
type Lookup = fn(&dyn Action, &App) -> Option<String>;

/// How keys are found for an action.
struct ShortcutLookup(Lookup);

impl Global for ShortcutLookup {}

/// Sets how an action's keys are found, as `Ctrl+Shift+P`; menus draw
/// nothing for an action it knows no keys for.
pub fn set_shortcut_lookup(lookup: fn(&dyn Action, &App) -> Option<String>, cx: &mut App) {
    cx.set_global(ShortcutLookup(lookup));
}

/// Binds the keys that drive an open menu.
pub(crate) fn init(cx: &mut App) {
    let context = Some(CONTEXT);
    cx.bind_keys([
        KeyBinding::new("down", SelectNext, context),
        KeyBinding::new("up", SelectPrevious, context),
        KeyBinding::new("home", SelectFirst, context),
        KeyBinding::new("end", SelectLast, context),
        KeyBinding::new("enter", Confirm, context),
        KeyBinding::new("space", Confirm, context),
        KeyBinding::new("escape", Dismiss, context),
        KeyBinding::new("right", OpenSubmenu, context),
        KeyBinding::new("left", CloseSubmenu, context),
        KeyBinding::new("tab", NextStop, context),
        KeyBinding::new("shift-tab", PreviousStop, context),
    ]);
}
