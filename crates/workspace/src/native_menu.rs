//! The menu bar of macOS, which is the system's: along the top of the screen and not in the window,
//! with the menu of the application first, where a Mac keeps About, Settings and Quit.
//!
//! The menus are those of the title bar on the other systems, built from the same list
//! ([`menus::GROUPS`]) so that a command is added in one place. What the title bar shows of the
//! window's state, a check mark or a command that waits for an editor, the system menu leaves to
//! the system: it greys a command that no focused element handles, and it shows the keys of the
//! key map as they are when the menus are set, which [`refresh`] does again whenever they change.

use vireo_ui::gpui::{
    Action, App, Menu as SystemMenu, MenuItem as SystemItem, OsAction, SystemMenuType,
};

use crate::actions::{
    BringAllToFront, CheckForUpdates, Exit, HideApp, HideOtherApps, MinimizeWindow, OpenSettings,
    ShowAbout, ShowAllApps, ZoomWindow,
};
use crate::menus::{self, Group, Item, Node};

/// Whether the menus of the windows are the system's, along the top of the screen.
pub(crate) const IS_NATIVE: bool = cfg!(target_os = "macos");

/// The commands of the application that the system's menus run themselves, without a window in
/// focus.
pub(crate) fn init(cx: &mut App) {
    cx.on_action(|_: &HideApp, cx| cx.hide());
    cx.on_action(|_: &HideOtherApps, cx| cx.hide_other_apps());
    cx.on_action(|_: &ShowAllApps, cx| cx.unhide_other_apps());
    cx.on_action(|_: &BringAllToFront, cx| cx.activate(true));
    cx.on_action(|_: &MinimizeWindow, cx| {
        if let Some(window) = cx.active_window() {
            let _ = window.update(cx, |_, window, _| window.minimize_window());
        }
    });
    cx.on_action(|_: &ZoomWindow, cx| {
        if let Some(window) = cx.active_window() {
            let _ = window.update(cx, |_, window, _| window.zoom_window());
        }
    });
    refresh(cx);
}

/// Sets the menu bar again, for the keys it shows. Nothing off macOS.
pub(crate) fn refresh(cx: &mut App) {
    if IS_NATIVE {
        cx.set_menus(menus());
    }
}

/// The menus of the bar, in order: the application's, then those of [`menus::GROUPS`] with the
/// window menu before the last, which is the help.
fn menus() -> Vec<SystemMenu> {
    let mut bar = vec![application()];
    bar.extend(menus::GROUPS.iter().map(group));
    let help = bar.pop();
    bar.push(window());
    bar.extend(help);
    bar
}

/// The menu named after the application.
fn application() -> SystemMenu {
    SystemMenu::new("Vireo").items([
        SystemItem::action("About Vireo", ShowAbout),
        SystemItem::action("Check for Updates…", CheckForUpdates),
        SystemItem::separator(),
        SystemItem::action("Settings…", OpenSettings),
        SystemItem::separator(),
        SystemItem::os_submenu("Services", SystemMenuType::Services),
        SystemItem::separator(),
        SystemItem::action("Hide Vireo", HideApp),
        SystemItem::action("Hide Others", HideOtherApps),
        SystemItem::action("Show All", ShowAllApps),
        SystemItem::separator(),
        SystemItem::action("Quit Vireo", Exit),
    ])
}

/// The menu of the windows, which the system adds its own list of them to.
fn window() -> SystemMenu {
    SystemMenu::new("Window").items([
        SystemItem::action("Minimize", MinimizeWindow),
        SystemItem::action("Zoom", ZoomWindow),
        SystemItem::separator(),
        SystemItem::action("Bring All to Front", BringAllToFront),
    ])
}

/// A menu of the title bar as the system's.
fn group(group: &Group) -> SystemMenu {
    SystemMenu::new(group.title).items(nodes(group.nodes))
}

/// The lines of a menu, without those the application's menu has taken over.
fn nodes(nodes: &'static [Node]) -> Vec<SystemItem> {
    let mut lines: Vec<SystemItem> = nodes
        .iter()
        .filter_map(|node| match node {
            Node::Item(item) if is_in_application_menu(item) => None,
            Node::Item(item) => Some(command(item)),
            Node::Separator => Some(SystemItem::separator()),
            Node::Submenu(label, nodes_in) => Some(SystemItem::submenu(
                SystemMenu::new(*label).items(self::nodes(nodes_in)),
            )),
            // The list of recent folders is the window's own, which differs from window to window.
            Node::Recent(_) => None,
        })
        .collect();
    tidy(&mut lines);
    lines
}

/// Whether the application's menu has the command, where a Mac looks for it.
fn is_in_application_menu(item: &Item) -> bool {
    let name = (item.action)().name();
    [Exit.name(), ShowAbout.name(), CheckForUpdates.name()].contains(&name)
}

/// Takes a separator that opens or closes a menu, or follows another, away: what was left out
/// around it leaves it with nothing to separate.
fn tidy(lines: &mut Vec<SystemItem>) {
    let mut kept: Vec<SystemItem> = Vec::with_capacity(lines.len());
    for line in lines.drain(..) {
        let is_separator = matches!(line, SystemItem::Separator);
        let after_one = matches!(kept.last(), None | Some(SystemItem::Separator));
        if !(is_separator && after_one) {
            kept.push(line);
        }
    }
    while matches!(kept.last(), Some(SystemItem::Separator)) {
        kept.pop();
    }
    *lines = kept;
}

/// A command of a menu: it runs its action in the window in focus, and the system shows the keys
/// of the key map beside it.
fn command(item: &Item) -> SystemItem {
    let action = (item.action)();
    let os_action = os_action(action.as_ref());
    SystemItem::Action {
        name: item.label.into(),
        action,
        os_action,
        checked: false,
        disabled: false,
    }
}

/// What the system calls the command, for the ones it knows by name: it keeps them for the
/// editing menu and answers them in text fields of its own.
fn os_action(action: &dyn Action) -> Option<OsAction> {
    match action.name() {
        "editor::Undo" => Some(OsAction::Undo),
        "editor::Redo" => Some(OsAction::Redo),
        "editor::Cut" => Some(OsAction::Cut),
        "editor::Copy" => Some(OsAction::Copy),
        "editor::Paste" => Some(OsAction::Paste),
        "editor::SelectAll" => Some(OsAction::SelectAll),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use vireo_editor_view::actions as editor;

    use super::*;

    fn names(menu: &SystemMenu) -> Vec<String> {
        menu.items
            .iter()
            .map(|item| match item {
                SystemItem::Separator => "-".to_owned(),
                SystemItem::Submenu(menu) => format!("{}>", menu.name),
                SystemItem::SystemMenu(menu) => menu.name.to_string(),
                SystemItem::Action { name, .. } => name.to_string(),
            })
            .collect()
    }

    #[test]
    fn the_application_menu_comes_first_and_quits_last() {
        let bar = menus();
        assert_eq!(bar[0].name, "Vireo");
        let names = names(&bar[0]);
        assert_eq!(names.first().map(String::as_str), Some("About Vireo"));
        assert_eq!(names.last().map(String::as_str), Some("Quit Vireo"));
        assert!(names.iter().any(|name| name == "Settings…"));
        assert!(names.iter().any(|name| name == "Services"));
    }

    #[test]
    fn the_window_menu_goes_before_the_help() {
        let bar = menus();
        let titles: Vec<&str> = bar.iter().map(|menu| menu.name.as_ref()).collect();
        assert_eq!(
            titles,
            [
                "Vireo",
                "File",
                "Edit",
                "Selection",
                "View",
                "Go",
                "Run",
                "Terminal",
                "Window",
                "Help"
            ]
        );
    }

    #[test]
    fn what_the_application_menu_has_is_not_in_the_menus_again() {
        let bar = menus();
        let file = names(&bar[1]);
        let help = names(&bar[9]);
        assert!(!file.iter().any(|name| name == "Exit"), "{file:?}");
        assert!(!help.iter().any(|name| name == "About Vireo"), "{help:?}");
        assert!(
            !help.iter().any(|name| name == "Check for Updates…"),
            "{help:?}"
        );
    }

    #[test]
    fn no_menu_starts_or_ends_with_a_separator_or_has_two_in_a_row() {
        for menu in menus() {
            let names = names(&menu);
            assert_ne!(
                names.first().map(String::as_str),
                Some("-"),
                "{}",
                menu.name
            );
            assert_ne!(names.last().map(String::as_str), Some("-"), "{}", menu.name);
            assert!(
                !names
                    .windows(2)
                    .any(|pair| pair[0] == "-" && pair[1] == "-"),
                "{}: {names:?}",
                menu.name
            );
        }
    }

    #[test]
    fn the_editing_commands_are_the_systems_by_name() {
        assert!(matches!(os_action(&editor::Undo), Some(OsAction::Undo)));
        assert!(matches!(os_action(&editor::Cut), Some(OsAction::Cut)));
        assert!(matches!(
            os_action(&editor::SelectAll),
            Some(OsAction::SelectAll)
        ));
        assert!(os_action(&Exit).is_none());
    }

    #[test]
    fn every_command_of_the_menus_is_in_the_system_menu() {
        let count = |menu: &SystemMenu| -> usize {
            fn actions(items: &[SystemItem]) -> usize {
                items
                    .iter()
                    .map(|item| match item {
                        SystemItem::Action { .. } => 1,
                        SystemItem::Submenu(menu) => actions(&menu.items),
                        _ => 0,
                    })
                    .sum()
            }
            actions(&menu.items)
        };
        let listed: usize = menus::GROUPS.iter().map(group).map(|m| count(&m)).sum();
        // The three that the menu of the application took over are the only ones missing.
        let total: usize = {
            fn walk(nodes: &[Node]) -> usize {
                nodes
                    .iter()
                    .map(|node| match node {
                        Node::Item(_) => 1,
                        Node::Submenu(_, inner) => walk(inner),
                        Node::Separator | Node::Recent(_) => 0,
                    })
                    .sum()
            }
            menus::GROUPS.iter().map(|g| walk(g.nodes)).sum()
        };
        assert_eq!(listed, total - 3);
    }
}
