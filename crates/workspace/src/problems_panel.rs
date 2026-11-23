//! Every problem the language servers report, grouped by file, in the
//! bottom panel.

use std::ops::Range;
use std::path::PathBuf;

use vireo_lsp::PositionEncoding;
use vireo_lsp::lsp_types;
use vireo_ui::gpui::assets::IconName;
use vireo_ui::gpui::component::{ActiveTheme as _, Icon, Sizable as _, h_flex, v_flex};
use vireo_ui::gpui::{
    App, Context, EventEmitter, FocusHandle, Focusable, FontWeight, InteractiveElement as _,
    IntoElement, ParentElement as _, Render, SharedString, StatefulInteractiveElement as _,
    Styled as _, UniformListScrollHandle, Window, div, px, uniform_list,
};

use crate::bottom_tabs;

const ROW_HEIGHT: f32 = 22.0;

/// How serious a problem is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Level {
    Error,
    Warning,
    Info,
}

/// One reported problem.
#[derive(Debug, Clone)]
pub(crate) struct Problem {
    pub level: Level,
    pub message: String,
    pub source: Option<String>,
    pub range: lsp_types::Range,
    pub encoding: PositionEncoding,
}

impl Problem {
    /// Where it was reported: its source, then the 1-based line and column.
    fn place(&self) -> String {
        format!(
            "{}[{}, {}]",
            self.source
                .as_ref()
                .map(|source| format!("{source} "))
                .unwrap_or_default(),
            self.range.start.line + 1,
            self.range.start.character + 1
        )
    }
}

/// What the panel asks of the workspace.
pub(crate) enum ProblemsEvent {
    /// Open `path` at `range`, given in `encoding`.
    Open {
        path: PathBuf,
        range: lsp_types::Range,
        encoding: PositionEncoding,
    },
}

enum Row {
    File {
        name: SharedString,
        dir: SharedString,
        count: usize,
    },
    Problem {
        file: usize,
        index: usize,
    },
}

pub(crate) struct ProblemsPanel {
    /// Files with their problems, most serious files first.
    files: Vec<(PathBuf, Vec<Problem>)>,
    rows: Vec<Row>,
    scroll: UniformListScrollHandle,
    focus_handle: FocusHandle,
}

impl EventEmitter<ProblemsEvent> for ProblemsPanel {}

impl Focusable for ProblemsPanel {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl ProblemsPanel {
    pub(crate) fn new(cx: &mut Context<Self>) -> Self {
        Self {
            files: Vec::new(),
            rows: Vec::new(),
            scroll: UniformListScrollHandle::new(),
            focus_handle: cx.focus_handle(),
        }
    }

    /// Replaces the problems; `display` names each file for the list.
    pub(crate) fn set_problems(
        &mut self,
        mut files: Vec<(PathBuf, Vec<Problem>)>,
        display: impl Fn(&PathBuf) -> (String, String),
        cx: &mut Context<Self>,
    ) {
        files.retain(|(_, problems)| !problems.is_empty());
        for (_, problems) in &mut files {
            problems.sort_by_key(|problem| (problem.level, problem.range.start.line));
        }
        files.sort_by(|a, b| {
            let worst = |problems: &[Problem]| problems.iter().map(|p| p.level).min();
            worst(&a.1).cmp(&worst(&b.1)).then_with(|| a.0.cmp(&b.0))
        });
        self.rows = files
            .iter()
            .enumerate()
            .flat_map(|(file, (path, problems))| {
                let (name, dir) = display(path);
                std::iter::once(Row::File {
                    name: name.into(),
                    dir: dir.into(),
                    count: problems.len(),
                })
                .chain((0..problems.len()).map(move |index| Row::Problem { file, index }))
            })
            .collect();
        self.files = files;
        cx.notify();
    }

    fn render_rows(
        &self,
        range: Range<usize>,
        cx: &mut Context<Self>,
    ) -> Vec<impl IntoElement + use<>> {
        let theme = cx.theme().clone();
        range
            .filter_map(|index| {
                let hover = theme.list_hover;
                let row = h_flex()
                    .id(("problem-row", index))
                    .w_full()
                    .h(px(ROW_HEIGHT))
                    .px_3()
                    .gap_1p5()
                    .hover(move |style| style.bg(hover));
                Some(match self.rows.get(index)? {
                    Row::File { name, dir, count } => row
                        .child(
                            Icon::new(IconName::File)
                                .with_size(px(13.0))
                                .text_color(theme.muted_foreground),
                        )
                        .child(
                            div()
                                .whitespace_nowrap()
                                .font_weight(FontWeight::MEDIUM)
                                .child(name.clone()),
                        )
                        .child(
                            div()
                                .min_w_0()
                                .overflow_hidden()
                                .text_ellipsis()
                                .whitespace_nowrap()
                                .text_color(theme.muted_foreground)
                                .child(dir.clone()),
                        )
                        .child(
                            div()
                                .flex_none()
                                .px_1p5()
                                .rounded(px(8.0))
                                .bg(theme.secondary)
                                .text_size(px(11.0))
                                .text_color(theme.muted_foreground)
                                .child(count.to_string()),
                        )
                        .into_any_element(),
                    Row::Problem { file, index } => {
                        let (path, problems) = &self.files[*file];
                        let problem = &problems[*index];
                        let (icon, color) = match problem.level {
                            Level::Error => (IconName::CircleX, theme.danger),
                            Level::Warning => (IconName::TriangleAlert, theme.warning),
                            Level::Info => (IconName::Info, theme.info),
                        };
                        let place = problem.place();
                        let (path, range, encoding) =
                            (path.clone(), problem.range, problem.encoding);
                        row.pl(px(30.0))
                            .cursor_pointer()
                            .child(Icon::new(icon).with_size(px(13.0)).text_color(color))
                            .child(
                                div()
                                    .min_w_0()
                                    .overflow_hidden()
                                    .text_ellipsis()
                                    .whitespace_nowrap()
                                    .child(
                                        problem
                                            .message
                                            .lines()
                                            .next()
                                            .unwrap_or_default()
                                            .to_owned(),
                                    ),
                            )
                            .child(
                                div()
                                    .flex_none()
                                    .whitespace_nowrap()
                                    .text_color(theme.muted_foreground)
                                    .child(place),
                            )
                            .on_click(cx.listener(move |_, _, _, cx| {
                                cx.emit(ProblemsEvent::Open {
                                    path: path.clone(),
                                    range,
                                    encoding,
                                });
                            }))
                            .into_any_element()
                    }
                })
            })
            .collect()
    }
}

impl Render for ProblemsPanel {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let total: usize = self.files.iter().map(|(_, problems)| problems.len()).sum();
        let body = if self.rows.is_empty() {
            div()
                .p_3()
                .text_color(theme.muted_foreground)
                .child("No problems have been detected.")
                .into_any_element()
        } else {
            uniform_list(
                "problem-rows",
                self.rows.len(),
                cx.processor(|this, range, _window, cx| this.render_rows(range, cx)),
            )
            .track_scroll(&self.scroll)
            .size_full()
            .into_any_element()
        };
        v_flex()
            .track_focus(&self.focus_handle)
            .size_full()
            .bg(theme.background)
            .text_size(px(12.5))
            .child(bottom_tabs::header(
                bottom_tabs::Tab::Problems,
                total,
                None,
                cx,
            ))
            .child(div().flex_1().min_h_0().py_1().child(body))
    }
}
