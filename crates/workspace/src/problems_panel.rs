//! Every problem the language servers report, grouped by file, in the
//! bottom panel.

use std::ops::Range;
use std::path::PathBuf;

use vireo_lsp::PositionEncoding;
use vireo_lsp::lsp_types;
use vireo_ui::gpui::assets::IconName;
use vireo_ui::gpui::component::{ActiveTheme as _, h_flex, v_flex};
use vireo_ui::gpui::prelude::FluentBuilder as _;
use vireo_ui::gpui::{
    App, Context, EventEmitter, FocusHandle, Focusable, FontWeight, InteractiveElement as _,
    IntoElement, ParentElement as _, Render, SharedString, StatefulInteractiveElement as _,
    Styled as _, UniformListScrollHandle, Window, div, uniform_list,
};

use vireo_ui::form::IconButton;
use vireo_ui::list::{CountBadge, Disclosure, ListRow};

use crate::bottom_tabs;
use crate::file_icons;
use vireo_ui::zoom::zoomed;

/// Side of the slot at the end of a row that holds the button that explains it.
const EXPLAIN_SIDE: f32 = 20.0;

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
    /// The tool's code for it, such as `E0308`.
    pub code: Option<String>,
    /// A page that documents the code, when the tool linked one.
    pub code_url: Option<String>,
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

/// `files` as the panel lists them: those with problems only, the most serious first and by
/// path among equals, each with its problems by seriousness and line.
pub(crate) fn in_order(mut files: Vec<(PathBuf, Vec<Problem>)>) -> Vec<(PathBuf, Vec<Problem>)> {
    files.retain(|(_, problems)| !problems.is_empty());
    for (_, problems) in &mut files {
        problems.sort_by_key(|problem| (problem.level, problem.range.start.line));
    }
    files.sort_by(|a, b| {
        let worst = |problems: &[Problem]| problems.iter().map(|p| p.level).min();
        worst(&a.1).cmp(&worst(&b.1)).then_with(|| a.0.cmp(&b.0))
    });
    files
}

/// What the panel asks of the workspace.
pub(crate) enum ProblemsEvent {
    /// Open `path` at `range`, given in `encoding`.
    Open {
        path: PathBuf,
        range: lsp_types::Range,
        encoding: PositionEncoding,
    },
    /// Explain `problem`, which was reported in `path`.
    Explain { path: PathBuf, problem: Problem },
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
    /// Whether the panel fills the window's body, for the header's button.
    maximized: bool,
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
            maximized: false,
        }
    }

    /// Whether the panel fills the body, which the header's button shows.
    pub(crate) fn set_maximized(&mut self, maximized: bool, cx: &mut Context<Self>) {
        if self.maximized != maximized {
            self.maximized = maximized;
            cx.notify();
        }
    }

    /// Replaces the problems; `display` names each file for the list.
    pub(crate) fn set_problems(
        &mut self,
        files: Vec<(PathBuf, Vec<Problem>)>,
        display: impl Fn(&PathBuf) -> (String, String),
        cx: &mut Context<Self>,
    ) {
        let files = in_order(files);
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
            .filter_map(|at| {
                let row = ListRow::new(("problem-row", at)).w_full();
                Some(match self.rows.get(at)? {
                    Row::File { name, dir, count } => row
                        .clickable(false)
                        .file_icon(file_icons::of_name(name, IconName::File, cx))
                        .label(div().font_weight(FontWeight::MEDIUM).child(name.clone()))
                        .detail(dir.clone())
                        .trailing(CountBadge::new(*count))
                        .into_any_element(),
                    Row::Problem { file, index } => {
                        let (path, problems) = &self.files[*file];
                        let problem = &problems[*index];
                        let (icon, color) = match problem.level {
                            Level::Error => (IconName::CircleX, theme.danger),
                            Level::Warning => (IconName::TriangleAlert, theme.warning),
                            Level::Info => (IconName::Info, theme.info),
                        };
                        let (path, range, encoding) =
                            (path.clone(), problem.range, problem.encoding);
                        // Rows without a code keep the room, so the places line up.
                        let explain = div().flex_none().w(zoomed(EXPLAIN_SIDE)).when(
                            problem.code.is_some(),
                            |slot| {
                                let (path, problem) = (path.clone(), problem.clone());
                                slot.child(
                                    IconButton::new(
                                        ("explain-problem", at as u64),
                                        IconName::Lightbulb,
                                    )
                                    .row()
                                    .tooltip("Explain this error")
                                    .on_click(cx.listener(
                                        move |_, _, _, cx| {
                                            cx.emit(ProblemsEvent::Explain {
                                                path: path.clone(),
                                                problem: problem.clone(),
                                            });
                                        },
                                    )),
                                )
                            },
                        );
                        row.disclosure(Disclosure::Leaf)
                            .icon(icon)
                            .icon_color(color)
                            .label(
                                problem
                                    .message
                                    .lines()
                                    .next()
                                    .unwrap_or_default()
                                    .to_owned(),
                            )
                            .trailing(
                                h_flex()
                                    .gap_1p5()
                                    .items_center()
                                    .child(
                                        div()
                                            .text_color(theme.muted_foreground)
                                            .child(problem.place()),
                                    )
                                    .child(explain),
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
            .text_size(zoomed(12.5))
            .child(bottom_tabs::header(
                bottom_tabs::Tab::Problems,
                total,
                None,
                self.maximized,
                cx,
            ))
            .child(div().flex_1().min_h_0().p_1().child(body))
    }
}
