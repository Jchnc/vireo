use std::cell::Cell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

use vireo_editor_view::EditorView;
use vireo_ui::form::{FieldSize, IconButton};
use vireo_ui::gpui::AppContext as _;
use vireo_ui::gpui::assets::IconName as Lucide;
use vireo_ui::gpui::component::{ActiveTheme as _, Theme, h_flex};
use vireo_ui::gpui::prelude::FluentBuilder as _;
use vireo_ui::gpui::{
    AnyElement, App, ClipboardItem, Context, Entity, ExternalPaths, InteractiveElement as _,
    IntoElement, ParentElement as _, ScrollHandle, SharedString, StatefulInteractiveElement as _,
    StyleRefinement, Styled, WeakEntity, Window, div, px,
};

use crate::actions::{
    CloseAllTabs, CloseOtherTabs, CloseTab, CloseTabsToRight, OpenChanges, TogglePreview,
};
use crate::drag::{DragChip, DraggedFile, DraggedTab};
use crate::group::{GroupId, Side};
use crate::group_actions::{SplitDown, SplitRight};
use crate::keybindings::with_shortcut;
use crate::workspace::{TabKey, Workspace, file_name, is_dirty, is_markdown};
use vireo_ui::list::TabItem;
use vireo_ui::menu::{ContextMenuExt as _, Menu, MenuItem};

pub(crate) const HEIGHT: f32 = 34.0;

/// A tab of an editor, with what its label and look depend on.
struct Tab {
    group: GroupId,
    index: usize,
    key: TabKey,
    editor: Entity<EditorView>,
    path: Option<PathBuf>,
    hint: Option<SharedString>,
    is_active: bool,
    dirty: bool,
}

/// The scroll of a tab strip, kept so the active tab can be brought into
/// view when it changes.
#[derive(Default)]
pub(crate) struct TabStrip {
    scroll: ScrollHandle,
    revealed: Cell<Option<usize>>,
    /// Frames left to scroll the revealed tab into view: a tab opened just
    /// now has no place in the strip until it has been laid out once.
    pending: Cell<u8>,
}

impl TabStrip {
    /// Scrolls tab `index` into view when it becomes the active one, so the
    /// strip otherwise stays where the user scrolled it. Returns whether
    /// another frame is needed to finish.
    fn reveal(&self, index: usize) -> bool {
        if self.revealed.replace(Some(index)) != Some(index) {
            self.pending.set(2);
        }
        let pending = self.pending.get();
        if pending > 0 {
            self.pending.set(pending - 1);
            self.scroll.scroll_to_item(index);
        }
        self.pending.get() > 0
    }
}

/// The tab strip of `group` with the buttons for its active tab. With
/// several groups, the focused one has a line along its top.
pub(crate) fn render(
    workspace: &Workspace,
    group: GroupId,
    cx: &mut Context<Workspace>,
) -> AnyElement {
    let theme = cx.theme().clone();
    let Some(data) = workspace.group(group) else {
        return div().into_any_element();
    };
    let marked = workspace.group_count() > 1 && workspace.focused_group() == group;
    let editors: Vec<_> = data
        .tabs
        .iter()
        .map(|key| workspace.editor_for(*key).cloned())
        .collect();
    let paths: Vec<Option<PathBuf>> = editors
        .iter()
        .map(|editor| {
            let editor = editor.as_ref()?;
            editor.read(cx).path().map(Path::to_path_buf)
        })
        .collect();
    let hints = disambiguation_hints(&paths);
    let tabs: Vec<_> = data
        .tabs
        .iter()
        .zip(editors)
        .enumerate()
        .map(|(index, (key, editor))| {
            let is_active = index == data.active;
            match editor {
                Some(editor) => render_tab(
                    Tab {
                        group,
                        index,
                        key: *key,
                        dirty: is_dirty(&editor, cx),
                        path: paths[index].clone(),
                        hint: hints[index].clone(),
                        is_active,
                        editor,
                    },
                    cx,
                )
                .into_any_element(),
                None => render_settings_tab(group, index, is_active, cx).into_any_element(),
            }
        })
        .collect();

    let strip = workspace.tab_strip(group);
    if strip.is_some_and(|strip| strip.reveal(data.active)) {
        cx.notify();
    }
    let toolbar = toolbar(workspace, group, &theme, cx);
    let id = group.get();
    h_flex()
        .id(("tab-bar", id))
        .relative()
        .h(px(HEIGHT))
        .flex_none()
        .w_full()
        .bg(theme.tab_bar)
        .text_size(px(12.5))
        .child(
            h_flex()
                .id(("tab-strip", id))
                .flex_1()
                .min_w_0()
                .h_full()
                .overflow_x_scroll()
                .when_some(strip, |el, strip| el.track_scroll(&strip.scroll))
                .children(tabs)
                .child(strip_end(group, &theme, cx)),
        )
        .child(toolbar)
        .when(marked, |el| {
            el.child(
                div()
                    .absolute()
                    .top_0()
                    .left_0()
                    .right_0()
                    .h(px(2.0))
                    .bg(theme.primary.opacity(0.85)),
            )
        })
        .into_any_element()
}

/// The empty stretch after the last tab, where a tab dropped goes to the
/// end of the group and a file dropped opens in it.
fn strip_end(group: GroupId, theme: &Theme, cx: &mut Context<Workspace>) -> impl IntoElement {
    let highlight = theme.list_active.opacity(0.5);
    div()
        .id(("tab-strip-end", group.get()))
        .flex_1()
        .min_w(px(0.0))
        .h_full()
        .border_b_1()
        .border_color(theme.border)
        .drag_over::<DraggedTab>(move |style, _, _, _| style.bg(highlight))
        .drag_over::<DraggedFile>(move |style, _, _, _| style.bg(highlight))
        .on_drop(cx.listener(move |this, tab: &DraggedTab, window, cx| {
            this.drop_tab_on_strip(tab, group, usize::MAX, window, cx);
        }))
        .on_drop(cx.listener(move |this, file: &DraggedFile, window, cx| {
            this.open_files_in(vec![file.path.clone()], group, window, cx);
        }))
        .on_drop(cx.listener(move |this, paths: &ExternalPaths, window, cx| {
            this.open_files_in(paths.paths().to_vec(), group, window, cx);
        }))
}

/// Buttons at the right end of a tab bar for the group's active file.
fn toolbar(
    workspace: &Workspace,
    group: GroupId,
    theme: &Theme,
    cx: &mut Context<Workspace>,
) -> impl IntoElement + use<> {
    let editor = workspace.group_editor(group);
    let markdown = editor.is_some_and(|editor| is_markdown(editor, cx));
    // The preview follows the focused group.
    let showing = workspace.focused_group() == group && workspace.preview_open();
    let tracked = editor.is_some_and(|editor| workspace.has_git_base(editor));
    let comparing = editor.is_some_and(|editor| workspace.diff_of(editor, cx).is_some());
    let id = group.get();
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
                tool_button(("open-changes", id), Lucide::GitCompare, comparing)
                    .tooltip(tip)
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
                tool_button(("toggle-preview", id), Lucide::BookOpenText, showing)
                    .tooltip(with_shortcut(tip, &TogglePreview, cx))
                    .on_click(|_, window, cx| window.dispatch_action(Box::new(TogglePreview), cx)),
            )
        })
        .child(
            tool_button(("split-editor", id), Lucide::Columns2, false)
                .tooltip(with_shortcut("Split Editor Right", &SplitRight, cx))
                .on_click(|_, window, cx| window.dispatch_action(Box::new(SplitRight), cx)),
        )
}

fn tool_button(id: (&'static str, u32), icon: Lucide, active: bool) -> IconButton {
    IconButton::new(id, icon)
        .size(FieldSize::Small)
        .toggled(active)
}

fn render_tab(tab: Tab, cx: &mut Context<Workspace>) -> impl IntoElement + use<> {
    let Tab {
        group,
        index,
        key,
        editor,
        path,
        hint,
        is_active,
        dirty,
    } = tab;
    let name = file_name(path.as_deref());
    let close_editor = editor.clone();
    let label = name.clone();
    let menu = TabMenu {
        workspace: cx.entity().downgrade(),
        editor,
        path,
    };

    TabItem::new((SharedString::from(format!("tab-{}", group.get())), index))
        .label(name)
        .hint(hint)
        .selected(is_active)
        .dirty(dirty)
        .on_click(
            cx.listener(move |this, _, window, cx| this.activate_tab(group, index, window, cx)),
        )
        .on_close(cx.listener(move |this, (), window, cx| {
            this.close_item(&close_editor, window, cx);
        }))
        .on_drag(DraggedTab { group, key, label }, drag_chip)
        .drag_over::<DraggedTab>(drop_marker)
        .on_drop(cx.listener(move |this, tab: &DraggedTab, window, cx| {
            this.drop_tab_on_strip(tab, group, index, window, cx);
        }))
        .context_menu(move |_, cx| menu.build(cx))
}

/// The tab of the settings editor.
fn render_settings_tab(
    group: GroupId,
    index: usize,
    is_active: bool,
    cx: &mut Context<Workspace>,
) -> impl IntoElement + use<> {
    let label = SharedString::from("Settings");
    TabItem::new(("settings-tab", group.get()))
        .label(label.clone())
        .selected(is_active)
        .on_click(
            cx.listener(move |this, _, window, cx| this.activate_tab(group, index, window, cx)),
        )
        .on_close(cx.listener(|this, (), window, cx| this.close_settings(window, cx)))
        .on_drag(
            DraggedTab {
                group,
                key: TabKey::Settings,
                label,
            },
            drag_chip,
        )
        .drag_over::<DraggedTab>(drop_marker)
        .on_drop(cx.listener(move |this, tab: &DraggedTab, window, cx| {
            this.drop_tab_on_strip(tab, group, index, window, cx);
        }))
}

/// The label that follows the pointer while a tab is dragged.
fn drag_chip(
    tab: &DraggedTab,
    _: vireo_ui::gpui::Point<vireo_ui::gpui::Pixels>,
    _: &mut Window,
    cx: &mut App,
) -> Entity<DragChip> {
    cx.new(|_| DragChip::new(tab.label.clone()))
}

/// A line at the front of the tab a dragged tab would be dropped before.
fn drop_marker(
    style: StyleRefinement,
    _: &DraggedTab,
    _: &mut Window,
    cx: &mut App,
) -> StyleRefinement {
    style.border_l_2().border_color(cx.theme().primary)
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

    /// Splits this tab off into a new group on `side`.
    fn split_item(&self, label: &'static str, icon: Lucide, side: Side) -> MenuItem {
        self.item(label, icon, move |this, editor, window, cx| {
            this.activate_editor(editor, window, cx);
            this.split_editor(side, window, cx);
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
                self.item("Close All", Lucide::ListX, |this, editor, window, cx| {
                    let group = this
                        .group_of(editor)
                        .unwrap_or_else(|| this.focused_group());
                    let all = this.group_editors(group);
                    this.close_many(all, window, cx);
                })
                .hint(CloseAllTabs),
            )
            .separator()
            .item(
                self.split_item("Split Right", Lucide::Columns2, Side::Right)
                    .hint(SplitRight),
            )
            .item(
                self.split_item("Split Down", Lucide::Rows2, Side::Bottom)
                    .hint(SplitDown),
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
                this.activate_editor(&editor, window, cx);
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
