//! The dialog that asks before something that cannot be taken back: saving
//! or discarding changes, deleting files, resetting a branch. It replaces the
//! message boxes of the operating system, so that the question looks like the
//! rest of Vireo and stays inside the window.
//!
//! [`confirm`] opens it over the window and returns a task that resolves
//! with the [`Answer`]; [`alert`] is the same dialog with a single button,
//! for a failure the user has to acknowledge.
//!
//! ```ignore
//! let answer = confirm(
//!     window,
//!     cx,
//!     Prompt::new("Delete \"main.rs\"?")
//!         .message("This file will be deleted. You can't undo this action.")
//!         .destructive()
//!         .primary("Delete"),
//! );
//! cx.spawn_in(window, async move |this, cx| {
//!     if answer.await.accepted() {
//!         // ...
//!     }
//! })
//! .detach();
//! ```
//!
//! The component library's dialog layer provides the dimmed backdrop, the
//! entrance animation, the focus trap that makes Tab cycle through the
//! buttons, Escape to cancel and Enter to confirm; this module provides what
//! is in the card.

use std::cell::RefCell;
use std::rc::Rc;

use futures::channel::oneshot;
use gpui_kit::assets::IconName;
use gpui_kit::component::{ActiveTheme as _, Icon, WindowExt as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, AppContext as _, Context, FocusHandle, FontWeight, Hsla,
    InteractiveElement as _, IntoElement, ParentElement as _, Render, ScrollHandle, SharedString,
    StatefulInteractiveElement as _, Styled as _, Task, Window, div,
};
use vireo_theme::Color;

use crate::form::{Button, ButtonKind, CheckField, FieldSize};
use crate::scrollbar::{SCROLLBAR_GUTTER, popup_scrollbar};
use crate::surface;
use crate::theme::{ActiveVireoTheme as _, color};
use crate::zoom::zoomed;

/// Width of the card.
const WIDTH: f32 = 456.0;

/// Padding around the text, and between it and the card's edge.
const INSET: f32 = 22.0;

/// Side of the badge that carries the icon.
const BADGE: f32 = 38.0;

/// How much of its color the badge is tinted with.
const TINT: f32 = 0.15;

/// How much of its color the ring around the badge shows.
const RING: f32 = 0.34;

/// Height of the line of one name in a list, and the room a list leaves between names and around
/// them.
const ITEM_HEIGHT: f32 = 20.0;
const ITEM_GAP: f32 = 2.0;
const LIST_PADDING: f32 = 12.0;

/// How many names a list shows before it scrolls.
pub const LIST_ITEMS: usize = 8;

/// Height from which a list of names scrolls: that of [`LIST_ITEMS`] names.
#[expect(clippy::cast_precision_loss, reason = "a handful of names")]
const LIST_MAX_HEIGHT: f32 =
    LIST_ITEMS as f32 * ITEM_HEIGHT + (LIST_ITEMS - 1) as f32 * ITEM_GAP + LIST_PADDING;

/// What a dialog is about, which decides its icon and color.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Kind {
    /// A question that loses nothing either way.
    Info,
    /// Something is at stake, such as unsaved changes.
    #[default]
    Warning,
    /// Something is lost for good, or went wrong.
    Danger,
}

impl Kind {
    fn icon(self) -> IconName {
        match self {
            Self::Info => IconName::Info,
            Self::Warning => IconName::TriangleAlert,
            Self::Danger => IconName::OctagonAlert,
        }
    }

    fn tone(self, cx: &App) -> Color {
        let colors = &cx.vireo_theme().colors;
        match self {
            Self::Info => colors.info,
            Self::Warning => colors.warning,
            Self::Danger => colors.error,
        }
    }

    /// The icon on a tint of the kind's color, which heads a dialog.
    #[must_use]
    pub fn badge(self, cx: &App) -> AnyElement {
        let tone = Hsla::from(color(self.tone(cx)));
        div()
            .flex_none()
            .size(zoomed(BADGE))
            .flex()
            .items_center()
            .justify_center()
            .rounded_full()
            .bg(tone.opacity(TINT))
            .border_1()
            .border_color(tone.opacity(RING))
            .child(Icon::new(self.icon()).size(zoomed(18.0)).text_color(tone))
            .into_any_element()
    }
}

/// The button that was pressed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Choice {
    /// The main action, such as "Save". Enter chooses it.
    Primary,
    /// The other action, such as "Don't Save".
    Secondary,
    /// Nothing is done: the cancel button, Escape, a click outside the card
    /// or a closed window.
    Cancel,
}

/// What the user answered.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Answer {
    /// The button that was pressed.
    pub choice: Choice,
    /// The box that stops the question from being asked again was ticked and
    /// the dialog went on. Never set for [`Choice::Cancel`], which the user
    /// can make without having decided.
    pub dont_ask_again: bool,
}

impl Answer {
    /// Whether the main action was chosen.
    #[must_use]
    pub fn accepted(self) -> bool {
        self.choice == Choice::Primary
    }

    fn new(choice: Choice, dont_ask_again: bool) -> Self {
        Self {
            choice,
            dont_ask_again: dont_ask_again && choice != Choice::Cancel,
        }
    }
}

/// A question to put to the user, see [`confirm`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Prompt {
    kind: Kind,
    destructive: bool,
    title: SharedString,
    message: Option<SharedString>,
    items: Vec<SharedString>,
    whole_items: bool,
    primary: SharedString,
    secondary: Option<SharedString>,
    cancel: Option<SharedString>,
    dont_ask_again: Option<SharedString>,
}

impl Prompt {
    /// A warning with `title` as the question, an "OK" button and a
    /// "Cancel" button.
    pub fn new(title: impl Into<SharedString>) -> Self {
        Self {
            kind: Kind::default(),
            destructive: false,
            title: title.into(),
            message: None,
            items: Vec::new(),
            whole_items: false,
            primary: "OK".into(),
            secondary: None,
            cancel: Some("Cancel".into()),
            dont_ask_again: None,
        }
    }

    /// What the dialog is about, for its icon and color.
    #[must_use]
    pub fn kind(mut self, kind: Kind) -> Self {
        self.kind = kind;
        self
    }

    /// Marks the main action as one that destroys something: the dialog
    /// turns red, the button is drawn in the error color and a click outside
    /// the card does not dismiss it.
    #[must_use]
    pub fn destructive(mut self) -> Self {
        self.kind = Kind::Danger;
        self.destructive = true;
        self
    }

    /// The sentence or two under the title that say what happens.
    #[must_use]
    pub fn message(mut self, message: impl Into<SharedString>) -> Self {
        self.message = Some(message.into());
        self
    }

    /// Names listed under the message, such as the files with unsaved
    /// changes. A long list scrolls.
    #[must_use]
    pub fn items(mut self, items: impl IntoIterator<Item = impl Into<SharedString>>) -> Self {
        self.items = items.into_iter().map(Into::into).collect();
        self
    }

    /// Lets each listed name wrap over several lines instead of being cut short with an
    /// ellipsis, for a name that must be read in full, such as a key's fingerprint.
    #[must_use]
    pub fn items_whole(mut self) -> Self {
        self.whole_items = true;
        self
    }

    /// The label of the main button, which Enter presses.
    #[must_use]
    pub fn primary(mut self, label: impl Into<SharedString>) -> Self {
        self.primary = label.into();
        self
    }

    /// Adds a second action between the cancel and the main button, such as
    /// "Don't Save".
    #[must_use]
    pub fn secondary(mut self, label: impl Into<SharedString>) -> Self {
        self.secondary = Some(label.into());
        self
    }

    /// The label of the button that does nothing; "Cancel" by default.
    #[must_use]
    pub fn cancel(mut self, label: impl Into<SharedString>) -> Self {
        self.cancel = Some(label.into());
        self
    }

    /// Leaves out the cancel button, for a dialog that only informs.
    #[must_use]
    pub fn without_cancel(mut self) -> Self {
        self.cancel = None;
        self
    }

    /// Shows a box with `label` that, when ticked, tells the caller not to
    /// ask again; see [`Answer::dont_ask_again`].
    #[must_use]
    pub fn dont_ask_again(mut self, label: impl Into<SharedString>) -> Self {
        self.dont_ask_again = Some(label.into());
        self
    }

    /// The buttons from left to right, with the look each has.
    fn buttons(&self) -> Vec<(Choice, SharedString, ButtonKind)> {
        let primary = if self.destructive {
            ButtonKind::Danger
        } else {
            ButtonKind::Primary
        };
        let mut buttons = Vec::with_capacity(3);
        if let Some(label) = &self.cancel {
            buttons.push((Choice::Cancel, label.clone(), ButtonKind::Secondary));
        }
        if let Some(label) = &self.secondary {
            buttons.push((Choice::Secondary, label.clone(), ButtonKind::Secondary));
        }
        buttons.push((Choice::Primary, self.primary.clone(), primary));
        buttons
    }

    /// Whether a click outside the card dismisses the dialog, as Escape
    /// does. It does not when a stray click could destroy something.
    fn closes_on_backdrop(&self) -> bool {
        !self.destructive
    }
}

/// Asks `request` in a card over the window.
///
/// The task resolves when the user chooses. It resolves with
/// [`Choice::Cancel`] when the dialog goes away some other way, such as the
/// window closing, so that a caller never waits for good.
pub fn confirm(window: &mut Window, cx: &mut App, request: Prompt) -> Task<Answer> {
    let (sender, receiver) = oneshot::channel();
    let pending = Rc::new(Pending(RefCell::new(Some(sender))));
    let backdrop = request.closes_on_backdrop();
    let body = cx.new(|cx| Body::new(request, pending.clone(), cx));

    let (on_ok, on_cancel) = (
        {
            let (body, pending) = (body.clone(), pending.clone());
            move |_: &_, window: &mut Window, cx: &mut App| {
                let choice = body.read(cx).enter_choice(window);
                let dont_ask_again = body.read(cx).dont_ask_again;
                pending.send(Answer::new(choice, dont_ask_again))
            }
        },
        {
            let pending = pending.clone();
            move |_: &_, _: &mut Window, _: &mut App| {
                pending.send(Answer::new(Choice::Cancel, false))
            }
        },
    );
    let first_frame = Rc::new(RefCell::new(true));
    window.open_dialog(cx, {
        let body = body.clone();
        move |dialog, window, cx| {
            if first_frame.replace(false) {
                let primary = body.read(cx).primary_focus.clone();
                primary.focus(window, cx);
            }
            let body = body.clone();
            surface::card(dialog, WIDTH, cx)
                .overlay_closable(backdrop)
                .on_ok(on_ok.clone())
                .on_cancel(on_cancel.clone())
                .content(move |content, _, _| content.child(body.clone()))
        }
    });
    cx.spawn(async move |_| {
        receiver
            .await
            .unwrap_or_else(|_| Answer::new(Choice::Cancel, false))
    })
}

/// Tells the user about a failure and waits, without blocking, for the
/// button to be pressed; nothing depends on the answer.
pub fn alert(window: &mut Window, cx: &mut App, title: &str, message: &str) {
    let request = Prompt::new(title.to_owned())
        .kind(Kind::Danger)
        .message(message.to_owned())
        .without_cancel();
    confirm(window, cx, request).detach();
}

/// Where the answer goes, until it was given.
struct Pending(RefCell<Option<oneshot::Sender<Answer>>>);

impl Pending {
    /// Delivers `answer`; whether it was the first, so that a button and a
    /// key pressed together answer once.
    fn send(&self, answer: Answer) -> bool {
        let Some(sender) = self.0.borrow_mut().take() else {
            return false;
        };
        let _ = sender.send(answer);
        true
    }
}

/// What the card holds, and the state that outlives each frame: which box
/// is ticked and which button has the focus.
struct Body {
    request: Prompt,
    pending: Rc<Pending>,
    dont_ask_again: bool,
    /// One handle per button, in the order of [`Prompt::buttons`].
    buttons: Vec<(Choice, FocusHandle)>,
    primary_focus: FocusHandle,
    scroll: ScrollHandle,
}

impl Body {
    fn new(request: Prompt, pending: Rc<Pending>, cx: &mut Context<Self>) -> Self {
        let buttons: Vec<_> = request
            .buttons()
            .into_iter()
            // Tab reaches only the handles that are tab stops.
            .map(|(choice, ..)| (choice, cx.focus_handle().tab_stop(true)))
            .collect();
        let primary_focus = buttons
            .iter()
            .find(|(choice, _)| *choice == Choice::Primary)
            .map_or_else(|| cx.focus_handle(), |(_, handle)| handle.clone());
        Self {
            request,
            pending,
            dont_ask_again: false,
            buttons,
            primary_focus,
            scroll: ScrollHandle::new(),
        }
    }

    /// What Enter chooses: the button that has the focus, the main one
    /// when none has.
    fn enter_choice(&self, window: &Window) -> Choice {
        self.buttons
            .iter()
            .find(|(_, handle)| handle.is_focused(window))
            .map_or(Choice::Primary, |(choice, _)| *choice)
    }

    /// Answers with `choice` and closes the dialog.
    fn choose(&self, choice: Choice, window: &mut Window, cx: &mut App) {
        let answer = Answer::new(choice, self.dont_ask_again);
        if self.pending.send(answer) {
            window.close_dialog(cx);
        }
    }

    /// The names under the message, in a well of their own.
    fn list(&self, cx: &App) -> AnyElement {
        let theme = cx.theme();
        div()
            .relative()
            .mt_3()
            .rounded(theme.radius)
            .border_1()
            .border_color(theme.border)
            .bg(theme.foreground.opacity(0.04))
            .child(
                v_flex()
                    .id("confirm-items")
                    .max_h(zoomed(LIST_MAX_HEIGHT))
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll)
                    .pl_2p5()
                    .pr(SCROLLBAR_GUTTER)
                    .py_1p5()
                    .gap_0p5()
                    .children(self.request.items.iter().map(|item| {
                        div()
                            // A name that may be cut short hides its overflow, which lets the
                            // column squeeze it below its height when the list is taller than its
                            // limit, cutting the text in half instead of scrolling.
                            .flex_none()
                            .when(!self.request.whole_items, gpui_kit::Styled::truncate)
                            .text_size(zoomed(12.5))
                            .line_height(zoomed(ITEM_HEIGHT))
                            .text_color(theme.foreground)
                            .child(item.clone())
                    })),
            )
            .child(popup_scrollbar("confirm-items-bar", &self.scroll))
            .into_any_element()
    }

    /// The title, the message and the names.
    fn text(&self, cx: &App) -> AnyElement {
        let theme = cx.theme();
        v_flex()
            .flex_1()
            .min_w_0()
            .gap_1()
            .child(
                div()
                    .text_size(zoomed(15.0))
                    .line_height(zoomed(22.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(theme.foreground)
                    .child(self.request.title.clone()),
            )
            .when_some(self.request.message.clone(), |el, message| {
                el.child(
                    div()
                        .text_size(zoomed(13.0))
                        .line_height(zoomed(19.0))
                        .text_color(theme.muted_foreground)
                        .child(message),
                )
            })
            .when(!self.request.items.is_empty(), |el| el.child(self.list(cx)))
            .into_any_element()
    }

    /// The buttons, with the box that stops the question before them.
    fn footer(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let (background, border) = (theme.foreground.opacity(0.035), theme.border);
        let radius = theme.radius_lg;
        let buttons = self.request.buttons().into_iter().zip(&self.buttons).map(
            |((choice, label, kind), (_, handle))| {
                Button::new(("confirm-button", choice as usize), label)
                    .kind(kind)
                    .size(FieldSize::Large)
                    .focus_handle(handle)
                    // The main button has the focus as the card opens, and shows it.
                    .focus_shown(choice == Choice::Primary)
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.choose(choice, window, cx);
                    }))
            },
        );
        h_flex()
            .px(zoomed(INSET))
            .py_3p5()
            .gap_3()
            .justify_between()
            .border_t_1()
            .border_color(border)
            .bg(background)
            .rounded_b(radius)
            .child(match self.request.dont_ask_again.clone() {
                Some(label) => CheckField::new("confirm-dont-ask-again", self.dont_ask_again)
                    .label(label)
                    .on_change(cx.listener(|this, on: &bool, _, cx| {
                        this.dont_ask_again = *on;
                        cx.notify();
                    }))
                    .into_any_element(),
                None => div().into_any_element(),
            })
            .child(h_flex().gap_2().children(buttons))
            .into_any_element()
    }
}

impl Render for Body {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        v_flex()
            .w_full()
            .child(
                h_flex()
                    .items_start()
                    .gap_4()
                    .px(zoomed(INSET))
                    .pt(zoomed(INSET))
                    .pb(zoomed(INSET - 2.0))
                    .child(self.request.kind.badge(cx))
                    .child(self.text(cx)),
            )
            .child(self.footer(cx))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn labels(request: &Prompt) -> Vec<(Choice, String)> {
        request
            .buttons()
            .into_iter()
            .map(|(choice, label, _)| (choice, label.to_string()))
            .collect()
    }

    #[test]
    fn a_question_has_cancel_then_the_main_button() {
        let request = Prompt::new("Delete?").primary("Delete");
        assert_eq!(
            labels(&request),
            [
                (Choice::Cancel, "Cancel".to_owned()),
                (Choice::Primary, "Delete".to_owned())
            ]
        );
    }

    #[test]
    fn a_second_action_sits_between_cancel_and_the_main_button() {
        let request = Prompt::new("Save?").primary("Save").secondary("Don't Save");
        let order: Vec<_> = request.buttons().into_iter().map(|(c, ..)| c).collect();
        assert_eq!(order, [Choice::Cancel, Choice::Secondary, Choice::Primary]);
    }

    #[test]
    fn listed_names_are_cut_short_unless_asked_to_be_whole() {
        let list = Prompt::new("Trust?").items(["SHA256:abc"]);
        assert!(!list.whole_items);
        assert!(list.items_whole().whole_items);
    }

    #[test]
    fn a_notice_has_one_button() {
        let request = Prompt::new("Could not connect.").without_cancel();
        assert_eq!(labels(&request), [(Choice::Primary, "OK".to_owned())]);
    }

    #[test]
    fn only_a_destructive_main_button_is_red() {
        let plain = Prompt::new("Save?").buttons();
        assert_eq!(plain.last().map(|b| b.2), Some(ButtonKind::Primary));
        let destructive = Prompt::new("Delete?").destructive().buttons();
        assert_eq!(destructive.last().map(|b| b.2), Some(ButtonKind::Danger));
        assert_eq!(
            destructive.first().map(|b| b.2),
            Some(ButtonKind::Secondary)
        );
        // A failure is red without making its button a warning.
        let failure = Prompt::new("Failed.").kind(Kind::Danger).buttons();
        assert_eq!(failure.last().map(|b| b.2), Some(ButtonKind::Primary));
    }

    #[test]
    fn a_click_outside_dismisses_unless_the_dialog_is_destructive() {
        assert!(Prompt::new("Save?").closes_on_backdrop());
        assert!(
            Prompt::new("Failed.")
                .kind(Kind::Danger)
                .closes_on_backdrop()
        );
        assert!(!Prompt::new("Delete?").destructive().closes_on_backdrop());
    }

    #[test]
    fn destructive_dialogs_are_dangerous_ones() {
        assert_eq!(Prompt::new("Delete?").destructive().kind, Kind::Danger);
        assert_eq!(Prompt::new("Save?").kind, Kind::Warning);
    }

    #[test]
    fn cancelling_never_remembers_the_box() {
        assert!(Answer::new(Choice::Primary, true).dont_ask_again);
        assert!(Answer::new(Choice::Secondary, true).dont_ask_again);
        assert!(!Answer::new(Choice::Cancel, true).dont_ask_again);
        assert!(!Answer::new(Choice::Primary, false).dont_ask_again);
    }

    #[test]
    fn only_the_main_button_accepts() {
        assert!(Answer::new(Choice::Primary, false).accepted());
        assert!(!Answer::new(Choice::Secondary, false).accepted());
        assert!(!Answer::new(Choice::Cancel, false).accepted());
    }

    #[test]
    fn a_question_is_answered_once() {
        let (sender, mut receiver) = oneshot::channel();
        let pending = Pending(RefCell::new(Some(sender)));
        assert!(pending.send(Answer::new(Choice::Secondary, false)));
        assert!(!pending.send(Answer::new(Choice::Cancel, false)));
        assert_eq!(
            receiver.try_recv().expect("open"),
            Some(Answer::new(Choice::Secondary, false))
        );
    }
}
