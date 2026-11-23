//! The tab strip of an editor group: its tabs, the labels of its tab groups,
//! and the buttons for the active tab.

mod insertion;
mod label;
mod menu;
mod palette;
mod strip;

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use vireo_editor_view::EditorView;
use vireo_ui::form::{FieldSize, IconButton};
use vireo_ui::gpui::AppContext as _;
use vireo_ui::gpui::assets::IconName as Lucide;
use vireo_ui::gpui::component::{ActiveTheme as _, Theme, h_flex};
use vireo_ui::gpui::prelude::FluentBuilder as _;
use vireo_ui::gpui::{
    AnyElement, ClickEvent, Context, DragMoveEvent, Entity, ExternalPaths, Hsla,
    InteractiveElement as _, IntoElement, ParentElement as _, Pixels, SharedString,
    StatefulInteractiveElement as _, Styled, Window, div, px,
};

pub(crate) use self::insertion::Dragged;
use self::insertion::Kind;
use self::label::Label;
use self::menu::TabMenu;
pub(crate) use self::strip::TabStrip;
use crate::actions::{OpenChanges, TogglePreview};
use crate::drag::{DraggedFile, DraggedTab, DraggedTabGroup, TabChip};
use crate::group::{Entry, GroupId};
use crate::group_actions::SplitRight;
use crate::keybindings::with_shortcut;
use crate::workspace::{TabKey, Workspace, file_name, is_dirty, is_markdown};
use vireo_ui::list::TabItem;
use vireo_ui::menu::ContextMenuExt as _;

pub(crate) const HEIGHT: f32 = 34.0;

/// How much of a tab stays when it is picked up: the strip shows where it
/// came from.
const PICKED_UP_OPACITY: f32 = 0.4;

/// The width of the soft glow around the bar that marks where a drop lands.
const BAR_GLOW: f32 = 6.0;

/// How a tab looks beyond what its file gives it.
#[derive(Clone, Copy)]
struct Styling {
    /// Picked together with other tabs.
    marked: bool,
    /// Being dragged.
    picked_up: bool,
    /// The color of the tab group the tab is in.
    underline: Option<Hsla>,
    /// How wide the tab was when last drawn.
    width: Option<Pixels>,
}

/// A tab of an editor, with what its label and look depend on.
struct Tab {
    group: GroupId,
    index: usize,
    key: TabKey,
    /// What a drag of the tab carries.
    carried: Vec<TabKey>,
    editor: Entity<EditorView>,
    path: Option<PathBuf>,
    hint: Option<SharedString>,
    is_active: bool,
    dirty: bool,
    styling: Styling,
}

/// What the tab of the settings editor, which has no file, depends on.
struct SettingsTab {
    group: GroupId,
    index: usize,
    carried: Vec<TabKey>,
    is_active: bool,
    styling: Styling,
}

/// What a strip draws, in order, and what each of it is.
struct Children {
    elements: Vec<AnyElement>,
    kinds: Vec<Kind>,
}

/// The labels of the tab groups and the tabs of `group`, in strip order.
fn strip_children(
    workspace: &Workspace,
    group: GroupId,
    dark: bool,
    cx: &mut Context<Workspace>,
) -> Children {
    let mut children = Children {
        elements: Vec::new(),
        kinds: Vec::new(),
    };
    let Some(data) = workspace.group(group) else {
        return children;
    };
    let strip = workspace.tab_strip(group);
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
    for entry in data.tab_groups.entries() {
        match entry {
            Entry::Label(id) => {
                let (Some(tab_group), Some(span)) =
                    (data.tab_groups.get(id), data.tab_groups.span(id))
                else {
                    continue;
                };
                let color = palette::color(tab_group.color, dark);
                let label = Label {
                    group,
                    id,
                    name: SharedString::from(tab_group.name.clone()),
                    color,
                    ink: palette::ink_on(color),
                    collapsed: tab_group.collapsed,
                    count: span.len(),
                    input: workspace.tab_group_input(group, id).cloned(),
                    width: strip.and_then(|strip| strip.label_width(id)),
                };
                children.elements.push(label.render(cx));
                children.kinds.push(Kind::Label {
                    group: id,
                    tabs: span,
                });
            }
            Entry::Tab(index) => {
                let key = data.tabs[index];
                let tab_group = data.tab_groups.of(index);
                let styling = Styling {
                    marked: workspace.is_marked(key),
                    picked_up: workspace.is_picked_up(key),
                    underline: tab_group
                        .and_then(|id| data.tab_groups.get(id))
                        .map(|tab_group| palette::color(tab_group.color, dark)),
                    width: strip.and_then(|strip| strip.tab_width(index)),
                };
                let is_active = index == data.active;
                let carried = workspace.drag_keys(key);
                let element = match &editors[index] {
                    Some(editor) => render_tab(
                        Tab {
                            group,
                            index,
                            key,
                            carried,
                            dirty: is_dirty(editor, cx),
                            path: paths[index].clone(),
                            hint: hints[index].clone(),
                            is_active,
                            editor: editor.clone(),
                            styling,
                        },
                        cx,
                    )
                    .into_any_element(),
                    None => render_settings_tab(
                        SettingsTab {
                            group,
                            index,
                            carried,
                            is_active,
                            styling,
                        },
                        cx,
                    )
                    .into_any_element(),
                };
                children.elements.push(element);
                children.kinds.push(Kind::Tab {
                    index,
                    group: tab_group,
                });
            }
        }
    }
    children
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
    let dark = theme.is_dark();
    let Children { elements, kinds } = strip_children(workspace, group, dark, cx);
    let strip = workspace.tab_strip(group);
    if let Some(strip) = strip {
        strip.set_layout(kinds, data.tabs.len());
        strip.clamp();
        if strip.reveal(data.active) | strip.autoscroll() {
            cx.notify();
        }
    }
    let bar = strip.and_then(TabStrip::bar).map(|(x, join)| {
        let color = join
            .and_then(|id| data.tab_groups.get(id))
            .map_or(theme.primary, |tab_group| {
                palette::color(tab_group.color, dark)
            });
        drop_bar(x, color)
    });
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
        .child(strip_row(strip, elements, group, &theme, cx))
        .child(toolbar)
        .children(bar)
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

/// The scrolling row of tabs, which takes the drops of tabs and tab groups.
fn strip_row(
    strip: Option<&TabStrip>,
    children: Vec<AnyElement>,
    group: GroupId,
    theme: &Theme,
    cx: &mut Context<Workspace>,
) -> impl IntoElement + use<> {
    h_flex()
        .id(("tab-strip", group.get()))
        .flex_1()
        .min_w_0()
        .h_full()
        .overflow_x_scroll()
        .when_some(strip, |el, strip| el.track_scroll(strip.scroll()))
        .children(children)
        .child(strip_end(group, theme, cx))
        .on_drag_move::<DraggedTab>(cx.listener(
            move |this, event: &DragMoveEvent<DraggedTab>, _, cx| {
                let tab = event.drag(cx).clone();
                let position = event.event.position;
                this.drag_tab_over_strip(&tab, group, event.bounds, position, cx);
            },
        ))
        .on_drag_move::<DraggedTabGroup>(cx.listener(
            move |this, event: &DragMoveEvent<DraggedTabGroup>, _, cx| {
                let dragged = event.drag(cx).clone();
                let position = event.event.position;
                this.drag_tab_group_over_strip(&dragged, group, event.bounds, position, cx);
            },
        ))
        .on_drop(cx.listener(move |this, tab: &DraggedTab, window, cx| {
            this.drop_tab_on_strip(tab, group, window, cx);
        }))
        .on_drop(
            cx.listener(move |this, dragged: &DraggedTabGroup, window, cx| {
                this.drop_tab_group_on_strip(dragged, group, window, cx);
            }),
        )
}

/// The bar that shows where a dragged tab or tab group would land, `x`
/// pixels from the strip's left edge: a line with rounded ends in a soft
/// glow of the same color.
fn drop_bar(x: f32, color: Hsla) -> impl IntoElement {
    div()
        .absolute()
        .top(px(3.0))
        .bottom(px(3.0))
        .left(px(x - BAR_GLOW / 2.0))
        .w(px(BAR_GLOW))
        .flex()
        .justify_center()
        .rounded_full()
        .bg(color.opacity(0.22))
        .child(div().h_full().w(px(2.0)).rounded_full().bg(color))
}

/// The empty stretch after the last tab, where a file dropped opens in the
/// group.
fn strip_end(group: GroupId, theme: &Theme, cx: &mut Context<Workspace>) -> impl IntoElement {
    let highlight = theme.list_active.opacity(0.5);
    div()
        .id(("tab-strip-end", group.get()))
        .flex_1()
        .min_w(px(0.0))
        .h_full()
        .border_b_1()
        .border_color(theme.border)
        .drag_over::<DraggedFile>(move |style, _, _, _| style.bg(highlight))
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

/// What a click on a tab does: with the secondary modifier it picks the tab
/// along with others, else it shows the tab alone.
fn click_tab(
    group: GroupId,
    index: usize,
    key: TabKey,
) -> impl Fn(&mut Workspace, &ClickEvent, &mut Window, &mut Context<Workspace>) + 'static {
    move |this, event, window, cx| {
        if !event.standard_click() {
            return;
        }
        if event.modifiers().secondary(cx) {
            this.toggle_mark(group, key, cx);
        } else {
            this.clear_marks(cx);
            this.activate_tab(group, index, window, cx);
        }
    }
}

fn render_tab(tab: Tab, cx: &mut Context<Workspace>) -> impl IntoElement + use<> {
    let Tab {
        group,
        index,
        key,
        carried,
        editor,
        path,
        hint,
        is_active,
        dirty,
        styling,
    } = tab;
    let name = file_name(path.as_deref());
    let close_editor = editor.clone();
    let label = name.clone();
    let menu = TabMenu {
        workspace: cx.entity().downgrade(),
        editor,
        path,
        key,
    };
    let click = click_tab(group, index, key);

    TabItem::new((SharedString::from(format!("tab-{}", group.get())), index))
        .label(name)
        .hint(hint)
        .selected(is_active)
        .dirty(dirty)
        .map(|tab| apply(tab, styling))
        .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
            click(this, event, window, cx);
        }))
        .on_close(cx.listener(move |this, (), window, cx| {
            this.close_item(&close_editor, window, cx);
        }))
        .on_drag(
            DraggedTab {
                group,
                key,
                keys: carried,
                label,
                width: styling.width,
            },
            drag_chip(cx),
        )
        .context_menu(move |_, cx| menu.build(cx))
}

/// The tab of the settings editor.
fn render_settings_tab(tab: SettingsTab, cx: &mut Context<Workspace>) -> impl IntoElement + use<> {
    let SettingsTab {
        group,
        index,
        carried,
        is_active,
        styling,
    } = tab;
    let label = SharedString::from("Settings");
    let click = click_tab(group, index, TabKey::Settings);
    TabItem::new(("settings-tab", group.get()))
        .label(label.clone())
        .selected(is_active)
        .map(|tab| apply(tab, styling))
        .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
            click(this, event, window, cx);
        }))
        .on_close(cx.listener(|this, (), window, cx| this.close_settings(window, cx)))
        .on_drag(
            DraggedTab {
                group,
                key: TabKey::Settings,
                keys: carried,
                label,
                width: styling.width,
            },
            drag_chip(cx),
        )
}

/// Gives a tab the looks of a [`Styling`].
fn apply(tab: TabItem, styling: Styling) -> TabItem {
    tab.marked(styling.marked)
        .underline(styling.underline)
        .when(styling.picked_up, |tab| tab.opacity(PICKED_UP_OPACITY))
}

/// Makes the preview that follows the pointer while a tab is dragged, and
/// notes which tab it is so the strip can dim it where it is.
fn drag_chip(
    cx: &mut Context<Workspace>,
) -> impl Fn(
    &DraggedTab,
    vireo_ui::gpui::Point<Pixels>,
    &mut Window,
    &mut vireo_ui::gpui::App,
) -> Entity<TabChip>
+ 'static {
    let workspace = cx.entity().downgrade();
    move |tab, _, _, cx| {
        let key = tab.key;
        let _ = workspace.update(cx, |this, cx| this.pick_up_tab(key, cx));
        cx.new(|_| TabChip::new(tab))
    }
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
