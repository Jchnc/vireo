//! Drawing the editor area: the groups with their tabs, the dividers
//! between them and the highlight of where a drag would drop.

use vireo_editor_view::EditorView;
use vireo_ui::ActiveVireoTheme as _;
use vireo_ui::gpui::component::{ActiveTheme as _, Theme, h_flex, v_flex};
use vireo_ui::gpui::prelude::FluentBuilder as _;
use vireo_ui::gpui::{
    AnyElement, Context, CursorStyle, DragMoveEvent, Entity, ExternalPaths, FontWeight,
    InteractiveElement as _, IntoElement, MouseButton, MouseDownEvent, MouseMoveEvent,
    ParentElement as _, SharedString, Styled, Window, canvas, div, relative,
};

use super::dnd::Payload;
use super::env_values;
use super::groups::{Divider, DropTarget, Spot, TabKey};
use super::{Workspace, is_markdown, open_on_double_click};
use vireo_ui::{Edge, Press, ResizeHandle};

use crate::actions::GoToFile;
use crate::breadcrumbs::Trailing;
use crate::drag::{DraggedFile, DraggedTab};
use crate::group::{Axis, Group, GroupId, Node, Side, Split, Zone};
use crate::keybindings::shortcut;
use crate::settings::{self, TabPosition};
use crate::{breadcrumbs, explain_panel, markdown_preview, tab_bar};
use vireo_ui::zoom::zoomed;

/// How wide the button that points a note at a file is, for the breadcrumbs to leave room for
/// it beside the one that opens the preview.
const REFERENCE_WIDTH: f32 = 96.0;
/// The most of a group's width that the panel explaining a diagnostic may take.
const EXPLAIN_MAX_SHARE: f32 = 0.5;

impl Workspace {
    /// The editor area, `width` pixels wide.
    pub(super) fn render_area(&mut self, width: f32, cx: &mut Context<Self>) -> AnyElement {
        if !cx.has_active_drag() {
            self.area.end_drag();
            self.hide_path_drop(cx);
        }
        self.area.sync_strips();
        let this = &*self;
        // A visit of the welcome page covers the groups, which are not drawn but stay as they are.
        if this.is_visiting_welcome() {
            return this.render_empty(width, cx).into_any_element();
        }
        render_node(this, this.area.groups.root(), &[], width, cx)
    }

    /// Follows the pointer while a divider between groups is dragged.
    pub(super) fn resize_groups(
        &mut self,
        event: &MouseMoveEvent,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(divider) = self.area.divider.clone() else {
            return;
        };
        if !event.dragging() {
            self.area.divider = None;
            self.save_session(cx);
            cx.notify();
            return;
        }
        let Some(bounds) = self.area.measured.get(&Spot::Split(divider.split.clone())) else {
            return;
        };
        let (origin, total, pointer) = if divider.horizontal {
            (bounds.origin.x, bounds.size.width, event.position.x)
        } else {
            (bounds.origin.y, bounds.size.height, event.position.y)
        };
        self.area.groups.resize(
            &divider.split,
            divider.index,
            (pointer - origin).as_f32(),
            total.as_f32(),
        );
        cx.notify();
    }
}

fn render_node(
    workspace: &Workspace,
    node: &Node<TabKey>,
    path: &[usize],
    width: f32,
    cx: &mut Context<Workspace>,
) -> AnyElement {
    match node {
        Node::Group(group) => render_group(workspace, group, width, cx),
        Node::Split(split) => render_split(workspace, split, path, width, cx),
    }
}

/// A branch: its children side by side or stacked, with a divider to drag
/// between each two.
fn render_split(
    workspace: &Workspace,
    split: &Split<TabKey>,
    path: &[usize],
    width: f32,
    cx: &mut Context<Workspace>,
) -> AnyElement {
    let horizontal = split.axis == Axis::Horizontal;
    let fractions = split.fractions();
    let theme = cx.theme().clone();
    let measured = workspace.area.measured.clone();
    let spot = Spot::Split(path.to_vec());
    let dragged = workspace
        .area
        .divider
        .as_ref()
        .filter(|divider| divider.split == path)
        .map(|divider| divider.index);
    let children: Vec<_> = split
        .children
        .iter()
        .enumerate()
        .map(|(index, child)| {
            let fraction = fractions[index];
            let mut at = path.to_vec();
            at.push(index);
            let child_width = if horizontal { width * fraction } else { width };
            let node = render_node(workspace, &child.node, &at, child_width, cx);
            let divider = (index > 0).then(|| {
                render_divider(
                    path,
                    index - 1,
                    horizontal,
                    dragged == Some(index - 1),
                    &theme,
                    cx,
                )
            });
            div()
                .relative()
                .flex_none()
                .min_w_0()
                .min_h_0()
                .when(horizontal, |el| el.w(relative(fraction)).h_full())
                .when(!horizontal, |el| el.h(relative(fraction)).w_full())
                .when(index > 0 && horizontal, Styled::border_l_1)
                .when(index > 0 && !horizontal, Styled::border_t_1)
                .border_color(theme.border)
                .child(node)
                .children(divider)
        })
        .collect();
    div()
        .relative()
        .flex()
        .size_full()
        .when(!horizontal, Styled::flex_col)
        .child(
            canvas(
                move |bounds, _, _| measured.set(spot, bounds),
                |_, (), _, _| {},
            )
            .absolute()
            .size_full(),
        )
        .children(children)
        .into_any_element()
}

/// The grab area between two children of a branch, which resizes them when
/// dragged and gives them equal room when double clicked.
fn render_divider(
    split: &[usize],
    index: usize,
    horizontal: bool,
    active: bool,
    theme: &Theme,
    cx: &mut Context<Workspace>,
) -> AnyElement {
    let name = SharedString::from(format!("divider-{split:?}-{index}"));
    let ring = theme.ring;
    let split = split.to_vec();
    let line = div()
        .when(horizontal, |el| el.mx_auto().w(zoomed(2.0)).h_full())
        .when(!horizontal, |el| el.my_auto().h(zoomed(2.0)).w_full())
        .when(active, |el| el.bg(ring))
        .group_hover(name.clone(), move |style| style.bg(ring.opacity(0.7)));
    div()
        .id(name.clone())
        .group(name)
        .absolute()
        .when(horizontal, |el| {
            el.top_0()
                .bottom_0()
                .left(zoomed(-3.0))
                .w(zoomed(6.0))
                .cursor(CursorStyle::ResizeLeftRight)
        })
        .when(!horizontal, |el| {
            el.left_0()
                .right_0()
                .top(zoomed(-3.0))
                .h(zoomed(6.0))
                .cursor(CursorStyle::ResizeUpDown)
        })
        .child(line)
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                if event.click_count >= 2 {
                    this.area.groups.equalize(&split);
                    this.save_session(cx);
                } else {
                    this.area.divider = Some(Divider {
                        split: split.clone(),
                        index,
                        horizontal,
                    });
                }
                cx.stop_propagation();
                cx.notify();
            }),
        )
        .into_any_element()
}

/// One group: its tabs, as a strip over its body or as a list beside it.
fn render_group(
    workspace: &Workspace,
    group: &Group<TabKey>,
    width: f32,
    cx: &mut Context<Workspace>,
) -> AnyElement {
    let id = group.id;
    // A lone, empty group is the welcome page, which needs no tabs.
    let welcome = group.tabs.is_empty() && workspace.group_count() == 1;
    let listed = !welcome && settings::tab_position(cx) == TabPosition::Side;
    let list_width = if listed {
        workspace.tab_list_width()
    } else {
        0.0
    };
    let strip = (!welcome && !listed).then(|| tab_bar::render(workspace, id, cx));
    let list = listed.then(|| tab_bar::render_list(workspace, id, list_width, cx));
    let body = render_body(workspace, group, width - list_width, cx);
    let column = v_flex()
        .id(("group-column", id.get()))
        .flex_1()
        .min_w_0()
        .h_full()
        .children(strip)
        .child(body);
    h_flex()
        .id(("group", id.get()))
        .size_full()
        .min_w_0()
        .overflow_hidden()
        // The pointer going down anywhere in the group, whatever takes the
        // click, makes it the focused one.
        .capture_any_mouse_down(cx.listener(move |this, _, window, cx| {
            this.pointer_focus(id, window, cx);
        }))
        .children(list)
        .child(column)
        .into_any_element()
}

/// What a group shows below its tabs, and where a drag can drop on it.
fn render_body(
    workspace: &Workspace,
    group: &Group<TabKey>,
    width: f32,
    cx: &mut Context<Workspace>,
) -> AnyElement {
    let id = group.id;
    let focused = workspace.focused_group() == id;
    let theme = cx.theme().clone();
    let content = match group.active_tab() {
        Some(TabKey::Settings) => workspace
            .settings_view()
            .map(|view| view.clone().into_any_element()),
        Some(TabKey::Commits) => workspace
            .commit_graph_view()
            .map(|view| view.clone().into_any_element()),
        Some(TabKey::Shortcuts) => workspace
            .shortcuts_view()
            .map(|view| view.clone().into_any_element()),
        Some(key @ TabKey::Scratch(_)) => workspace.scratch_body(*key),
        Some(key @ TabKey::Request(_)) => workspace.request_body(*key),
        Some(key @ TabKey::Browser(_)) => workspace
            .browser_for(*key)
            .map(|view| view.clone().into_any_element()),
        Some(key) => workspace
            .editor_for(*key)
            .cloned()
            .map(|editor| render_editor(workspace, &editor, focused, width, cx)),
        None => None,
    }
    .unwrap_or_else(|| {
        if workspace.group_count() > 1 {
            render_placeholder(id, cx)
        } else {
            workspace.render_empty(width, cx).into_any_element()
        }
    });
    let measured = workspace.area.measured.clone();
    let overlay = workspace
        .area
        .drop
        .filter(|drop| drop.group == id && cx.has_active_drag())
        .map(|drop| render_drop_zone(drop, &theme));
    div()
        .id(("group-body", id.get()))
        .relative()
        .flex_1()
        .min_h_0()
        .w_full()
        .child(content)
        .child(
            canvas(
                move |bounds, _, _| measured.set(Spot::Group(id), bounds),
                |_, (), _, _| {},
            )
            .absolute()
            .size_full(),
        )
        .children(overlay)
        .on_drag_move::<DraggedTab>(cx.listener(
            move |this, event: &DragMoveEvent<DraggedTab>, _, cx| {
                let copy = event.event.modifiers.alt;
                if copy {
                    this.menu_bar_alt_used(cx);
                }
                let payload = this.tab_payload(event.drag(cx), id, copy);
                this.drag_over_group(id, event.bounds, event.event.position, payload, cx);
            },
        ))
        .on_drag_move::<DraggedFile>(cx.listener(
            move |this, event: &DragMoveEvent<DraggedFile>, window, cx| {
                this.drag_file_over_group(id, event, window, cx);
            },
        ))
        .on_drag_move::<ExternalPaths>(cx.listener(
            move |this, event: &DragMoveEvent<ExternalPaths>, _, cx| {
                let position = event.event.position;
                this.drag_over_group(id, event.bounds, position, Payload::Files, cx);
            },
        ))
        .on_drop(cx.listener(move |this, tab: &DraggedTab, window, cx| {
            this.drop_tab_on_group(tab, id, window, cx);
        }))
        .on_drop(cx.listener(move |this, file: &DraggedFile, window, cx| {
            this.drop_file_on_group(file, id, window, cx);
        }))
        .on_drop(cx.listener(move |this, paths: &ExternalPaths, window, cx| {
            let files = this.open_dropped_folders(paths.paths(), window, cx);
            this.drop_files_on_group(files, id, window, cx);
        }))
        .into_any_element()
}

/// The editor of a tab with its breadcrumbs above and, in the focused
/// group, the Markdown preview beside it; or its comparison with the last
/// commit.
fn render_editor(
    workspace: &Workspace,
    editor: &Entity<EditorView>,
    focused: bool,
    width: f32,
    cx: &mut Context<Workspace>,
) -> AnyElement {
    let diff = workspace.diff_of(editor, cx).cloned();
    // The preview shows beside the file it previews only; another tab
    // hides it until a Markdown tab is back in front.
    let previewing = focused
        && diff.is_none()
        && workspace
            .preview
            .as_ref()
            .is_some_and(|preview| preview.read(cx).source() == editor);
    // The panel that explains a diagnostic takes what it needs from the right.
    let explain_width = (focused && diff.is_none() && workspace.explain.is_some())
        .then(|| explain_panel::WIDTH.min(width * EXPLAIN_MAX_SHARE));
    let editor_width = if previewing {
        width * (1.0 - workspace.preview_share)
    } else {
        width
    } - explain_width.unwrap_or(0.0);
    // What sits at the end of the bar above the file: the way to the
    // Markdown preview, or the pill that shows the values of a `.env` file.
    let trailing = diff.is_none().then(|| {
        if is_markdown(editor, cx) {
            let toggle =
                markdown_preview::toggle::button(editor.entity_id().as_u64(), previewing, cx);
            // A note or an idea of the scratchpad has the way to point at a file beside it.
            Some(match Workspace::reference_button(editor, cx) {
                Some(reference) => Trailing {
                    element: h_flex()
                        .gap_1()
                        .child(reference)
                        .child(toggle)
                        .into_any_element(),
                    width: REFERENCE_WIDTH + markdown_preview::toggle::WIDTH + 4.0,
                },
                None => Trailing {
                    element: toggle,
                    width: markdown_preview::toggle::WIDTH,
                },
            })
        } else {
            env_values::pill(workspace, editor, cx).map(|element| Trailing {
                element,
                width: env_values::WIDTH,
            })
        }
    });
    let crumbs = diff
        .is_none()
        .then(|| {
            breadcrumbs::render(
                workspace,
                editor,
                focused,
                editor_width,
                trailing.flatten(),
                cx,
            )
        })
        .flatten();
    let references = diff
        .is_none()
        .then(|| workspace.note_references_bar(editor, cx))
        .flatten();
    let preview = previewing.then(|| render_preview(workspace, cx)).flatten();
    h_flex()
        .size_full()
        .items_stretch()
        .map(|el| match diff {
            Some(diff) => el.child(div().flex_1().min_w_0().h_full().child(diff)),
            None => el
                .child(
                    v_flex()
                        .relative()
                        .flex_1()
                        .min_w_0()
                        .h_full()
                        .children(crumbs)
                        .children(references)
                        .child(div().flex_1().min_h_0().child(editor.clone())),
                )
                .children(preview)
                .children(explain_width.and_then(|width| render_explanation(workspace, width, cx))),
        })
        .into_any_element()
}

/// The panel that explains a diagnostic, `width` pixels wide.
fn render_explanation(
    workspace: &Workspace,
    width: f32,
    cx: &mut Context<Workspace>,
) -> Option<AnyElement> {
    let panel = workspace.explain.as_ref()?.panel.clone();
    let border = cx.theme().border;
    Some(
        div()
            .flex_none()
            .w(zoomed(width))
            .h_full()
            .border_l_1()
            .border_color(border)
            .child(panel)
            .into_any_element(),
    )
}

/// The Markdown preview with the edge that resizes it.
fn render_preview(workspace: &Workspace, cx: &mut Context<Workspace>) -> Option<AnyElement> {
    let preview = workspace.preview.clone()?;
    let border = cx.theme().border;
    Some(
        div()
            .relative()
            .flex_none()
            .w(relative(workspace.preview_share))
            .min_w_0()
            .h_full()
            .border_l_1()
            .border_color(border)
            .child(preview)
            .child(
                ResizeHandle::new("preview-resize", Edge::Left)
                    .active(workspace.preview_resizing)
                    .on_press(cx.listener(|this, press: &Press, _, cx| {
                        this.press_preview_edge(*press, cx);
                    })),
            )
            .into_any_element(),
    )
}

/// What a group with no tab shows while others hold files; a double click
/// on its empty space opens a new Untitled file in it.
fn render_placeholder(group: GroupId, cx: &mut Context<Workspace>) -> AnyElement {
    let theme = cx.theme().clone();
    let hint = shortcut(&GoToFile, cx).map_or_else(
        || "Open a file, or drag a tab here".to_owned(),
        |keys| format!("Open a file with {keys}, or drag a tab here"),
    );
    let space = div()
        .id(("group-placeholder", group.get()))
        .size_full()
        .flex()
        .items_center()
        .justify_center()
        .bg(vireo_ui::color(cx.vireo_theme().colors.editor_background))
        .text_size(zoomed(12.5))
        .text_color(theme.muted_foreground)
        .child(div().block_mouse_except_scroll().child(hint));
    open_on_double_click(space, group, cx).into_any_element()
}

/// What a drop in `zone` does, as the label of its highlight; `copy` when
/// the tab dragged is shown there as well and stays where it is.
fn zone_label(zone: Zone, files: bool, copy: bool) -> &'static str {
    match zone {
        Zone::Center if files => "Open Here",
        Zone::Center if copy => "Copy Here",
        Zone::Center => "Move Here",
        Zone::Edge(Side::Left) if copy => "Copy to the Left",
        Zone::Edge(Side::Right) if copy => "Copy to the Right",
        Zone::Edge(Side::Top) if copy => "Copy Above",
        Zone::Edge(Side::Bottom) if copy => "Copy Below",
        Zone::Edge(Side::Left) => "Split Left",
        Zone::Edge(Side::Right) => "Split Right",
        Zone::Edge(Side::Top) => "Split Up",
        Zone::Edge(Side::Bottom) => "Split Down",
    }
}

/// How far the highlight of a drop is inset from the edges of what it fills.
const ZONE_INSET: f32 = 8.0;

/// The highlight over the part of a group a drop would fill, with a label
/// that says what the drop would do.
fn render_drop_zone(drop: DropTarget, theme: &Theme) -> AnyElement {
    let (x, y, width, height) = drop.zone.bounds(1.0, 1.0);
    let accent = theme.primary;
    div()
        .absolute()
        .left(relative(x))
        .top(relative(y))
        .w(relative(width))
        .h(relative(height))
        .child(
            div()
                .absolute()
                .inset(zoomed(ZONE_INSET))
                .flex()
                .items_center()
                .justify_center()
                .rounded(zoomed(ZONE_INSET))
                .bg(accent.opacity(0.14))
                .border_1()
                .border_color(accent.opacity(0.85))
                .child(
                    div()
                        .px_3()
                        .py_1()
                        .rounded_full()
                        .bg(accent)
                        .text_color(theme.primary_foreground)
                        .text_size(zoomed(12.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .shadow_md()
                        .child(zone_label(drop.zone, drop.files, drop.copy)),
                ),
        )
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_zone_says_what_dropping_in_it_does() {
        assert_eq!(zone_label(Zone::Center, false, false), "Move Here");
        assert_eq!(zone_label(Zone::Center, true, false), "Open Here");
        assert_eq!(
            zone_label(Zone::Edge(Side::Right), false, false),
            "Split Right"
        );
        assert_eq!(
            zone_label(Zone::Edge(Side::Bottom), true, false),
            "Split Down"
        );
        assert_eq!(
            zone_label(Zone::Edge(Side::Left), false, false),
            "Split Left"
        );
        assert_eq!(zone_label(Zone::Edge(Side::Top), false, false), "Split Up");
        // With Alt held the tab is copied.
        assert_eq!(zone_label(Zone::Center, false, true), "Copy Here");
        assert_eq!(
            zone_label(Zone::Edge(Side::Right), false, true),
            "Copy to the Right"
        );
    }
}
