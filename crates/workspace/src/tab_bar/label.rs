//! The label that heads a tab group in a strip: a colored chip with the
//! group's name, or a dot while it has none. In the classic style a line
//! runs under the group's tabs; in the pill style the label starts the
//! capsule that holds them.

use vireo_ui::form::{FieldSize, TextField};
use vireo_ui::gpui::assets::IconName as Lucide;
use vireo_ui::gpui::component::input::InputState;
use vireo_ui::gpui::component::{ActiveTheme as _, Icon, Sizable as _, h_flex};
use vireo_ui::gpui::prelude::FluentBuilder as _;
use vireo_ui::gpui::{
    AnyElement, AppContext as _, ClickEvent, Context, Entity, FontWeight, Hsla,
    InteractiveElement as _, IntoElement, ParentElement as _, Pixels, SharedString,
    StatefulInteractiveElement as _, Styled as _, div, px,
};
use vireo_ui::menu::ContextMenuExt as _;

use super::group_panel::GroupPanel;
use super::seat::{Seat, frame_element};
use super::side;
use super::style::{Capsule, Mark, Metrics};
use crate::drag::{DraggedTabGroup, GroupChip};
use crate::group::{GroupId, TabGroupId};
use crate::workspace::{RENAME_CONTEXT, Workspace};

/// Side of the dot that stands for a name.
const DOT: f32 = 12.0;

/// Thickness of the line under the group.
const LINE: f32 = 2.0;

/// Width of the box the name is typed in.
const FIELD_WIDTH: f32 = 128.0;

/// Side of the chevron that says whether a group of a list is open, and of
/// the dot that marks a group of a list with no icon.
const CHEVRON: f32 = 12.0;
const LIST_DOT: f32 = 8.0;

/// Side of the icon a group wears, and of the lock that marks it.
const ICON: f32 = 12.0;
const LOCK: f32 = 10.0;

/// What a label shows.
pub(super) struct Label {
    pub group: GroupId,
    pub id: TabGroupId,
    pub name: SharedString,
    pub color: Hsla,
    /// What the name is written in over `color`.
    pub ink: Hsla,
    pub collapsed: bool,
    /// How many tabs the group has, which a collapsed group shows.
    pub count: usize,
    pub icon: Option<Lucide>,
    /// Whether the group's tabs are kept open by bulk closing.
    pub locked: bool,
    /// The input the name is being typed in, if it is.
    pub input: Option<Entity<InputState>>,
    pub width: Option<Pixels>,
    pub metrics: Metrics,
    pub capsule: Capsule,
    /// Whether the label heads a tab group of a list down the side, as a
    /// row of its own, rather than starting it in a strip.
    pub listed: bool,
}

impl Label {
    /// A group with no name is drawn as a dot until it is collapsed, when
    /// its count needs a chip, or has an icon or a lock to show.
    fn is_dot(&self) -> bool {
        self.name.is_empty() && !self.collapsed && self.icon.is_none() && !self.locked
    }

    /// The chip: the icon, the name, a lock and, collapsed, how many tabs it
    /// hides.
    fn chip(&self) -> impl IntoElement + use<> {
        let ink = self.ink;
        let metrics = &self.metrics;
        div()
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .gap(px(6.0))
            .h(px(metrics.label))
            .min_w(px(metrics.label))
            .px(px(metrics.label_pad))
            .rounded(px(metrics.label_radius))
            .bg(self.color)
            .text_color(ink)
            .text_size(px(11.5))
            .font_weight(FontWeight::SEMIBOLD)
            .hover(|style| style.opacity(0.88))
            .children(
                self.icon
                    .map(|icon| Icon::new(icon).with_size(px(ICON)).flex_none()),
            )
            .when(!self.name.is_empty(), |el| {
                el.child(div().whitespace_nowrap().child(self.name.clone()))
            })
            .when(self.locked, |el| {
                el.child(
                    Icon::new(Lucide::Lock)
                        .with_size(px(LOCK))
                        .flex_none()
                        .opacity(0.8),
                )
            })
            .when(self.collapsed, |el| {
                el.child(
                    div()
                        .flex()
                        .items_center()
                        .justify_center()
                        .min_w(px(16.0))
                        .h(px(16.0))
                        .px(px(4.0))
                        .rounded_full()
                        .bg(ink.opacity(0.2))
                        .text_size(px(10.5))
                        .child(self.count.to_string()),
                )
            })
    }

    /// What heads a group in a list: its icon or a dot in its color, its
    /// name, a lock, how many tabs it has and the chevron that opens it.
    fn heading(&self, foreground: Hsla, muted: Hsla) -> impl IntoElement + use<> {
        let mark = match self.icon {
            Some(icon) => Icon::new(icon)
                .with_size(px(ICON))
                .text_color(self.color)
                .into_any_element(),
            None => div()
                .size(px(LIST_DOT))
                .rounded_full()
                .bg(self.color)
                .into_any_element(),
        };
        let (name, ink) = if self.name.is_empty() {
            (SharedString::from("Unnamed group"), muted)
        } else {
            (self.name.clone(), foreground)
        };
        h_flex()
            .flex_1()
            .min_w_0()
            .items_center()
            .gap(px(7.0))
            .child(
                div()
                    .flex()
                    .flex_none()
                    .size(px(ICON + 2.0))
                    .items_center()
                    .justify_center()
                    .child(mark),
            )
            .child(
                div()
                    .min_w_0()
                    .whitespace_nowrap()
                    .overflow_hidden()
                    .text_ellipsis()
                    .text_size(px(12.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(ink)
                    .child(name),
            )
            .when(self.locked, |el| {
                el.child(
                    Icon::new(Lucide::Lock)
                        .with_size(px(LOCK))
                        .flex_none()
                        .text_color(muted),
                )
            })
            .child(div().flex_1())
            .child(
                div()
                    .flex_none()
                    .text_size(px(11.0))
                    .text_color(muted)
                    .child(self.count.to_string()),
            )
            .child(
                Icon::new(if self.collapsed {
                    Lucide::ChevronRight
                } else {
                    Lucide::ChevronDown
                })
                .with_size(px(CHEVRON))
                .flex_none()
                .text_color(muted),
            )
    }

    /// The dot that stands in for a group with no name.
    fn dot(&self) -> impl IntoElement + use<> {
        div()
            .flex_none()
            .size(px(DOT))
            .rounded_full()
            .bg(self.color)
            .hover(|style| style.opacity(0.8))
    }

    /// The box the name is typed in.
    fn field(input: &Entity<InputState>, id: TabGroupId) -> impl IntoElement + use<> {
        div()
            .key_context(RENAME_CONTEXT)
            .flex_none()
            .w(px(FIELD_WIDTH))
            .h(px(FieldSize::Small.height()))
            .child(
                TextField::new(("tab-group-name", id.get() as usize), input)
                    .size(FieldSize::Small)
                    .text_size(px(12.0))
                    .h_full(),
            )
    }

    pub(super) fn render(self, cx: &mut Context<Workspace>) -> AnyElement {
        let theme = cx.theme();
        let (border, line) = (theme.border, self.color);
        let (foreground, muted) = (theme.foreground, theme.muted_foreground);
        let (group, id) = (self.group, self.id);
        let panel = GroupPanel {
            workspace: cx.entity().downgrade(),
            group,
            id,
        };
        let dragged = DraggedTabGroup {
            group,
            id,
            name: self.name.clone(),
            color: self.color,
            ink: self.ink,
            width: self.width,
        };
        let content = match &self.input {
            Some(input) => Self::field(input, id).into_any_element(),
            None if self.listed => self.heading(foreground, muted).into_any_element(),
            None if self.is_dot() => self.dot().into_any_element(),
            None => self.chip().into_any_element(),
        };
        let editing = self.input.is_some();
        let key = (
            SharedString::from(format!("tab-group-{}", group.get())),
            id.get() as usize,
        );
        let base = div().id(key).relative().flex().flex_none().items_center();
        let base = match self.metrics.mark {
            _ if self.listed => {
                side::heading(base, self.capsule, self.color, self.collapsed).child(content)
            }
            Mark::Underline => base
                .h(px(self.metrics.bar))
                .px(px(if self.is_dot() && !editing { 9.0 } else { 5.0 }))
                .border_b_1()
                .border_color(border)
                .child(content)
                .child(
                    div()
                        .absolute()
                        .left_0()
                        .right_0()
                        .bottom_0()
                        .h(px(LINE))
                        .bg(line),
                ),
            Mark::Capsule => {
                let seat = Seat::Label {
                    collapsed: self.collapsed,
                    dot: self.is_dot() && !editing,
                };
                frame_element(base, seat, Some(self.capsule), &self.metrics, DOT).child(content)
            }
        };
        if editing {
            return base.into_any_element();
        }
        base.cursor_pointer()
            .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                if !event.standard_click() {
                    return;
                }
                this.toggle_tab_group(group, id, window, cx);
                // A double click names the group; the first of its clicks
                // toggled it, so the second puts it back.
                if event.click_count() >= 2 {
                    this.toggle_tab_group(group, id, window, cx);
                    this.begin_rename_tab_group(group, id, window, cx);
                }
            }))
            .on_drag(dragged, |dragged, _, _, cx| {
                cx.new(|_| GroupChip::new(dragged))
            })
            .context_menu(move |window, cx| panel.build(window, cx))
            .into_any_element()
    }
}
