//! The commit box: the message, a line under it with how the subject stands and the split button
//! that commits, and the error that stopped the last operation.

use vireo_ui::form::{FieldSize, IconButton, SplitButton, TextArea};
use vireo_ui::gpui::assets::IconName;
use vireo_ui::gpui::component::{ActiveTheme as _, Icon, Sizable as _, Theme, h_flex, v_flex};
use vireo_ui::gpui::prelude::FluentBuilder as _;
use vireo_ui::gpui::{
    AnyElement, Context, Hsla, InteractiveElement as _, IntoElement, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, WeakEntity, Window, div,
};
use vireo_ui::menu::{Menu, MenuItem};
use vireo_ui::sidebar::{self, INSET, toolbar};
use vireo_ui::tip::{Tip, Tipped};

use super::message::{self, Blocker, Counts, SubjectHint, SubjectLevel};
use super::{AfterCommit, Hooks, Load, ScmPanel};
use crate::actions::ShowRestrictions;
use crate::trust::Limit;
use vireo_ui::zoom::zoomed;

/// The key that commits from the message box: Command on macOS, Control elsewhere.
const COMMIT_KEYS: &str = if cfg!(target_os = "macos") {
    "Cmd+Enter"
} else {
    "Ctrl+Enter"
};

/// What the empty message box says: with the key that commits, unless the sidebar is too
/// narrow to hold it.
pub(super) fn message_placeholder(narrow: bool) -> String {
    if narrow {
        "Message".to_owned()
    } else {
        format!("Message ({COMMIT_KEYS} to commit)")
    }
}

impl ScmPanel {
    /// Words the placeholder of the message box for the width of the sidebar.
    pub(super) fn fit_placeholder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let placeholder = message_placeholder(sidebar::is_narrow(cx));
        if self.placeholder != placeholder {
            self.message.update(cx, |state, cx| {
                state.set_placeholder(placeholder.clone(), window, cx);
            });
            self.placeholder = placeholder;
        }
    }

    /// The message box, the line under it and the last error.
    pub(super) fn render_commit_box(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let message = self.message.read(cx).value().to_string();
        let counts = self.counts;
        let blocker = message::blocker(self.busy, self.amend, self.has_changes(), &message);
        v_flex()
            .flex_none()
            .child(
                toolbar().child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(TextArea::new("scm-message", &self.message).quiet(true)),
                ),
            )
            .child(
                toolbar()
                    .justify_between()
                    .gap_2()
                    .child(self.render_message_hint(&message, cx))
                    .child(self.render_commit_button(blocker, counts, cx)),
            )
            .children((self.hooks == Hooks::Off).then(|| Self::render_restricted_note(cx)))
            .children(self.render_error(cx).map(|error| {
                div()
                    .w_full()
                    .px(zoomed(INSET))
                    .py(zoomed(3.0))
                    .child(error)
            }))
    }

    /// The line that says git runs without the repository's hooks, with the way to trust the
    /// folder.
    fn render_restricted_note(cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let (warning, muted, foreground) =
            (theme.warning, theme.muted_foreground, theme.foreground);
        Tipped::new(
            "scm-restricted-tip",
            Tip::new("Restricted mode").detail(Limit::Git.reason()),
            h_flex()
                .id("scm-restricted")
                .w_full()
                .px(zoomed(INSET))
                .py(zoomed(3.0))
                .gap_1p5()
                .items_center()
                .text_size(zoomed(11.0))
                .text_color(muted)
                .cursor_pointer()
                .hover(move |style| style.text_color(foreground))
                .child(
                    Icon::new(IconName::ShieldAlert)
                        .with_size(zoomed(12.0))
                        .text_color(warning),
                )
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .child("Hooks and git programs are off"),
                )
                .on_click(|_, window, cx| {
                    window.dispatch_action(Box::new(ShowRestrictions), cx);
                }),
        )
        .into_any_element()
    }

    /// Left of the commit button: the amend notice or the length of the subject.
    fn render_message_hint(&self, message: &str, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let notice: Option<AnyElement> = if self.amend {
            Some(Self::render_amend_notice(&theme, cx))
        } else {
            message::subject_hint(message).map(|hint| subject_counter(hint, &theme))
        };
        div()
            .min_w_0()
            .overflow_hidden()
            .text_size(zoomed(11.0))
            .text_color(theme.muted_foreground)
            .children(notice)
    }

    /// The chip that says the next commit rewrites the last one, and ends it when clicked.
    fn render_amend_notice(theme: &Theme, cx: &mut Context<Self>) -> AnyElement {
        let warning = theme.warning;
        Tipped::new(
            "scm-amending-tip",
            Tip::new("Stop amending the last commit"),
            h_flex()
                .id("scm-amending")
                .h(zoomed(18.0))
                .pl_1p5()
                .pr_1()
                .gap_1()
                .items_center()
                .rounded(zoomed(9.0))
                .bg(warning.opacity(0.14))
                .text_color(warning)
                .cursor_pointer()
                .hover(move |style| style.bg(warning.opacity(0.24)))
                .child(Icon::new(IconName::Pencil).with_size(zoomed(11.0)))
                .child("Amending")
                .child(Icon::new(IconName::X).with_size(zoomed(11.0)))
                .on_click(cx.listener(|this, _, window, cx| this.toggle_amend(window, cx))),
        )
        .into_any_element()
    }

    /// The commit button, with an arrow that opens the ways to commit, push or sync, and amend.
    /// When it cannot commit, its tooltip says why.
    fn render_commit_button(
        &self,
        blocker: Option<Blocker>,
        counts: Counts,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let (amend, can_amend) = (self.amend, self.head.is_some());
        // The key that commits is told only while there is a commit to make.
        let tip = match blocker {
            Some(blocker) => Tip::new(blocker.reason()),
            None => Tip::new(message::commit_tooltip(amend, counts)).keys(COMMIT_KEYS),
        };
        let panel = cx.entity().downgrade();
        SplitButton::new("scm-commit", message::commit_label(amend, counts.staged))
            .size(FieldSize::Small)
            .disabled(blocker.is_some())
            .busy(self.busy)
            .tooltip(tip)
            .menu_tooltip("More Commit Actions")
            .on_click(cx.listener(|this, _, window, cx| {
                this.commit(AfterCommit::Nothing, window, cx);
            }))
            .menu(move |_, _| commit_menu(&panel, amend, can_amend, blocker))
    }

    /// Why the last operation failed, or why the repository could not be read.
    pub(super) fn render_error(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let theme = cx.theme().clone();
        let text = self.error.clone().or_else(|| match &self.load {
            Load::Failed(error) => Some(error.clone()),
            _ => None,
        })?;
        let danger = theme.danger;
        Some(
            h_flex()
                .items_start()
                .gap_2()
                .py_1p5()
                .pl_2()
                .pr_1()
                .rounded(theme.radius)
                .bg(danger.opacity(0.1))
                .child(
                    div().flex_none().pt(zoomed(2.0)).child(
                        Icon::new(IconName::TriangleAlert)
                            .with_size(zoomed(14.0))
                            .text_color(danger),
                    ),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_size(zoomed(12.0))
                        .text_color(theme.foreground)
                        .child(text),
                )
                .when(self.error.is_some(), |el| {
                    el.child(
                        IconButton::new("scm-dismiss-error", IconName::X)
                            .row()
                            .tooltip("Dismiss")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.error = None;
                                cx.notify();
                            })),
                    )
                })
                .into_any_element(),
        )
    }
}

/// How long the subject is, in the color of how it stands: calm while short, a warning past 50
/// characters and an error past 72.
fn subject_counter(hint: SubjectHint, theme: &Theme) -> AnyElement {
    let (color, advice): (Hsla, &str) = match hint.level {
        SubjectLevel::Short => (
            theme.muted_foreground,
            "A short subject reads well in a list.",
        ),
        SubjectLevel::Long => (
            theme.warning,
            "Past 50 characters; try to keep the subject short.",
        ),
        SubjectLevel::TooLong => (
            theme.danger,
            "Past 72 characters: most tools cut the subject off.",
        ),
    };
    Tipped::new(
        "scm-subject-tip",
        Tip::new(format!("Subject line: {} characters", hint.length)).detail(advice),
        div()
            .id("scm-subject")
            .text_color(color)
            .child(format!("{}/{}", hint.length, hint.limit)),
    )
    .into_any_element()
}

/// What the arrow of the commit button offers. Amending rewrites a commit that may be published
/// already, which a plain push refuses, so it comes without the push variants.
fn commit_menu(
    panel: &WeakEntity<ScmPanel>,
    amend: bool,
    can_amend: bool,
    blocker: Option<Blocker>,
) -> Menu {
    let stopped = blocker.is_some();
    let item = |label, icon, after: AfterCommit| {
        MenuItem::new(label)
            .icon(icon)
            .on_view(panel, move |this, window, cx| {
                this.commit(after, window, cx);
            })
    };
    Menu::new()
        .item(item("Commit", IconName::Check, AfterCommit::Nothing).disabled(stopped))
        .item(
            item("Commit & Push", IconName::ArrowUp, AfterCommit::Push).disabled(amend || stopped),
        )
        .item(
            item("Commit & Sync", IconName::RefreshCw, AfterCommit::Sync)
                .disabled(amend || stopped),
        )
        .separator()
        .item(
            MenuItem::new("Amend Last Commit")
                .icon(IconName::Pencil)
                .checked(amend)
                .disabled(!amend && !can_amend)
                .on_view(panel, ScmPanel::toggle_amend),
        )
}
