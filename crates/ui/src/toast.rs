//! The toasts that report what an action did: a tinted badge for the kind,
//! a title when there is one and the message under it.
//!
//! A [`Toast`] becomes the component library's notification, so it stacks,
//! slides in, fades out and hides itself the way every notification does;
//! only the card and what is in it are Vireo's. A toast can carry buttons,
//! and then stays until one is pressed or it is closed.

use std::fmt;
use std::rc::Rc;

use gpui_kit::assets::IconName;
use gpui_kit::component::notification::Notification;
use gpui_kit::component::{ActiveTheme as _, Icon, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, Context, FontWeight, Hsla, IntoElement as _, ParentElement as _, SharedString,
    Styled as _, Window, div,
};
use vireo_theme::Color;

use crate::form::{Button, ButtonKind, FieldSize};
use crate::theme::{ActiveVireoTheme as _, color};
use crate::zoom::zoomed;

/// Padding of the card, which the close button floats over.
const PADDING: (f32, f32) = (12.0, 14.0);

/// Side of the badge, the height of the first line of text so the two share
/// a center.
const BADGE: f32 = 20.0;

/// Height of the first line of text.
const LINE: f32 = 20.0;

/// How much of its color the badge is tinted with.
const TINT: f32 = 0.16;

/// How much of its color the ring around the badge shows.
const RING: f32 = 0.34;

/// What a toast reports, which decides its icon and color.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ToastKind {
    /// Something worth knowing.
    Info,
    /// An action went through.
    Success,
    /// Something went through, but not as planned.
    Warning,
    /// An action failed.
    Error,
}

impl ToastKind {
    fn icon(self) -> IconName {
        match self {
            Self::Info => IconName::Info,
            Self::Success => IconName::Check,
            Self::Warning => IconName::TriangleAlert,
            Self::Error => IconName::X,
        }
    }

    fn tone(self, cx: &App) -> Color {
        let colors = &cx.vireo_theme().colors;
        match self {
            Self::Info => colors.info,
            Self::Success => colors.success,
            Self::Warning => colors.warning,
            Self::Error => colors.error,
        }
    }
}

/// What a button of a toast does once the toast is closed.
type Run = Rc<dyn Fn(&mut Window, &mut App)>;

/// A button of a toast, which closes it and does something.
#[derive(Clone)]
struct ToastAction {
    label: SharedString,
    kind: ButtonKind,
    run: Run,
}

/// A short report shown in a corner of the window until it fades.
///
/// Push it with `window.push_notification`.
#[derive(Clone)]
pub struct Toast {
    kind: ToastKind,
    title: Option<SharedString>,
    message: SharedString,
    actions: Vec<ToastAction>,
    /// Gives the notification the identity its pusher chose, so that a toast
    /// pushed again replaces the earlier one.
    name: Option<fn(Notification) -> Notification>,
}

impl fmt::Debug for Toast {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Toast")
            .field("kind", &self.kind)
            .field("title", &self.title)
            .field("message", &self.message)
            .field(
                "actions",
                &self.actions.iter().map(|a| &a.label).collect::<Vec<_>>(),
            )
            .finish_non_exhaustive()
    }
}

impl Toast {
    fn new(kind: ToastKind, message: impl Into<SharedString>) -> Self {
        Self {
            kind,
            title: None,
            message: message.into(),
            actions: Vec::new(),
            name: None,
        }
    }

    /// A toast with something worth knowing.
    pub fn info(message: impl Into<SharedString>) -> Self {
        Self::new(ToastKind::Info, message)
    }

    /// A toast for an action that went through.
    pub fn success(message: impl Into<SharedString>) -> Self {
        Self::new(ToastKind::Success, message)
    }

    /// A toast for something that went through, but not as planned.
    pub fn warning(message: impl Into<SharedString>) -> Self {
        Self::new(ToastKind::Warning, message)
    }

    /// A toast for an action that failed.
    pub fn error(message: impl Into<SharedString>) -> Self {
        Self::new(ToastKind::Error, message)
    }

    /// Sets the title shown above the message.
    #[must_use]
    pub fn title(mut self, title: impl Into<SharedString>) -> Self {
        self.title = Some(title.into());
        self
    }

    /// Adds a button that closes the toast and runs `run`. A toast with
    /// buttons stays until one is pressed or the toast is closed.
    #[must_use]
    pub fn action(
        mut self,
        label: impl Into<SharedString>,
        kind: ButtonKind,
        run: impl Fn(&mut Window, &mut App) + 'static,
    ) -> Self {
        self.actions.push(ToastAction {
            label: label.into(),
            kind,
            run: Rc::new(run),
        });
        self
    }

    /// Names the toast by `T`, so that pushing it again replaces the toast
    /// still on screen instead of stacking a second one.
    #[must_use]
    pub fn replacing<T: 'static>(mut self) -> Self {
        self.name = Some(Notification::id::<T>);
        self
    }

    /// The badge: the kind's icon on a tint of its color.
    fn badge(&self, cx: &App) -> AnyElement {
        let tone = Hsla::from(color(self.kind.tone(cx)));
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
            .child(
                Icon::new(self.kind.icon())
                    .size(zoomed(12.0))
                    .text_color(tone),
            )
            .into_any_element()
    }

    /// The title over the message, or the message alone.
    fn text(&self, cx: &App) -> AnyElement {
        let theme = cx.theme();
        let message = div()
            .text_size(zoomed(12.5))
            .line_height(zoomed(18.0))
            .text_color(theme.muted_foreground)
            .child(self.message.clone());
        match &self.title {
            Some(title) => v_flex()
                .min_w_0()
                .gap_0p5()
                .child(
                    div()
                        .text_size(zoomed(13.0))
                        .line_height(zoomed(LINE))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme.foreground)
                        .child(title.clone()),
                )
                .child(message)
                .into_any_element(),
            None => div()
                .min_w_0()
                .text_size(zoomed(13.0))
                .line_height(zoomed(LINE))
                .text_color(theme.foreground)
                .child(self.message.clone())
                .into_any_element(),
        }
    }

    /// The buttons under the text, which close the toast `notification`.
    fn buttons(&self, notification: &gpui_kit::WeakEntity<Notification>) -> AnyElement {
        h_flex()
            .gap_2()
            .pt_2p5()
            .children(self.actions.iter().enumerate().map(|(index, action)| {
                let (run, notification) = (action.run.clone(), notification.clone());
                Button::new(("toast-action", index), action.label.clone())
                    .kind(action.kind)
                    .size(FieldSize::Small)
                    .on_click(move |_, window, cx| {
                        let _ = notification.update(cx, |notification, cx| {
                            notification.dismiss(window, cx);
                        });
                        run(window, cx);
                    })
            }))
            .into_any_element()
    }

    /// What the card holds.
    fn content(&self, cx: &mut Context<Notification>) -> AnyElement {
        let text = v_flex().min_w_0().child(self.text(cx)).when_some(
            (!self.actions.is_empty()).then(|| cx.entity().downgrade()),
            |text, notification| text.child(self.buttons(&notification)),
        );
        h_flex()
            .items_start()
            .gap_3()
            .pr_2()
            .child(self.badge(cx))
            .child(div().flex_1().min_w_0().child(text))
            .into_any_element()
    }
}

impl From<Toast> for Notification {
    fn from(toast: Toast) -> Self {
        let (vertical, horizontal) = PADDING;
        // The library's own icon and text columns stay empty, so the card is
        // all content; its surface, border and corners follow the theme.
        let sticky = !toast.actions.is_empty();
        let name = toast.name;
        let notification = Notification::new()
            .content(move |_, _, cx| toast.content(cx))
            .autohide(!sticky)
            .py(zoomed(vertical))
            .px(zoomed(horizontal))
            .gap_0();
        match name {
            Some(named) => named(notification),
            None => notification,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_toast_keeps_its_kind_message_and_title() {
        let toast = Toast::warning("It stopped.").title("rust-analyzer");
        assert_eq!(toast.kind, ToastKind::Warning);
        assert_eq!(toast.message, "It stopped.");
        assert_eq!(toast.title.as_deref(), Some("rust-analyzer"));
    }

    #[test]
    fn buttons_keep_their_order_and_labels() {
        let toast = Toast::info("Ready.")
            .action("Restart", ButtonKind::Primary, |_, _| {})
            .action("Later", ButtonKind::Ghost, |_, _| {});
        let labels: Vec<_> = toast.actions.iter().map(|a| a.label.to_string()).collect();
        assert_eq!(labels, ["Restart", "Later"]);
        assert_eq!(toast.actions[0].kind, ButtonKind::Primary);
        assert!(Toast::info("Plain.").actions.is_empty());
    }

    #[test]
    fn a_toast_can_be_named_to_replace_an_earlier_one() {
        struct Same;
        assert!(Toast::info("a").name.is_none());
        assert!(Toast::info("a").replacing::<Same>().name.is_some());
    }

    #[test]
    fn each_kind_wears_its_own_icon() {
        let kinds = [
            ToastKind::Info,
            ToastKind::Success,
            ToastKind::Warning,
            ToastKind::Error,
        ];
        for (index, kind) in kinds.iter().enumerate() {
            for other in &kinds[index + 1..] {
                assert_ne!(format!("{:?}", kind.icon()), format!("{:?}", other.icon()));
            }
        }
    }
}
