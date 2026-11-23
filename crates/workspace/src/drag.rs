//! What is dragged between the file tree, the tab strips and the editor
//! groups, and the chip that follows the pointer.

use std::path::PathBuf;

use vireo_ui::gpui::assets::IconName;
use vireo_ui::gpui::component::{ActiveTheme as _, Icon, Sizable as _};
use vireo_ui::gpui::prelude::FluentBuilder as _;
use vireo_ui::gpui::{
    Context, Hsla, InteractiveElement as _, IntoElement, ParentElement as _, Pixels, Render,
    SharedString, Styled, Window, div, px,
};

use crate::group::{GroupId, TabGroupId};
use crate::tab_bar::HEIGHT;
use crate::workspace::{TabKey, file_name};

/// How much of the dragged tab's own look its preview keeps.
const PREVIEW_OPACITY: f32 = 0.92;

/// A tab being dragged by its label, with the tabs picked together with it.
#[derive(Debug, Clone)]
pub(crate) struct DraggedTab {
    pub group: GroupId,
    pub key: TabKey,
    /// Every tab the drag carries, in strip order; only `key` unless it was
    /// picked with others.
    pub keys: Vec<TabKey>,
    pub label: SharedString,
    /// How wide the tab was where it was picked up, for a preview of the
    /// same size.
    pub width: Option<Pixels>,
}

/// A tab group being dragged by its label.
#[derive(Debug, Clone)]
pub(crate) struct DraggedTabGroup {
    pub group: GroupId,
    pub id: TabGroupId,
    pub name: SharedString,
    pub color: Hsla,
    pub ink: Hsla,
    pub width: Option<Pixels>,
}

/// A file being dragged out of the file tree.
#[derive(Debug, Clone)]
pub(crate) struct DraggedFile {
    pub path: PathBuf,
}

impl DraggedFile {
    pub(crate) fn name(&self) -> SharedString {
        file_name(Some(&self.path))
    }
}

/// The label that follows the pointer during a drag.
pub(crate) struct DragChip {
    label: SharedString,
}

impl DragChip {
    pub(crate) fn new(label: SharedString) -> Self {
        Self { label }
    }
}

impl Render for DragChip {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        div()
            .id("drag-chip")
            .px_2p5()
            .py_1()
            .rounded(theme.radius)
            .border_1()
            .border_color(theme.border)
            .bg(theme.popover)
            .text_color(theme.popover_foreground)
            .text_size(px(12.0))
            .shadow_md()
            .child(self.label.clone())
    }
}

/// The preview that follows the pointer while a tab is dragged: a copy of
/// the tab, lifted off the strip.
pub(crate) struct TabChip {
    label: SharedString,
    icon: IconName,
    width: Option<Pixels>,
    /// How many tabs the drag carries.
    count: usize,
}

impl TabChip {
    pub(crate) fn new(tab: &DraggedTab) -> Self {
        let icon = match tab.key {
            TabKey::Editor(_) => IconName::File,
            TabKey::Settings => IconName::Settings,
        };
        Self {
            label: tab.label.clone(),
            icon,
            width: tab.width,
            count: tab.keys.len(),
        }
    }
}

impl Render for TabChip {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        div()
            .id("tab-chip")
            .flex()
            .items_center()
            .gap_1p5()
            .h(px(HEIGHT))
            .px_3()
            .when_some(self.width, Styled::w)
            .rounded(px(6.0))
            .border_1()
            .border_color(theme.border)
            .bg(theme.tab_active)
            .text_color(theme.tab_active_foreground)
            .text_size(px(12.5))
            .shadow_lg()
            .opacity(PREVIEW_OPACITY)
            .child(
                Icon::new(self.icon)
                    .with_size(px(14.0))
                    .text_color(theme.muted_foreground),
            )
            .child(
                div()
                    .min_w_0()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .child(self.label.clone()),
            )
            .when(self.count > 1, |chip| {
                chip.child(
                    div()
                        .flex_none()
                        .px_1p5()
                        .rounded_full()
                        .bg(theme.primary)
                        .text_color(theme.primary_foreground)
                        .text_size(px(10.5))
                        .child(self.count.to_string()),
                )
            })
    }
}

/// The preview of a tab group being dragged: its label, lifted.
pub(crate) struct GroupChip {
    group: DraggedTabGroup,
}

impl GroupChip {
    pub(crate) fn new(group: &DraggedTabGroup) -> Self {
        Self {
            group: group.clone(),
        }
    }
}

impl Render for GroupChip {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let group = &self.group;
        div()
            .id("group-chip")
            .flex()
            .items_center()
            .h(px(HEIGHT))
            .px(px(5.0))
            .when_some(group.width, Styled::w)
            .opacity(PREVIEW_OPACITY)
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_center()
                    .h(px(22.0))
                    .min_w(px(22.0))
                    .px(px(8.0))
                    .rounded(px(6.0))
                    .bg(group.color)
                    .text_color(group.ink)
                    .text_size(px(11.5))
                    .font_weight(vireo_ui::gpui::FontWeight::SEMIBOLD)
                    .shadow_lg()
                    .child(group.name.clone()),
            )
    }
}
