//! The toasts that report what an action did: an icon in the color of the kind, a title when
//! there is one and the message under it.
//!
//! A [`Toast`] becomes the component library's notification, so it stacks, slides in, fades out
//! and hides itself the way every notification does; the card takes its fill, border and corners
//! from the same theme colors as every popover (see [`crate::surface`]) and what is in it is
//! Vireo's. A toast can carry buttons,
//! and then stays until one is pressed or it is closed.

use std::fmt;
use std::path::{MAIN_SEPARATOR, Path};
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

/// Side of the icon's slot, the height of the first line of text so the two share a center.
const SLOT: f32 = 20.0;

/// Side of the icon of the kind.
const ICON: f32 = 16.0;

/// Height of the first line of text.
const LINE: f32 = 20.0;

/// How far a small ghost button sets its text in from its edge.
const GHOST_INSET: f32 = 10.0;

/// The most characters of the folder of a file a toast shows, which a card
/// of the usual width holds on one line.
const FOLDER_CHARS: usize = 40;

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
            Self::Success => IconName::CircleCheck,
            Self::Warning => IconName::TriangleAlert,
            Self::Error => IconName::CircleX,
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
    /// What is said under the message, in the lighter tone of a path. A toast
    /// with one keeps its lines whole instead of wrapping them.
    detail: Option<SharedString>,
    actions: Vec<ToastAction>,
    /// Whether the toast fades even though it has buttons.
    fading: bool,
    /// Gives the notification the identity its pusher chose, so that a toast
    /// pushed again replaces the earlier one.
    name: Option<fn(Notification) -> Notification>,
    /// What runs once the toast is gone, however it went.
    closed: Option<Run>,
}

impl fmt::Debug for Toast {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Toast")
            .field("kind", &self.kind)
            .field("title", &self.title)
            .field("message", &self.message)
            .field("detail", &self.detail)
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
            detail: None,
            actions: Vec::new(),
            fading: false,
            name: None,
            closed: None,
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

    /// A toast for an action that wrote the file `path`: the name of the file,
    /// the folder it is in cut short in the middle to fit on a line, and a
    /// button that shows it in the file manager. It fades like any toast.
    pub fn file(path: &Path) -> Self {
        let name = path.file_name().map_or_else(
            || path.display().to_string(),
            |name| name.to_string_lossy().into_owned(),
        );
        let folder = path
            .parent()
            .map(|folder| shorten_folder(&folder.display().to_string(), FOLDER_CHARS))
            .filter(|folder| !folder.is_empty());
        let shown = path.to_path_buf();
        let mut toast = Self::success(name).fading().action(
            "Show in folder",
            ButtonKind::Ghost,
            move |_, cx| {
                cx.reveal_path(&shown);
            },
        );
        toast.detail = folder.map(SharedString::from);
        toast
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

    /// Lets a toast with buttons fade like one without, for buttons that are
    /// a shortcut rather than something to decide.
    #[must_use]
    pub fn fading(mut self) -> Self {
        self.fading = true;
        self
    }

    /// Names the toast by `T`, so that pushing it again replaces the toast
    /// still on screen instead of stacking a second one.
    #[must_use]
    pub fn replacing<T: 'static>(mut self) -> Self {
        self.name = Some(Notification::id::<T>);
        self
    }

    /// Runs `run` when the toast is gone: after a button ran, and also when it was closed, faded
    /// or replaced without one being pressed.
    #[must_use]
    pub fn on_close(mut self, run: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.closed = Some(Rc::new(run));
        self
    }

    /// The icon of the kind, in its color, centered on the first line of text.
    fn icon(&self, cx: &App) -> AnyElement {
        let tone = Hsla::from(color(self.kind.tone(cx)));
        div()
            .flex_none()
            .size(zoomed(SLOT))
            .flex()
            .items_center()
            .justify_center()
            .child(
                Icon::new(self.kind.icon())
                    .size(zoomed(ICON))
                    .text_color(tone),
            )
            .into_any_element()
    }

    /// The title over the message and what is said under it, or the message
    /// alone.
    fn text(&self, cx: &App) -> AnyElement {
        let theme = cx.theme();
        // A file's lines are cut where they end rather than wrapped, which
        // would break a name or a path in the middle of a word.
        let whole = self.detail.is_some();
        let message = div()
            .min_w_0()
            .when(whole, |line| {
                line.overflow_hidden().text_ellipsis().whitespace_nowrap()
            })
            .child(self.message.clone());
        let detail = self.detail.clone().map(|detail| {
            div()
                .min_w_0()
                .overflow_hidden()
                .text_ellipsis()
                .whitespace_nowrap()
                .text_size(zoomed(11.5))
                .line_height(zoomed(16.0))
                .text_color(theme.muted_foreground.opacity(0.8))
                .child(detail)
        });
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
                .child(
                    message
                        .text_size(zoomed(12.5))
                        .line_height(zoomed(18.0))
                        .text_color(theme.muted_foreground),
                )
                .children(detail)
                .into_any_element(),
            None => v_flex()
                .min_w_0()
                .child(
                    message
                        .text_size(zoomed(13.0))
                        .line_height(zoomed(LINE))
                        .text_color(theme.foreground),
                )
                .children(detail)
                .into_any_element(),
        }
    }

    /// The buttons under the text, which close the toast `notification`.
    fn buttons(&self, notification: &gpui_kit::WeakEntity<Notification>) -> AnyElement {
        // A ghost button shows only its text, which is set in from the edge
        // of the button; the first one is pulled back to line up with the
        // text above it.
        let flush = self
            .actions
            .first()
            .is_some_and(|action| action.kind == ButtonKind::Ghost);
        h_flex()
            .gap_2()
            .pt_2p5()
            .when(flush, |row| row.ml(zoomed(-GHOST_INSET)))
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
            .child(self.icon(cx))
            .child(div().flex_1().min_w_0().child(text))
            .into_any_element()
    }
}

/// `folder` cut to `max` characters by leaving out folders in the middle: its
/// first one, then an ellipsis, then as many of the last ones as fit, as in
/// `C:\Users\…\Work\Vireo`. A folder with no room for even its last name is
/// cut in the middle of that name.
fn shorten_folder(folder: &str, max: usize) -> String {
    if folder.chars().count() <= max {
        return folder.to_owned();
    }
    let separators = ['\\', '/'];
    let parts: Vec<&str> = folder
        .split(separators)
        .filter(|part| !part.is_empty())
        .collect();
    let (Some(first), Some(last)) = (parts.first(), parts.last()) else {
        return cut_middle(folder, max);
    };
    let lead = if folder.starts_with(separators) {
        MAIN_SEPARATOR.to_string()
    } else {
        String::new()
    };
    // What the first folder, the ellipsis and their separators take.
    let mut used = lead.chars().count() + first.chars().count() + 3;
    let mut kept = 0;
    for part in parts[1..].iter().rev() {
        used += part.chars().count() + 1;
        if used > max {
            break;
        }
        kept += 1;
    }
    if kept == 0 {
        return cut_middle(last, max);
    }
    let tail = parts[parts.len() - kept..].join(&String::from(MAIN_SEPARATOR));
    format!("{lead}{first}{MAIN_SEPARATOR}…{MAIN_SEPARATOR}{tail}")
}

/// `text` cut to `max` characters with an ellipsis where its middle was.
fn cut_middle(text: &str, max: usize) -> String {
    let chars: Vec<char> = text.chars().collect();
    if chars.len() <= max {
        return text.to_owned();
    }
    let keep = max.saturating_sub(1);
    let (head, tail) = (keep.div_ceil(2), keep / 2);
    let start: String = chars[..head].iter().collect();
    let end: String = chars[chars.len() - tail..].iter().collect();
    format!("{start}…{end}")
}

impl From<Toast> for Notification {
    fn from(toast: Toast) -> Self {
        let (vertical, horizontal) = PADDING;
        // The library's own icon and text columns stay empty, so the card is
        // all content; its surface, border and corners follow the theme.
        let sticky = !toast.actions.is_empty() && !toast.fading;
        let (name, closed) = (toast.name, toast.closed.clone());
        let notification = Notification::new()
            .content(move |_, _, cx| toast.content(cx))
            .autohide(!sticky)
            .py(zoomed(vertical))
            .px(zoomed(horizontal))
            .gap_0()
            .when_some(closed, |notification, closed| {
                notification.on_close(move |window, cx| closed(window, cx))
            });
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
    fn a_toast_remembers_what_to_run_when_it_is_gone() {
        assert!(Toast::info("a").closed.is_none());
        assert!(Toast::info("a").on_close(|_, _| {}).closed.is_some());
    }

    #[test]
    fn a_toast_can_be_named_to_replace_an_earlier_one() {
        struct Same;
        assert!(Toast::info("a").name.is_none());
        assert!(Toast::info("a").replacing::<Same>().name.is_some());
    }

    #[test]
    fn a_short_folder_is_shown_whole() {
        assert_eq!(shorten_folder("C:\\Users\\jean", 40), "C:\\Users\\jean");
    }

    #[test]
    fn a_long_folder_loses_its_middle_and_keeps_its_ends() {
        let shortened = shorten_folder("C:\\Users\\jean\\Documents\\Work\\Vireo\\exports", 28);
        assert!(shortened.chars().count() <= 28, "{shortened}");
        assert!(shortened.starts_with("C:"));
        assert!(shortened.contains('…'));
        assert!(shortened.ends_with("exports"));
    }

    #[test]
    fn a_folder_with_one_long_name_is_cut_in_the_middle() {
        let shortened = shorten_folder("C:\\a-very-long-folder-name-with-no-end", 16);
        assert_eq!(shortened.chars().count(), 16);
        assert!(shortened.contains('…'));
    }

    #[test]
    fn a_file_toast_names_the_file_and_shows_its_folder() {
        let toast = Toast::file(Path::new("settings.json"));
        assert_eq!(toast.message, "settings.json");
        assert_eq!(toast.detail, None);
        assert_eq!(toast.actions.len(), 1);
        assert!(toast.fading);

        let path = Path::new("exports").join("settings.json");
        let toast = Toast::file(&path);
        assert_eq!(toast.detail.as_deref(), Some("exports"));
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
