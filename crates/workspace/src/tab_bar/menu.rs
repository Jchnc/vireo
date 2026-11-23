//! The right-click menus of a tab and of the label of a tab group.

use std::path::PathBuf;

use vireo_editor_view::EditorView;
use vireo_ui::gpui::assets::IconName as Lucide;
use vireo_ui::gpui::component::ActiveTheme as _;
use vireo_ui::gpui::{App, ClipboardItem, Entity, WeakEntity, Window};
use vireo_ui::menu::{Menu, MenuItem, Swatch};

use super::{icons, palette};
use crate::actions::{CloseAllTabs, CloseOtherTabs, CloseTab, CloseTabsToRight, TogglePreview};
use crate::group::{GroupIcon, GroupId, Side, TabGroup, TabGroupColor, TabGroupId};
use crate::group_actions::{RemoveTabFromGroup, SplitDown, SplitRight};
use crate::workspace::{TabKey, Workspace, is_markdown};

/// The name a tab group goes by in a menu: its own, or its color.
pub(super) fn title(group: &TabGroup) -> String {
    if group.name.is_empty() {
        format!("{} group", group.color.label())
    } else {
        group.name.clone()
    }
}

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

    /// Splits this tab off into a new group on `side`.
    fn split_item(&self, label: &'static str, icon: Lucide, side: Side) -> MenuItem {
        self.item(label, icon, move |this, editor, window, cx| {
            this.activate_editor(editor, window, cx);
            this.split_editor(side, window, cx);
        })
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
        Menu::new()
            .item(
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
                    let all = this.without_locked(this.group_editors(group));
                    this.close_many(all, window, cx);
                })
                .hint(CloseAllTabs),
            )
            .separator()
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
                menu.item(
                    MenuItem::new(REVEAL)
                        .icon(Lucide::FolderOpen)
                        .on_click(move |_, cx| cx.reveal_path(&path)),
                )
            })
            .when_some(local, |menu, path| {
                menu.separator().item(
                    MenuItem::new("View File History")
                        .icon(Lucide::Clock)
                        .on_view(&self.workspace, move |this, window, cx| {
                            this.show_file_history(path.clone(), window, cx);
                        }),
                )
            })
            .when(markdown, |menu| menu.separator().item(self.preview_item()))
    }

    /// The submenu that splits this tab off to any side.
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
                        MenuItem::new(title(group))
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

/// The right-click menu of the label of a tab group.
#[derive(Clone)]
pub(super) struct LabelMenu {
    pub(super) workspace: WeakEntity<Workspace>,
    pub(super) group: GroupId,
    pub(super) id: TabGroupId,
}

impl LabelMenu {
    pub(super) fn build(&self, cx: &App) -> Menu {
        let Some(workspace) = self.workspace.upgrade() else {
            return Menu::new();
        };
        let Some(tab_group) = workspace.read(cx).tab_group(self.group, self.id).cloned() else {
            return Menu::new();
        };
        let (group, id) = (self.group, self.id);
        let dark = cx.theme().is_dark();
        let swatches = TabGroupColor::ALL.map(|color| {
            let fill = palette::color(color, dark);
            Swatch::new(fill)
                .mark(palette::ink_on(fill))
                .tooltip(color.label())
                .checked(color == tab_group.color)
                .on_view(&self.workspace, move |this, _, cx| {
                    this.set_tab_group_color(group, id, color, cx);
                })
        });
        let (toggle, icon) = if tab_group.collapsed {
            ("Expand Group", Lucide::ChevronsUpDown)
        } else {
            ("Collapse Group", Lucide::ChevronsDownUp)
        };
        let (lock, lock_icon) = if tab_group.locked {
            ("Unlock Group", Lucide::LockOpen)
        } else {
            ("Lock Group", Lucide::Lock)
        };
        let workspace_view = self.workspace.clone();
        let icons_menu = MenuItem::submenu("Icon", move |menu| {
            let none = MenuItem::new("None")
                .checked(tab_group.icon.is_none())
                .on_view(&workspace_view, move |this, _, cx| {
                    this.set_tab_group_icon(group, id, None, cx);
                });
            GroupIcon::ALL
                .into_iter()
                .fold(menu.item(none), |menu, icon| {
                    menu.item(
                        MenuItem::new(icon.label())
                            .icon(icons::lucide(icon))
                            .on_view(&workspace_view, move |this, _, cx| {
                                this.set_tab_group_icon(group, id, Some(icon), cx);
                            }),
                    )
                })
        })
        .icon(Lucide::Palette);
        let can_undo = workspace.read(cx).can_undo_group_change();
        Menu::new()
            .item(MenuItem::new("Rename Group").icon(Lucide::Pencil).on_view(
                &self.workspace,
                move |this, window, cx| {
                    this.begin_rename_tab_group(group, id, window, cx);
                },
            ))
            .header("Color")
            .swatches(swatches)
            .separator()
            .item(icons_menu)
            .item(MenuItem::new(lock).icon(lock_icon).on_view(
                &self.workspace,
                move |this, _, cx| {
                    this.toggle_tab_group_lock(group, id, cx);
                },
            ))
            .item(MenuItem::new(toggle).icon(icon).on_view(
                &self.workspace,
                move |this, window, cx| {
                    this.toggle_tab_group(group, id, window, cx);
                },
            ))
            .item(
                MenuItem::new("Undo Last Group Change")
                    .icon(Lucide::Undo2)
                    .disabled(!can_undo)
                    .on_view(&self.workspace, |this, window, cx| {
                        this.undo_group_change(window, cx);
                    }),
            )
            .item(MenuItem::new("Ungroup").icon(Lucide::Ungroup).on_view(
                &self.workspace,
                move |this, window, cx| {
                    this.ungroup_tab_group(group, id, window, cx);
                },
            ))
            .separator()
            .item(
                MenuItem::new("Close Group")
                    .icon(Lucide::X)
                    .danger()
                    .disabled(tab_group.locked)
                    .on_view(&self.workspace, move |this, window, cx| {
                        this.close_tab_group(group, id, window, cx);
                    }),
            )
    }
}

const REVEAL: &str = if cfg!(target_os = "macos") {
    "Reveal in Finder"
} else if cfg!(windows) {
    "Reveal in File Explorer"
} else {
    "Reveal in File Manager"
};

fn copy(text: &str, cx: &mut App) {
    cx.write_to_clipboard(ClipboardItem::new_string(text.to_owned()));
}
