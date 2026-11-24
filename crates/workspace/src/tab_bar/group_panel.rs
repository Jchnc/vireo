//! The panel that opens on the label of a tab group: its name, color and
//! icon, and what can be done to the group.
//!
//! The name, the colors and the icons are sections of the menu with a focus
//! of their own: the Tab key goes from one to the next, and on to the
//! commands, which are rows like any menu's. Colors and icons apply at once and
//! leave the panel open, so a group can be dressed in one visit.

mod colors;
mod grid;
mod icons;
mod name;

use vireo_ui::gpui::assets::IconName as Lucide;
use vireo_ui::gpui::{
    App, FontWeight, Hsla, IntoElement, ParentElement as _, Styled as _, WeakEntity, Window, div,
    px,
};
use vireo_ui::menu::{Menu, MenuItem, Section};

use self::colors::ColorRow;
use self::icons::IconGrid;
use self::name::NameField;
use crate::group::{GroupId, TabGroupId};
use crate::workspace::Workspace;

pub(crate) use self::grid::init;
use vireo_ui::zoom::zoomed;

/// How wide the panel is, which the color row and icon grid fill exactly.
const WIDTH: f32 = 260.0;

/// The small heading of a section, with the current choice at its end.
fn caption(title: &'static str, value: Option<&'static str>, muted: Hsla) -> impl IntoElement {
    div()
        .flex()
        .flex_none()
        .items_center()
        .justify_between()
        .h(zoomed(20.0))
        .px(px(8.0))
        .text_size(zoomed(10.5))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(muted)
        .child(title.to_uppercase())
        .children(value.map(|value| {
            div()
                .font_weight(FontWeight::NORMAL)
                .text_size(zoomed(11.5))
                .child(value)
        }))
}

/// The panel of one tab group.
#[derive(Clone)]
pub(super) struct GroupPanel {
    pub(super) workspace: WeakEntity<Workspace>,
    pub(super) group: GroupId,
    pub(super) id: TabGroupId,
}

impl GroupPanel {
    /// A command of the panel: `label` with its icon, run on the workspace.
    fn command(
        &self,
        label: &'static str,
        icon: Lucide,
        run: impl Fn(
            &mut Workspace,
            GroupId,
            TabGroupId,
            &mut Window,
            &mut vireo_ui::gpui::Context<Workspace>,
        ) + 'static,
    ) -> MenuItem {
        let (group, id) = (self.group, self.id);
        MenuItem::new(label)
            .icon(icon)
            .on_view(&self.workspace, move |this, window, cx| {
                run(this, group, id, window, cx);
            })
    }

    pub(super) fn build(&self, window: &mut Window, cx: &mut App) -> Menu {
        let Some(workspace) = self.workspace.upgrade() else {
            return Menu::new();
        };
        let (group, id) = (self.group, self.id);
        let state = workspace.read(cx);
        let Some(tab_group) = state.tab_group(group, id).cloned() else {
            return Menu::new();
        };
        let (can_split, can_undo) = (
            state.can_split_tab_group(group, id),
            state.can_undo_group_change(),
        );
        let menu = Menu::new().width(WIDTH);
        let name = NameField::entity(id, &tab_group.name, menu.closer(), window, cx);
        let name_focus = name.read(cx).focus(cx);
        let colors = ColorRow::entity(&workspace, group, id, tab_group.color, cx);
        let colors_focus = colors.read(cx).focus.clone();
        let icons = IconGrid::entity(&workspace, group, id, tab_group.icon, cx);
        let icons_focus = icons.read(cx).focus.clone();
        // What was typed is kept however the panel closes, but for Escape,
        // which puts the name back before it does.
        let typed = name.clone();
        let keep = {
            let target = self.workspace.clone();
            move |_: &mut Window, cx: &mut App| {
                let name = typed.read(cx).typed(cx);
                let _ = target.update(cx, |this, cx| {
                    this.set_tab_group_name(group, id, &name, cx);
                });
            }
        };
        let (lock, lock_icon) = if tab_group.locked {
            ("Unlock Group", Lucide::LockOpen)
        } else {
            ("Lock Group", Lucide::Lock)
        };
        let (fold, fold_icon) = if tab_group.collapsed {
            ("Expand Group", Lucide::ChevronsUpDown)
        } else {
            ("Collapse Group", Lucide::ChevronsDownUp)
        };
        menu.section(Section::new(name, name_focus).autofocus().on_close(keep))
            .separator()
            .section(Section::new(colors, colors_focus))
            .section(Section::new(icons, icons_focus))
            .separator()
            .item(self.command(
                "New Tab in Group",
                Lucide::FilePlus,
                Workspace::new_tab_in_group,
            ))
            .item(
                self.command(
                    "Split Group to the Side",
                    Lucide::Columns2,
                    Workspace::split_tab_group,
                )
                .disabled(!can_split),
            )
            .item(self.command("Save Group", Lucide::Bookmark, Workspace::save_tab_group))
            .item(self.command(lock, lock_icon, |this, group, id, _, cx| {
                this.toggle_tab_group_lock(group, id, cx);
            }))
            .item(
                self.command(fold, fold_icon, |this, group, id, window, cx| {
                    this.toggle_tab_group(group, id, window, cx);
                }),
            )
            .item(
                self.command("Close Group", Lucide::X, |this, group, id, window, cx| {
                    this.close_tab_group(group, id, window, cx);
                })
                .danger()
                .disabled(tab_group.locked),
            )
            .separator()
            .item(
                MenuItem::new("Undo Last Group Change")
                    .icon(Lucide::Undo2)
                    .disabled(!can_undo)
                    .on_view(&self.workspace, |this, window, cx| {
                        this.undo_group_change(window, cx);
                    }),
            )
            .item(self.command(
                "Ungroup Tabs",
                Lucide::Ungroup,
                Workspace::ungroup_tab_group,
            ))
    }
}
