//! What is dragged between the file tree, the tab strips and the editor
//! groups, and the chip that follows the pointer.

use std::path::PathBuf;

use vireo_ui::gpui::component::ActiveTheme as _;
use vireo_ui::gpui::{
    Context, InteractiveElement as _, IntoElement, ParentElement as _, Render, SharedString,
    Styled as _, Window, div, px,
};

use crate::group::GroupId;
use crate::workspace::{TabKey, file_name};

/// A tab being dragged by its label.
#[derive(Debug, Clone)]
pub(crate) struct DraggedTab {
    pub group: GroupId,
    pub key: TabKey,
    pub label: SharedString,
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
