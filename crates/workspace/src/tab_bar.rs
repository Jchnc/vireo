use std::collections::HashMap;
use std::path::{Path, PathBuf};

use vireo_editor_view::EditorView;
use vireo_ui::gpui::assets::IconName as Lucide;
use vireo_ui::gpui::component::{ActiveTheme as _, Icon, IconName, Sizable as _, Theme, h_flex};
use vireo_ui::gpui::prelude::FluentBuilder as _;
use vireo_ui::gpui::{
    App, ClickEvent, ClipboardItem, Context, Div, ElementId, Entity, InteractiveElement as _,
    IntoElement, MouseButton, ParentElement as _, SharedString, Stateful,
    StatefulInteractiveElement as _, Styled, WeakEntity, Window, div, px,
};

use crate::actions::{
    CloseAllTabs, CloseOtherTabs, CloseTab, CloseTabsToRight, OpenChanges, TogglePreview,
};
use crate::keybindings::with_shortcut;
use crate::workspace::{Workspace, file_name, is_dirty, is_markdown};
use vireo_ui::menu::{ContextMenuExt as _, Menu, MenuItem};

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
    // The settings tab, when showing, is the active one instead.
    let active = (!workspace.settings_active()).then(|| workspace.active_index());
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
            is_active: Some(index) == active,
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
    let settings = workspace
        .settings_open()
        .then(|| render_settings_tab(workspace.settings_active(), &theme, cx));

    let toolbar = toolbar(workspace, &theme, cx);
    h_flex()
        .h(px(HEIGHT))
        .flex_none()
        .w_full()
        .bg(theme.tab_bar)
        .text_size(px(12.5))
        .child(
            h_flex()
                .id("tab-strip")
                .flex_1()
                .min_w_0()
                .h_full()
                .overflow_x_scroll()
                .children(tabs)
                .children(settings)
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.0))
                        .h_full()
                        .border_b_1()
                        .border_color(theme.border),
                ),
        )
        .child(toolbar)
}

/// Buttons at the right end of the tab bar for the active file.
fn toolbar(
    workspace: &Workspace,
    theme: &Theme,
    cx: &mut Context<Workspace>,
) -> impl IntoElement + use<> {
    let editor_active = !workspace.settings_active();
    let markdown = editor_active
        && workspace
            .tabs()
            .nth(workspace.active_index())
            .is_some_and(|editor| is_markdown(editor, cx));
    let showing = workspace.preview_open();
    let tracked = editor_active
        && workspace
            .tabs()
            .nth(workspace.active_index())
            .is_some_and(|editor| workspace.has_git_base(editor));
    let comparing = workspace.diff_open(cx);
    h_flex()
        .flex_none()
        .h_full()
        .px_1()
        .gap_0p5()
        .border_b_1()
        .border_color(theme.border)
        .when(tracked, |el| {
            let tip = if comparing {
                "Close Changes"
            } else {
                "Open Changes"
            };
            el.child(
                tool_button("open-changes", Lucide::GitCompare, comparing, theme)
                    .tooltip(vireo_ui::tooltip(tip))
                    .on_click(|_, window, cx| window.dispatch_action(Box::new(OpenChanges), cx)),
            )
        })
        .when(markdown && !comparing, |el| {
            let tip = if showing {
                "Close Preview"
            } else {
                "Open Preview to the Side"
            };
            el.child(
                tool_button("toggle-preview", Lucide::BookOpenText, showing, theme)
                    .tooltip(vireo_ui::tooltip(with_shortcut(tip, &TogglePreview, cx)))
                    .on_click(|_, window, cx| window.dispatch_action(Box::new(TogglePreview), cx)),
            )
        })
}

fn tool_button(id: &'static str, icon: Lucide, active: bool, theme: &Theme) -> Stateful<Div> {
    let (hover, foreground) = (theme.list_hover, theme.foreground);
    div()
        .id(id)
        .flex()
        .items_center()
        .justify_center()
        .size(px(26.0))
        .rounded(px(4.0))
        .cursor_pointer()
        .text_color(if active {
            theme.foreground
        } else {
            theme.muted_foreground
        })
        .when(active, |el| el.bg(theme.list_active))
        .hover(move |style| style.bg(hover).text_color(foreground))
        .child(Icon::new(icon).with_size(px(15.0)))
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
    let middle_editor = editor.clone();
    let close_editor = editor.clone();
    let menu = TabMenu {
        workspace: cx.entity().downgrade(),
        editor: editor.clone(),
        path: path.clone(),
    };

    tab_frame(("tab", index).into(), is_active, theme)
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
        .child(trailing(
            index,
            is_active,
            dirty,
            theme,
            cx.listener(move |this, _, window, cx| this.close_item(&close_editor, window, cx)),
        ))
        .on_click(cx.listener(move |this, _, window, cx| this.activate(index, window, cx)))
        .on_mouse_down(
            MouseButton::Middle,
            cx.listener(move |this, _, window, cx| this.close_item(&middle_editor, window, cx)),
        )
        .context_menu(move |_, cx| menu.build(cx))
}

/// The box of a tab: separators, and the active one opening onto the
/// content below.
fn tab_frame(id: ElementId, is_active: bool, theme: &Theme) -> Stateful<Div> {
    h_flex()
        .id(id)
        .group(GROUP)
        .flex_none()
        .h_full()
        .pl_3()
        .pr_1p5()
        .gap_1p5()
        .cursor_pointer()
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
}

/// The tab of the settings editor, which follows the files' tabs.
fn render_settings_tab(
    is_active: bool,
    theme: &Theme,
    cx: &mut Context<Workspace>,
) -> impl IntoElement + use<> {
    tab_frame("settings-tab".into(), is_active, theme)
        .child(div().whitespace_nowrap().child("Settings"))
        .child(trailing(
            usize::MAX,
            is_active,
            false,
            theme,
            cx.listener(|this, _, window, cx| this.close_settings(window, cx)),
        ))
        .on_click(cx.listener(|this, _, window, cx| this.show_settings(window, cx)))
        .on_mouse_down(
            MouseButton::Middle,
            cx.listener(|this, _, window, cx| this.close_settings(window, cx)),
        )
}

/// The right-click menu of one tab.
#[derive(Clone)]
struct TabMenu {
    workspace: WeakEntity<Workspace>,
    editor: Entity<EditorView>,
    path: Option<PathBuf>,
}

impl TabMenu {
    fn item(
        &self,
        label: &'static str,
        icon: Lucide,
        run: impl Fn(&mut Workspace, &Entity<EditorView>, &mut Window, &mut Context<Workspace>)
        + 'static,
    ) -> MenuItem {
        let editor = self.editor.clone();
        MenuItem::new(label)
            .icon(icon)
            .on_view(&self.workspace, move |this, window, cx| {
                run(this, &editor, window, cx);
            })
    }

    fn build(&self, cx: &App) -> Menu {
        let local = self
            .path
            .as_ref()
            .filter(|path| !Workspace::is_remote_file(path))
            .cloned();
        let relative = self.path.as_ref().and_then(|path| {
            self.workspace
                .upgrade()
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
                self.item("Close All", Lucide::ListX, |this, _, window, cx| {
                    let all = this.tabs().cloned().collect();
                    this.close_many(all, window, cx);
                })
                .hint(CloseAllTabs),
            )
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

    /// Opens the preview beside this tab, making the tab the active one.
    fn preview_item(&self) -> MenuItem {
        let editor = self.editor.clone();
        MenuItem::new("Open Preview")
            .icon(Lucide::Eye)
            .hint(TogglePreview)
            .on_view(&self.workspace, move |this, window, cx| {
                let index = this.tabs().position(|tab| *tab == editor);
                if let Some(index) = index {
                    this.activate(index, window, cx);
                }
                if !this.preview_open() {
                    window.dispatch_action(Box::new(TogglePreview), cx);
                }
            })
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

// The close button shows on the active and the hovered tab. A dirty tab
// shows a dot in its place until hovered.
fn trailing<F>(
    index: usize,
    is_active: bool,
    dirty: bool,
    theme: &Theme,
    close: F,
) -> impl IntoElement + use<F>
where
    F: Fn(&ClickEvent, &mut Window, &mut App) + 'static,
{
    let (hover_background, hover_text) = (theme.list_hover, theme.foreground);
    let close_button = div()
        .id(("close", index))
        .flex()
        .items_center()
        .justify_center()
        .size(px(18.0))
        .rounded(px(4.0))
        .cursor_pointer()
        .text_color(theme.muted_foreground)
        .hover(move |style| style.bg(hover_background).text_color(hover_text))
        .child(Icon::new(IconName::Close).with_size(px(12.0)))
        .on_click(move |event, window, cx| {
            cx.stop_propagation();
            close(event, window, cx);
        });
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
