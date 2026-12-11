//! Side-by-side comparison of a file with its committed or staged version,
//! shown in place of the editor.
//!
//! Lines are paired by [`vireo_git::aligned_rows`], unchanged stretches fold
//! away around the changes, and both sides keep their syntax colors. When
//! the right side is the working tree it follows the editor as you type.

use std::collections::HashSet;
use std::ops::Range;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

use ropey::Rope;
use vireo_editor_view::{EditorEvent, EditorView, Language};
use vireo_git::{DiffRow, FileCommit, Repository, RowKind, aligned_rows, changed_span};
use vireo_language::{Highlight, Syntax};
use vireo_ui::form::{FieldSize, IconButton};
use vireo_ui::gpui::assets::IconName;
use vireo_ui::gpui::component::scroll::ScrollableElement as _;
use vireo_ui::gpui::component::{ActiveTheme as _, Icon, Sizable as _, h_flex, v_flex};
use vireo_ui::gpui::prelude::FluentBuilder as _;
use vireo_ui::gpui::{
    AnyElement, App, AppContext as _, ClickEvent, Context, DispatchPhase, Div, Entity,
    EventEmitter, FocusHandle, Focusable, Font, FontStyle, FontWeight, HitboxBehavior, Hsla,
    InteractiveElement as _, IntoElement, KeyBinding, MouseMoveEvent, MouseUpEvent,
    ParentElement as _, Render, ScrollEvent, ScrollStrategy, SharedString,
    StatefulInteractiveElement as _, Styled as _, StyledText, Subscription, Task, TextRun,
    UniformListScrollHandle, Window, actions, canvas, div, font, px, relative, uniform_list,
};
use vireo_ui::{ActiveVireoTheme as _, Edge, Press, ResizeHandle, color};

mod ruler;

use crate::breadcrumbs::trailing_button;
use crate::nav_history::DiffSpot;
use crate::view_state::{DIFF_SHARE, DIFF_SHARE_DEFAULT};

// The derive inside `actions!` expands to `gpui::...` paths.
use vireo_ui::gpui;
use vireo_ui::zoom::{crisp, hairline, snap, zoomed};

const KEY_CONTEXT: &str = "DiffView";
/// Unchanged lines kept around each change.
const CONTEXT: usize = 3;
/// Shorter unchanged stretches are shown rather than folded.
const MIN_FOLD: usize = 4;
const TAB_WIDTH: usize = 4;
const REDIFF_DELAY: Duration = Duration::from_millis(150);

actions!(diff_view, [NextChange, PreviousChange, CloseDiff]);

/// Registers the diff view shortcuts. Call once at startup.
pub(crate) fn init(cx: &mut App) {
    let context = Some(KEY_CONTEXT);
    cx.bind_keys([
        KeyBinding::new("f7", NextChange, context),
        KeyBinding::new("alt-f5", NextChange, context),
        KeyBinding::new("shift-f7", PreviousChange, context),
        KeyBinding::new("shift-alt-f5", PreviousChange, context),
        KeyBinding::new("escape", CloseDiff, context),
    ]);
}

/// The older side of the comparison.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum DiffBase {
    /// The last commit.
    Head,
    /// What is staged.
    Index,
    /// The commit's first parent.
    Parent,
    /// The commit itself, which the working tree is compared with.
    Commit,
    /// A copy kept in the local history, see [`DiffView::show_copy`].
    Copy,
    /// Another file, given to [`DiffView::show_copy`] as a copy named after it.
    File,
}

impl DiffBase {
    /// Whether the text is given to the view, which does not read it from the repository.
    fn is_given(self) -> bool {
        matches!(self, Self::Copy | Self::File)
    }
}

/// The newer side of the comparison.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum DiffTarget {
    /// The editor's text, saved or not.
    WorkingTree,
    /// What is staged.
    Index,
    /// The commit.
    Commit,
    /// A text given to the view, see [`DiffView::show_sides`].
    Text,
}

/// What the view asks of the workspace.
pub(crate) enum DiffEvent {
    /// Close the comparison and put the cursor on this 0-based line.
    OpenAt(Option<u32>),
    /// Put the compared copy back in place of the editor's text.
    Restore,
    /// The divider moved: the older side now takes this share of the width.
    Resized(f32),
    /// Go to the commit (by id) whose change this shows, in the Commits tab.
    ShowCommit(String),
}

/// A copy kept in the local history, shown as the older side.
#[derive(Clone)]
pub(crate) struct LocalCopy {
    /// What names it in the header, such as `Saved, 3 min ago`.
    pub label: SharedString,
    pub text: Arc<str>,
}

/// One side's lines, ready to draw.
#[derive(Default)]
struct Line {
    text: SharedString,
    spans: Vec<(Range<usize>, Highlight)>,
}

/// Everything computed off the UI thread for one comparison.
#[derive(Default)]
struct Snapshot {
    base: Vec<Line>,
    current: Vec<Line>,
    rows: Vec<DiffRow>,
    /// For changed rows, the part of each line that differs.
    emphasis: Vec<Option<(Range<usize>, Range<usize>)>>,
    added: usize,
    removed: usize,
    /// Characters in the longest line of either side.
    widest: usize,
}

/// A row of the list: a pair of lines or a folded stretch.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Display {
    Row(usize),
    Fold(Range<usize>),
}

pub(crate) struct DiffView {
    source: Entity<EditorView>,
    path: PathBuf,
    base: DiffBase,
    target: DiffTarget,
    /// The commit compared with its parent, for [`DiffBase::Parent`] and [`DiffTarget::Commit`].
    revision: Option<FileCommit>,
    /// The copy compared, for [`DiffBase::Copy`].
    copy: Option<LocalCopy>,
    /// The text compared with it, for [`DiffTarget::Text`].
    target_copy: Option<LocalCopy>,
    /// What names the editor's file as the newer side, for [`DiffBase::File`].
    target_label: Option<SharedString>,
    base_text: Option<Arc<str>>,
    /// The staged or committed text, when that is the newer side.
    target_text: Option<Arc<str>>,
    snapshot: Arc<Snapshot>,
    display: Vec<Display>,
    /// The runs of changed rows of `display`, for the ruler.
    marks: Vec<ruler::Span>,
    /// Folds opened by the user, by their first row.
    expanded: HashSet<usize>,
    /// How far both sides are scrolled sideways, in pixels.
    scroll_x: f32,
    /// The share of the width the older side takes.
    share: f32,
    /// Whether the divider is being dragged.
    resizing: bool,
    /// Display index of the change last moved to.
    position: Option<usize>,
    /// Whether the first change has been scrolled to.
    scrolled: bool,
    scroll: UniformListScrollHandle,
    focus_handle: FocusHandle,
    load: Task<()>,
    compute: Task<()>,
    _events: Subscription,
}

impl EventEmitter<DiffEvent> for DiffView {}

impl Focusable for DiffView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl DiffView {
    pub(crate) fn new(
        source: Entity<EditorView>,
        path: PathBuf,
        (base, target): (DiffBase, DiffTarget),
        revision: Option<FileCommit>,
        share: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let events = cx.subscribe_in(&source, window, |this, _, event, _, cx| {
            if matches!(event, EditorEvent::Changed) && this.target == DiffTarget::WorkingTree {
                this.recompute(REDIFF_DELAY, cx);
            }
        });
        let mut this = Self {
            source,
            path,
            base,
            target,
            revision,
            copy: None,
            target_copy: None,
            target_label: None,
            base_text: None,
            target_text: None,
            snapshot: Arc::default(),
            display: Vec::new(),
            marks: Vec::new(),
            expanded: HashSet::new(),
            scroll_x: 0.0,
            share,
            resizing: false,
            position: None,
            scrolled: false,
            scroll: UniformListScrollHandle::new(),
            focus_handle: cx.focus_handle(),
            load: Task::ready(()),
            compute: Task::ready(()),
            _events: events,
        };
        this.reload(cx);
        this
    }

    pub(crate) fn source(&self) -> &Entity<EditorView> {
        &self.source
    }

    pub(crate) fn sides(&self) -> (DiffBase, DiffTarget) {
        (self.base, self.target)
    }

    /// The commit this compares with its parent, if any.
    pub(crate) fn revision(&self) -> Option<&FileCommit> {
        self.revision.as_ref()
    }

    /// What shows this comparison again, when it can: comparisons of texts the view was given,
    /// such as the copies of the local history, cannot be made again.
    pub(crate) fn spot(&self) -> Option<DiffSpot> {
        (!self.base.is_given() && self.target != DiffTarget::Text).then(|| DiffSpot {
            path: self.path.clone(),
            sides: self.sides(),
            revision: self.revision.clone(),
        })
    }

    /// The copy this compares with the editor's text, if any.
    pub(crate) fn copy(&self) -> Option<&LocalCopy> {
        self.copy.as_ref()
    }

    /// Compares `copy` with the editor's text, which the view follows.
    pub(crate) fn show_copy(&mut self, copy: LocalCopy, cx: &mut Context<Self>) {
        self.base_text = Some(copy.text.clone());
        self.copy = Some(copy);
        self.recompute(Duration::ZERO, cx);
    }

    /// Compares `file`, another file's text, with the editor's text, which the view follows.
    /// `label` names the editor's file beside the other's.
    pub(crate) fn show_file(
        &mut self,
        file: LocalCopy,
        label: SharedString,
        cx: &mut Context<Self>,
    ) {
        self.target_label = Some(label);
        self.show_copy(file, cx);
    }

    /// Compares two texts given whole, such as the two sides of a merge conflict, instead of the
    /// editor's text. The view does not follow the editor.
    pub(crate) fn show_sides(
        &mut self,
        base: LocalCopy,
        target: LocalCopy,
        cx: &mut Context<Self>,
    ) {
        self.base_text = Some(base.text.clone());
        self.target_text = Some(target.text.clone());
        self.copy = Some(base);
        self.target_copy = Some(target);
        self.recompute(Duration::ZERO, cx);
    }

    /// Reads the committed or staged texts again, as after staging.
    pub(crate) fn reload(&mut self, cx: &mut Context<Self>) {
        // A copy does not change when the repository does.
        if self.base.is_given() {
            return;
        }
        let path = self.path.clone();
        let (base, target) = (self.base, self.target);
        let revision = self.revision.clone();
        self.load = cx.spawn(async move |this, cx| {
            let texts = cx
                .background_spawn(async move {
                    let repo = Repository::discover(path.parent()?).ok().flatten()?;
                    let revision = revision.as_ref();
                    let before = match base {
                        DiffBase::Head => repo.base_text(&path),
                        DiffBase::Index => repo.index_text(&path),
                        DiffBase::Parent => revision.map_or(Ok(None), |commit| {
                            repo.revision_text(&format!("{}^", commit.id), &commit.previous_path)
                        }),
                        DiffBase::Commit => revision.map_or(Ok(None), |commit| {
                            repo.revision_text(&commit.id, &commit.previous_path)
                        }),
                        DiffBase::Copy | DiffBase::File => Ok(None),
                    };
                    let after = match target {
                        DiffTarget::WorkingTree | DiffTarget::Text => None,
                        DiffTarget::Index => Some(repo.index_text(&path)),
                        DiffTarget::Commit => Some(revision.map_or(Ok(None), |commit| {
                            repo.revision_text(&commit.id, &commit.path)
                        })),
                    };
                    // A file new to the repository compares with nothing.
                    Some((
                        before.ok().flatten().unwrap_or_default(),
                        after.map(|text| text.ok().flatten().unwrap_or_default()),
                    ))
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                let (base, staged) = texts.unwrap_or_default();
                this.base_text = Some(Arc::from(base));
                this.target_text = staged.map(Arc::from);
                this.recompute(Duration::ZERO, cx);
            });
        });
    }

    fn recompute(&mut self, delay: Duration, cx: &mut Context<Self>) {
        let Some(base) = self.base_text.clone() else {
            return;
        };
        let source = self.source.read(cx);
        let language = source.language().cloned();
        let current = match &self.target_text {
            Some(text) => Either::Text(text.clone()),
            None => Either::Rope(source.editor().buffer().rope().clone()),
        };
        self.compute = cx.spawn(async move |this, cx| {
            if !delay.is_zero() {
                cx.background_executor().timer(delay).await;
            }
            let snapshot = cx
                .background_spawn(async move {
                    let current = match current {
                        Either::Text(text) => text.to_string(),
                        Either::Rope(rope) => rope.to_string(),
                    };
                    snapshot(&base, &current, language)
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.snapshot = Arc::new(snapshot);
                this.refold();
                if !this.scrolled {
                    this.scrolled = true;
                    this.go_to_change(true, cx);
                }
                cx.notify();
            });
        });
    }

    fn refold(&mut self) {
        self.display = display_rows(&self.snapshot.rows, &self.expanded);
        self.marks = ruler::spans(&self.snapshot.rows, &self.display);
        self.position = self.position.filter(|p| *p < self.display.len());
    }

    /// Display indices where a change starts.
    fn change_starts(&self) -> Vec<usize> {
        let rows = &self.snapshot.rows;
        let mut previous_same = true;
        let mut starts = Vec::new();
        for (index, display) in self.display.iter().enumerate() {
            let same = match display {
                Display::Row(row) => rows[*row].kind == RowKind::Same,
                Display::Fold(_) => true,
            };
            if !same && previous_same {
                starts.push(index);
            }
            previous_same = same;
        }
        starts
    }

    fn go_to_change(&mut self, forward: bool, cx: &mut Context<Self>) {
        let starts = self.change_starts();
        let target = match (self.position, forward) {
            (None, _) => starts.first().copied(),
            (Some(at), true) => starts
                .iter()
                .copied()
                .find(|s| *s > at)
                .or(starts.first().copied()),
            (Some(at), false) => starts
                .iter()
                .rev()
                .copied()
                .find(|s| *s < at)
                .or(starts.last().copied()),
        };
        if let Some(target) = target {
            self.position = Some(target);
            self.scroll.scroll_to_item(target, ScrollStrategy::Center);
            cx.notify();
        }
    }

    fn next_change(&mut self, _: &NextChange, _: &mut Window, cx: &mut Context<Self>) {
        self.go_to_change(true, cx);
    }

    fn previous_change(&mut self, _: &PreviousChange, _: &mut Window, cx: &mut Context<Self>) {
        self.go_to_change(false, cx);
    }

    /// Back to the editor, on the line of the change last moved to.
    fn close(&mut self, _: &CloseDiff, _: &mut Window, cx: &mut Context<Self>) {
        let line = self.position.and_then(|p| self.current_line_near(p));
        cx.emit(DiffEvent::OpenAt(line));
    }

    /// The working tree line shown at or just below a display row.
    fn current_line_near(&self, display: usize) -> Option<u32> {
        self.display[display..].iter().find_map(|d| match d {
            Display::Row(row) => self.snapshot.rows[*row].current,
            Display::Fold(rows) => self.snapshot.rows[rows.start].current,
        })
    }

    fn expand(&mut self, start: usize, cx: &mut Context<Self>) {
        self.expanded.insert(start);
        self.refold();
        cx.notify();
    }
}

enum Either {
    Text(Arc<str>),
    Rope(Rope),
}

fn snapshot(base: &str, current: &str, language: Option<Arc<Language>>) -> Snapshot {
    let rows = aligned_rows(base, current);
    let base_raw: Vec<&str> = base.lines().collect();
    let current_raw: Vec<&str> = current.lines().collect();
    let emphasis = rows
        .iter()
        .map(|row| match (row.kind, row.base, row.current) {
            (RowKind::Changed, Some(b), Some(c)) => {
                let b_line = base_raw.get(b as usize).copied().unwrap_or_default();
                let c_line = current_raw.get(c as usize).copied().unwrap_or_default();
                let (b_span, c_span) = changed_span(b_line, c_line);
                Some((expand_range(b_line, b_span), expand_range(c_line, c_span)))
            }
            _ => None,
        })
        .collect();
    let count = |kinds: &[RowKind]| rows.iter().filter(|r| kinds.contains(&r.kind)).count();
    let widest = base
        .lines()
        .chain(current.lines())
        .map(|line| expand_tabs(line).chars().count())
        .max()
        .unwrap_or(0);
    Snapshot {
        widest,
        added: count(&[RowKind::Added, RowKind::Changed]),
        removed: count(&[RowKind::Removed, RowKind::Changed]),
        base: lines(base, language.clone()),
        current: lines(current, language),
        rows,
        emphasis,
    }
}

/// Splits `text` into display lines with their highlights.
fn lines(text: &str, language: Option<Arc<Language>>) -> Vec<Line> {
    let raw: Vec<&str> = text.lines().collect();
    // Line starts are found here rather than by the rope, which also breaks
    // lines at Unicode separators that `str::lines` keeps.
    let starts: Vec<usize> = std::iter::once(0)
        .chain(text.match_indices('\n').map(|(at, _)| at + 1))
        .take(raw.len())
        .collect();
    let mut spans: Vec<Vec<(Range<usize>, Highlight)>> = vec![Vec::new(); raw.len()];
    let rope = Rope::from_str(text);
    if let Some(syntax) =
        language.and_then(|l| Syntax::parse(l, &rope, None, &AtomicBool::new(false)))
    {
        for span in syntax.highlights(&rope, 0..rope.len_bytes()) {
            let first = starts
                .partition_point(|start| *start <= span.range.start)
                .saturating_sub(1);
            for (line, start) in starts.iter().enumerate().skip(first) {
                if *start >= span.range.end {
                    break;
                }
                let end = start + raw[line].len();
                let (a, b) = (span.range.start.max(*start), span.range.end.min(end));
                if a < b {
                    spans[line].push((a - start..b - start, span.highlight));
                }
            }
        }
    }
    raw.iter()
        .zip(spans)
        .map(|(line, spans)| {
            let offsets = tab_offsets(line);
            Line {
                text: expand_tabs(line).into(),
                spans: spans
                    .into_iter()
                    .map(|(range, highlight)| (moved(offsets.as_deref(), range), highlight))
                    .collect(),
            }
        })
        .collect()
}

/// `line` with tabs turned into spaces up to the next tab stop.
fn expand_tabs(line: &str) -> String {
    if !line.contains('\t') {
        return line.to_owned();
    }
    let mut out = String::with_capacity(line.len() + 8);
    // The column is counted as the line goes: counting what was written for each tab would make
    // the work grow with the square of a line of tabs.
    let mut column = 0;
    for ch in line.chars() {
        if ch == '\t' {
            let pad = TAB_WIDTH - column % TAB_WIDTH;
            out.extend(std::iter::repeat_n(' ', pad));
            column += pad;
        } else {
            out.push(ch);
            column += 1;
        }
    }
    out
}

/// Where each byte offset of `line` lands after [`expand_tabs`]; `None` for a line with no tab,
/// where nothing moves.
fn tab_offsets(line: &str) -> Option<Vec<usize>> {
    if !line.contains('\t') {
        return None;
    }
    let mut offsets = Vec::with_capacity(line.len() + 1);
    let (mut column, mut landed) = (0, 0);
    for ch in line.chars() {
        offsets.push(landed);
        let width = if ch == '\t' {
            TAB_WIDTH - column % TAB_WIDTH
        } else {
            1
        };
        offsets.extend(std::iter::repeat_n(landed, ch.len_utf8() - 1));
        column += width;
        landed += if ch == '\t' { width } else { ch.len_utf8() };
    }
    offsets.push(landed);
    Some(offsets)
}

/// `range` moved to where it lands according to `offsets`.
fn moved(offsets: Option<&[usize]>, range: Range<usize>) -> Range<usize> {
    let Some(offsets) = offsets else {
        return range;
    };
    let at = |offset: usize| offsets.get(offset).copied().unwrap_or(offset);
    at(range.start)..at(range.end)
}

/// A byte range of `line` moved to where it lands after [`expand_tabs`].
fn expand_range(line: &str, range: Range<usize>) -> Range<usize> {
    moved(tab_offsets(line).as_deref(), range)
}

/// Pairs of lines to show, with long unchanged stretches folded except
/// for [`CONTEXT`] lines next to each change.
fn display_rows(rows: &[DiffRow], expanded: &HashSet<usize>) -> Vec<Display> {
    let mut display = Vec::with_capacity(rows.len());
    let mut index = 0;
    while index < rows.len() {
        if rows[index].kind != RowKind::Same {
            display.push(Display::Row(index));
            index += 1;
            continue;
        }
        let start = index;
        while index < rows.len() && rows[index].kind == RowKind::Same {
            index += 1;
        }
        let head = if start == 0 { 0 } else { CONTEXT };
        let tail = if index == rows.len() { 0 } else { CONTEXT };
        let hidden = (start + head)..index.saturating_sub(tail).max(start + head);
        if hidden.len() >= MIN_FOLD && !expanded.contains(&hidden.start) {
            display.extend((start..hidden.start).map(Display::Row));
            display.push(Display::Fold(hidden.clone()));
            display.extend((hidden.end..index).map(Display::Row));
        } else {
            display.extend((start..index).map(Display::Row));
        }
    }
    display
}

/// Splits a line of `len` bytes where its highlight or emphasis changes.
fn segments(
    len: usize,
    spans: &[(Range<usize>, Highlight)],
    emphasis: Option<&Range<usize>>,
) -> Vec<(Range<usize>, Option<Highlight>, bool)> {
    let mut cuts = vec![0, len];
    for (range, _) in spans {
        cuts.extend([range.start, range.end]);
    }
    if let Some(range) = emphasis {
        cuts.extend([range.start, range.end]);
    }
    cuts.retain(|cut| *cut <= len);
    cuts.sort_unstable();
    cuts.dedup();
    cuts.windows(2)
        .map(|pair| {
            let at = pair[0];
            let highlight = spans
                .iter()
                .find(|(range, _)| range.contains(&at))
                .map(|(_, highlight)| *highlight);
            let emphasized = emphasis.is_some_and(|range| range.contains(&at));
            (pair[0]..pair[1], highlight, emphasized)
        })
        .collect()
}

/// Colors and metrics for one frame. The sizes are in pixels of the screen, at the zoom now.
struct Style {
    /// Sideways scroll of the text columns.
    scroll_x: f32,
    /// The share of the width the older side takes.
    share: f32,
    font: Font,
    size: f32,
    row_height: f32,
    gutter: f32,
    text: Hsla,
    muted: Hsla,
    line_number: Hsla,
    border: Hsla,
    background: Hsla,
    added: (Hsla, Hsla, Hsla),
    removed: (Hsla, Hsla, Hsla),
    filler: Hsla,
    fold: Hsla,
    syntax: [Option<(Option<Hsla>, bool, bool)>; Highlight::ALL.len()],
}

impl Style {
    fn resolve(lines: usize, window: &Window, cx: &App) -> Self {
        let theme = cx.vireo_theme();
        let editor_font = vireo_ui::editor_font(window, cx);
        let colors = &theme.colors;
        let hsla = |value| Hsla::from(color(value));
        // The font of the editors comes zoomed already, so what is laid out by it is in pixels
        // of the screen and is not zoomed again.
        let size = editor_font.size;
        let row_height = editor_font.row_height();
        let digits = f32::from(u8::try_from(lines.max(1).ilog10() + 1).unwrap_or(9));
        let tint = |base: Hsla| (base.opacity(0.13), base.opacity(0.32), base);
        Self {
            scroll_x: 0.0,
            share: DIFF_SHARE_DEFAULT,
            font: Font {
                features: editor_font.features,
                ..font(editor_font.family)
            },
            size,
            row_height,
            gutter: snap(px(
                digits.max(3.0) * size * 0.62 + vireo_ui::zoom::scale(16.0)
            ))
            .as_f32(),
            text: hsla(colors.editor_foreground),
            muted: hsla(colors.text_muted),
            line_number: hsla(colors.editor_line_number),
            border: hsla(colors.border),
            background: hsla(colors.editor_background),
            added: tint(hsla(colors.success)),
            removed: tint(hsla(colors.error)),
            filler: hsla(colors.text_muted).opacity(0.06),
            fold: hsla(colors.accent).opacity(0.08),
            syntax: Highlight::ALL.map(|highlight| {
                theme
                    .syntax_style(highlight.theme_keys())
                    .map(|style| (style.color.map(hsla), style.italic, style.bold))
            }),
        }
    }

    fn runs(&self, line: &Line, emphasis: Option<&Range<usize>>, strong: Hsla) -> Vec<TextRun> {
        segments(line.text.len(), &line.spans, emphasis)
            .into_iter()
            .map(|(range, highlight, emphasized)| {
                let syntax = highlight
                    .and_then(|h| Highlight::ALL.iter().position(|x| *x == h))
                    .and_then(|index| self.syntax[index]);
                let mut font = self.font.clone();
                if syntax.is_some_and(|s| s.1) {
                    font.style = FontStyle::Italic;
                }
                if syntax.is_some_and(|s| s.2) {
                    font.weight = FontWeight::BOLD;
                }
                TextRun {
                    len: range.len(),
                    font,
                    color: syntax.and_then(|s| s.0).unwrap_or(self.text),
                    background_color: emphasized.then_some(strong),
                    underline: None,
                    strikethrough: None,
                }
            })
            .collect()
    }
}

/// Which column a half row belongs to.
#[derive(Clone, Copy)]
enum Side {
    Base,
    Current,
}

impl DiffView {
    fn render_rows(
        &self,
        range: Range<usize>,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let snapshot = self.snapshot.clone();
        let mut style = Style::resolve(snapshot.base.len().max(snapshot.current.len()), window, cx);
        style.scroll_x = self.scroll_x;
        style.share = self.share;
        range
            .filter_map(|index| match self.display.get(index)? {
                Display::Row(row) => Some(Self::render_row(index, &snapshot, *row, &style, cx)),
                Display::Fold(rows) => Some(Self::render_fold(index, rows, &style, cx)),
            })
            .collect()
    }

    fn render_row(
        index: usize,
        snapshot: &Snapshot,
        row: usize,
        style: &Style,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let diff = &snapshot.rows[row];
        let emphasis = snapshot.emphasis[row].as_ref();
        let current = diff.current;
        h_flex()
            .id(("diff-row", index))
            .h(px(style.row_height))
            .w_full()
            .child(
                half(snapshot, diff, emphasis.map(|e| &e.0), Side::Base, style)
                    .border_r(hairline()),
            )
            .child(half(
                snapshot,
                diff,
                emphasis.map(|e| &e.1),
                Side::Current,
                style,
            ))
            .on_click(cx.listener(move |_, event: &ClickEvent, _, cx| {
                if event.click_count() >= 2 {
                    cx.emit(DiffEvent::OpenAt(current));
                }
            }))
            .into_any_element()
    }

    fn render_fold(
        index: usize,
        rows: &Range<usize>,
        style: &Style,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let start = rows.start;
        let hover = style.fold.opacity(0.16);
        h_flex()
            .id(("diff-fold", index))
            .h(px(style.row_height))
            .w_full()
            .gap_2()
            .pl(px(style.gutter - vireo_ui::zoom::scale(14.0)))
            .bg(style.fold)
            .text_size(zoomed(12.0))
            .text_color(style.muted)
            .cursor_pointer()
            .hover(move |s| s.bg(hover))
            .child(Icon::new(IconName::UnfoldVertical).with_size(zoomed(13.0)))
            .child(format!("{} unchanged lines", rows.len()))
            .on_click(cx.listener(move |this, _, _, cx| this.expand(start, cx)))
            .into_any_element()
    }

    /// The names of the two sides, as the header and the column titles show them.
    fn labels(&self) -> (SharedString, SharedString) {
        let commit = |suffix: &str| {
            self.revision.as_ref().map_or_else(
                || "Commit".to_owned(),
                |commit| format!("{}{suffix}", commit.short_id),
            )
        };
        let left = match self.base {
            DiffBase::Head => "HEAD".into(),
            DiffBase::Index => "Staged".into(),
            DiffBase::Parent => commit("^").into(),
            DiffBase::Commit => commit("").into(),
            DiffBase::Copy | DiffBase::File => self
                .copy
                .as_ref()
                .map_or_else(|| "Copy".into(), |copy| copy.label.clone()),
        };
        let right = match self.target {
            DiffTarget::WorkingTree if self.base == DiffBase::Copy => "Current".into(),
            DiffTarget::WorkingTree if self.base == DiffBase::File => self
                .target_label
                .clone()
                .unwrap_or_else(|| "Current".into()),
            DiffTarget::WorkingTree => "Working Tree".into(),
            DiffTarget::Index => "Staged".into(),
            DiffTarget::Commit => commit("").into(),
            DiffTarget::Text => self
                .target_copy
                .as_ref()
                .map_or_else(|| "Text".into(), |copy| copy.label.clone()),
        };
        (left, right)
    }

    fn render_header(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let theme = cx.theme().clone();
        let name = self
            .path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let (left, right) = self.labels();
        let snapshot = &self.snapshot;
        let (added, removed) = (snapshot.added, snapshot.removed);
        let colors = &cx.vireo_theme().colors;
        let (green, red) = (
            Hsla::from(color(colors.success)),
            Hsla::from(color(colors.error)),
        );
        h_flex()
            .h(crisp(30.0))
            .flex_none()
            .px_3()
            .gap_2()
            .border_b(hairline())
            .border_color(theme.border)
            .bg(theme.tab_bar)
            .text_size(zoomed(12.5))
            .children(self.revision.as_ref().map(|commit| {
                let id = commit.id.clone();
                trailing_button(
                    "diff-commit",
                    format!("Commit {}", commit.short_id),
                    IconName::ArrowLeft,
                    None,
                )
                .tooltip("Back to the commit in the Commits tab")
                .on_click(cx.listener(move |_, _, _, cx| {
                    cx.emit(DiffEvent::ShowCommit(id.clone()));
                }))
            }))
            .child(div().text_color(theme.foreground).child(name))
            .child(
                div()
                    .text_color(theme.muted_foreground)
                    .child(format!("{left} \u{2194} {right}")),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .text_ellipsis()
                    .whitespace_nowrap()
                    .text_color(theme.muted_foreground)
                    .children(self.revision.as_ref().map(|commit| commit.subject.clone())),
            )
            .child(div().text_color(green).child(format!("+{added}")))
            .child(div().text_color(red).child(format!("\u{2212}{removed}")))
            .child(
                h_flex()
                    .gap_0p5()
                    .when(
                        self.sides() == (DiffBase::Copy, DiffTarget::WorkingTree),
                        |buttons| {
                            buttons.child(
                                header_button("diff-restore", IconName::RotateCcw)
                                    .tooltip("Restore This Version")
                                    .on_click(
                                        cx.listener(|_, _, _, cx| cx.emit(DiffEvent::Restore)),
                                    ),
                            )
                        },
                    )
                    .child(
                        header_button("diff-previous", IconName::ArrowUp)
                            .tooltip("Previous Change (Shift+F7)")
                            .on_click(cx.listener(|this, _, _, cx| this.go_to_change(false, cx))),
                    )
                    .child(
                        header_button("diff-next", IconName::ArrowDown)
                            .tooltip("Next Change (F7)")
                            .on_click(cx.listener(|this, _, _, cx| this.go_to_change(true, cx))),
                    )
                    .child(
                        header_button("diff-open-file", IconName::FileText)
                            .tooltip("Open File (Escape)")
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.close(&CloseDiff, window, cx);
                            })),
                    ),
            )
    }

    fn render_columns(&self, style: &Style, cx: &App) -> impl IntoElement + use<> {
        let theme = cx.theme();
        let (left, right) = self.labels();
        let label = |text: SharedString| {
            div()
                .min_w_0()
                .pl(px(style.gutter + vireo_ui::zoom::scale(18.0)))
                .text_size(zoomed(11.0))
                .text_color(theme.muted_foreground)
                .child(text)
        };
        h_flex()
            .h(crisp(22.0))
            .flex_none()
            .border_b(hairline())
            .border_color(style.border)
            .child(
                label(left)
                    .flex_none()
                    .w(relative(style.share))
                    .border_r(hairline())
                    .border_color(style.border),
            )
            .child(label(right).flex_1())
    }
}

/// One side of a row: line number, sign and text.
fn half(
    snapshot: &Snapshot,
    row: &DiffRow,
    emphasis: Option<&Range<usize>>,
    side: Side,
    style: &Style,
) -> Div {
    let (number, lines, tint, sign) = match side {
        Side::Base => (row.base, &snapshot.base, style.removed, "\u{2212}"),
        Side::Current => (row.current, &snapshot.current, style.added, "+"),
    };
    let changed = row.kind != RowKind::Same;
    let cell = h_flex()
        .min_w_0()
        .h_full()
        .overflow_hidden()
        .border_color(style.border)
        .map(|cell| match side {
            Side::Base => cell.flex_none().w(relative(style.share)),
            Side::Current => cell.flex_1(),
        });
    let Some(number) = number else {
        return cell.bg(style.filler);
    };
    let line = lines.get(number as usize);
    let text = line.map(|l| l.text.clone()).unwrap_or_default();
    let runs = line.map_or_else(Vec::new, |l| style.runs(l, emphasis, tint.1));
    cell.when(changed, |el| el.bg(tint.0))
        .child(
            div()
                .flex_none()
                .w(px(style.gutter))
                .pr_2()
                .text_right()
                .text_size(px(style.size * 0.92))
                .text_color(if changed { tint.2 } else { style.line_number })
                .child(SharedString::from((number + 1).to_string())),
        )
        .child(
            div()
                .flex_none()
                .w(crisp(14.0))
                .text_size(px(style.size))
                .text_color(tint.2)
                .when(changed, |el| el.child(sign)),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .overflow_hidden()
                .whitespace_nowrap()
                .font(style.font.clone())
                .text_size(px(style.size))
                .child(
                    div()
                        .ml(px(-style.scroll_x))
                        .child(StyledText::new(text).with_runs(runs)),
                ),
        )
}

fn header_button(id: &'static str, icon: IconName) -> IconButton {
    IconButton::new(id, icon).size(FieldSize::Small)
}

impl DiffView {
    /// The ruler of the changes, which scrolls the list to the one clicked on.
    fn ruler(&self, style: &Style, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let accent = Hsla::from(color(cx.vireo_theme().colors.accent));
        let colors = ruler::Colors {
            added: style.added.2,
            removed: style.removed.2,
            changed: accent,
        };
        let this = cx.entity().downgrade();
        ruler::overlay(
            self.marks.clone(),
            self.display.len(),
            style.row_height,
            colors,
            move |row, cx| {
                let _ = this.update(cx, |this, cx| {
                    this.scroll.scroll_to_item(row, ScrollStrategy::Center);
                    cx.notify();
                });
            },
        )
    }

    /// Catches sideways scrolling over the rows before the list takes it as
    /// vertical: a horizontal swipe, or the wheel with Shift held.
    fn sideways_wheel(cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let this = cx.entity().downgrade();
        canvas(
            |bounds, window, _| window.insert_hitbox(bounds, HitboxBehavior::Normal),
            move |bounds, hitbox, window, _| {
                let this = this.clone();
                window.on_mouse_event(move |event: &ScrollEvent, phase, window, cx| {
                    // The hitbox is not hovered under a popup covering the rows.
                    if phase != DispatchPhase::Capture || !hitbox.should_handle_scroll(window) {
                        return;
                    }
                    let delta = event.delta.pixel_delta(px(20.0));
                    // Windows already turns Shift with the wheel into a
                    // sideways delta; other platforms may not.
                    let sideways = if delta.x != px(0.0) {
                        delta.x
                    } else if event.modifiers.shift {
                        delta.y
                    } else {
                        px(0.0)
                    };
                    if sideways == px(0.0) {
                        return;
                    }
                    let width = bounds.size.width.as_f32();
                    let _ = this.update(cx, |this, cx| {
                        this.scroll_sideways(sideways.as_f32(), width, window, cx);
                    });
                    if event.modifiers.shift || delta.y == px(0.0) {
                        cx.stop_propagation();
                    }
                });
            },
        )
        .absolute()
        .inset_0()
    }

    fn scroll_sideways(
        &mut self,
        delta: f32,
        view_width: f32,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let style = Style::resolve(self.snapshot.base.len(), window, cx);
        // Both sides scroll together, so the narrower one sets the reach.
        let visible =
            view_width * self.share.min(1.0 - self.share) - style.gutter - crisp(14.0).as_f32();
        #[expect(clippy::cast_precision_loss, reason = "line lengths are small")]
        let content = self.snapshot.widest as f32 * style.size * 0.62 + style.size;
        let max = (content - visible).max(0.0);
        let next = (self.scroll_x - delta).clamp(0.0, max);
        if (next - self.scroll_x).abs() > 0.1 {
            self.scroll_x = next;
            cx.notify();
        }
    }
}

impl DiffView {
    /// The grab area between the two sides, full height of the columns.
    fn divider(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        div()
            .absolute()
            .top_0()
            .bottom_0()
            .left(relative(self.share))
            .w_0()
            .child(
                ResizeHandle::new("diff-resize", Edge::Left)
                    .active(self.resizing)
                    .on_press(
                        cx.listener(|this, press: &Press, _, cx| this.press_divider(*press, cx)),
                    ),
            )
    }

    /// A press on the divider: a drag starts, a double click shares the
    /// width equally.
    fn press_divider(&mut self, press: Press, cx: &mut Context<Self>) {
        match press {
            Press::Drag => self.resizing = true,
            Press::Reset => self.set_share(DIFF_SHARE_DEFAULT, cx),
        }
        cx.notify();
    }

    fn set_share(&mut self, share: f32, cx: &mut Context<Self>) {
        if (share - self.share).abs() > f32::EPSILON {
            self.share = share;
            cx.emit(DiffEvent::Resized(share));
            cx.notify();
        }
    }

    /// Follows the pointer for as long as the divider is dragged, on and
    /// past the view; fills the area the two sides share.
    fn follow_divider(cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let this = cx.entity().downgrade();
        canvas(
            |_, _, _| (),
            move |bounds, (), window, _| {
                let moves = this.clone();
                window.on_mouse_event(move |event: &MouseMoveEvent, phase, _, cx| {
                    if phase != DispatchPhase::Capture {
                        return;
                    }
                    let _ = moves.update(cx, |this, cx| {
                        if event.dragging() {
                            let share = share_at(
                                event.position.x.as_f32(),
                                bounds.left().as_f32(),
                                bounds.size.width.as_f32(),
                            );
                            this.set_share(share, cx);
                        } else {
                            this.resizing = false;
                            cx.notify();
                        }
                    });
                });
                let ups = this.clone();
                window.on_mouse_event(move |_: &MouseUpEvent, phase, _, cx| {
                    if phase == DispatchPhase::Capture {
                        let _ = ups.update(cx, |this, cx| {
                            this.resizing = false;
                            cx.notify();
                        });
                    }
                });
            },
        )
        .absolute()
        .size_full()
    }
}

/// The share of a view `width` wide, starting at `left`, that a divider at
/// `pointer` leaves the older side.
fn share_at(pointer: f32, left: f32, width: f32) -> f32 {
    ((pointer - left) / width.max(1.0)).clamp(*DIFF_SHARE.start(), *DIFF_SHARE.end())
}

impl Render for DiffView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let snapshot = self.snapshot.clone();
        let mut style = Style::resolve(snapshot.base.len().max(snapshot.current.len()), window, cx);
        style.share = self.share;
        let unchanged =
            self.base_text.is_some() && snapshot.rows.iter().all(|row| row.kind == RowKind::Same);
        let body = if unchanged {
            div()
                .flex_1()
                .flex()
                .items_center()
                .justify_center()
                .text_size(zoomed(13.0))
                .text_color(style.muted)
                .child("No changes.")
                .into_any_element()
        } else {
            uniform_list(
                "diff-rows",
                self.display.len(),
                cx.processor(|this, range, window, cx| this.render_rows(range, window, cx)),
            )
            .track_scroll(&self.scroll)
            .size_full()
            .into_any_element()
        };
        let body = div()
            .relative()
            .flex_1()
            .min_h_0()
            .child(body)
            .child(Self::sideways_wheel(cx))
            .when(!unchanged, |body| body.child(self.ruler(&style, cx)))
            .vertical_scrollbar(&self.scroll);
        let sides = v_flex()
            .relative()
            .flex_1()
            .min_h_0()
            .child(self.render_columns(&style, cx))
            .child(body)
            .child(self.divider(cx))
            .when(self.resizing, |el| {
                el.child(Self::follow_divider(cx))
                    .child(ResizeHandle::overlay(Edge::Left))
            });
        v_flex()
            .key_context(KEY_CONTEXT)
            .track_focus(&self.focus_handle)
            .on_action(cx.listener(Self::next_change))
            .on_action(cx.listener(Self::previous_change))
            .on_action(cx.listener(Self::close))
            .size_full()
            .bg(style.background)
            .child(self.render_header(cx))
            .child(sides)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rows(kinds: &str) -> Vec<DiffRow> {
        kinds
            .chars()
            .map(|c| DiffRow {
                kind: if c == '=' {
                    RowKind::Same
                } else {
                    RowKind::Changed
                },
                base: Some(0),
                current: Some(0),
            })
            .collect()
    }

    #[test]
    fn long_unchanged_stretches_fold_around_changes() {
        let display = display_rows(&rows("==========x=========="), &HashSet::new());
        assert_eq!(display[0], Display::Fold(0..7));
        assert_eq!(&display[1..4], &[7, 8, 9].map(Display::Row));
        assert_eq!(display[4], Display::Row(10));
        assert_eq!(&display[5..8], &[11, 12, 13].map(Display::Row));
        assert_eq!(display[8], Display::Fold(14..21));
        assert_eq!(display.len(), 9);
    }

    #[test]
    fn short_stretches_and_open_folds_show_every_row() {
        let short = display_rows(&rows("x======x"), &HashSet::new());
        assert_eq!(short.len(), 8);
        let opened = display_rows(&rows("==========x"), &HashSet::from([0]));
        assert_eq!(opened.len(), 11);
    }

    #[test]
    fn segments_split_on_highlights_and_emphasis() {
        let spans = [(0..3, Highlight::Keyword), (6..8, Highlight::Number)];
        assert_eq!(
            segments(10, &spans, Some(&(2..7))),
            vec![
                (0..2, Some(Highlight::Keyword), false),
                (2..3, Some(Highlight::Keyword), true),
                (3..6, None, true),
                (6..7, Some(Highlight::Number), true),
                (7..8, Some(Highlight::Number), false),
                (8..10, None, false),
            ]
        );
        assert_eq!(segments(0, &[], None), vec![]);
    }

    #[test]
    fn the_divider_follows_the_pointer_within_limits() {
        assert!((share_at(500.0, 100.0, 800.0) - 0.5).abs() < f32::EPSILON);
        assert!((share_at(0.0, 100.0, 800.0) - 0.2).abs() < f32::EPSILON);
        assert!((share_at(5000.0, 100.0, 800.0) - 0.8).abs() < f32::EPSILON);
        // A view with no width still gives a share in range.
        assert!((share_at(10.0, 0.0, 0.0) - 0.8).abs() < f32::EPSILON);
    }

    #[test]
    fn tabs_expand_to_stops_and_ranges_follow() {
        assert_eq!(expand_tabs("\tx"), "    x");
        assert_eq!(expand_tabs("ab\tc"), "ab  c");
        assert_eq!(expand_range("\tx", 1..2), 4..5);
    }

    #[test]
    fn a_long_line_of_tabs_expands_in_one_pass() {
        let line = "\t".repeat(200_000);
        assert_eq!(expand_tabs(&line).len(), 200_000 * TAB_WIDTH);
        assert_eq!(
            expand_range(&line, 1_000..2_000),
            1_000 * TAB_WIDTH..2_000 * TAB_WIDTH
        );
    }

    #[test]
    fn ranges_follow_tabs_after_wide_characters() {
        let line = "é\tx";
        assert_eq!(expand_tabs(line), "é   x");
        assert_eq!(expand_range(line, 3..4), 5..6);
    }

    #[test]
    fn snapshot_counts_and_pairs_lines() {
        let snapshot = snapshot("a\nb\nc\n", "a\nB\nc\nd\n", None);
        assert_eq!((snapshot.added, snapshot.removed), (2, 1));
        assert_eq!(snapshot.base.len(), 3);
        assert_eq!(snapshot.current[1].text.as_ref(), "B");
        assert_eq!(snapshot.emphasis[1], Some((0..1, 0..1)));
    }

    #[test]
    fn highlights_land_on_their_lines() {
        let rust = vireo_editor_view::LanguageRegistry::new()
            .by_name("Rust")
            .expect("Rust is built in");
        let lines = lines("fn a() {}\r\n// note\n\tlet x = 1;\n", Some(rust));
        assert_eq!(lines.len(), 3);
        assert_eq!(lines[1].text.as_ref(), "// note");
        assert_eq!(lines[1].spans, vec![(0..7, Highlight::Comment)]);
        assert!(lines[0].spans.contains(&(0..2, Highlight::Keyword)));
        // The tab became four spaces, and the keyword moved with it.
        assert!(lines[2].spans.contains(&(4..7, Highlight::Keyword)));
    }
}
