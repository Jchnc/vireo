//! The grid of icons a tab group can wear, in the group panel.

use vireo_ui::gpui::assets::IconName as Lucide;
use vireo_ui::gpui::component::{ActiveTheme as _, Icon, Sizable as _};
use vireo_ui::gpui::prelude::FluentBuilder as _;
use vireo_ui::gpui::{
    AppContext as _, ClickEvent, Context, ElementId, Entity, FocusHandle, InteractiveElement as _,
    IntoElement, ParentElement as _, Render, StatefulInteractiveElement as _, Styled as _,
    Subscription, Window, div,
};
use vireo_ui::tip;

use super::caption;
use super::grid::{CHOICES_CONTEXT, MoveDown, MoveLeft, MoveRight, MoveUp, Pick, Step, step};
use crate::group::{GroupIcon, GroupId, TabGroupId};
use crate::tab_bar::{icons, palette};
use crate::workspace::Workspace;
use vireo_ui::zoom::zoomed;

/// How many cells a row has: "no icon" and the icons fill three rows.
const COLUMNS: usize = 7;

/// Side of a cell, the icon in it and the space between cells.
const CELL: f32 = 32.0;
const ICON: f32 = 16.0;
const GAP: f32 = 4.0;

/// What a cell stands for: no icon, or one of them.
fn choice(at: usize) -> Option<GroupIcon> {
    at.checked_sub(1)
        .and_then(|at| GroupIcon::ALL.get(at).copied())
}

/// The cell of a group's icon.
fn cell_of(icon: Option<GroupIcon>) -> usize {
    icon.and_then(|icon| GroupIcon::ALL.iter().position(|other| *other == icon))
        .map_or(0, |at| at + 1)
}

/// How many cells there are.
const CELLS: usize = GroupIcon::ALL.len() + 1;

/// The icons and "none", one of which is the group's.
pub(super) struct IconGrid {
    workspace: Entity<Workspace>,
    group: GroupId,
    id: TabGroupId,
    pub(super) focus: FocusHandle,
    /// The cell the keyboard is on.
    cursor: usize,
    _observing: Subscription,
}

impl IconGrid {
    /// A grid for tab group `id` of `group`, as a section of a menu.
    pub(super) fn entity(
        workspace: &Entity<Workspace>,
        group: GroupId,
        id: TabGroupId,
        current: Option<GroupIcon>,
        cx: &mut vireo_ui::gpui::App,
    ) -> Entity<Self> {
        cx.new(|cx| Self {
            workspace: workspace.clone(),
            group,
            id,
            focus: cx.focus_handle(),
            cursor: cell_of(current),
            _observing: cx.observe(workspace, |_, _, cx| cx.notify()),
        })
    }

    fn choose(&mut self, at: usize, cx: &mut Context<Self>) {
        let (group, id) = (self.group, self.id);
        self.cursor = at;
        self.workspace.update(cx, |workspace, cx| {
            workspace.set_tab_group_icon(group, id, choice(at), cx);
        });
    }

    fn move_cursor(&mut self, by: Step, cx: &mut Context<Self>) {
        match step(self.cursor, CELLS, COLUMNS, by) {
            Some(next) => {
                self.cursor = next;
                cx.notify();
            }
            None => cx.propagate(),
        }
    }
}

impl Render for IconGrid {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (icon, color) = self
            .workspace
            .read(cx)
            .tab_group(self.group, self.id)
            .map_or((None, None), |tab_group| {
                (tab_group.icon, Some(tab_group.color))
            });
        let theme = cx.theme().clone();
        let accent = color.map_or(theme.primary, |color| {
            palette::color(color, theme.is_dark())
        });
        let focused = self.focus.is_focused(window);
        let ring = theme.ring;
        let cells: Vec<_> = (0..CELLS)
            .map(|at| {
                let selected = at == cell_of(icon);
                let on_cursor = focused && self.cursor == at;
                let (glyph, name) = match choice(at) {
                    Some(icon) => (icons::lucide(icon), icon.label()),
                    None => (Lucide::Ban, "No icon"),
                };
                let id = ElementId::from(("tab-group-icon", at));
                let tone = if selected {
                    accent
                } else {
                    theme.muted_foreground
                };
                let cell = div()
                    .id(id.clone())
                    .flex()
                    .flex_none()
                    .items_center()
                    .justify_center()
                    .size(zoomed(CELL))
                    .rounded(zoomed(8.0))
                    .border_1()
                    .border_color(if on_cursor {
                        ring
                    } else {
                        theme.popover.opacity(0.0)
                    })
                    .cursor_pointer()
                    .text_color(tone)
                    .when(selected, |cell| cell.bg(accent.opacity(0.2)))
                    .when(!selected, |cell| {
                        let hover = theme.list_hover;
                        let strong = theme.popover_foreground;
                        cell.hover(move |style| style.bg(hover).text_color(strong))
                    })
                    .child(Icon::new(glyph).with_size(zoomed(ICON)))
                    .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                        window.focus(&this.focus, cx);
                        this.choose(at, cx);
                    }));
                tip::attach(cell, &id, name, window, cx)
            })
            .collect();
        let mut cells = cells.into_iter();
        let rows: Vec<_> = (0..CELLS.div_ceil(COLUMNS))
            .map(|_| {
                div()
                    .flex()
                    .gap(zoomed(GAP))
                    .children(cells.by_ref().take(COLUMNS).collect::<Vec<_>>())
            })
            .collect();
        div()
            .id("tab-group-icons")
            .w_full()
            .py(zoomed(4.0))
            .key_context(CHOICES_CONTEXT)
            .track_focus(&self.focus)
            .on_action(cx.listener(|this, _: &MoveLeft, _, cx| this.move_cursor(Step::Left, cx)))
            .on_action(cx.listener(|this, _: &MoveRight, _, cx| {
                this.move_cursor(Step::Right, cx);
            }))
            .on_action(cx.listener(|this, _: &MoveUp, _, cx| this.move_cursor(Step::Up, cx)))
            .on_action(cx.listener(|this, _: &MoveDown, _, cx| this.move_cursor(Step::Down, cx)))
            .on_action(cx.listener(|this, _: &Pick, _, cx| this.choose(this.cursor, cx)))
            .flex()
            .flex_col()
            .gap(zoomed(GAP))
            .child(caption(
                "Icon",
                Some(choice(cell_of(icon)).map_or("None", GroupIcon::label)),
                theme.muted_foreground,
            ))
            .child(div().flex().flex_col().gap(zoomed(GAP)).children(rows))
    }
}
