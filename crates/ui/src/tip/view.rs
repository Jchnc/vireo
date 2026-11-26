//! A tip as drawn: its text, which can be selected, the keys and the copy
//! button.

use gpui_kit::assets::IconName;
use gpui_kit::component::{ActiveTheme as _, h_flex, v_flex};
use gpui_kit::{
    Anchor, AnyElement, App, Bounds, Entity, FontWeight, Hsla, InteractiveElement as _,
    IntoElement as _, ParentElement as _, Pixels, SharedString, StatefulInteractiveElement as _,
    Styled as _, Window, anchored, canvas, deferred, div, font, point, px,
};

use super::Tip;
use super::state::TipState;
use crate::form::IconButton;
use crate::keys::Shortcut;
use crate::occlusion;
use crate::scrollbar::{popup_gutter, popup_scrollbar};
use crate::selectable_text::SelectableText;
use crate::theme::{ActiveVireoTheme as _, color};
use crate::zoom::zoomed;

/// The widest a tip grows before its text wraps.
const MAX_WIDTH: f32 = 360.0;
/// The tallest a tip grows before it scrolls.
const MAX_HEIGHT: f32 = 260.0;
/// Above the menus and popups a trigger may be in.
const PRIORITY: usize = 200;
/// Space between the trigger and its tip, which the pointer crosses.
const GAP: f32 = 4.0;
/// Space kept between a tip and the window's edge.
const MARGIN: f32 = 8.0;

/// A run of the tip's text, in reading order `order`.
fn text(
    order: u64,
    text: &str,
    family: SharedString,
    weight: FontWeight,
    color: Hsla,
    selection: Hsla,
) -> SelectableText {
    let mut face = font(family);
    face.weight = weight;
    SelectableText::plain(
        ("tip-text", order),
        order,
        text.to_owned(),
        face,
        color,
        selection,
    )
}

/// The tip for `tip`, hung under `trigger` or above it when the window ends
/// first.
pub(super) fn popup(
    state: &Entity<TipState>,
    tip: &Tip,
    trigger: Bounds<Pixels>,
    cx: &App,
) -> AnyElement {
    let theme = cx.theme();
    let scroll = state.read(cx).scroll();
    let selection = Hsla::from(color(cx.vireo_theme().colors.selection));
    let probe = {
        let state = state.clone();
        canvas(
            |bounds, window, cx| occlusion::report(window, cx, bounds, zoomed(6.0)),
            move |bounds, (), _, cx| {
                state.update(cx, |state, _| state.set_popup_bounds(bounds));
            },
        )
        .absolute()
        .size_full()
    };
    let mut head = h_flex()
        .gap_2()
        .items_center()
        .child(div().min_w_0().flex_1().child(text(
            0,
            &tip.label,
            if tip.monospace {
                theme.mono_font_family.clone()
            } else {
                theme.font_family.clone()
            },
            FontWeight::NORMAL,
            theme.popover_foreground,
            selection,
        )));
    if let Some(keys) = &tip.keys {
        head = head.child(Shortcut::new(keys).small());
    }
    if tip.copyable {
        head = head.child(copy_button(state, tip.copy_text(), state.read(cx).copied()));
    }
    let mut body = v_flex().gap_0p5().child(head);
    if let Some(detail) = &tip.detail {
        body = body.child(text(
            1,
            detail,
            theme.font_family.clone(),
            FontWeight::NORMAL,
            theme.muted_foreground,
            selection,
        ));
    }
    deferred(
        anchored()
            .attach(trigger, Anchor::BottomCenter)
            .anchor(Anchor::TopCenter)
            .offset(point(px(0.0), zoomed(GAP)))
            .snap_to_window_with_margin(zoomed(MARGIN))
            .child(
                div()
                    .id("tip")
                    .relative()
                    .occlude()
                    .max_w(zoomed(MAX_WIDTH))
                    .px_2()
                    .py_1()
                    .bg(theme.popover)
                    .text_color(theme.popover_foreground)
                    .border_1()
                    .border_color(theme.border)
                    .rounded(zoomed(6.0))
                    .shadow_md()
                    .cursor_text()
                    // The trigger's text style is inherited, and a status
                    // bar's does not wrap.
                    .whitespace_normal()
                    .font_weight(FontWeight::NORMAL)
                    .text_size(zoomed(12.0))
                    .line_height(zoomed(17.0))
                    .child(probe)
                    .child(popup_scrollbar("tip-bar", scroll))
                    .child(
                        div()
                            .id("tip-scroll")
                            .max_h(zoomed(MAX_HEIGHT))
                            .pr(popup_gutter(scroll))
                            .overflow_y_scroll()
                            .track_scroll(scroll)
                            .child(body),
                    ),
            ),
    )
    .with_priority(PRIORITY)
    .into_any_element()
}

/// The button that copies the whole tip.
fn copy_button(state: &Entity<TipState>, text: String, copied: bool) -> IconButton {
    let state = state.clone();
    IconButton::new(
        "tip-copy",
        if copied {
            IconName::Check
        } else {
            IconName::Copy
        },
    )
    .row()
    .on_click(move |_, _: &mut Window, cx| {
        state.update(cx, |state, cx| state.copy(text.clone(), cx));
    })
}
