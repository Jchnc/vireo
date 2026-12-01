//! The tree of groups and tests.

use std::ops::Range;
use std::time::Duration;

use vireo_ui::form::IconButton;
use vireo_ui::gpui::assets::IconName;
use vireo_ui::gpui::component::{ActiveTheme as _, Icon, Sizable as _, Theme, h_flex};
use vireo_ui::gpui::prelude::FluentBuilder as _;
use vireo_ui::gpui::{
    AnyElement, Context, FontWeight, Hsla, IntoElement, ParentElement as _, Styled as _, div,
    uniform_list,
};
use vireo_ui::gpui::{InteractiveElement as _, StatefulInteractiveElement as _};
use vireo_ui::list::{Disclosure, ListRow, Scope, TREE_GROUP};
use vireo_ui::loading::Spinner;
use vireo_ui::scrolled;
use vireo_ui::sidebar;

use super::{RunRequest, TestEvent, TestPanel};
use crate::file_icons;
use crate::tasks::status::duration_text;
use crate::testing::model::{Counts, GroupKind, Status};
use crate::testing::runner;
use crate::testing::tree::{Node, NodeKind};
use crate::tree_guides::{self, indent};
use vireo_ui::zoom::zoomed;

/// The icon and color that tell how a test went.
fn look(status: Status, theme: &Theme) -> (IconName, Hsla) {
    match status {
        Status::Passed => (IconName::CircleCheck, theme.success),
        Status::Failed => (IconName::CircleX, theme.danger),
        Status::Skipped => (IconName::CircleSlash, theme.muted_foreground),
        Status::Running => (IconName::LoaderCircle, theme.primary),
        Status::NotRun => (IconName::CircleDashed, theme.muted_foreground.opacity(0.7)),
    }
}

/// How long a test took: milliseconds under a second, as the status bar
/// words longer times.
fn took_text(took: Duration) -> String {
    if took < Duration::from_secs(1) {
        format!("{} ms", took.as_millis())
    } else {
        duration_text(took)
    }
}

fn row_button(id: &'static str, icon: IconName, tip: &'static str) -> IconButton {
    IconButton::new(id, icon).row().tooltip(tip)
}

impl TestPanel {
    pub(super) fn render_tree(&self, cx: &mut Context<Self>) -> AnyElement {
        scrolled(
            uniform_list(
                "test-rows",
                self.rows.len(),
                cx.processor(|this, range: Range<usize>, _, cx| {
                    let scope = this.guide_scope(range.end, cx);
                    range
                        .filter_map(|row| this.render_row(row, scope.as_ref(), cx))
                        .collect::<Vec<_>>()
                }),
            )
            .track_scroll(&self.scroll)
            .size_full()
            .px_1(),
            &self.scroll,
        )
        .group(TREE_GROUP)
        .into_any_element()
    }

    /// The group around the selected row, whose guide shows stronger, as far
    /// as the rows before `limit`.
    fn guide_scope(&self, limit: usize, cx: &Context<Self>) -> Option<Scope> {
        let key = self.selected.as_deref();
        let node = |row: usize| self.rows.get(row).and_then(|&node| self.tree.node(node));
        let selected =
            (0..self.rows.len()).find(|&row| node(row).is_some_and(|n| Some(&*n.key) == key));
        tree_guides::scope(
            self.rows.len(),
            selected,
            limit,
            |row| node(row).map_or(0, |node| node.depth),
            cx,
        )
    }

    fn render_row(
        &self,
        row: usize,
        scope: Option<&Scope>,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let index = *self.rows.get(row)?;
        let node = self.tree.node(index)?.clone();
        let theme = cx.theme().clone();
        let narrow = sidebar::is_narrow(cx);
        let listed = ListRow::new(("test-row", row))
            .w_full()
            .indent(indent(node.depth))
            .when_some(
                tree_guides::guides(row, node.depth, scope, cx),
                ListRow::guides,
            )
            .selected(self.selected.as_deref() == Some(&node.key));
        let row = match node.kind {
            NodeKind::Test => self.test_row(listed, &node, narrow, &theme),
            NodeKind::Group(kind) => self.group_row(listed, &node, kind, index, &theme, cx),
        };
        let cases = node.cases.clone();
        let key = node.key.clone();
        // The output is one click away in the panel's header; a narrow row keeps only the run.
        let output = (!narrow).then(|| {
            row_button("test-output", IconName::SquareTerminal, "Show Output")
                .on_click(cx.listener(|_, _, _, cx| cx.emit(TestEvent::ShowOutput)))
        });
        let run = row_button("test-run", IconName::Play, "Run").on_click(cx.listener({
            let cases = cases.clone();
            move |_, _, _, cx| {
                cx.emit(TestEvent::Run(RunRequest::Cases(cases.clone())));
            }
        }));
        // Only the tests that a debug adapter follows have a button for it.
        let debug = self.debuggable(&cases).then(|| {
            row_button("test-debug", IconName::Bug, "Debug").on_click(cx.listener({
                let cases = cases.clone();
                move |_, _, _, cx| {
                    cx.emit(TestEvent::Debug(RunRequest::Cases(cases.clone())));
                }
            }))
        });
        Some(
            row.actions(debug.into_iter().chain(std::iter::once(run)).chain(output))
                .on_click(cx.listener(move |this, _, _, cx| this.click_node(&key, cx)))
                .into_any_element(),
        )
    }

    /// Whether a debug session follows the tests at these positions of the suite: their tool
    /// has a debug adapter, and they are what one session runs.
    fn debuggable(&self, cases: &Range<usize>) -> bool {
        let Some(chosen) = self.suite.cases().get(cases.clone()) else {
            return false;
        };
        if chosen
            .first()
            .is_some_and(|case| crate::testing::provider::debuggable(case.runner))
        {
            return chosen.iter().all(|case| case.runner == chosen[0].runner);
        }
        chosen
            .first()
            .and_then(|case| runner::by_id(case.runner))
            .and_then(runner::TestRunner::debugger)
            .is_some()
            && runner::Debugger::follows(chosen)
    }

    /// A test: its status as the icon, its time at the end.
    fn test_row(&self, row: ListRow, node: &Node, narrow: bool, theme: &Theme) -> ListRow {
        let case = node.cases.start;
        let outcome = self.suite.outcome(case);
        let (icon, color) = look(outcome.status, theme);
        let row = if outcome.status == Status::Running {
            row.disclosure(Disclosure::Leaf).field(
                div()
                    .flex_none()
                    .child(Spinner::new().size(14.0).color(color)),
            )
        } else {
            row.disclosure(Disclosure::Leaf)
                .icon(icon)
                .icon_color(color)
        };
        let row = row.label(node.label.clone());
        match outcome.took {
            // The time is what a narrow row gives up first.
            Some(took) if !narrow => row.detail(took_text(took)).detail_end().keep_detail(),
            _ => row,
        }
    }

    /// A package, file or module: its counts at the end.
    fn group_row(
        &self,
        row: ListRow,
        node: &Node,
        kind: GroupKind,
        index: usize,
        theme: &Theme,
        cx: &Context<Self>,
    ) -> ListRow {
        let counts = self.counts.get(index).copied().unwrap_or_default();
        let tint = match counts.status() {
            Status::Failed => theme.danger,
            Status::Passed => theme.success,
            _ => theme.muted_foreground,
        };
        let folded = self.folded.contains(&node.key);
        let disclosure = if folded {
            Disclosure::Collapsed
        } else {
            Disclosure::Expanded
        };
        let row = row.disclosure(disclosure);
        let narrow = sidebar::is_narrow(cx);
        // A file is named by its path, which a narrow row cuts down to the file itself.
        let name = node.label.rsplit('/').next().unwrap_or(&node.label);
        let label = if narrow && kind == GroupKind::File {
            name.to_owned()
        } else {
            node.label.clone()
        };
        let row = match kind {
            GroupKind::Tool(id) => {
                let icon = runner::by_id(id).map_or("tests", |tool| tool.icon());
                row.file_icon(file_icons::of_name(icon, IconName::FlaskConical, cx))
            }
            GroupKind::Package => row.icon(IconName::Package).icon_color(tint),
            GroupKind::Module => row.icon(IconName::Boxes).icon_color(tint),
            GroupKind::File => row.file_icon(file_icons::of_name(name, IconName::FileCode, cx)),
        };
        row.label(
            div()
                .font_weight(if matches!(kind, GroupKind::Package | GroupKind::Tool(_)) {
                    FontWeight::SEMIBOLD
                } else {
                    FontWeight::NORMAL
                })
                .child(label),
        )
        .trailing(group_tally(&counts, narrow, theme))
    }

    /// A click on a node: a group folds or unfolds, a test is shown in its
    /// file.
    fn click_node(&mut self, key: &str, cx: &mut Context<Self>) {
        self.select(Some(key.to_owned()), cx);
        let Some(node) = self.tree.find(key).and_then(|index| self.tree.node(index)) else {
            return;
        };
        if node.is_group() {
            self.toggle_folded(key, cx);
        } else if let Some(location) = &self.suite.cases()[node.cases.start].location {
            cx.emit(TestEvent::Open {
                path: location.file.clone(),
                line: location.line + 1,
                column: 1,
            });
        }
    }
}

/// How a group's tests stand: a red count while any failed, a check when
/// all passed, otherwise how many ran.
fn group_tally(counts: &Counts, narrow: bool, theme: &Theme) -> impl IntoElement + use<> {
    let muted = theme.muted_foreground;
    let text = |color: Hsla, text: String| {
        div()
            .text_size(zoomed(11.0))
            .font_weight(FontWeight::MEDIUM)
            .text_color(color)
            .child(text)
    };
    let line = h_flex().gap_1p5().items_center();
    if counts.running > 0 {
        return line.child(Spinner::new().size(12.0).color(theme.primary));
    }
    if counts.failed > 0 {
        // The red tint says it failed, so a narrow row keeps the pill to the count alone and
        // leaves the room to the name.
        let pill = h_flex()
            .gap_0p5()
            .items_center()
            .rounded(zoomed(8.0))
            .bg(theme.danger.opacity(0.16))
            .map(|pill| {
                if narrow {
                    pill.px_1()
                } else {
                    pill.pl_1().pr_1p5().child(
                        Icon::new(IconName::CircleX)
                            .with_size(zoomed(11.0))
                            .text_color(theme.danger),
                    )
                }
            })
            .child(text(theme.danger, counts.failed.to_string()));
        return line.child(pill).when(!narrow, |tally| {
            tally.child(text(muted, format!("{}/{}", counts.done(), counts.total)))
        });
    }
    if counts.done() == 0 {
        return line.child(text(muted.opacity(0.8), counts.total.to_string()));
    }
    if counts.passed == counts.total {
        return line
            .child(text(theme.success, counts.total.to_string()))
            .child(
                Icon::new(IconName::Check)
                    .with_size(zoomed(12.0))
                    .text_color(theme.success),
            );
    }
    line.child(text(muted, format!("{}/{}", counts.done(), counts.total)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_short_test_takes_milliseconds_and_a_long_one_seconds() {
        assert_eq!(took_text(Duration::from_millis(7)), "7 ms");
        assert_eq!(took_text(Duration::from_millis(999)), "999 ms");
        assert_eq!(took_text(Duration::from_secs(12)), "12s");
    }
}
