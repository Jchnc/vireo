//! Menus drawn in one style everywhere, hung from what opens them: the pointer, a button or a
//! row (see [`placement`](crate::placement)), and never taller than the room there is.
//!
//! A [`Menu`] lists items, separators, headers and [`Section`]s of the caller's own, which
//! the Tab key stops at; [`ContextMenuExt`] opens
//! it on a right click, or from the keyboard (Shift+F10 or the Menu key, see
//! [`ContextMenu::keyboard_anchor`]), and [`DropdownMenuExt`] below a button on a left one.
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

mod bar;
mod dropdown;
mod intent;
mod item;
mod places;
mod trigger;
mod view;

pub use bar::{Build, Layout, MenuBar, Title};
pub use dropdown::{DropdownMenu, DropdownMenuExt, Opened};
pub use item::{Closer, Menu, MenuItem, Section, Side, Swatch};
pub use places::{reveal_item, reveal_label};
pub use trigger::{ContextMenu, ContextMenuExt, MenuHandle};

const CONTEXT: &str = "VireoMenu";
/// The key context of a menu bar while it has the keys.
const BAR_CONTEXT: &str = "VireoMenuBar";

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

/// The commands a menu bar answers to while it has the keys.
mod bar_commands {
    use gpui_kit::actions;

    actions!(vireo_menu_bar, [BarPrevious, BarNext, BarOpen, BarExit]);
}

use bar_commands::{BarExit, BarNext, BarOpen, BarPrevious};

/// Opens the menu of the element that has the focus, at the place it names
/// for the keyboard. Shift+F10 and the Menu key do it.
mod open {
    // The `actions!` macro cannot carry doc comments.
    #![allow(missing_docs)]
    use gpui_kit::actions;

    actions!(vireo_menu, [ShowContextMenu]);
}

pub use open::ShowContextMenu;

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
    let bar = Some(BAR_CONTEXT);
    cx.bind_keys([
        KeyBinding::new("left", BarPrevious, bar),
        KeyBinding::new("right", BarNext, bar),
        KeyBinding::new("down", BarOpen, bar),
        KeyBinding::new("up", BarOpen, bar),
        KeyBinding::new("enter", BarOpen, bar),
        KeyBinding::new("space", BarOpen, bar),
        KeyBinding::new("escape", BarExit, bar),
    ]);
    cx.bind_keys([
        KeyBinding::new("shift-f10", ShowContextMenu, None),
        KeyBinding::new("menu", ShowContextMenu, None),
    ]);
}

#[cfg(test)]
mod tests {
    use super::*;

    // KeyBinding::new panics on a malformed keystroke, which would otherwise
    // only surface when the application starts.
    #[test]
    fn the_keyboard_keys_for_the_menu_parse() {
        for keys in ["shift-f10", "menu"] {
            let binding = KeyBinding::new(keys, ShowContextMenu, None);
            assert_eq!(binding.keystrokes().len(), 1, "{keys}");
        }
    }
}
