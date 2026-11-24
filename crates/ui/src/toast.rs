//! The toasts that report what an action did: a tinted badge for the kind,
//! a title when there is one and the message under it.
//!
//! A [`Toast`] becomes the component library's notification, so it stacks,
//! slides in, fades out and hides itself the way every notification does;
//! only the card and what is in it are Vireo's.

use std::fmt;
use std::rc::Rc;

use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::notification::Notification;
use gpui_kit::component::{ActiveTheme as _, Icon, h_flex, v_flex};
use gpui_kit::{
    AnyElement, App, ClickEvent, FontWeight, Hsla, IntoElement as _, ParentElement as _,
    SharedString, Styled as _, Window, div, px,
};
use vireo_theme::Color;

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

/// What pressing the button of a toast does.
type Run = Rc<dyn Fn(&mut Window, &mut App)>;

/// A button of a toast and what pressing it does.
#[derive(Clone)]
struct ToastAction {
    label: SharedString,
    run: Run,
}

impl fmt::Debug for ToastAction {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ToastAction")
            .field("label", &self.label)
            .finish_non_exhaustive()
    }
}

/// Two actions are the same when their buttons read the same.
impl PartialEq for ToastAction {
    fn eq(&self, other: &Self) -> bool {
        self.label == other.label
    }
}

impl Eq for ToastAction {}

/// A short report shown in a corner of the window until it fades.
///
/// Push it with `window.push_notification`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Toast {
    kind: ToastKind,
    title: Option<SharedString>,
    message: SharedString,
    action: Option<ToastAction>,
}

impl Toast {
    fn new(kind: ToastKind, message: impl Into<SharedString>) -> Self {
        Self {
            kind,
            title: None,
            message: message.into(),
            action: None,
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

    /// Adds a button that runs `run`, such as "Undo", and closes the toast.
    /// A toast with a button stays until it is dismissed.
    #[must_use]
    pub fn action(
        mut self,
        label: impl Into<SharedString>,
        run: impl Fn(&mut Window, &mut App) + 'static,
    ) -> Self {
        self.action = Some(ToastAction {
            label: label.into(),
            run: Rc::new(run),
        });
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

    /// What the card holds.
    fn content(&self, cx: &App) -> AnyElement {
        h_flex()
            .items_start()
            .gap_3()
            .pr_2()
            .child(self.badge(cx))
            .child(div().flex_1().min_w_0().child(self.text(cx)))
            .into_any_element()
    }
}

impl From<Toast> for Notification {
    fn from(toast: Toast) -> Self {
        let (vertical, horizontal) = PADDING;
        let action = toast.action.clone();
        // The library's own icon and text columns stay empty, so the card is
        // all content; its surface, border and corners follow the theme.
        let notification = Notification::new()
            .content(move |_, _, cx| toast.content(cx))
            .py(px(vertical))
            .px(px(horizontal))
            .gap_0();
        match action {
            Some(action) => notification.action(move |_, _, cx| {
                let run = Rc::clone(&action.run);
                Button::new("toast-action")
                    .label(action.label.clone())
                    .link()
                    .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                        run(window, cx);
                        this.dismiss(window, cx);
                    }))
            }),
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
    fn a_button_makes_a_toast_another_toast() {
        let plain = Toast::info("Saved.");
        let undoable = Toast::info("Saved.").action("Undo", |_, _| {});
        assert_ne!(plain, undoable);
        assert_eq!(undoable.clone(), undoable);
        assert_ne!(undoable, Toast::info("Saved.").action("Redo", |_, _| {}));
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
