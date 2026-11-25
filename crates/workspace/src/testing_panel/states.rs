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

use super::{Load, TestEvent, TestPanel};
use crate::scm_panel::state_card;
use vireo_ui::zoom::zoomed;

impl TestPanel {
    /// What stands for the list while there is none to show: a card, or in
    /// a section among several folders a line.
    pub(super) fn state(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if self.is_compact() {
            return self.quiet_state(cx);
        }
        let theme = cx.theme().clone();
        let empty = self.suite.is_empty();
        match self.load {
            Load::Idle | Load::Listing if empty => Some(
                state_card(
                    IconName::FlaskConical,
                    theme.primary,
                    "Listing tests",
                    "Building the tests and asking each tool for its list. A first run can take a minute.",
                    &theme,
                )
                .child(
                    div()
                        .mt_2()
                        .child(Spinner::new().size(16.0).color(theme.muted_foreground)),
                )
                .into_any_element(),
            ),
            Load::Ready if empty && self.problems.is_empty() => Some(
                state_card(
                    IconName::FlaskConical,
                    theme.muted_foreground,
                    "No tests found",
                    &self.none_found(),
                    &theme,
                )
                .child(Self::retry_button(cx))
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
                    state_card(icon, color, &title, "", &theme)
                        .child(reason_box(&problem.reason, cx))
                        .child(Self::retry_button(cx))
                        .into_any_element(),
                )
            }
            _ if self.rows.is_empty() => Some(
                state_card(
                    IconName::SearchX,
                    theme.muted_foreground,
                    "No tests match",
                    "Change the filter to see more of them.",
                    &theme,
                )
                .into_any_element(),
            ),
            _ => None,
        }
    }

    /// [`state`](Self::state) for a section that has no room for a card: the
    /// same words, in a line that is out of the way.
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
                quiet_line(
                    quiet_icon(IconName::FlaskConical, muted),
                    "No tests found",
                    muted,
                    Some(Self::retry_icon(cx)),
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
                        .child(
                            div()
                                .px_3()
                                .pb_1p5()
                                .text_size(zoomed(11.5))
                                .text_color(muted)
                                .line_clamp(3)
                                .child(problem.reason),
                        )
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

    /// Why there is nothing to list: no tool has tests here, or one has none.
    fn none_found(&self) -> String {
        if self.tools.is_empty() {
            "Vireo lists the tests of Rust, JavaScript and TypeScript, Python, Go, .NET, Java, PHP, Ruby, Elixir, Dart and Swift projects. Open a folder that has some."
                .to_owned()
        } else {
            format!(
                "{} lists no tests in this folder.",
                self.tools.join(" and ")
            )
        }
    }

    fn retry_button(cx: &mut Context<Self>) -> Div {
        div().mt_3().child(
            Button::new("tests-retry", "List Tests Again")
                .kind(ButtonKind::Secondary)
                .icon(IconName::RefreshCw)
                .on_click(cx.listener(|_, _, _, cx| cx.emit(TestEvent::Discover))),
        )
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
                .mx_2()
                .mt_2()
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
/// or in a section among several folders a line.
pub(crate) fn elsewhere(compact: bool, theme: &Theme) -> AnyElement {
    if compact {
        return quiet_line(
            quiet_icon(IconName::FlaskConical, theme.muted_foreground),
            "Tests run on this machine only",
            theme.muted_foreground,
            None,
        )
        .into_any_element();
    }
    state_card(
        IconName::FlaskConical,
        theme.muted_foreground,
        "Tests run on this machine",
        "Open a folder on this computer to list its tests.",
        theme,
    )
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
        .h(zoomed(FieldSize::Small.height()))
        .px_3()
        .gap_1p5()
        .items_center()
        .text_size(zoomed(12.0))
        .text_color(color)
        .child(mark)
        .child(div().flex_1().min_w_0().truncate().child(text.to_owned()))
        .children(action)
}

/// The reason, in the code font, cut to a few lines.
fn reason_box(reason: &str, cx: &mut Context<TestPanel>) -> impl IntoElement + use<> {
    let theme = cx.theme().clone();
    div()
        .mt_2()
        .w_full()
        .max_h(zoomed(160.0))
        .overflow_hidden()
        .p_2()
        .rounded(theme.radius)
        .border_1()
        .border_color(theme.border)
        .bg(theme.secondary.opacity(0.5))
        .font_family(theme.mono_font_family.clone())
        .text_size(zoomed(11.5))
        .text_color(theme.muted_foreground)
        .child(reason.to_owned())
}
