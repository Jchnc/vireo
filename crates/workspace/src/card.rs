//! What the cards that ask about connections are made of: the confirmation card of the interface
//! with a body of fields in it, opened over the window, answered once, and laid out the same way
//! (a heading, labeled fields, findings, and a footer with the buttons).

use std::cell::RefCell;
use std::rc::Rc;

use futures::channel::oneshot;
use vireo_ui::gpui::assets::IconName;
use vireo_ui::gpui::component::dialog::DialogEntrance;
use vireo_ui::gpui::component::{ActiveTheme as _, Icon, WindowExt as _, h_flex, v_flex};
use vireo_ui::gpui::{
    AnyElement, App, Entity, FontWeight, Hsla, IntoElement, ParentElement as _, Render,
    SharedString, Styled as _, Window, div, px,
};
use vireo_ui::zoom::zoomed;

/// Room around the content of a card.
pub(crate) const INSET: f32 = 22.0;

/// Where the answer of a card goes, until it was given.
pub(crate) struct Answer<T>(RefCell<Option<oneshot::Sender<Option<T>>>>);

impl<T> Answer<T> {
    /// A place for one answer, and what resolves when it is given: `None` when the card was
    /// cancelled or went away.
    pub(crate) fn channel() -> (Rc<Self>, oneshot::Receiver<Option<T>>) {
        let (sender, receiver) = oneshot::channel();
        (Rc::new(Self(RefCell::new(Some(sender)))), receiver)
    }

    /// Delivers `answer`; whether it was the first, so that a button and a key pressed together
    /// answer once.
    pub(crate) fn send(&self, answer: Option<T>) -> bool {
        let Some(sender) = self.0.borrow_mut().take() else {
            return false;
        };
        let _ = sender.send(answer);
        true
    }
}

/// Opens `body` as a card `width` wide over the window. `accept` is what Enter does, which
/// decides by itself whether the card closes; Escape and the overlay cancel with `cancel`, which
/// says whether the card may close.
pub(crate) fn open<B: Render + 'static>(
    window: &mut Window,
    cx: &mut App,
    width: f32,
    body: &Entity<B>,
    accept: impl Fn(&mut Window, &mut App) + Clone + 'static,
    cancel: impl Fn(&mut Window, &mut App) -> bool + Clone + 'static,
) {
    let body = body.clone();
    window.open_dialog(cx, move |dialog, _, cx| {
        let theme = cx.theme();
        let (surface, radius) = (theme.popover, theme.radius_lg);
        let body = body.clone();
        let (accept, cancel) = (accept.clone(), cancel.clone());
        dialog
            .w(zoomed(width))
            .p_0()
            .bg(surface)
            .rounded(radius)
            .centered()
            .close_button(false)
            .overlay_closable(false)
            .entrance(DialogEntrance::FadeSlide)
            .on_ok(move |_: &_, window: &mut Window, cx: &mut App| {
                accept(window, cx);
                // The card closes itself once there is an answer.
                false
            })
            .on_cancel(move |_: &_, window: &mut Window, cx: &mut App| cancel(window, cx))
            .content(move |content, _, _| content.child(body.clone()))
    });
}

/// The heading of a card: what it is, and a line on what it does.
pub(crate) fn header(title: &str, hint: &str, cx: &App) -> AnyElement {
    let theme = cx.theme();
    v_flex()
        .gap_1()
        .px(zoomed(INSET))
        .pt(zoomed(INSET))
        .pb_3()
        .child(
            div()
                .text_size(zoomed(15.0))
                .line_height(zoomed(22.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(theme.foreground)
                .child(title.to_owned()),
        )
        .child(
            div()
                .text_size(zoomed(13.0))
                .line_height(zoomed(19.0))
                .text_color(theme.muted_foreground)
                .child(hint.to_owned()),
        )
        .into_any_element()
}

/// A field with its label above it and, when there is one, a line of help under it.
pub(crate) fn labeled(
    label: &'static str,
    help: Option<SharedString>,
    field: impl IntoElement,
    cx: &App,
) -> AnyElement {
    let theme = cx.theme();
    v_flex()
        .gap_1()
        .child(
            div()
                .text_size(zoomed(12.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(theme.muted_foreground)
                .child(label),
        )
        .child(field)
        .children(help.map(|help| {
            div()
                .text_size(zoomed(12.0))
                .line_height(zoomed(17.0))
                .text_color(theme.muted_foreground.opacity(0.9))
                .child(help)
        }))
        .into_any_element()
}

/// A line that says something: a mark in a tone, and what it says.
pub(crate) fn finding(
    icon: IconName,
    tone: Hsla,
    text: impl Into<SharedString>,
    cx: &App,
) -> AnyElement {
    h_flex()
        .items_start()
        .gap_2()
        .text_size(zoomed(12.5))
        .line_height(zoomed(18.0))
        .text_color(cx.theme().foreground.opacity(0.92))
        .child(
            div()
                .flex_none()
                .pt(px(2.0))
                .child(Icon::new(icon).size(zoomed(13.0)).text_color(tone)),
        )
        .child(div().flex_1().min_w_0().child(text.into()))
        .into_any_element()
}

/// The foot of a card: a line of what is chosen or wrong on the left, the buttons on the right.
pub(crate) fn footer(
    note: impl Into<SharedString>,
    buttons: impl IntoElement,
    cx: &App,
) -> AnyElement {
    let theme = cx.theme();
    let radius = theme.radius_lg;
    h_flex()
        .px(zoomed(INSET))
        .py_3p5()
        .gap_3()
        .justify_between()
        .items_center()
        .border_t_1()
        .border_color(theme.border)
        .bg(theme.foreground.opacity(0.035))
        .rounded_b(radius)
        .child(
            div()
                .flex_1()
                .min_w_0()
                .text_size(zoomed(12.0))
                .text_color(theme.muted_foreground)
                .child(note.into()),
        )
        .child(h_flex().gap_2().child(buttons))
        .into_any_element()
}
