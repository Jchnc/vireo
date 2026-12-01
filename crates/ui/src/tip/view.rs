//! A tip as drawn: its text, which can be selected, the keys and the copy
//! button.

use gpui_kit::assets::IconName;
use gpui_kit::component::{ActiveTheme as _, h_flex, v_flex};
use gpui_kit::{
    AnyElement, App, Bounds, Entity, FontWeight, Hsla, InteractiveElement as _, IntoElement as _,
    ParentElement as _, Pixels, SharedString, StatefulInteractiveElement as _, Styled as _, Window,
    div, font,
};

use super::Tip;
use super::state::TipState;
use crate::form::IconButton;
use crate::keys::Shortcut;
use crate::measure::probe;
use crate::overlay::overlay;
use crate::placement::{Place, placed};
use crate::scrollbar::{popup_gutter, popup_scrollbar};
use crate::selectable_text::SelectableText;
use crate::surface::{Surface, popover};
use crate::theme::{ActiveVireoTheme as _, color};
use crate::zoom::zoomed;

/// The widest a tip grows before its text wraps.
const MAX_WIDTH: f32 = 320.0;
/// The tallest a tip grows before it scrolls.
const MAX_HEIGHT: f32 = 260.0;
/// The lines a tip's text may have before it is cut, which no text comes to.
const UNCLAMPED_LINES: usize = 10_000;
/// Above the menus and popups a trigger may be in.
const PRIORITY: usize = 200;
/// Space between the trigger and its tip, which the pointer crosses: enough that the tip never
/// touches the trigger it is for.
const GAP: f32 = 6.0;
/// Space between the text of a tip and its border, side to side and top to bottom.
const PAD_X: f32 = 9.0;
const PAD_Y: f32 = 5.0;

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
        probe(move |bounds, _, cx| {
            state.update(cx, |state, _| state.set_popup_bounds(bounds));
        })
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
        head = head.child(div().pl_1().child(Shortcut::new(keys).subtle()));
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
    let mut tip = div()
        .id("tip")
        .relative()
        .occlude()
        .max_w(zoomed(MAX_WIDTH))
        .px(zoomed(PAD_X))
        .py(zoomed(PAD_Y))
        .cursor_text()
        // The trigger's text style is inherited, and a status bar's does not wrap.
        .whitespace_normal()
        .font_weight(FontWeight::NORMAL)
        .text_size(zoomed(12.0))
        .line_height(zoomed(17.0));
    // A trigger that cuts its text off with an ellipsis passes that on to its tip, which would cut
    // the lines of the tip's text at the width of one; a line limit that is never reached keeps
    // the text whole.
    tip.text_style().line_clamp = Some(UNCLAMPED_LINES);
    overlay(
        placed(Place::centered(trigger, GAP)),
        crate::motion::appear(
            popover(tip, theme, Surface::Small)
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
            "tip-in",
            cx,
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
