//! The row of colors a tab group can be given, in the group panel.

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
use super::grid::{CHOICES_CONTEXT, MoveLeft, MoveRight, Pick, Step, step};
use crate::group::{GroupId, TabGroupColor, TabGroupId};
use crate::tab_bar::palette;
use crate::workspace::Workspace;
use vireo_ui::zoom::zoomed;

/// Side of a swatch, and of the ring that frames it.
const SWATCH: f32 = 20.0;
const CELL: f32 = 24.0;

/// The colors, one of which is the group's.
pub(super) struct ColorRow {
    workspace: Entity<Workspace>,
    group: GroupId,
    id: TabGroupId,
    pub(super) focus: FocusHandle,
    /// The swatch the keyboard is on.
    cursor: usize,
    _observing: Subscription,
}

impl ColorRow {
    pub(super) fn new(
        workspace: &Entity<Workspace>,
        group: GroupId,
        id: TabGroupId,
        current: TabGroupColor,
        cx: &mut Context<Self>,
    ) -> Self {
        Self {
            workspace: workspace.clone(),
            group,
            id,
            focus: cx.focus_handle(),
            cursor: TabGroupColor::ALL
                .iter()
                .position(|color| *color == current)
                .unwrap_or_default(),
            _observing: cx.observe(workspace, |_, _, cx| cx.notify()),
        }
    }

    fn choose(&mut self, at: usize, cx: &mut Context<Self>) {
        let (group, id) = (self.group, self.id);
        if let Some(color) = TabGroupColor::ALL.get(at).copied() {
            self.cursor = at;
            self.workspace.update(cx, |workspace, cx| {
                workspace.set_tab_group_color(group, id, color, cx);
            });
        }
    }

    fn move_cursor(&mut self, by: Step, cx: &mut Context<Self>) {
        match step(
            self.cursor,
            TabGroupColor::ALL.len(),
            TabGroupColor::ALL.len(),
            by,
        ) {
            Some(next) => {
                self.cursor = next;
                cx.notify();
            }
            None => cx.propagate(),
        }
    }
}

impl Render for ColorRow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let current = self
            .workspace
            .read(cx)
            .tab_group(self.group, self.id)
            .map(|tab_group| tab_group.color);
        let theme = cx.theme().clone();
        let dark = theme.is_dark();
        let focused = self.focus.is_focused(window);
        let ring = theme.ring;
        let swatches: Vec<_> = TabGroupColor::ALL
            .into_iter()
            .enumerate()
            .map(|(at, color)| {
                let fill = palette::color(color, dark);
                let id = ElementId::from(("tab-group-color", at));
                let selected = current == Some(color);
                let on_cursor = focused && self.cursor == at;
                let cell = div()
                    .id(id.clone())
                    .flex()
                    .flex_none()
                    .items_center()
                    .justify_center()
                    .size(zoomed(CELL))
                    .rounded_full()
                    .border_2()
                    .border_color(if on_cursor {
                        ring
                    } else {
                        theme.popover.opacity(0.0)
                    })
                    .cursor_pointer()
                    .hover(move |style| style.border_color(ring.opacity(0.7)))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_center()
                            .size(zoomed(SWATCH))
                            .rounded_full()
                            .bg(fill)
                            .border_1()
                            .border_color(theme.popover_foreground.opacity(0.14))
                            .when(selected, |swatch| {
                                swatch.child(
                                    Icon::new(Lucide::Check)
                                        .with_size(zoomed(12.0))
                                        .text_color(palette::ink_on(fill)),
                                )
                            }),
                    )
                    .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                        window.focus(&this.focus, cx);
                        this.choose(at, cx);
                    }));
                tip::attach(cell, &id, color.label(), window, cx)
            })
            .collect();
        div()
            .id("tab-group-colors")
            .w_full()
            .py(zoomed(4.0))
            .key_context(CHOICES_CONTEXT)
            .track_focus(&self.focus)
            .on_action(cx.listener(|this, _: &MoveLeft, _, cx| this.move_cursor(Step::Left, cx)))
            .on_action(cx.listener(|this, _: &MoveRight, _, cx| {
                this.move_cursor(Step::Right, cx);
            }))
            .on_action(cx.listener(|this, _: &Pick, _, cx| this.choose(this.cursor, cx)))
            .flex()
            .flex_col()
            .gap(zoomed(4.0))
            .child(caption(
                "Color",
                current.map(TabGroupColor::label),
                theme.muted_foreground,
            ))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .children(swatches),
            )
    }
}

impl ColorRow {
    /// A row for tab group `id` of `group`, as a section of a menu.
    pub(super) fn entity(
        workspace: &Entity<Workspace>,
        group: GroupId,
        id: TabGroupId,
        current: TabGroupColor,
        cx: &mut vireo_ui::gpui::App,
    ) -> Entity<Self> {
        cx.new(|cx| Self::new(workspace, group, id, current, cx))
    }
}
