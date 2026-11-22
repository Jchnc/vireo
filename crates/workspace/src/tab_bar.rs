use std::collections::HashMap;
use std::path::{Path, PathBuf};

use vireo_editor_view::EditorView;
use vireo_ui::gpui::component::tooltip::Tooltip;
use vireo_ui::gpui::component::{ActiveTheme as _, Icon, IconName, Sizable as _, Theme, h_flex};
use vireo_ui::gpui::prelude::FluentBuilder as _;
use vireo_ui::gpui::{
    Context, Entity, InteractiveElement as _, IntoElement, MouseButton, ParentElement as _,
    SharedString, StatefulInteractiveElement as _, Styled, div, px,
};

use crate::workspace::{Workspace, file_name, is_dirty};

pub(crate) const HEIGHT: f32 = 34.0;
const GROUP: &str = "tab";

struct Tab {
    index: usize,
    editor: Entity<EditorView>,
    path: Option<PathBuf>,
    hint: Option<SharedString>,
    is_active: bool,
    dirty: bool,
}

pub(crate) fn render(
    workspace: &Workspace,
    cx: &mut Context<Workspace>,
) -> impl IntoElement + use<> {
    let theme = cx.theme().clone();
    let active = workspace.active_index();
    let paths: Vec<Option<PathBuf>> = workspace
        .tabs()
        .map(|editor| editor.read(cx).path().map(Path::to_path_buf))
        .collect();
    let hints = disambiguation_hints(&paths);
    let tabs: Vec<_> = workspace
        .tabs()
        .cloned()
        .enumerate()
        .map(|(index, editor)| Tab {
            index,
            is_active: index == active,
            dirty: is_dirty(&editor, cx),
            path: paths[index].clone(),
            hint: hints[index].clone(),
            editor,
        })
        .collect();
    let tabs: Vec<_> = tabs
        .into_iter()
        .map(|tab| render_tab(tab, &theme, cx))
        .collect();

    h_flex()
        .id("tab-bar")
        .h(px(HEIGHT))
        .flex_none()
        .w_full()
        .overflow_x_scroll()
        .bg(theme.tab_bar)
        .text_size(px(12.5))
        .children(tabs)
        .child(
            div()
                .flex_1()
                .min_w(px(0.0))
                .h_full()
                .border_b_1()
                .border_color(theme.border),
        )
}

fn render_tab(tab: Tab, theme: &Theme, cx: &mut Context<Workspace>) -> impl IntoElement + use<> {
    let Tab {
        index,
        editor,
        path,
        hint,
        is_active,
        dirty,
    } = tab;
    let name = file_name(path.as_deref());
    let tooltip: SharedString = path
        .as_deref()
        .map_or_else(|| name.clone(), |path| path.display().to_string().into());
    let middle_editor = editor.clone();

    h_flex()
        .id(("tab", index))
        .group(GROUP)
        .flex_none()
        .h_full()
        .pl_3()
        .pr_1p5()
        .gap_1p5()
        .border_r_1()
        .border_color(theme.border)
        // The active tab has no bottom border so it opens onto the editor;
        // the padding stands in for it to keep labels level across tabs.
        .when(is_active, |el| {
            el.bg(theme.tab_active)
                .pb(px(1.0))
                .text_color(theme.tab_active_foreground)
        })
        .when(!is_active, |el| {
            let hover = theme.list_hover;
            el.border_b_1()
                .text_color(theme.tab_foreground)
                .hover(move |style| style.bg(hover))
        })
        .child(div().whitespace_nowrap().child(name))
        .when_some(hint, |el, hint| {
            el.child(
                div()
                    .whitespace_nowrap()
                    .text_size(px(11.5))
                    .text_color(theme.muted_foreground)
                    .child(hint),
            )
        })
        .child(trailing(index, editor, is_active, dirty, theme, cx))
        .tooltip(move |window, cx| Tooltip::new(tooltip.clone()).build(window, cx))
        .on_click(cx.listener(move |this, _, window, cx| this.activate(index, window, cx)))
        .on_mouse_down(
            MouseButton::Middle,
            cx.listener(move |this, _, window, cx| this.close_item(&middle_editor, window, cx)),
        )
}

// The close button shows on the active and the hovered tab. A dirty tab
// shows a dot in its place until hovered.
fn trailing(
    index: usize,
    editor: Entity<EditorView>,
    is_active: bool,
    dirty: bool,
    theme: &Theme,
    cx: &mut Context<Workspace>,
) -> impl IntoElement + use<> {
    let (hover_background, hover_text) = (theme.list_hover, theme.foreground);
    let close_button = div()
        .id(("close", index))
        .flex()
        .items_center()
        .justify_center()
        .size(px(18.0))
        .rounded(px(4.0))
        .text_color(theme.muted_foreground)
        .hover(move |style| style.bg(hover_background).text_color(hover_text))
        .child(Icon::new(IconName::Close).with_size(px(12.0)))
        .on_click(cx.listener(move |this, _, window, cx| {
            cx.stop_propagation();
            this.close_item(&editor, window, cx);
        }));
    let dot_color = if is_active {
        theme.foreground
    } else {
        theme.muted_foreground
    };

    div()
        .relative()
        .size(px(18.0))
        .flex_none()
        .child(
            div()
                .absolute()
                .inset_0()
                .when(!is_active || dirty, Styled::invisible)
                .group_hover(GROUP, Styled::visible)
                .child(close_button),
        )
        .when(dirty, |el| {
            el.child(
                div()
                    .absolute()
                    .inset_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .group_hover(GROUP, Styled::invisible)
                    .child(div().size(px(8.0)).rounded_full().bg(dot_color)),
            )
        })
}

// Tabs that share a file name get the nearest differing parent directory
// as a hint, so `src/mod.rs` and `tests/mod.rs` can be told apart.
fn disambiguation_hints(paths: &[Option<PathBuf>]) -> Vec<Option<SharedString>> {
    let mut by_name: HashMap<String, Vec<usize>> = HashMap::new();
    for (index, path) in paths.iter().enumerate() {
        if let Some(name) = path.as_deref().and_then(Path::file_name) {
            by_name
                .entry(name.to_string_lossy().into_owned())
                .or_default()
                .push(index);
        }
    }
    let mut hints = vec![None; paths.len()];
    for indices in by_name.values().filter(|indices| indices.len() > 1) {
        for &index in indices {
            let parent = paths[index]
                .as_deref()
                .and_then(Path::parent)
                .and_then(Path::file_name)
                .map(|name| SharedString::from(name.to_string_lossy().into_owned()));
            hints[index] = parent;
        }
    }
    hints
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_duplicate_names_get_a_hint() {
        let paths = vec![
            Some(PathBuf::from("/p/src/mod.rs")),
            Some(PathBuf::from("/p/tests/mod.rs")),
            Some(PathBuf::from("/p/src/main.rs")),
            None,
        ];
        let hints = disambiguation_hints(&paths);
        assert_eq!(hints[0].as_deref(), Some("src"));
        assert_eq!(hints[1].as_deref(), Some("tests"));
        assert_eq!(hints[2], None);
        assert_eq!(hints[3], None);
    }
}
