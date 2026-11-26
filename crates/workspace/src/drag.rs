//! What is dragged between the file tree, the tab strips and the editor
//! groups, and the chip that follows the pointer.

use std::path::PathBuf;

use vireo_ui::FileIcon;
use vireo_ui::gpui::assets::IconName;
use vireo_ui::gpui::component::{ActiveTheme as _, Sizable as _};
use vireo_ui::gpui::prelude::FluentBuilder as _;
use vireo_ui::gpui::{
    Context, Hsla, InteractiveElement as _, IntoElement, ParentElement as _, Pixels, Render,
    SharedString, Styled, Window, div, px,
};

use crate::file_icons;
use crate::group::{GroupId, TabGroupId};
use crate::settings::{self, TabStyle};
use crate::tab_bar::stack_depth;
use crate::workspace::{TabKey, file_name};
use vireo_ui::list::pill_surface;
use vireo_ui::zoom::zoomed;

/// How much of the dragged tab's own look its preview keeps.
const PREVIEW_OPACITY: f32 = 0.92;

/// How far each tab stacked behind the dragged one peeks out.
const STACK_STEP: f32 = 4.0;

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
    /// The file the drag was picked up by.
    pub path: PathBuf,
    /// Every file the drag carries, in the order of the tree: the files
    /// picked together with `path`, or only it.
    pub files: Vec<PathBuf>,
}

impl DraggedFile {
    /// What the chip that follows the pointer says: the name of the file,
    /// or how many files there are.
    pub(crate) fn label(&self) -> SharedString {
        match self.files.len() {
            0 | 1 => file_name(Some(&self.path)),
            count => format!("{count} files").into(),
        }
    }
}

/// A folder of the workspace being dragged by the header of its section, to
/// take the place of another.
#[derive(Debug, Clone)]
pub(crate) struct DraggedRoot {
    pub root: PathBuf,
    pub name: SharedString,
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
            .text_size(zoomed(12.0))
            .shadow_md()
            .child(self.label.clone())
    }
}

/// The preview that follows the pointer while a tab is dragged: a copy of
/// the tab, lifted off the strip. Tabs dragged together stack up behind it
/// and show how many there are.
pub(crate) struct TabChip {
    label: SharedString,
    /// The icon of what is not a file; a file's is found from its name.
    icon: Option<FileIcon>,
    width: Option<Pixels>,
    /// How many tabs the drag carries.
    count: usize,
}

impl TabChip {
    pub(crate) fn new(tab: &DraggedTab) -> Self {
        let icon = match tab.key {
            TabKey::Editor(_) => None,
            TabKey::Settings => Some(FileIcon::plain(IconName::Settings)),
            TabKey::Commits => Some(FileIcon::plain(IconName::GitGraph)),
            TabKey::Shortcuts => Some(FileIcon::plain(IconName::Keyboard)),
            TabKey::Scratch(_) => Some(FileIcon::plain(IconName::NotebookPen)),
            TabKey::Browser(_) => Some(FileIcon::plain(IconName::Globe)),
            TabKey::Request(_) => Some(FileIcon::plain(IconName::SendHorizontal)),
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
        let icon = self
            .icon
            .clone()
            .unwrap_or_else(|| file_icons::of_name(&self.label, IconName::File, cx));
        let icon_color = icon.color(cx).unwrap_or(theme.muted_foreground);
        let style = settings::tab_style(cx);
        let metrics = style.metrics();
        let pills = style == TabStyle::Pills;
        let (surface, ring) = if pills {
            (pill_surface(theme), theme.primary.opacity(0.5))
        } else {
            (theme.tab_active, theme.border)
        };
        let radius = px(metrics.tab_radius);
        let depth = if pills { stack_depth(self.count) } else { 0 };
        let behind = (1..=depth).rev().map(|level| {
            let offset = px(STACK_STEP * f32::from(level));
            div()
                .absolute()
                .top(offset)
                .left(offset)
                .size_full()
                .rounded(radius)
                .border_1()
                .border_color(theme.border)
                .bg(surface)
                .opacity(1.0 - 0.25 * f32::from(level))
        });
        let chip = div()
            .id("tab-chip")
            .relative()
            .flex()
            .items_center()
            .gap_1p5()
            .h(zoomed(metrics.tab))
            .px(px(if pills { 9.0 } else { 12.0 }))
            .when(!pills, |el| el.when_some(self.width, Styled::w))
            .rounded(radius)
            .border_1()
            .border_color(ring)
            .bg(surface)
            .text_color(theme.tab_active_foreground)
            .text_size(zoomed(if pills { 12.0 } else { 12.5 }))
            .shadow_lg()
            .child(icon.glyph().with_size(zoomed(13.0)).text_color(icon_color))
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
                        .flex()
                        .flex_none()
                        .items_center()
                        .justify_center()
                        .min_w(zoomed(16.0))
                        .h(zoomed(16.0))
                        .px_1()
                        .rounded_full()
                        .bg(theme.primary)
                        .text_color(theme.primary_foreground)
                        .text_size(zoomed(10.5))
                        .font_weight(vireo_ui::gpui::FontWeight::SEMIBOLD)
                        .child(self.count.to_string()),
                )
            });
        let room = px(STACK_STEP * f32::from(depth));
        div()
            .flex()
            .pr(room)
            .pb(room)
            .opacity(PREVIEW_OPACITY)
            .child(div().relative().flex().children(behind).child(chip))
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
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let group = &self.group;
        let style = settings::tab_style(cx);
        let metrics = style.metrics();
        let pills = style == TabStyle::Pills;
        div()
            .id("group-chip")
            .flex()
            .items_center()
            .when(!pills, |el| {
                el.h(zoomed(metrics.bar))
                    .px(zoomed(5.0))
                    .when_some(group.width, Styled::w)
            })
            .opacity(PREVIEW_OPACITY)
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_center()
                    .h(zoomed(metrics.label))
                    .min_w(zoomed(metrics.label))
                    .px(px(metrics.label_pad))
                    .rounded(px(metrics.label_radius))
                    .bg(group.color)
                    .text_color(group.ink)
                    .text_size(zoomed(11.5))
                    .font_weight(vireo_ui::gpui::FontWeight::SEMIBOLD)
                    .shadow_lg()
                    .child(group.name.clone()),
            )
    }
}
