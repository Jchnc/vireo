//! What the panel shows where there is no list of tests: while the tools
//! build and list them, when they found none, when they could not, and when
//! the filter keeps none.

use vireo_ui::form::{Button, ButtonKind, FieldSize, IconButton};
use vireo_ui::gpui::assets::IconName;
use vireo_ui::gpui::component::{ActiveTheme as _, Icon, Sizable as _, Theme, h_flex, v_flex};
use vireo_ui::gpui::{
    AnyElement, Context, Div, FontWeight, Hsla, IntoElement, ParentElement as _, Styled as _, div,
    px,
};
use vireo_ui::loading::Spinner;
use vireo_ui::sidebar::{EmptyState, INSET, ROW_INSET};

use super::{Load, TestEvent, TestPanel};
use crate::actions::TrustFolder;
use crate::trust::Limit;
use vireo_ui::zoom::{crisp, zoomed};

impl TestPanel {
    /// What stands for the list while there is none to show. With no tests at all it is a
    /// quiet line, since there is nothing to sum up or filter; when only the filter keeps
    /// none, a card, or in a section among several folders a line.
    pub(super) fn state(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if self.restricted {
            return Some(self.restricted_state(cx));
        }
        if self.is_compact() || self.is_vacant() {
            return self.quiet_state(cx);
        }
        self.rows.is_empty().then(|| {
            EmptyState::new(IconName::SearchX, "No tests match")
                .hint("Change the filter to see more of them.")
                .into_any_element()
        })
    }

    /// What stands for the tests of a folder that is restricted: that they are off, why, and the
    /// button that trusts the folder.
    fn restricted_state(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        if self.is_compact() {
            return v_flex()
                .child(quiet_line(
                    quiet_icon(IconName::ShieldAlert, theme.warning),
                    "Tests are off",
                    theme.foreground,
                    None,
                ))
                .child(quiet_note(
                    Limit::Tests.reason().to_owned(),
                    theme.muted_foreground,
                ))
                .into_any_element();
        }
        EmptyState::new(IconName::ShieldAlert, "Tests are off")
            .hint(Limit::Tests.reason())
            .action(
                Button::new("tests-trust", "Trust Folder")
                    .kind(ButtonKind::Primary)
                    .size(FieldSize::Small)
                    .on_click(|_, window, cx| {
                        window.dispatch_action(Box::new(TrustFolder), cx);
                    }),
            )
            .into_any_element()
    }

    /// [`state`](Self::state) in a line that is out of the way: the same words, for a section
    /// that has no room for a card and a panel that has no tests to make one for.
    fn quiet_state(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let theme = cx.theme().clone();
        let muted = theme.muted_foreground;
        let empty = self.suite.is_empty();
        match self.load {
            Load::Idle | Load::Listing if empty => Some(
                quiet_line(
                    div()
                        .flex_none()
                        .child(Spinner::new().size(13.0).color(muted)),
                    "Listing tests…",
                    muted,
                    None,
                )
                .into_any_element(),
            ),
            Load::Ready if empty && self.problems.is_empty() => Some(
                v_flex()
                    .child(quiet_line(
                        quiet_icon(IconName::FlaskConical, muted),
                        "No tests found",
                        muted,
                        Some(Self::retry_icon(cx)),
                    ))
                    .children(
                        self.none_found()
                            .filter(|_| !self.is_compact())
                            .map(|note| quiet_note(note, muted)),
                    )
                    .into_any_element(),
            ),
            Load::Ready if empty => {
                let problem = self.problems.first().cloned().unwrap_or_default();
                let (icon, color, title) = if problem.missing {
                    (
                        IconName::PackageOpen,
                        theme.primary,
                        format!("{} needs to be installed", problem.tool),
                    )
                } else {
                    (
                        IconName::TriangleAlert,
                        theme.warning,
                        format!("{} could not list its tests", problem.tool),
                    )
                };
                Some(
                    v_flex()
                        .child(quiet_line(
                            quiet_icon(icon, color),
                            &title,
                            theme.foreground,
                            Some(Self::retry_icon(cx)),
                        ))
                        .child(quiet_note(problem.reason, muted).line_clamp(3))
                        .into_any_element(),
                )
            }
            _ if self.rows.is_empty() => Some(
                quiet_line(
                    quiet_icon(IconName::SearchX, muted),
                    "No tests match",
                    muted,
                    None,
                )
                .into_any_element(),
            ),
            _ => None,
        }
    }

    /// The button that lists the tests again, for a line.
    fn retry_icon(cx: &mut Context<Self>) -> IconButton {
        IconButton::new("tests-retry", IconName::RefreshCw)
            .row()
            .tooltip("List Tests Again")
            .on_click(cx.listener(|_, _, _, cx| cx.emit(TestEvent::Discover)))
    }

    /// What the tools that looked say of the folder, when any did: that they list no tests in it.
    fn none_found(&self) -> Option<String> {
        (!self.tools.is_empty()).then(|| {
            format!(
                "{} lists no tests in this folder.",
                self.tools.join(" and ")
            )
        })
    }

    /// A card over the list for each tool that could not list its tests,
    /// while others could: what is missing and how to get it, or that the
    /// listing failed.
    pub(super) fn render_problems(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if self.suite.is_empty() || self.problems.is_empty() {
            return None;
        }
        let theme = cx.theme().clone();
        let cards = self.problems.iter().map(|problem| {
            let (icon, color, title, hint) = if problem.missing {
                let mut lines = problem.reason.lines();
                let title = lines.next().unwrap_or_default().to_owned();
                let hint = lines.collect::<Vec<_>>().join(" ");
                (IconName::PackageOpen, theme.primary, title, hint)
            } else {
                (
                    IconName::TriangleAlert,
                    theme.warning,
                    format!("{} could not list its tests", problem.tool),
                    String::new(),
                )
            };
            h_flex()
                .mx(zoomed(INSET))
                .mt(zoomed(INSET))
                .px_2()
                .py_1p5()
                .gap_2()
                .items_start()
                .rounded(theme.radius)
                .border_1()
                .border_color(color.opacity(0.35))
                .bg(color.opacity(0.08))
                .text_size(zoomed(12.0))
                .child(
                    div()
                        .flex_none()
                        .mt(zoomed(1.0))
                        .child(Icon::new(icon).with_size(zoomed(14.0)).text_color(color)),
                )
                .child(
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .gap_0p5()
                        .child(div().font_weight(FontWeight::MEDIUM).child(title))
                        .children(
                            (!hint.is_empty())
                                .then(|| div().text_color(theme.muted_foreground).child(hint)),
                        ),
                )
        });
        Some(v_flex().children(cards).into_any_element())
    }
}

/// What a folder on another machine shows, where tests cannot run: a card,
/// or in a section among several folders a line. `files_only` is the name of the host when it
/// only transfers files, which is then said to be why.
pub(crate) fn elsewhere(compact: bool, files_only: Option<&str>, theme: &Theme) -> AnyElement {
    if compact {
        let line = files_only.map_or_else(
            || "Tests run on this machine only".to_owned(),
            |host| format!("{host} only transfers files"),
        );
        return quiet_line(
            quiet_icon(IconName::FlaskConical, theme.muted_foreground),
            &line,
            theme.muted_foreground,
            None,
        )
        .into_any_element();
    }
    let (title, hint) = match files_only {
        Some(host) => (
            format!("Tests cannot run on {host}"),
            format!(
                "{host} is an SFTP connection: it only transfers files, so nothing is run there. \
                 Open a folder on this computer to list its tests."
            ),
        ),
        None => (
            "Tests run on this machine".to_owned(),
            "Open a folder on this computer to list its tests.".to_owned(),
        ),
    };
    EmptyState::new(IconName::FlaskConical, title)
        .hint(hint)
        .into_any_element()
}

/// The icon of a line of [`quiet_line`].
fn quiet_icon(icon: IconName, color: Hsla) -> Div {
    div()
        .flex_none()
        .child(Icon::new(icon).with_size(px(13.0)).text_color(color))
}

/// One quiet line for a state: its `mark`, `text` and, at the end, an
/// optional button.
fn quiet_line(mark: Div, text: &str, color: Hsla, action: Option<IconButton>) -> Div {
    h_flex()
        .w_full()
        .h(crisp(FieldSize::Small.height()))
        .px(zoomed(ROW_INSET))
        .gap_1p5()
        .items_center()
        .text_size(zoomed(12.0))
        .text_color(color)
        .child(mark)
        .child(div().flex_1().min_w_0().truncate().child(text.to_owned()))
        .children(action)
}

/// Smaller text under a [`quiet_line`], which says more of it, cut to two lines.
fn quiet_note(text: String, color: Hsla) -> Div {
    div()
        .px(zoomed(ROW_INSET))
        .pb_1p5()
        .text_size(zoomed(11.5))
        .text_color(color)
        .line_clamp(2)
        .child(text)
}
