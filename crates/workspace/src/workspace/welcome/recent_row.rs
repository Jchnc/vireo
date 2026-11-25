//! A folder of the recent list as the welcome page draws it: its initial in
//! a soft square, its name and branch, the shortened path below, and at the
//! end when it was opened, which gives way to a pin and a remove button under
//! the pointer. A thin bar of the accent marks the row the pointer or the
//! keyboard is on.

use std::path::PathBuf;

use vireo_ui::form::IconButton;
use vireo_ui::gpui::assets::IconName;
use vireo_ui::gpui::component::{ActiveTheme as _, Icon, Sizable as _, h_flex, v_flex};
use vireo_ui::gpui::prelude::FluentBuilder as _;
use vireo_ui::gpui::{
    AnyElement, Context, Div, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _,
    SharedString, StatefulInteractiveElement as _, Styled, div,
};

use crate::accent::is_dark;
use crate::workspace::Workspace;
use crate::workspace::recent::Folder;
use vireo_ui::zoom::zoomed;

/// Height of a row.
const HEIGHT: f32 = 54.0;
/// Side of the square that carries the initial.
const MONOGRAM: f32 = 32.0;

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

/// The name of the folder, or its whole path when it has none, as in `C:\`; that of a
/// workspace is its file's, without the extension.
fn name_of(folder: &Folder) -> String {
    if folder.is_workspace() {
        return crate::workspace_file::name_of(&folder.path);
    }
    folder.path.file_name().map_or_else(
        || folder.path.display().to_string(),
        |name| name.to_string_lossy().into_owned(),
    )
}

/// The letter a folder is known by: the first of its name, in capitals.
fn initial(name: &str) -> String {
    name.chars()
        .find(|letter| letter.is_alphanumeric())
        .map_or_else(
            || "·".to_owned(),
            |letter| letter.to_uppercase().to_string(),
        )
}

/// The row of `folder`.
pub(super) fn render(
    place: Place,
    folder: &Folder,
    words: &Words,
    cx: &mut Context<Workspace>,
) -> AnyElement {
    let theme = cx.theme();
    let (hover, active, radius, primary) = (
        theme.list_hover,
        theme.list_active,
        theme.radius,
        theme.primary,
    );
    let group = SharedString::from(format!("recent-{}", place.index));
    let open = folder.path.clone();
    let marker = div()
        .absolute()
        .left_0()
        .top(zoomed(HEIGHT / 2.0 - 9.0))
        .h(zoomed(18.0))
        .w(zoomed(2.0))
        .rounded_full()
        .bg(primary)
        .when(!place.selected, Styled::invisible)
        .group_hover(group.clone(), Styled::visible);
    div()
        .id(("recent", place.index))
        .group(group.clone())
        .relative()
        .flex()
        .items_center()
        .gap_3()
        .h(zoomed(HEIGHT))
        .px_3()
        .rounded(radius)
        .cursor_pointer()
        .when(place.selected, |el| el.bg(active))
        .hover(move |style| style.bg(hover))
        .active(move |style| style.bg(active))
        .on_click(cx.listener(move |this, _, window, cx| {
            this.open_chosen_folder(&open, window, cx);
        }))
        .child(marker)
        .child(monogram(folder, cx))
        .child(labels(folder, words, cx))
        .child(end(place, folder, words, &group, cx))
        .into_any_element()
}

/// The initial of the folder in a soft square, in the accent once pinned; a workspace has
/// the layers glyph in place of one.
fn monogram(folder: &Folder, cx: &Context<Workspace>) -> impl IntoElement + use<> {
    let theme = cx.theme();
    let (fill, ink) = if folder.pinned {
        (theme.primary.opacity(0.15), theme.primary)
    } else {
        (theme.foreground.opacity(0.06), theme.muted_foreground)
    };
    div()
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(zoomed(MONOGRAM))
        .rounded(theme.radius_lg)
        .bg(fill)
        .text_color(ink)
        .text_size(zoomed(14.0))
        .font_weight(FontWeight::SEMIBOLD)
        .child(if folder.is_workspace() {
            Icon::new(IconName::Layers)
                .with_size(zoomed(16.0))
                .into_any_element()
        } else {
            initial(&name_of(folder)).into_any_element()
        })
}

/// The name with its branch, and the path under it.
fn labels(folder: &Folder, words: &Words, cx: &Context<Workspace>) -> impl IntoElement + use<> {
    let muted = cx.theme().muted_foreground;
    // A folder says which branch it is on, a workspace that it is one.
    let pill = |icon: IconName, text: String| {
        h_flex()
            .flex_none()
            .max_w(zoomed(150.0))
            .items_center()
            .gap_1()
            .text_size(zoomed(11.5))
            .text_color(muted)
            .child(Icon::new(icon).with_size(zoomed(11.0)))
            .child(div().truncate().child(text))
    };
    // The color the folder's window wears, as a dot after its name.
    let dot = folder
        .accent
        .map(|accent| vireo_ui::swatch::dot(7.0, accent.color(is_dark(cx))));
    let hint = if folder.is_workspace() {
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
        .gap(zoomed(2.0))
        .child(
            h_flex()
                .items_center()
                .gap_2p5()
                .min_w_0()
                .child(
                    div()
                        .min_w_0()
                        .text_size(zoomed(14.0))
                        .font_weight(FontWeight::MEDIUM)
                        .truncate()
                        .child(name_of(folder)),
                )
                .children(dot)
                .children(hint),
        )
        .child(
            div()
                .text_size(zoomed(12.0))
                .text_color(muted.opacity(0.85))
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
            el.child(
                div()
                    .text_size(zoomed(11.5))
                    .text_color(muted.opacity(0.85))
                    .child(when),
            )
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_folder_is_known_by_the_first_letter_of_its_name() {
        assert_eq!(initial("vireo"), "V");
        assert_eq!(initial("Api"), "A");
        assert_eq!(initial(".config"), "C");
        assert_eq!(initial("2048"), "2");
    }

    #[test]
    fn a_name_without_letters_gets_a_dot() {
        assert_eq!(initial("__"), "·");
        assert_eq!(initial(""), "·");
    }
}
