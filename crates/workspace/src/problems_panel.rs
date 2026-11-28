//! Every problem the language servers report, grouped by file, in the
//! bottom panel.

use std::collections::HashSet;
use std::ops::Range;
use std::path::{Path, PathBuf};

use vireo_lsp::PositionEncoding;
use vireo_lsp::lsp_types;
use vireo_ui::gpui::assets::IconName;
use vireo_ui::gpui::component::{ActiveTheme as _, h_flex, v_flex};
use vireo_ui::gpui::prelude::FluentBuilder as _;
use vireo_ui::gpui::{
    AnyElement, App, Context, EventEmitter, FocusHandle, Focusable, FontWeight,
    InteractiveElement as _, IntoElement, ParentElement as _, Render, SharedString,
    StatefulInteractiveElement as _, Styled as _, UniformListScrollHandle, Window, div,
    uniform_list,
};

use vireo_ui::form::IconButton;
use vireo_ui::list::{CountBadge, Disclosure, ListRow, Scope, TREE_GROUP};
use vireo_ui::scrolled;

use crate::bottom_tabs;
use crate::file_icons;
use crate::tree_guides::{self, indent};
use vireo_ui::zoom::zoomed;

/// Side of the slot at the end of a row that holds the button that explains it.
const EXPLAIN_SIDE: f32 = 20.0;

/// How serious a problem is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) enum Level {
    Error,
    Warning,
    Info,
}

/// A place a problem points at besides its own, such as where a moved value was moved.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Related {
    /// What the tool says of the place, such as `value moved here`.
    pub message: String,
    pub path: PathBuf,
    pub position: lsp_types::Position,
    /// Where it is, as people read it: `src/main.rs:10:16`.
    pub place: String,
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
    /// The other places it points at, listed under it when the row is opened.
    pub related: Vec<Related>,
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

/// How many errors and warnings `files` list, for the status bar.
pub(crate) fn counts(files: &[(PathBuf, Vec<Problem>)]) -> (usize, usize) {
    let count = |level| {
        files
            .iter()
            .flat_map(|(_, problems)| problems)
            .filter(|problem| problem.level == level)
            .count()
    };
    (count(Level::Error), count(Level::Warning))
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

/// A row of the list, by the place of what it shows in the files.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Row {
    File(usize),
    Problem {
        file: usize,
        index: usize,
    },
    /// A related place of a problem that is open.
    Related {
        file: usize,
        index: usize,
        at: usize,
    },
}

impl Row {
    /// How many folders the row is in: a problem is in its file, and the places it points at are
    /// in the problem.
    fn depth(self) -> usize {
        match self {
            Self::File(_) => 0,
            Self::Problem { .. } => 1,
            Self::Related { .. } => 2,
        }
    }
}

/// The problem, or the place of a problem, last clicked.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Picked {
    problem: Key,
    /// The place it points at, if that is what was clicked.
    related: Option<usize>,
}

/// Names a problem for as long as the list is read again with it in: where it is and what it
/// says, which an update keeps while the places in the lists of problems change.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct Key {
    path: PathBuf,
    line: u32,
    character: u32,
    message: String,
}

impl Key {
    fn of(path: &Path, problem: &Problem) -> Self {
        Self {
            path: path.to_path_buf(),
            line: problem.range.start.line,
            character: problem.range.start.character,
            message: problem.message.clone(),
        }
    }
}

/// The rows of `files`, top to bottom: each file, its problems unless it is `folded`, and, under
/// those `open`, the places they point at.
fn rows_of(
    files: &[(PathBuf, Vec<Problem>)],
    open: &HashSet<Key>,
    folded: &HashSet<PathBuf>,
) -> Vec<Row> {
    let mut rows = Vec::new();
    for (file, (path, problems)) in files.iter().enumerate() {
        rows.push(Row::File(file));
        if folded.contains(path) {
            continue;
        }
        for (index, problem) in problems.iter().enumerate() {
            rows.push(Row::Problem { file, index });
            if open.contains(&Key::of(path, problem)) {
                rows.extend((0..problem.related.len()).map(|at| Row::Related { file, index, at }));
            }
        }
    }
    rows
}

pub(crate) struct ProblemsPanel {
    /// Files with their problems, most serious files first.
    files: Vec<(PathBuf, Vec<Problem>)>,
    /// How each file is named in the list, and where it is.
    names: Vec<(SharedString, SharedString)>,
    /// The problems whose related places are listed under them.
    open: HashSet<Key>,
    /// The files whose problems are folded away.
    folded: HashSet<PathBuf>,
    rows: Vec<Row>,
    /// What was clicked, which the guide of its file or problem shows around.
    picked: Option<Picked>,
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
            names: Vec::new(),
            open: HashSet::new(),
            folded: HashSet::new(),
            rows: Vec::new(),
            picked: None,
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
        self.names = files
            .iter()
            .map(|(path, _)| {
                let (name, dir) = display(path);
                (name.into(), dir.into())
            })
            .collect();
        // What is gone from the list is not kept open.
        let present: HashSet<Key> = files
            .iter()
            .flat_map(|(path, problems)| problems.iter().map(|problem| Key::of(path, problem)))
            .collect();
        self.open.retain(|key| present.contains(key));
        self.folded
            .retain(|path| files.iter().any(|(listed, _)| listed == path));
        self.files = files;
        self.rows = rows_of(&self.files, &self.open, &self.folded);
        cx.notify();
    }

    /// Hides the problems of a file, or lists them again.
    fn toggle_file(&mut self, file: usize, cx: &mut Context<Self>) {
        let Some((path, _)) = self.files.get(file) else {
            return;
        };
        if !self.folded.remove(path) {
            self.folded.insert(path.clone());
        }
        self.rows = rows_of(&self.files, &self.open, &self.folded);
        cx.notify();
    }

    /// Picks the problem `index` of `file`, or its place `related`, which tints its row and shows
    /// the guide around it stronger.
    fn pick(&mut self, file: usize, index: usize, related: Option<usize>, cx: &mut Context<Self>) {
        if let Some(problem) = self.key_of(file, index) {
            self.picked = Some(Picked { problem, related });
            cx.notify();
        }
    }

    /// Whether `row` is the one picked.
    fn is_picked(&self, row: Row) -> bool {
        let Some(picked) = &self.picked else {
            return false;
        };
        let (file, index, related) = match row {
            Row::File(_) => return false,
            Row::Problem { file, index } => (file, index, None),
            Row::Related { file, index, at } => (file, index, Some(at)),
        };
        picked.related == related && self.key_of(file, index).as_ref() == Some(&picked.problem)
    }

    /// The key of the problem `index` of `file`.
    fn key_of(&self, file: usize, index: usize) -> Option<Key> {
        let (path, problems) = self.files.get(file)?;
        Some(Key::of(path, problems.get(index)?))
    }

    /// The file or problem around the picked row, whose guide shows stronger, as far as the rows
    /// before `limit`.
    fn guide_scope(&self, limit: usize, cx: &App) -> Option<Scope> {
        let selected = self
            .picked
            .as_ref()
            .and_then(|_| self.rows.iter().position(|&row| self.is_picked(row)));
        tree_guides::scope(
            self.rows.len(),
            selected,
            limit,
            |row| self.rows[row].depth(),
            cx,
        )
    }

    /// Lists the related places of a problem under it, or stops listing them.
    fn toggle_related(&mut self, file: usize, index: usize, cx: &mut Context<Self>) {
        let Some((path, problems)) = self.files.get(file) else {
            return;
        };
        let Some(problem) = problems.get(index) else {
            return;
        };
        let key = Key::of(path, problem);
        if !self.open.remove(&key) {
            self.open.insert(key);
        }
        self.rows = rows_of(&self.files, &self.open, &self.folded);
        cx.notify();
    }

    fn render_rows(
        &self,
        range: Range<usize>,
        cx: &mut Context<Self>,
    ) -> Vec<impl IntoElement + use<>> {
        let scope = self.guide_scope(range.end, cx);
        range
            .filter_map(|at| {
                let line = *self.rows.get(at)?;
                let row = ListRow::new(("problem-row", at))
                    .w_full()
                    .indent(indent(line.depth()))
                    .when_some(
                        tree_guides::guides(at, line.depth(), scope.as_ref(), cx),
                        ListRow::guides,
                    )
                    .selected(self.is_picked(line));
                Some(match line {
                    Row::File(file) => self.render_file(row, file, cx),
                    Row::Problem { file, index } => self.render_problem(row, at, (file, index), cx),
                    Row::Related { file, index, at } => {
                        self.render_related(row, (file, index, at), cx)
                    }
                })
            })
            .collect()
    }

    /// The row of a file: its name, where it is and how many problems it has.
    fn render_file(&self, row: ListRow, file: usize, cx: &mut Context<Self>) -> AnyElement {
        let (name, dir) = &self.names[file];
        let open = !self.folded.contains(&self.files[file].0);
        row.disclosure(if open {
            Disclosure::Expanded
        } else {
            Disclosure::Collapsed
        })
        .on_click(cx.listener(move |this, _, _, cx| this.toggle_file(file, cx)))
        .file_icon(file_icons::of_name(name, IconName::File, cx))
        .label(div().font_weight(FontWeight::MEDIUM).child(name.clone()))
        .detail(dir.clone())
        .trailing(CountBadge::new(self.files[file].1.len()))
        .into_any_element()
    }

    /// The row of a related place, under its problem: what the tool says of it, and where it is.
    fn render_related(
        &self,
        row: ListRow,
        (file, index, at): (usize, usize, usize),
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let related = &self.files[file].1[index].related[at];
        let (path, position) = (related.path.clone(), related.position);
        row.disclosure(Disclosure::Leaf)
            .icon(IconName::CornerDownRight)
            .label(related.message.clone())
            .trailing(
                div()
                    .text_color(cx.theme().muted_foreground)
                    .child(related.place.clone()),
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                this.pick(file, index, Some(at), cx);
                cx.emit(ProblemsEvent::Open {
                    path: path.clone(),
                    range: lsp_types::Range::new(position, position),
                    encoding: PositionEncoding::Utf16,
                });
            }))
            .into_any_element()
    }

    /// The row of a problem at row `at` of the list, which is the `index`th of `file`: its
    /// message, where it is and the button that explains it, and a chevron to list the places
    /// it points at when there are any.
    fn render_problem(
        &self,
        row: ListRow,
        at: usize,
        (file, index): (usize, usize),
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = cx.theme().clone();
        let (path, problems) = &self.files[file];
        let problem = &problems[index];
        let opened = self.open.contains(&Key::of(path, problem));
        let (icon, color) = match problem.level {
            Level::Error => (IconName::CircleX, theme.danger),
            Level::Warning => (IconName::TriangleAlert, theme.warning),
            Level::Info => (IconName::Info, theme.info),
        };
        let (path, range, encoding) = (path.clone(), problem.range, problem.encoding);
        // Rows without a code keep the room, so the places line up.
        let explain =
            div()
                .flex_none()
                .w(zoomed(EXPLAIN_SIDE))
                .when(problem.code.is_some(), |slot| {
                    let (path, problem) = (path.clone(), problem.clone());
                    slot.child(
                        IconButton::new(("explain-problem", at as u64), IconName::Lightbulb)
                            .row()
                            .tooltip("Explain this error")
                            .on_click(cx.listener(move |_, _, _, cx| {
                                cx.emit(ProblemsEvent::Explain {
                                    path: path.clone(),
                                    problem: problem.clone(),
                                });
                            })),
                    )
                });
        let disclosure = match (problem.related.is_empty(), opened) {
            (true, _) => Disclosure::Leaf,
            (false, true) => Disclosure::Expanded,
            (false, false) => Disclosure::Collapsed,
        };
        row.disclosure(disclosure)
            .on_disclose(cx.listener(move |this, _, _, cx| {
                this.toggle_related(file, index, cx);
            }))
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
            .on_click(cx.listener(move |this, _, _, cx| {
                this.pick(file, index, None, cx);
                cx.emit(ProblemsEvent::Open {
                    path: path.clone(),
                    range,
                    encoding,
                });
            }))
            .into_any_element()
    }
}

impl Render for ProblemsPanel {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let total: usize = self.files.iter().map(|(_, problems)| problems.len()).sum();
        let body = if self.rows.is_empty() {
            div()
                .p_4()
                .text_color(theme.muted_foreground)
                .child("No problems have been detected.")
                .into_any_element()
        } else {
            scrolled(
                uniform_list(
                    "problem-rows",
                    self.rows.len(),
                    cx.processor(|this, range, _window, cx| this.render_rows(range, cx)),
                )
                .track_scroll(&self.scroll)
                .size_full()
                .p_1(),
                &self.scroll,
            )
            .group(TREE_GROUP)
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
            .child(div().flex_1().min_h_0().child(body))
    }
}

#[cfg(test)]
mod tests {
    use vireo_lsp::lsp_types::{Position, Range};

    use super::*;

    fn related(message: &str, line: u32) -> Related {
        Related {
            message: message.to_owned(),
            path: PathBuf::from("src/lib.rs"),
            position: Position::new(line, 4),
            place: format!("src/lib.rs:{}:5", line + 1),
        }
    }

    fn problem(message: &str, line: u32, places: Vec<Related>) -> Problem {
        Problem {
            level: Level::Error,
            message: message.to_owned(),
            source: Some("rustc".to_owned()),
            code: None,
            code_url: None,
            range: Range::new(Position::new(line, 0), Position::new(line, 3)),
            encoding: PositionEncoding::Utf16,
            related: places,
        }
    }

    fn files() -> Vec<(PathBuf, Vec<Problem>)> {
        vec![
            (
                PathBuf::from("src/main.rs"),
                vec![
                    problem(
                        "borrow of moved value",
                        9,
                        vec![related("value moved here", 3), related("move occurs", 1)],
                    ),
                    problem("unused variable", 20, Vec::new()),
                ],
            ),
            (
                PathBuf::from("src/lib.rs"),
                vec![problem("dead code", 2, Vec::new())],
            ),
        ]
    }

    #[test]
    fn errors_and_warnings_are_counted_and_the_rest_is_not() {
        let mut files = files();
        assert_eq!(counts(&files), (3, 0));
        files[0].1[1].level = Level::Warning;
        files[1].1[0].level = Level::Info;
        assert_eq!(counts(&files), (1, 1));
        assert_eq!(counts(&[]), (0, 0));
    }

    #[test]
    fn related_places_are_listed_only_under_a_problem_that_is_open() {
        let files = files();
        assert_eq!(
            rows_of(&files, &HashSet::new(), &HashSet::new()),
            [
                Row::File(0),
                Row::Problem { file: 0, index: 0 },
                Row::Problem { file: 0, index: 1 },
                Row::File(1),
                Row::Problem { file: 1, index: 0 },
            ]
        );
        let open = HashSet::from([Key::of(&files[0].0, &files[0].1[0])]);
        assert_eq!(
            rows_of(&files, &open, &HashSet::new()),
            [
                Row::File(0),
                Row::Problem { file: 0, index: 0 },
                Row::Related {
                    file: 0,
                    index: 0,
                    at: 0
                },
                Row::Related {
                    file: 0,
                    index: 0,
                    at: 1
                },
                Row::Problem { file: 0, index: 1 },
                Row::File(1),
                Row::Problem { file: 1, index: 0 },
            ]
        );
    }

    #[test]
    fn a_problem_without_related_places_has_nothing_to_list_when_open() {
        let files = files();
        let open = HashSet::from([Key::of(&files[0].0, &files[0].1[1])]);
        assert_eq!(
            rows_of(&files, &open, &HashSet::new()),
            rows_of(&files, &HashSet::new(), &HashSet::new())
        );
    }

    #[test]
    fn a_folded_file_lists_none_of_its_problems() {
        let files = files();
        let folded = HashSet::from([files[0].0.clone()]);
        assert_eq!(
            rows_of(&files, &HashSet::new(), &folded),
            [
                Row::File(0),
                Row::File(1),
                Row::Problem { file: 1, index: 0 }
            ]
        );
    }

    #[test]
    fn rows_are_as_deep_as_what_holds_them() {
        assert_eq!(Row::File(0).depth(), 0);
        assert_eq!(Row::Problem { file: 0, index: 0 }.depth(), 1);
        assert_eq!(
            Row::Related {
                file: 0,
                index: 0,
                at: 0
            }
            .depth(),
            2
        );
    }

    #[test]
    fn a_problem_is_the_same_one_when_the_list_is_read_again() {
        let files = files();
        let (path, first) = (&files[0].0, &files[0].1[0]);
        let moved = problem(&first.message, 9, Vec::new());
        assert_eq!(Key::of(path, first), Key::of(path, &moved));
        let elsewhere = problem(&first.message, 10, Vec::new());
        assert_ne!(Key::of(path, first), Key::of(path, &elsewhere));
        assert_ne!(
            Key::of(path, first),
            Key::of(Path::new("src/other.rs"), first)
        );
    }
}
