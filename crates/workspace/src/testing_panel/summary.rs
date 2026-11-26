//! The block at the top of the panel: the buttons that run tests, stop the run, list them again
//! and watch files, how the last run went, and the field that filters the tree.

use vireo_ui::form::{FieldSize, IconButton, SearchField};
use vireo_ui::gpui::assets::IconName;
use vireo_ui::gpui::component::{ActiveTheme as _, Icon, Sizable as _, Theme, h_flex};
use vireo_ui::gpui::prelude::FluentBuilder as _;
use vireo_ui::gpui::{
    AnyElement, Context, FontWeight, Hsla, InteractiveElement as _, IntoElement,
    ParentElement as _, Styled as _, div, relative,
};
use vireo_ui::loading::Spinner;
use vireo_ui::sidebar::{INSET, LinkButton, SummaryLine, controls, toolbar};
use vireo_ui::tip::Tipped;

use super::{RunRequest, TestEvent, TestPanel};
use crate::tasks::status::duration_text;
use crate::testing::model::Counts;
use vireo_ui::zoom::zoomed;

impl TestPanel {
    /// The buttons, the summary of the last run and the filter, in one block.
    pub(super) fn render_summary(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let counts = self.suite.counts();
        controls()
            .child(self.render_toolbar(&counts, cx))
            .child(self.render_tally(&counts, &theme))
            .children(has_run(&counts).then(|| progress(&counts, &theme)))
            .child(self.render_filter(cx))
            .into_any_element()
    }

    /// What the last run found, as icons and counts, and how long it took; before there is a
    /// run, how many tests there are.
    fn render_tally(&self, counts: &Counts, theme: &Theme) -> impl IntoElement + use<> {
        // Icons and numbers keep the line short; the tip says the word.
        let tally = |at: usize, icon: IconName, count: usize, color: Hsla, word: &str| {
            (count > 0).then(|| {
                Tipped::new(
                    ("tests-tally", at),
                    format!("{count} {word}"),
                    h_flex()
                        .id(("tests-tally", at))
                        .gap_1()
                        .items_center()
                        .child(Icon::new(icon).with_size(zoomed(13.0)).text_color(color))
                        .child(
                            div()
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(theme.foreground)
                                .child(count.to_string()),
                        ),
                )
            })
        };
        let took = match (self.is_running(), self.took) {
            (true, _) => Some(format!(
                "{} of {}",
                counts.done(),
                counts.done() + counts.running
            )),
            (false, Some(took)) => Some(duration_text(took)),
            (false, None) => None,
        };
        let line = if has_run(counts) {
            div().child(
                h_flex()
                    .w_full()
                    .gap_x_3()
                    .items_center()
                    .children(tally(
                        0,
                        IconName::CircleCheck,
                        counts.passed,
                        theme.success,
                        "passed",
                    ))
                    .children(tally(
                        1,
                        IconName::CircleX,
                        counts.failed,
                        theme.danger,
                        "failed",
                    ))
                    .children(tally(
                        2,
                        IconName::CircleSlash,
                        counts.skipped,
                        theme.muted_foreground,
                        "skipped",
                    ))
                    .children(took.map(|took| div().ml_auto().child(took))),
            )
        } else {
            div().child(match counts.total {
                0 => "No tests".to_owned(),
                1 => "1 test, not run yet".to_owned(),
                total => format!("{total} tests, not run yet"),
            })
        };
        SummaryLine::new(line).when(self.is_running(), |line| {
            line.lead(Spinner::new().size(13.0).color(theme.primary))
        })
    }

    /// The one thing to do, run every test or stop the run, with what else there is to do beside
    /// it: run those that failed, and watch files.
    fn render_toolbar(&self, counts: &Counts, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let idle = !self.is_running();
        let has_tests = !self.suite.is_empty();
        let run_or_stop = if idle {
            LinkButton::new("tests-run-all", "Run all")
                .icon(IconName::Play)
                .tinted()
                .disabled(!has_tests)
                .on_click(cx.listener(|_, _, _, cx| cx.emit(TestEvent::Run(RunRequest::All))))
        } else {
            LinkButton::new("tests-stop", "Stop")
                .icon(IconName::Square)
                .tinted()
                .danger()
                .on_click(cx.listener(|_, _, _, cx| cx.emit(TestEvent::Stop)))
        };
        // Icons, so that the row fits the narrowest sidebar.
        let failed = IconButton::new("tests-run-failed", IconName::ListRestart)
            .size(FieldSize::Small)
            .disabled(!idle || counts.failed == 0)
            .tooltip("Run the Tests That Failed")
            .on_click(cx.listener(|_, _, _, cx| cx.emit(TestEvent::Run(RunRequest::Failed))));
        toolbar()
            .child(run_or_stop)
            .child(div().flex_1())
            .child(failed)
            .child(
                IconButton::new("tests-watch", IconName::Eye)
                    .size(FieldSize::Small)
                    .tooltip("Run a File's Tests When It Is Saved")
                    .toggled(self.watching)
                    .on_click(cx.listener(|this, _, _, cx| this.toggle_watching(cx))),
            )
    }

    /// The filter field, with the button that keeps only failed tests.
    fn render_filter(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        toolbar().child(
            SearchField::new("tests-filter", &self.filter)
                .size(FieldSize::Small)
                .toggle(
                    IconButton::new("tests-only-failed", IconName::ListFilter)
                        .tooltip("Show Only Failed Tests")
                        .toggled(self.only_failed)
                        .on_click(cx.listener(|this, _, _, cx| this.toggle_only_failed(cx))),
                ),
        )
    }
}

/// Whether there is anything for the bar to show: tests that ran or are running.
fn has_run(counts: &Counts) -> bool {
    counts.done() > 0 || counts.running > 0
}

/// A thin bar split in the shares of passed, failed, skipped and running tests, as wide as the
/// fields above and below it.
fn progress(counts: &Counts, theme: &Theme) -> impl IntoElement + use<> {
    let total = counts.total.max(1);
    #[expect(clippy::cast_precision_loss, reason = "a share of a bar")]
    let share = |count: usize| relative(count as f32 / total as f32);
    let segment =
        |count: usize, color: Hsla| (count > 0).then(|| div().h_full().w(share(count)).bg(color));
    div()
        .w_full()
        .flex_none()
        .px(zoomed(INSET))
        .pt(zoomed(2.0))
        .pb(zoomed(3.0))
        .child(
            h_flex()
                .h(zoomed(3.0))
                .w_full()
                .rounded_full()
                .overflow_hidden()
                .bg(theme.border.opacity(0.6))
                .children(segment(counts.passed, theme.success))
                .children(segment(counts.failed, theme.danger))
                .children(segment(counts.skipped, theme.muted_foreground.opacity(0.5)))
                .children(segment(counts.running, theme.primary.opacity(0.6))),
        )
}
