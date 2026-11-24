//! A folder of the recent list as the welcome page draws it: its icon, name
//! and branch, the shortened path below, and at the end when it was opened,
//! which gives way to a pin and a remove button under the pointer.

use std::path::PathBuf;

use vireo_ui::form::IconButton;
use vireo_ui::gpui::assets::IconName;
use vireo_ui::gpui::component::{ActiveTheme as _, Icon, Sizable as _, h_flex, v_flex};
use vireo_ui::gpui::prelude::FluentBuilder as _;
use vireo_ui::gpui::{
    AnyElement, Context, Div, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _,
    SharedString, StatefulInteractiveElement as _, Styled, div, px,
};

use super::tile;
use crate::file_icons;
use crate::workspace::Workspace;
use crate::workspace::recent::Folder;
use vireo_ui::zoom::zoomed;

/// Height of a row.
const HEIGHT: f32 = 52.0;

/// The texts of a row that depend on the clock and the home folder.
pub(super) struct Words {
    pub path: String,
    pub when: Option<String>,
}

/// Where the keyboard is and how much room there is.
#[derive(Clone, Copy)]
pub(super) struct Place {
    pub index: usize,
    pub selected: bool,
    pub compact: bool,
}

/// The row of `folder`.
pub(super) fn render(
    place: Place,
    folder: &Folder,
    words: &Words,
    cx: &mut Context<Workspace>,
) -> AnyElement {
    let theme = cx.theme();
    let (hover, active, radius) = (theme.list_hover, theme.list_active, theme.radius);
    let group = SharedString::from(format!("recent-{}", place.index));
    // The icon the folder has in the tree, in the accent of the page; a workspace has its own.
    let name = folder.path.file_name().and_then(|name| name.to_str());
    let icon = if folder.is_workspace() {
        Icon::new(IconName::Layers)
    } else {
        file_icons::folder(name.unwrap_or_default(), false, cx).glyph()
    };
    let open = folder.path.clone();
    div()
        .id(("recent", place.index))
        .group(group.clone())
        .flex()
        .items_center()
        .gap_3()
        .h(zoomed(HEIGHT))
        .px_2()
        .rounded(radius)
        .cursor_pointer()
        .when(place.selected, |el| el.bg(active))
        .hover(move |style| style.bg(hover))
        .active(move |style| style.bg(active))
        .on_click(cx.listener(move |this, _, window, cx| {
            this.open_chosen_folder(&open, window, cx);
        }))
        .child(tile(icon, folder.pinned, cx))
        .child(labels(folder, words, cx))
        .child(end(place, folder, words, &group, cx))
        .into_any_element()
}

/// The name with its branch, and the path under it.
fn labels(folder: &Folder, words: &Words, cx: &Context<Workspace>) -> impl IntoElement + use<> {
    let theme = cx.theme();
    let muted = theme.muted_foreground;
    let name = if folder.is_workspace() {
        crate::workspace_file::name_of(&folder.path)
    } else {
        folder.path.file_name().map_or_else(
            || folder.path.display().to_string(),
            |name| name.to_string_lossy().into_owned(),
        )
    };
    // A folder says which branch it is on, a workspace that it is one.
    let pill = |icon: IconName, text: String| {
        h_flex()
            .flex_none()
            .max_w(zoomed(160.0))
            .items_center()
            .gap_1()
            .px(px(6.0))
            .py(px(1.0))
            .rounded_full()
            .bg(theme.foreground.opacity(0.06))
            .text_size(zoomed(11.0))
            .text_color(muted)
            .child(Icon::new(icon).with_size(zoomed(11.0)))
            .child(div().truncate().child(text))
    };
    let branch = if folder.is_workspace() {
        Some(pill(IconName::Layers, "Workspace".to_owned()))
    } else {
        folder
            .branch
            .clone()
            .map(|branch| pill(IconName::GitBranch, branch))
    };
    v_flex()
        .flex_1()
        .min_w_0()
        .gap(px(1.0))
        .child(
            h_flex()
                .items_center()
                .gap_2()
                .min_w_0()
                .child(
                    div()
                        .min_w_0()
                        .text_size(zoomed(13.0))
                        .font_weight(FontWeight::MEDIUM)
                        .truncate()
                        .child(name),
                )
                .children(branch),
        )
        .child(
            div()
                .text_size(zoomed(11.5))
                .text_color(muted)
                .truncate()
                .child(words.path.clone()),
        )
}

/// A slot at the end of the row that holds one of the two things it shows.
fn slot() -> Div {
    div()
        .absolute()
        .top_0()
        .bottom_0()
        .right_0()
        .flex()
        .items_center()
}

/// At rest the end shows when the folder was opened; under the pointer, or on
/// the folder the keyboard is on, it shows what can be done with it.
fn end(
    place: Place,
    folder: &Folder,
    words: &Words,
    group: &SharedString,
    cx: &mut Context<Workspace>,
) -> impl IntoElement + use<> {
    let theme = cx.theme();
    let (muted, primary) = (theme.muted_foreground, theme.primary);
    let pinned = folder.pinned;
    let (pin_path, forget_path): (PathBuf, PathBuf) = (folder.path.clone(), folder.path.clone());
    let at_rest = slot()
        .gap_1p5()
        .when(place.selected, Styled::invisible)
        .group_hover(group.clone(), Styled::invisible)
        .when(pinned, |el| {
            el.child(
                Icon::new(IconName::Pin)
                    .with_size(zoomed(12.0))
                    .text_color(primary),
            )
        })
        .when_some(words.when.clone(), |el, when| {
            el.child(div().text_size(zoomed(11.5)).text_color(muted).child(when))
        });
    let pin = IconButton::new(
        ("recent-pin", place.index),
        if pinned {
            IconName::PinOff
        } else {
            IconName::Pin
        },
    )
    .row()
    .tooltip(if pinned { "Unpin" } else { "Pin to the top" })
    .on_click(cx.listener(move |this, _, _, cx| {
        // The row under the button must not take the click as its own.
        cx.stop_propagation();
        this.pin_recent_folder(&pin_path, !pinned, cx);
    }));
    let forget = IconButton::new(("recent-forget", place.index), IconName::X)
        .row()
        .tooltip("Remove from the list")
        .on_click(cx.listener(move |this, _, _, cx| {
            cx.stop_propagation();
            this.forget_recent_folder(&forget_path, cx);
        }));
    let buttons = slot()
        .gap_1()
        .when(!place.selected, Styled::invisible)
        .group_hover(group.clone(), Styled::visible)
        .child(pin)
        .child(forget);
    div()
        .relative()
        .flex_none()
        .h_full()
        .w(zoomed(if place.compact { 72.0 } else { 104.0 }))
        .child(at_rest)
        .child(buttons)
}
