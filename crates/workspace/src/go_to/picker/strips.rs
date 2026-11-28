//! The two strips under the box: the modes the picker has, as pills that
//! switch between them, and, while nothing is typed, requests to try.

use vireo_ui::form::FieldSize;
use vireo_ui::gpui::assets::IconName;
use vireo_ui::gpui::component::{ActiveTheme as _, h_flex};
use vireo_ui::gpui::{
    AnyElement, Context, Focusable as _, FontWeight, InteractiveElement as _, IntoElement,
    ParentElement as _, StatefulInteractiveElement as _, Styled, Window, div,
};
use vireo_ui::list::{TabItem, TabShape};
use vireo_ui::zoom::{crisp, zoomed};

use super::{GoTo, Mode, Query};
use crate::go_to::query::PREFIXES;
use crate::go_to::tools::{catalogue_len, try_requests};

/// How tall the strip of modes is.
pub(super) const MODES_HEIGHT: f32 = FieldSize::Medium.height() + 6.0;

/// How tall the strip of requests to try is.
pub(super) const TRY_HEIGHT: f32 = 30.0;

/// Below this width of the picker the pills of the modes that are not the
/// one picked keep only their icon.
const ROOMY: f32 = 600.0;

/// Room kept at both ends of a strip, and between its parts.
const SIDE: f32 = 10.0;
const GAP: f32 = 6.0;

/// What a chip of a request to try is wider than the text of the request,
/// and how wide a character of it is, at a zoom of one.
const CHIP_PADDING: f32 = 18.0;
const CHIP_CHARACTER: f32 = 6.9;

/// The room the label of the strip, and the link to all the tools after the
/// chips, take.
const TRY_LABEL: f32 = 30.0;
const TRY_ALL: f32 = 74.0;

/// The mode a prefix picks, as the box reads it.
fn mode_of(prefix: Option<char>) -> Mode {
    match prefix {
        None => Mode::All,
        Some(prefix) => Query::parse(&prefix.to_string()).mode,
    }
}

/// What a mode is called in its pill and the icon before the name.
fn pill_of(prefix: Option<char>) -> (&'static str, IconName) {
    match prefix {
        None => ("Files", IconName::File),
        Some('>') => ("Commands", IconName::SquareTerminal),
        Some('@') => ("Symbols", IconName::Braces),
        Some('#') => ("Workspace", IconName::Boxes),
        Some(':') => ("Line", IconName::CornerDownRight),
        Some('=') => ("Tools", IconName::WandSparkles),
        Some(_) => ("Help", IconName::Info),
    }
}

impl GoTo {
    /// The modes as pills, the one the box is in raised: a click puts the
    /// prefix of a mode before what is typed, in place of the one there.
    pub(super) fn render_modes(active: Mode, width: f32, cx: &mut Context<Self>) -> AnyElement {
        let roomy = width >= ROOMY;
        let prefixes =
            std::iter::once(None).chain(PREFIXES.iter().map(|&(prefix, _, _)| Some(prefix)));
        h_flex()
            .id("go-to-modes")
            .w_full()
            .h(crisp(MODES_HEIGHT))
            .flex_none()
            .px(zoomed(SIDE - 2.0))
            .gap(zoomed(2.0))
            .items_center()
            .children(prefixes.map(|prefix| {
                let (name, icon) = pill_of(prefix);
                let selected = mode_of(prefix) == active;
                let label = if roomy || selected { name } else { "" };
                TabItem::new(("go-to-mode", prefix.map_or(0, |prefix| prefix as usize)))
                    .shape(TabShape::Pill)
                    .icon(icon)
                    .label(label)
                    .selected(selected)
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.pick_mode(prefix, window, cx);
                    }))
            }))
            .into_any_element()
    }

    /// Requests that work, as chips that put one in the box, and a link to
    /// the list of every tool. As many chips as the `width` holds.
    pub(super) fn render_try(width: f32, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let (muted, chip, hover, text) = (
            theme.muted_foreground,
            theme.muted.opacity(0.5),
            theme.list_hover,
            theme.popover_foreground,
        );
        let code_font = theme.mono_font_family.clone();
        let mut room = width - 2.0 * SIDE - TRY_LABEL - TRY_ALL;
        let requests: Vec<&str> = try_requests(8)
            .into_iter()
            .take_while(|request| {
                #[expect(clippy::cast_precision_loss, reason = "a few dozen characters")]
                let need = request.chars().count() as f32 * CHIP_CHARACTER + CHIP_PADDING + GAP;
                room -= need;
                room >= 0.0
            })
            .collect();
        h_flex()
            .id("go-to-try")
            .w_full()
            .h(crisp(TRY_HEIGHT))
            .flex_none()
            .px(zoomed(SIDE))
            .gap(zoomed(GAP))
            .items_center()
            .overflow_hidden()
            .text_size(zoomed(11.5))
            .child(
                div()
                    .flex_none()
                    .w(zoomed(TRY_LABEL))
                    .text_color(muted)
                    .child("Try"),
            )
            .children(requests.into_iter().enumerate().map(|(at, request)| {
                div()
                    .id(("go-to-try-chip", at))
                    .flex_none()
                    .h(zoomed(22.0))
                    .px(zoomed(CHIP_PADDING / 2.0))
                    .flex()
                    .items_center()
                    .rounded(zoomed(5.0))
                    .bg(chip)
                    .text_color(text)
                    .font_family(code_font.clone())
                    .cursor_pointer()
                    .hover(move |style| style.bg(hover))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.fill(request, window, cx);
                    }))
                    .child(request)
            }))
            .child(div().flex_1())
            .child(
                div()
                    .id("go-to-try-all")
                    .flex_none()
                    .cursor_pointer()
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(muted)
                    .hover(move |style| style.text_color(text))
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.fill("?", window, cx);
                    }))
                    .child(format!("All {} tools", catalogue_len())),
            )
            .into_any_element()
    }

    /// Puts the prefix of a mode before what is typed, in place of the one
    /// there; none for files.
    fn pick_mode(&mut self, prefix: Option<char>, window: &mut Window, cx: &mut Context<Self>) {
        let typed = self.text(cx);
        let rest = Query::parse(&typed).text;
        let text = prefix.map_or_else(|| rest.to_owned(), |prefix| format!("{prefix}{rest}"));
        self.fill(&text, window, cx);
        self.input.focus_handle(cx).focus(window, cx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_prefix_has_a_pill_and_each_pill_its_own_mode() {
        let mut modes = vec![mode_of(None)];
        for &(prefix, _, _) in &PREFIXES {
            modes.push(mode_of(Some(prefix)));
            assert_ne!(pill_of(Some(prefix)).0, "Files");
        }
        for mode in &modes {
            assert_eq!(modes.iter().filter(|other| *other == mode).count(), 1);
        }
    }
}
