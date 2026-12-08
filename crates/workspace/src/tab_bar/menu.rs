//! The right-click menu of a tab.

use std::path::PathBuf;

use vireo_editor_view::EditorView;
use vireo_ui::gpui::assets::IconName as Lucide;
use vireo_ui::gpui::component::ActiveTheme as _;
use vireo_ui::gpui::{App, ClipboardItem, Entity, WeakEntity, Window};
use vireo_ui::menu::{Menu, MenuItem, reveal_item};

use vireo_extensions::MenuPlace;

use super::palette;
use crate::actions::{CloseAllTabs, CloseOtherTabs, CloseTab, CloseTabsToRight, TogglePreview};
use crate::extensions::add_menu_items;
use crate::group::{Side, TabGroup};
use crate::group_actions::{
    RemoveTabFromGroup, ReopenClosedTab, ReopenSavedGroup, ShowRecentlyClosed, SplitDown,
    SplitRight, TogglePinTab,
};
use crate::workspace::{TabKey, Workspace, is_markdown};

/// The right-click menu of one tab.
#[derive(Clone)]
pub(super) struct TabMenu {
    pub(super) workspace: WeakEntity<Workspace>,
    pub(super) editor: Entity<EditorView>,
    pub(super) path: Option<PathBuf>,
    pub(super) key: TabKey,
}

impl TabMenu {
    fn item(
        &self,
        label: &'static str,
        icon: Lucide,
        run: impl Fn(
            &mut Workspace,
            &Entity<EditorView>,
            &mut Window,
            &mut vireo_ui::gpui::Context<Workspace>,
        ) + 'static,
    ) -> MenuItem {
        let editor = self.editor.clone();
        MenuItem::new(label)
            .icon(icon)
            .on_view(&self.workspace, move |this, window, cx| {
                run(this, &editor, window, cx);
            })
    }

    /// Shows this tab in a new group on `side` as well.
    fn split_item(&self, label: &'static str, icon: Lucide, side: Side) -> MenuItem {
        self.item(label, icon, move |this, editor, window, cx| {
            this.activate_editor(editor, window, cx);
            this.split_editor(side, window, cx);
        })
    }

    /// The items that close this tab and others.
    fn close_section(&self, menu: Menu) -> Menu {
        menu.item(
            self.item("Close", Lucide::X, |this, editor, window, cx| {
                this.close_item(editor, window, cx);
            })
            .hint(CloseTab),
        )
        .item(
            self.item("Close Others", Lucide::CopyX, |this, editor, window, cx| {
                this.close_others(editor, window, cx);
            })
            .hint(CloseOtherTabs),
        )
        .item(
            self.item(
                "Close to the Right",
                Lucide::ArrowRightToLine,
                Workspace::close_to_right,
            )
            .hint(CloseTabsToRight),
        )
        .item(
            self.item("Close Saved", Lucide::CircleCheck, |this, _, window, cx| {
                this.close_saved(window, cx);
            }),
        )
        .item(
            self.item("Close All", Lucide::ListX, |this, editor, window, cx| {
                let group = this
                    .group_of(editor)
                    .unwrap_or_else(|| this.focused_group());
                let all = this.without_kept(this.group_editors(group));
                this.close_many(all, window, cx);
            })
            .hint(CloseAllTabs),
        )
    }

    pub(super) fn build(&self, cx: &App) -> Menu {
        let workspace = self.workspace.upgrade();
        let local = self
            .path
            .as_ref()
            .filter(|path| !Workspace::is_remote_file(path))
            .cloned();
        let relative = self.path.as_ref().and_then(|path| {
            workspace
                .as_ref()
                .and_then(|workspace| workspace.read(cx).relative_to_project(path))
        });
        let markdown = is_markdown(&self.editor, cx);
        let menu = self
            .close_section(Menu::new())
            .separator()
            .when_some(workspace.as_ref(), |menu, workspace| {
                menu.item(self.pin_item(workspace.read(cx)))
            })
            .separator()
            .when_some(workspace.as_ref(), |menu, workspace| {
                reopen_section(menu, workspace.read(cx).has_closed_tabs())
            })
            .separator()
            .item(self.item(
                "Open to the Side",
                Lucide::PanelRight,
                Workspace::open_to_side,
            ))
            .item(self.split_menu())
            .separator()
            .when_some(workspace.as_ref(), |menu, workspace| {
                self.group_section(menu, workspace.read(cx), cx)
            })
            .separator()
            .when_some(self.path.clone(), |menu, path| {
                menu.item(
                    MenuItem::new("Copy Path")
                        .icon(Lucide::Copy)
                        .on_click(move |_, cx| copy(&path.display().to_string(), cx)),
                )
            })
            .when_some(relative, |menu, relative| {
                menu.item(
                    MenuItem::new("Copy Relative Path")
                        .icon(Lucide::ClipboardCopy)
                        .on_click(move |_, cx| copy(&relative, cx)),
                )
            })
            .when_some(local.clone(), |menu, path| {
                menu.item(reveal_item(path, true))
            })
            .when_some(local, |menu, path| {
                menu.separator()
                    .item(
                        MenuItem::new("View File History")
                            .icon(Lucide::Clock)
                            .on_view(&self.workspace, move |_, window, cx| {
                                Workspace::show_file_history(path.clone(), window, cx);
                            }),
                    )
                    .item(self.item(
                        "Show Local History",
                        Lucide::FileClock,
                        Workspace::show_local_history_of,
                    ))
            })
            .when(markdown, |menu| menu.separator().item(self.preview_item()));
        add_menu_items(menu, MenuPlace::Tab, self.path.as_deref(), cx)
    }

    /// The item that pins this tab, or the ones picked with it, or unpins
    /// them when they are all pinned.
    fn pin_item(&self, workspace: &Workspace) -> MenuItem {
        let keys = workspace.tabs_for(self.key);
        let pinned = workspace.all_pinned(&keys);
        let (verb, icon) = if pinned {
            ("Unpin", Lucide::PinOff)
        } else {
            ("Pin", Lucide::Pin)
        };
        let label = match keys.len() {
            0 | 1 => format!("{verb} Tab"),
            count => format!("{verb} {count} Tabs"),
        };
        MenuItem::new(label).icon(icon).hint(TogglePinTab).on_view(
            &self.workspace,
            move |this, window, cx| {
                this.toggle_pin(&keys, window, cx);
            },
        )
    }

    /// The submenu that shows this tab in a new group on any side.
    fn split_menu(&self) -> MenuItem {
        let this = self.clone();
        MenuItem::submenu("Split", move |menu| {
            menu.item(
                this.split_item("Right", Lucide::PanelRight, Side::Right)
                    .hint(SplitRight),
            )
            .item(
                this.split_item("Down", Lucide::PanelBottom, Side::Bottom)
                    .hint(SplitDown),
            )
            .item(this.split_item("Left", Lucide::PanelLeft, Side::Left))
            .item(this.split_item("Up", Lucide::PanelTop, Side::Top))
        })
        .icon(Lucide::Columns2)
    }

    /// The items that put this tab, or the ones picked with it, in a tab
    /// group or take them out.
    fn group_section(&self, menu: Menu, workspace: &Workspace, cx: &App) -> Menu {
        let keys = workspace.tabs_for(self.key);
        let dark = cx.theme().is_dark();
        let choices = workspace.tab_groups_for(&keys);
        let grouped = workspace.any_in_tab_group(&keys);
        let for_remove = keys.clone();
        let menu = menu.item(self.add_to_group(keys, choices, dark));
        menu.when(grouped, |menu| {
            menu.item(
                MenuItem::new("Remove from Group")
                    .icon(Lucide::Ungroup)
                    .hint(RemoveTabFromGroup)
                    .on_view(&self.workspace, move |this, window, cx| {
                        this.remove_from_tab_group(&for_remove, window, cx);
                    }),
            )
        })
        .item(MenuItem::action("Reopen Saved Group…", ReopenSavedGroup).icon(Lucide::Bookmark))
    }

    /// Puts `keys` in a new tab group, or in one of `groups` through a
    /// submenu when there are some.
    fn add_to_group(&self, keys: Vec<TabKey>, groups: Vec<TabGroup>, dark: bool) -> MenuItem {
        let several = keys.len() > 1;
        let new_group = {
            let (workspace, keys) = (self.workspace.clone(), keys.clone());
            move |label: String| {
                let keys = keys.clone();
                MenuItem::new(label).icon(Lucide::Group).on_view(
                    &workspace,
                    move |this, window, cx| {
                        this.add_to_new_tab_group(&keys, window, cx);
                    },
                )
            }
        };
        if groups.is_empty() {
            return new_group(if several {
                format!("Add {} Tabs to New Group", keys.len())
            } else {
                "Add Tab to New Group".to_owned()
            });
        }
        let label = if several {
            format!("Add {} Tabs to Group", keys.len())
        } else {
            "Add to Group".to_owned()
        };
        let workspace = self.workspace.clone();
        MenuItem::submenu(label, move |menu| {
            groups.iter().fold(
                menu.item(new_group("New Group".to_owned())).separator(),
                |menu, group| {
                    let (id, keys) = (group.id, keys.clone());
                    menu.item(
                        MenuItem::new(group.title())
                            .swatch(palette::color(group.color, dark))
                            .on_view(&workspace, move |this, window, cx| {
                                this.add_to_tab_group(&keys, id, window, cx);
                            }),
                    )
                },
            )
        })
        .icon(Lucide::Group)
    }

    /// Opens the preview beside this tab, making the tab the active one.
    fn preview_item(&self) -> MenuItem {
        let editor = self.editor.clone();
        MenuItem::new("Open Preview")
            .icon(Lucide::Eye)
            .hint(TogglePreview)
            .on_view(&self.workspace, move |this, window, cx| {
                this.activate_editor(&editor, window, cx);
                if !this.preview_open() {
                    window.dispatch_action(Box::new(TogglePreview), cx);
                }
            })
    }
}

/// The items that open closed tabs again, which wait for there to be
/// some.
fn reopen_section(menu: Menu, any: bool) -> Menu {
    menu.item(
        MenuItem::action("Reopen Closed Tab", ReopenClosedTab)
            .icon(Lucide::ArchiveRestore)
            .disabled(!any),
    )
    .item(
        MenuItem::action("Recently Closed…", ShowRecentlyClosed)
            .icon(Lucide::Archive)
            .disabled(!any),
    )
}

fn copy(text: &str, cx: &mut App) {
    cx.write_to_clipboard(ClipboardItem::new_string(text.to_owned()));
}
