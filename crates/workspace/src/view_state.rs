//! What Vireo remembers between runs: how each file it opened was left
//! (where the cursors were, how far the text was scrolled and which lines
//! were folded) and how the window was laid out.
//!
//! Kept in `state.json` in the configuration folder, apart from the
//! settings, with the files most recently used first. The list
//! stays short, and a file that is missing, damaged or written by another
//! version of the format is ignored rather than reported to the user.

use std::io;
use std::ops::RangeInclusive;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use vireo_editor_core::{Buffer, Point, Selections};

use crate::bookmarks::SavedBookmarks;
use crate::debug::saved::{SavedBreakpoints, SavedExceptionFilters};
use crate::extension_views::ViewId;
use crate::go_to::frecency::Frecency;
use crate::go_to::habits::Habits;
use crate::group::SavedGroups;
use crate::hints::Hints;
use crate::nav_history::NavHistories;
use crate::persist;
use crate::sidebar_views::ViewPrefs;

const STATE_FILE: &str = "state.json";

/// The version of the format written; files of another version are ignored.
pub(crate) const VERSION: u32 = 1;

/// How many files are remembered; the least recently used go first.
pub(crate) const MAX_FILES: usize = 500;

/// A place in the text: the byte offset when it was saved, and the line and
/// column (in bytes) to fall back to when the text has changed since.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Spot {
    pub offset: usize,
    pub line: usize,
    pub column: usize,
}

/// A selection; the head is the end that moves.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Caret {
    pub anchor: Spot,
    pub head: Spot,
}

/// How a file was left.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct FileState {
    /// Size of the text in bytes, which says whether the offsets still hold.
    pub len: usize,
    /// Number of lines, which says whether the folds still hold.
    pub lines: usize,
    /// The selections in ascending order.
    pub carets: Vec<Caret>,
    /// Index in `carets` of the most recent one.
    pub newest: usize,
    /// The line at the top of the view, with the fraction scrolled past.
    pub top_line: f32,
    /// Folded stretches as first and last line.
    pub folds: Vec<(usize, usize)>,
    /// Whether the Markdown preview was open beside the file.
    pub preview: bool,
}

/// A state fitted to the text as it is now.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct Restored {
    /// `(anchor, head)` offsets at character boundaries, ascending.
    pub selections: Vec<(usize, usize)>,
    /// Index in `selections` of the most recent one.
    pub newest: usize,
    /// The line to show at the top, when it is still in the text.
    pub top_line: Option<f32>,
    pub folds: Vec<(usize, usize)>,
    pub preview: bool,
}

/// The offset `offset` moved back to a character boundary of the text.
fn floor_boundary(buffer: &Buffer, offset: usize) -> usize {
    let rope = buffer.rope();
    rope.char_to_byte(rope.byte_to_char(offset.min(rope.len_bytes())))
}

fn spot(buffer: &Buffer, offset: usize) -> Spot {
    let point = buffer.offset_to_point(offset);
    Spot {
        offset,
        line: point.row,
        column: point.column,
    }
}

/// Where `spot` is in `buffer`: the same offset while the text has the size
/// it had, otherwise the same line and column, when the line still exists.
fn resolve(buffer: &Buffer, spot: Spot, same_size: bool) -> Option<usize> {
    if same_size && spot.offset <= buffer.len() {
        return Some(floor_boundary(buffer, spot.offset));
    }
    (spot.line < buffer.line_count()).then(|| {
        let offset = buffer.point_to_offset(Point {
            row: spot.line,
            column: spot.column,
        });
        floor_boundary(buffer, offset)
    })
}

impl FileState {
    /// The size and selections of `buffer`; the rest is for the caller to
    /// fill in.
    pub(crate) fn of(buffer: &Buffer, selections: &Selections) -> Self {
        Self {
            len: buffer.len(),
            lines: buffer.line_count(),
            carets: selections
                .iter()
                .map(|selection| Caret {
                    anchor: spot(buffer, selection.anchor),
                    head: spot(buffer, selection.head),
                })
                .collect(),
            newest: selections.newest_index(),
            ..Self::default()
        }
    }

    /// Whether the file is as a fresh one: nothing is worth remembering.
    fn is_blank(&self) -> bool {
        let at_start = |spot: Spot| spot.offset == 0;
        self.top_line <= 0.0
            && self.folds.is_empty()
            && !self.preview
            && self
                .carets
                .iter()
                .all(|caret| at_start(caret.anchor) && at_start(caret.head))
    }

    /// Fits the state to `buffer`.
    ///
    /// A text of the same size keeps its offsets; one that changed falls
    /// back to lines and columns, and loses what points past its end. Folds
    /// stay only while the number of lines is the same, as they could hide
    /// the wrong code otherwise.
    pub(crate) fn fit(&self, buffer: &Buffer) -> Restored {
        let same_size = self.len == buffer.len();
        let lines = buffer.line_count();
        let mut selections = Vec::new();
        let mut newest = 0;
        for (index, caret) in self.carets.iter().enumerate() {
            let anchor = resolve(buffer, caret.anchor, same_size);
            let head = resolve(buffer, caret.head, same_size);
            if let (Some(anchor), Some(head)) = (anchor, head) {
                if index == self.newest {
                    newest = selections.len();
                }
                selections.push((anchor, head));
            }
        }
        let count = f64::from(u32::try_from(lines).unwrap_or(u32::MAX));
        let top_line =
            (self.top_line.is_finite() && self.top_line >= 0.0 && f64::from(self.top_line) < count)
                .then_some(self.top_line);
        let folds = if self.lines == lines {
            self.folds
                .iter()
                .copied()
                .filter(|&(start, end)| start < end && end < lines)
                .collect()
        } else {
            Vec::new()
        };
        Restored {
            selections,
            newest,
            top_line,
            folds,
            preview: self.preview,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Entry {
    path: String,
    #[serde(flatten)]
    state: FileState,
}

/// Whether two paths name the same file, as the file system sees it.
pub(crate) fn same_path(a: &str, b: &str) -> bool {
    if cfg!(windows) {
        a.eq_ignore_ascii_case(b)
    } else {
        a == b
    }
}

/// The states of the files last used, the most recent first.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(transparent)]
pub(crate) struct Files {
    entries: Vec<Entry>,
}

impl Files {
    fn position(&self, path: &str) -> Option<usize> {
        self.entries
            .iter()
            .position(|entry| same_path(&entry.path, path))
    }

    /// How `path` was left.
    pub(crate) fn get(&self, path: &Path) -> Option<&FileState> {
        let at = self.position(path.to_str()?)?;
        Some(&self.entries[at].state)
    }

    /// Remembers `state` for `path` as the most recent file, forgetting the
    /// oldest ones beyond [`MAX_FILES`]. A state of nothing worth keeping
    /// forgets the file instead. Returns whether what is remembered
    /// changed.
    pub(crate) fn record(&mut self, path: &Path, state: FileState) -> bool {
        let Some(path) = path.to_str() else {
            return false;
        };
        let at = self.position(path);
        if state.is_blank() {
            return at.is_some_and(|at| {
                self.entries.remove(at);
                true
            });
        }
        let changed = at.is_none_or(|at| self.entries[at].state != state);
        if let Some(at) = at {
            self.entries.remove(at);
        }
        self.entries.insert(
            0,
            Entry {
                path: path.to_owned(),
                state,
            },
        );
        self.entries.truncate(MAX_FILES);
        changed
    }
}

/// How many folders keep the order their tasks were run in.
pub(crate) const MAX_TASK_FOLDERS: usize = 50;

/// How many tasks a folder remembers.
pub(crate) const MAX_RECENT_TASKS: usize = 20;

/// The keys of the tasks run lately in one folder, the latest first.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct FolderTasks {
    folder: String,
    keys: Vec<String>,
}

/// The tasks run lately in each folder, folders used last first.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(transparent)]
pub(crate) struct RecentTasks {
    entries: Vec<FolderTasks>,
}

impl RecentTasks {
    pub(crate) fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// The keys of the tasks run in `folder`, the latest first.
    pub(crate) fn get(&self, folder: &Path) -> &[String] {
        let Some(folder) = folder.to_str() else {
            return &[];
        };
        self.entries
            .iter()
            .find(|entry| same_path(&entry.folder, folder))
            .map_or(&[], |entry| &entry.keys)
    }

    /// Notes that the task `key` was run in `folder`: it leads that
    /// folder's tasks, and the folder leads the others.
    pub(crate) fn record(&mut self, folder: &Path, key: &str) {
        let Some(folder) = folder.to_str() else {
            return;
        };
        let mut entry = match self
            .entries
            .iter()
            .position(|entry| same_path(&entry.folder, folder))
        {
            Some(at) => self.entries.remove(at),
            None => FolderTasks {
                folder: folder.to_owned(),
                keys: Vec::new(),
            },
        };
        entry.keys.retain(|known| known != key);
        entry.keys.insert(0, key.to_owned());
        entry.keys.truncate(MAX_RECENT_TASKS);
        self.entries.insert(0, entry);
        self.entries.truncate(MAX_TASK_FOLDERS);
    }

    /// Keeps what a file edited by hand may have grown past the limits.
    fn truncate(&mut self) {
        self.entries.truncate(MAX_TASK_FOLDERS);
        for entry in &mut self.entries {
            entry.keys.truncate(MAX_RECENT_TASKS);
        }
    }
}

/// The widths the sidebar can have, in pixels.
pub(crate) const SIDEBAR_WIDTH: RangeInclusive<f32> = 170.0..=640.0;

/// The width the sidebar starts with and returns to when reset.
pub(crate) const SIDEBAR_WIDTH_DEFAULT: f32 = 260.0;

/// The heights the bottom panel can have, in pixels. The upper bound only
/// guards against a damaged file: the window limits the panel sooner.
pub(crate) const BOTTOM_HEIGHT: RangeInclusive<f32> = 100.0..=4096.0;

/// The height the bottom panel starts with and returns to when reset.
pub(crate) const BOTTOM_HEIGHT_DEFAULT: f32 = 260.0;

/// The share of the editor area the Markdown preview can take.
pub(crate) const PREVIEW_SHARE: RangeInclusive<f32> = 0.2..=0.8;

/// The share the preview starts with and returns to when reset.
pub(crate) const PREVIEW_SHARE_DEFAULT: f32 = 0.5;

/// The share of the comparison's width its older side can take.
pub(crate) const DIFF_SHARE: RangeInclusive<f32> = 0.2..=0.8;

/// The share the older side starts with and returns to when reset.
pub(crate) const DIFF_SHARE_DEFAULT: f32 = 0.5;

/// The widths the list of tabs down the side of a group can have, in pixels.
pub(crate) const TAB_LIST_WIDTH: RangeInclusive<f32> = 140.0..=480.0;

/// The width the list starts with and returns to when reset.
pub(crate) const TAB_LIST_WIDTH_DEFAULT: f32 = 200.0;

/// The heights the pane of a commit's details can have, in pixels. The upper bound only guards
/// against a damaged file: the tab limits the pane sooner.
pub(crate) const COMMIT_DETAILS_HEIGHT: RangeInclusive<f32> = 140.0..=4096.0;

/// The height the pane starts with and returns to when reset.
pub(crate) const COMMIT_DETAILS_HEIGHT_DEFAULT: f32 = 300.0;

/// The view the sidebar shows.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum SidebarPane {
    #[default]
    Explorer,
    Search,
    SourceControl,
    Testing,
    Debug,
    Bookmarks,
    Scratchpad,
    Requests,
    Remote,
    Extensions,
    /// A view an extension contributes.
    ExtensionView(ViewId),
}

/// The view the bottom panel shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum BottomPane {
    Problems,
    Terminal,
    DebugConsole,
    /// A view an extension contributes.
    Extension(ViewId),
}

/// Whether a tab that is shown once, such as the settings, is open, and the one showing.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum OpenTab {
    #[default]
    Closed,
    Open,
    Showing,
}

/// Where the Commits tab was left in the history.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct CommitPlace {
    /// The commit whose details were showing, by id.
    pub selected: Option<String>,
    /// The row at the top of the list.
    pub top: usize,
}

/// The columns of the Commits tab that stand after the message, in the order they are shown,
/// which is also the order they are given up in when the tab is too narrow: the last goes first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum CommitColumn {
    Author,
    Date,
    Id,
}

impl CommitColumn {
    /// Every column, in the order shown.
    pub(crate) const ALL: [Self; 3] = [Self::Author, Self::Date, Self::Id];

    /// The width the column starts with and returns to when reset.
    pub(crate) fn default_width(self) -> f32 {
        match self {
            Self::Author => 128.0,
            Self::Date => 84.0,
            Self::Id => 60.0,
        }
    }

    /// The widths the column can have, in pixels.
    pub(crate) fn limits(self) -> RangeInclusive<f32> {
        match self {
            Self::Author => 56.0..=480.0,
            Self::Date => 48.0..=240.0,
            Self::Id => 48.0..=160.0,
        }
    }
}

/// How wide the columns of the Commits tab are, and which are put away.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct CommitColumns {
    pub author: f32,
    pub date: f32,
    pub id: f32,
    /// The columns the user put away; the others are shown while the tab is wide enough.
    pub hidden: Vec<CommitColumn>,
}

impl Default for CommitColumns {
    fn default() -> Self {
        Self {
            author: CommitColumn::Author.default_width(),
            date: CommitColumn::Date.default_width(),
            id: CommitColumn::Id.default_width(),
            hidden: Vec::new(),
        }
    }
}

impl CommitColumns {
    /// The width of `column`.
    pub(crate) fn width(&self, column: CommitColumn) -> f32 {
        match column {
            CommitColumn::Author => self.author,
            CommitColumn::Date => self.date,
            CommitColumn::Id => self.id,
        }
    }

    /// Sets the width of `column`, kept within the widths it can have.
    pub(crate) fn set_width(&mut self, column: CommitColumn, width: f32) {
        let limits = column.limits();
        let width = clamped(width, &limits, column.default_width());
        match column {
            CommitColumn::Author => self.author = width,
            CommitColumn::Date => self.date = width,
            CommitColumn::Id => self.id = width,
        }
    }

    /// Whether the user put `column` away.
    pub(crate) fn is_hidden(&self, column: CommitColumn) -> bool {
        self.hidden.contains(&column)
    }

    /// Puts `column` away, or brings it back.
    pub(crate) fn toggle(&mut self, column: CommitColumn) {
        if self.is_hidden(column) {
            self.hidden.retain(|hidden| *hidden != column);
        } else {
            self.hidden.push(column);
        }
    }

    /// The columns the user has not put away, in the order shown.
    pub(crate) fn enabled(&self) -> impl Iterator<Item = CommitColumn> + '_ {
        CommitColumn::ALL
            .into_iter()
            .filter(|column| !self.is_hidden(*column))
    }

    /// The widths brought into range, as for a file edited by hand.
    fn sanitized(mut self) -> Self {
        for column in CommitColumn::ALL {
            self.set_width(column, self.width(column));
        }
        let mut seen = Vec::new();
        self.hidden.retain(|column| {
            let first = !seen.contains(column);
            seen.push(*column);
            first
        });
        self
    }
}

/// How the window is laid out.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Layout {
    pub sidebar_visible: bool,
    pub sidebar_width: f32,
    pub sidebar_pane: SidebarPane,
    /// The view of the bottom panel while it is open.
    pub bottom: Option<BottomPane>,
    pub bottom_height: f32,
    /// Whether the open bottom panel hides the editor area.
    pub bottom_maximized: bool,
    pub preview_share: f32,
    /// The share of the side-by-side comparison the older side takes.
    pub diff_share: f32,
    /// How wide the list of tabs down the side of a group is.
    pub tab_list_width: f32,
    pub settings: OpenTab,
    pub commits: OpenTab,
    /// How tall the pane of a commit's details is.
    pub commit_details_height: f32,
    pub commit_columns: CommitColumns,
    pub commit_place: CommitPlace,
    /// How the request tabs split between the request and its answer.
    pub requests: RequestsLayout,
    /// Whether the welcome page shows the older recent projects, which are folded away
    /// until they are asked for.
    pub welcome_more_recent: bool,
    /// The parts of the panels of the sidebar that are folded away.
    pub folded: Folded,
    /// What each folder of the window keeps in the sidebar, by the folder.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub folders: Vec<FolderLayout>,
}

/// Whether `layout` keeps something other than `open` as the folders of the explorer of `root`
/// that are open, as paths from the root. A layout that was never recorded keeps none.
pub(crate) fn open_differs(layout: Option<&Layout>, root: &Path, open: &[PathBuf]) -> bool {
    let kept = layout
        .and_then(|layout| layout.folders.iter().find(|record| record.root == root))
        .map_or(&[][..], |record| record.open.as_slice());
    kept != open
}

/// How many folders a layout keeps something of: the latest of those it has seen.
pub(crate) const FOLDER_RECORDS: usize = 24;

/// How many open folders of the explorer a folder keeps, the shallowest first: what a monorepo
/// has open after Expand All is not remembered to the last one.
pub(crate) const OPEN_FOLDERS: usize = 200;

/// How many open folders of the explorer a folder on another machine keeps: opening each again
/// is a round trip, so fewer are put back than from a disk of the computer.
pub(crate) const REMOTE_OPEN_FOLDERS: usize = 48;

/// What the sidebar keeps of one folder of the window, which is put back when that folder is
/// open again, however many folders the window has.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct FolderLayout {
    /// The folder. One on another machine is by the virtual folder that stands for it, which
    /// names the host and the path on it, so a connection is told from another by its host.
    pub root: PathBuf,
    /// The folders of the explorer that are open, as paths from the root, the shallowest first.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub open: Vec<PathBuf>,
    /// The sections of the folder's changes that are folded away: the conflicts, the staged
    /// files, the others.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub changes: Vec<String>,
    /// The views of the sidebar in which the folder's section is folded away, when the window
    /// has several folders and so a section for each.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub collapsed: Vec<SidebarPane>,
}

impl FolderLayout {
    /// Whether there is nothing to remember of the folder, which is how a folder starts.
    pub(crate) fn is_empty(&self) -> bool {
        self.open.is_empty() && self.changes.is_empty() && self.collapsed.is_empty()
    }

    /// The record brought into bounds, as for a file edited by hand: the open folders
    /// shallowest first, once each and no more than [`OPEN_FOLDERS`], the views once each.
    pub(crate) fn sanitized(mut self) -> Self {
        self.open = bounded_open(self.open);
        self.changes.sort_unstable();
        self.changes.dedup();
        self.collapsed.sort_unstable();
        self.collapsed.dedup();
        self
    }
}

/// `open`, the open folders as paths from their root, without the root itself and anything
/// that does not stay below it, shallowest first and in order among the ones as deep, once each,
/// and no more than [`OPEN_FOLDERS`] of them. The shallowest are kept, since a folder only shows
/// open while the ones above it do.
pub(crate) fn bounded_open(open: Vec<PathBuf>) -> Vec<PathBuf> {
    let mut open: Vec<PathBuf> = open
        .into_iter()
        .filter(|path| {
            path.components().next().is_some()
                && path
                    .components()
                    .all(|part| matches!(part, std::path::Component::Normal(_)))
        })
        .collect();
    open.sort_by(|a, b| {
        a.components()
            .count()
            .cmp(&b.components().count())
            .then_with(|| a.cmp(b))
    });
    open.dedup();
    open.truncate(OPEN_FOLDERS);
    open
}

/// `records` with each folder once, the first record of it, and without those that say nothing,
/// no more than [`FOLDER_RECORDS`] of them.
fn bounded_folders(records: Vec<FolderLayout>) -> Vec<FolderLayout> {
    let mut kept: Vec<FolderLayout> = Vec::new();
    for record in records {
        let record = record.sanitized();
        if !record.is_empty() && !kept.iter().any(|seen| seen.root == record.root) {
            kept.push(record);
        }
    }
    kept.truncate(FOLDER_RECORDS);
    kept
}

/// What the panels of the sidebar have folded away, each by the names of its parts.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Folded {
    /// The sections of the debug view.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub debug: Vec<String>,
    /// The groups of the scratchpad.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub scratchpad: Vec<String>,
    /// The parts of the list of remote machines.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub remote: Vec<String>,
}

/// How the request tabs are laid out.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct RequestsLayout {
    /// The share of a tab the request takes, the answer taking the rest.
    pub share: f32,
    /// Whether the answer sits beside the request in a tab that is wide enough.
    pub side_by_side: bool,
}

impl Default for RequestsLayout {
    fn default() -> Self {
        Self {
            share: crate::chirp::SHARE_DEFAULT,
            side_by_side: false,
        }
    }
}

impl Default for Layout {
    fn default() -> Self {
        Self {
            sidebar_visible: false,
            sidebar_width: SIDEBAR_WIDTH_DEFAULT,
            sidebar_pane: SidebarPane::default(),
            bottom: None,
            bottom_height: BOTTOM_HEIGHT_DEFAULT,
            bottom_maximized: false,
            preview_share: PREVIEW_SHARE_DEFAULT,
            diff_share: DIFF_SHARE_DEFAULT,
            tab_list_width: TAB_LIST_WIDTH_DEFAULT,
            settings: OpenTab::default(),
            commits: OpenTab::default(),
            commit_details_height: COMMIT_DETAILS_HEIGHT_DEFAULT,
            commit_columns: CommitColumns::default(),
            commit_place: CommitPlace::default(),
            requests: RequestsLayout::default(),
            welcome_more_recent: false,
            folded: Folded::default(),
            folders: Vec::new(),
        }
    }
}

/// `value` within `range`, or `fallback` when it is not a number.
fn clamped(value: f32, range: &RangeInclusive<f32>, fallback: f32) -> f32 {
    if value.is_finite() {
        value.clamp(*range.start(), *range.end())
    } else {
        fallback
    }
}

impl Layout {
    /// The layout with sizes that no longer make sense, such as those of a
    /// file edited by hand, brought back into range.
    pub(crate) fn sanitized(self) -> Self {
        let fallback = Self::default();
        Self {
            sidebar_width: clamped(self.sidebar_width, &SIDEBAR_WIDTH, fallback.sidebar_width),
            bottom_height: clamped(self.bottom_height, &BOTTOM_HEIGHT, fallback.bottom_height),
            preview_share: clamped(self.preview_share, &PREVIEW_SHARE, fallback.preview_share),
            diff_share: clamped(self.diff_share, &DIFF_SHARE, fallback.diff_share),
            tab_list_width: clamped(
                self.tab_list_width,
                &TAB_LIST_WIDTH,
                fallback.tab_list_width,
            ),
            commit_details_height: clamped(
                self.commit_details_height,
                &COMMIT_DETAILS_HEIGHT,
                fallback.commit_details_height,
            ),
            commit_columns: self.commit_columns.sanitized(),
            requests: RequestsLayout {
                share: clamped(
                    self.requests.share,
                    &crate::chirp::SHARE,
                    crate::chirp::SHARE_DEFAULT,
                ),
                ..self.requests
            },
            folders: bounded_folders(self.folders),
            ..self
        }
    }

    /// The layout with the records of the folders `earlier` knew, other than those in `window`,
    /// after its own: what the window has open does not make the layout forget the folders
    /// that other windows had, the latest being the first.
    pub(crate) fn keeping_folders(mut self, earlier: &[FolderLayout], window: &[PathBuf]) -> Self {
        let others = earlier
            .iter()
            .filter(|record| !window.contains(&record.root))
            .cloned();
        self.folders = bounded_folders(self.folders.into_iter().chain(others).collect());
        self
    }

    /// The layout without what it keeps of folders on other machines, which a session leaves out
    /// as it does the folders themselves: the state of the explorer keeps those.
    pub(crate) fn without_remote_folders(mut self) -> Self {
        self.folders
            .retain(|record| !vireo_remote::is_remote_path(&record.root));
        self
    }

    /// The layout without the tabs that are shown once: what another window had open is not
    /// what a window of its own starts with.
    pub(crate) fn without_tabs(self) -> Self {
        Self {
            settings: OpenTab::Closed,
            commits: OpenTab::Closed,
            ..self
        }
    }

    /// The layout for a window that starts with a folder: as the last window used was left, but
    /// with the sidebar shown, as it is whenever a folder opens.
    pub(crate) fn for_folder_start(self) -> Self {
        Self {
            sidebar_visible: true,
            ..self.without_tabs()
        }
    }
}

/// Everything that is remembered.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct State {
    pub files: Files,
    /// The layout of the window when it was last used, if ever.
    pub layout: Option<Layout>,
    /// The order the tasks of each folder were run in.
    pub tasks: RecentTasks,
    /// The tab groups kept by name in each folder.
    pub saved_groups: SavedGroups,
    /// How often and how lately files were visited, for ranking them.
    pub frecency: Frecency,
    /// The commands and tools run from the palette, for ranking them.
    pub habits: Habits,
    /// The places Back and Forward lead to in each folder.
    pub navs: NavHistories,
    /// The breakpoints of each folder.
    pub breakpoints: SavedBreakpoints,
    /// The bookmarks of each folder.
    pub bookmarks: SavedBookmarks,
    /// The kinds of exceptions each folder's programs are stopped on.
    pub exception_filters: SavedExceptionFilters,
    /// The views of the sidebar the rail offers, and their order.
    pub views: ViewPrefs,
    /// The notices the user turned off.
    pub hints: Hints,
}

#[derive(Deserialize)]
struct Header {
    version: u32,
}

#[derive(Deserialize)]
struct Document {
    #[serde(default)]
    files: Files,
    #[serde(default)]
    layout: Option<Layout>,
    #[serde(default)]
    tasks: RecentTasks,
    #[serde(default)]
    saved_groups: SavedGroups,
    #[serde(default)]
    frecency: Frecency,
    #[serde(default)]
    habits: Habits,
    #[serde(default)]
    navs: NavHistories,
    #[serde(default)]
    breakpoints: SavedBreakpoints,
    #[serde(default)]
    bookmarks: SavedBookmarks,
    #[serde(default)]
    exception_filters: SavedExceptionFilters,
    #[serde(default)]
    views: ViewPrefs,
    #[serde(default)]
    hints: Hints,
}

#[derive(Serialize)]
struct DocumentRef<'a> {
    version: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    layout: Option<&'a Layout>,
    #[serde(skip_serializing_if = "RecentTasks::is_empty")]
    tasks: &'a RecentTasks,
    #[serde(skip_serializing_if = "SavedGroups::is_empty")]
    saved_groups: &'a SavedGroups,
    #[serde(skip_serializing_if = "Frecency::is_empty")]
    frecency: &'a Frecency,
    #[serde(skip_serializing_if = "Habits::is_empty")]
    habits: &'a Habits,
    #[serde(skip_serializing_if = "NavHistories::is_empty")]
    navs: &'a NavHistories,
    #[serde(skip_serializing_if = "SavedBreakpoints::is_empty")]
    breakpoints: &'a SavedBreakpoints,
    #[serde(skip_serializing_if = "SavedBookmarks::is_empty")]
    bookmarks: &'a SavedBookmarks,
    #[serde(skip_serializing_if = "SavedExceptionFilters::is_empty")]
    exception_filters: &'a SavedExceptionFilters,
    #[serde(skip_serializing_if = "ViewPrefs::is_default")]
    views: &'a ViewPrefs,
    #[serde(skip_serializing_if = "Hints::is_empty")]
    hints: &'a Hints,
    files: &'a Files,
}

fn state_path() -> Option<PathBuf> {
    vireo_platform::config_dir().map(|dir| dir.join(STATE_FILE))
}

impl State {
    /// Reads the state of the last runs; empty when there is none or it
    /// cannot be used.
    pub(crate) fn load() -> Self {
        state_path()
            .map(|path| Self::read(&path))
            .unwrap_or_default()
    }

    fn read(path: &Path) -> Self {
        let text = match std::fs::read_to_string(path) {
            Ok(text) => text,
            Err(err) if err.kind() == io::ErrorKind::NotFound => return Self::default(),
            Err(err) => {
                tracing::warn!(path = %path.display(), "cannot read the saved view state: {err}");
                return Self::default();
            }
        };
        Self::parse(&text).unwrap_or_else(|err| {
            tracing::warn!(path = %path.display(), "ignoring the saved view state: {err}");
            Self::default()
        })
    }

    /// Reads state written by [`State::to_json`]; the message says why a
    /// text cannot be used.
    pub(crate) fn parse(text: &str) -> Result<Self, String> {
        let header: Header = serde_json::from_str(text).map_err(|err| err.to_string())?;
        if header.version != VERSION {
            return Err(format!("format version {} is not known", header.version));
        }
        let mut document: Document = serde_json::from_str(text).map_err(|err| err.to_string())?;
        document.files.entries.truncate(MAX_FILES);
        document.tasks.truncate();
        document.saved_groups.truncate();
        document.frecency.truncate();
        document.habits.truncate();
        document.navs.truncate();
        document.breakpoints.truncate();
        document.bookmarks.truncate();
        document.exception_filters.truncate();
        document.hints.truncate();
        Ok(Self {
            files: document.files,
            layout: document.layout.map(Layout::sanitized),
            tasks: document.tasks,
            saved_groups: document.saved_groups,
            frecency: document.frecency,
            habits: document.habits,
            navs: document.navs,
            breakpoints: document.breakpoints,
            bookmarks: document.bookmarks,
            exception_filters: document.exception_filters,
            views: document.views.sanitized(),
            hints: document.hints,
        })
    }

    pub(crate) fn to_json(&self) -> serde_json::Result<String> {
        serde_json::to_string(&DocumentRef {
            version: VERSION,
            layout: self.layout.as_ref(),
            tasks: &self.tasks,
            saved_groups: &self.saved_groups,
            frecency: &self.frecency,
            habits: &self.habits,
            navs: &self.navs,
            breakpoints: &self.breakpoints,
            bookmarks: &self.bookmarks,
            exception_filters: &self.exception_filters,
            views: &self.views,
            hints: &self.hints,
            files: &self.files,
        })
    }

    /// Writes the state to the configuration folder in the background.
    pub(crate) fn save(self) {
        let Some(path) = state_path() else {
            return;
        };
        persist::write(path, move || self.render());
    }

    fn render(&self) -> io::Result<Vec<u8>> {
        self.to_json()
            .map(String::into_bytes)
            .map_err(io::Error::other)
    }
}

#[cfg(test)]
mod tests {
    use std::fmt::Write as _;

    use vireo_editor_core::Selection;

    use super::*;

    /// Text of `lines` lines of ten bytes each, such as `line 0000\n`.
    fn text(lines: usize) -> String {
        let mut text = String::new();
        for n in 0..lines {
            writeln!(text, "line {n:04}").expect("a string takes writes");
        }
        text
    }

    fn state(buffer: &Buffer, anchor: usize, head: usize) -> FileState {
        FileState::of(buffer, &Selections::single(Selection::new(anchor, head)))
    }

    fn path(name: &str) -> PathBuf {
        PathBuf::from(format!("/work/{name}"))
    }

    #[test]
    fn tasks_are_remembered_by_folder_latest_first() {
        let mut tasks = RecentTasks::default();
        tasks.record(Path::new("/work/a"), "cargo:build");
        tasks.record(Path::new("/work/a"), "cargo:test");
        tasks.record(Path::new("/work/b"), "npm:lint");
        tasks.record(Path::new("/work/a"), "cargo:build");

        assert_eq!(
            tasks.get(Path::new("/work/a")),
            ["cargo:build", "cargo:test"]
        );
        assert_eq!(tasks.get(Path::new("/work/b")), ["npm:lint"]);
        assert_eq!(tasks.get(Path::new("/work/c")), [] as [String; 0]);
        assert_eq!(tasks.entries[0].folder, "/work/a");
    }

    #[test]
    fn a_folder_remembers_a_few_tasks_and_a_few_folders_are_kept() {
        let mut tasks = RecentTasks::default();
        for n in 0..MAX_RECENT_TASKS + 5 {
            tasks.record(Path::new("/work/a"), &format!("make:{n}"));
        }
        assert_eq!(tasks.get(Path::new("/work/a")).len(), MAX_RECENT_TASKS);
        for n in 0..MAX_TASK_FOLDERS + 5 {
            tasks.record(Path::new(&format!("/work/{n}")), "make:all");
        }
        assert_eq!(tasks.entries.len(), MAX_TASK_FOLDERS);
        assert_eq!(tasks.get(Path::new("/work/a")), [] as [String; 0]);
    }

    #[test]
    fn the_order_of_tasks_is_saved_and_older_files_still_load() {
        let mut remembered = State::default();
        remembered.tasks.record(Path::new("/work/a"), "cargo:test");
        let json = remembered.to_json().expect("serializes");
        assert!(
            json.contains(r#""tasks":[{"folder":"/work/a","keys":["cargo:test"]}]"#),
            "{json}"
        );
        assert_eq!(State::parse(&json), Ok(remembered));
        // Without any, nothing is said, and a file without the field loads.
        let none = State::default().to_json().expect("serializes");
        assert!(!none.contains("tasks"), "{none}");
        assert_eq!(State::parse(r#"{"version":1}"#), Ok(State::default()));
    }

    #[test]
    fn the_views_of_the_rail_are_written_with_the_state_and_older_files_still_load() {
        use crate::sidebar_views::DEFAULT_ORDER;

        let mut remembered = State::default();
        remembered.views.toggle(SidebarPane::Debug);
        remembered
            .views
            .move_onto(SidebarPane::Scratchpad, SidebarPane::Explorer);
        let json = remembered.to_json().expect("serializes");
        assert!(json.contains(r#""views":{"hidden":["debug"]"#), "{json}");
        assert_eq!(State::parse(&json), Ok(remembered));
        // Unchanged, nothing is written, and a file without the field shows every view.
        let none = State::default().to_json().expect("serializes");
        assert!(!none.contains("views"), "{none}");
        let older = State::parse(r#"{"version":1}"#).expect("loads");
        assert_eq!(older.views.shown(), DEFAULT_ORDER);
        // A file that put every view away still has a rail.
        let emptied = State::parse(
            r#"{"version":1,"views":{"hidden":["explorer","search","source_control","testing","debug","bookmarks","scratchpad","requests","remote","extensions"]}}"#,
        )
        .expect("loads");
        assert_eq!(emptied.views.shown(), DEFAULT_ORDER);
    }

    #[test]
    fn turned_off_notices_are_written_with_the_state_and_older_files_still_load() {
        let mut remembered = State::default();
        assert!(remembered.hints.dismiss("luau-lsp"));
        let json = remembered.to_json().expect("serializes");
        assert!(json.contains(r#""hints":["luau-lsp"]"#), "{json}");
        let loaded = State::parse(&json).expect("loads");
        assert!(loaded.hints.is_dismissed("luau-lsp"));
        assert_eq!(loaded, remembered);
        // Without any, nothing is said, and a file without the field loads.
        let none = State::default().to_json().expect("serializes");
        assert!(!none.contains("hints"), "{none}");
        let older = State::parse(r#"{"version":1}"#).expect("loads");
        assert!(!older.hints.is_dismissed("luau-lsp"));
    }

    #[test]
    fn a_view_of_an_extension_is_saved_by_its_id() {
        let view = SidebarPane::ExtensionView(ViewId::new("acme.notes.main"));
        let mut remembered = State::default();
        remembered
            .views
            .set_extension_views([ViewId::new("acme.notes.main")]);
        remembered.views.toggle(view);
        let json = remembered.to_json().expect("serializes");
        assert!(
            json.contains(r#""hidden":[{"extension_view":"acme.notes.main"}]"#),
            "{json}"
        );
        // The views the extensions offer are not remembered, only what was done with them.
        let loaded = State::parse(&json).expect("loads");
        assert_eq!(
            loaded.views.arranged().len(),
            crate::sidebar_views::DEFAULT_ORDER.len()
        );
    }

    #[test]
    fn saved_groups_are_written_with_the_state_and_older_files_still_load() {
        use crate::group::{GroupIcon, SavedGroup, TabGroupColor};

        let mut remembered = State::default();
        remembered.saved_groups.save(
            Path::new("/work/a"),
            SavedGroup {
                name: "api".to_owned(),
                color: TabGroupColor::Cyan,
                icon: Some(GroupIcon::Server),
                files: vec![PathBuf::from("/work/a/src/api.rs")],
            },
        );
        let json = remembered.to_json().expect("serializes");
        assert!(
            json.contains(r#""saved_groups":[{"folder":"/work/a""#),
            "{json}"
        );
        assert_eq!(State::parse(&json), Ok(remembered));
        // Without any, nothing is said.
        let none = State::default().to_json().expect("serializes");
        assert!(!none.contains("saved_groups"), "{none}");
    }

    #[test]
    fn what_was_run_in_the_palette_is_saved_and_older_files_still_load() {
        use crate::go_to::habits::{Kind, Used};

        let mut remembered = State::default();
        let used = Used {
            kind: Kind::Command,
            name: "File: Save".to_owned(),
            request: String::new(),
        };
        remembered.habits.note(&used, 1_800_000_000);
        let json = remembered.to_json().expect("serializes");
        assert!(json.contains(r#""habits":[{"kind":"command""#), "{json}");
        assert_eq!(State::parse(&json), Ok(remembered));
        let none = State::default().to_json().expect("serializes");
        assert!(!none.contains("habits"), "{none}");
        // A file written before there were any still loads.
        let old = State::parse(&none).expect("loads");
        assert!(old.habits.is_empty());
    }

    #[test]
    fn visits_are_saved_and_older_files_still_load() {
        use crate::go_to::frecency::Spot;

        let mut remembered = State::default();
        let spot = Spot {
            path: "src/lib.rs",
            line: None,
            label: "",
        };
        remembered
            .frecency
            .visit(Path::new("/work/a"), spot, 1_800_000_000);
        let json = remembered.to_json().expect("serializes");
        assert!(
            json.contains(r#""frecency":[{"folder":"/work/a""#),
            "{json}"
        );
        assert_eq!(State::parse(&json), Ok(remembered));
        let none = State::default().to_json().expect("serializes");
        assert!(!none.contains("frecency"), "{none}");
    }

    #[test]
    fn navigation_histories_are_saved_and_older_files_still_load() {
        use crate::nav_history::{Location, NavHistory};

        let mut history = NavHistory::default();
        history.visit(Location::File {
            path: PathBuf::from("/work/a/src/lib.rs"),
            line: 3,
            column: 0,
        });
        let mut remembered = State::default();
        assert!(remembered.navs.record(Path::new("/work/a"), &history));
        let json = remembered.to_json().expect("serializes");
        assert!(json.contains(r#""navs":[{"folder":"/work/a""#), "{json}");
        assert_eq!(State::parse(&json), Ok(remembered));
        let none = State::default().to_json().expect("serializes");
        assert!(!none.contains("navs"), "{none}");
    }

    #[test]
    fn breakpoints_are_saved_and_older_files_still_load() {
        use vireo_dap::{Breakpoint, Breakpoints};

        let mut breakpoints = Breakpoints::default();
        breakpoints.set(Path::new("/work/a/src/main.rs"), Breakpoint::new(12));
        let mut remembered = State::default();
        assert!(
            remembered
                .breakpoints
                .record(Path::new("/work/a"), &breakpoints)
        );

        let json = remembered.to_json().expect("serializes");

        assert!(
            json.contains(r#""breakpoints":[{"folder":"/work/a""#),
            "{json}"
        );
        let loaded = State::parse(&json).expect("loads");
        assert_eq!(loaded.breakpoints.get(Path::new("/work/a")), breakpoints);
        let none = State::default().to_json().expect("serializes");
        assert!(!none.contains("breakpoints"), "{none}");
        assert!(State::parse(r#"{"version":1}"#).is_ok());
    }

    #[test]
    fn bookmarks_are_saved_with_their_labels_and_older_files_still_load() {
        use crate::bookmarks::{Bookmark, Bookmarks};

        let mut bookmarks = Bookmarks::default();
        let file = Path::new("/work/a/src/main.rs");
        bookmarks.toggle(file, 12, "    fn main() {");
        bookmarks.set_label(file, 12, "entry point");
        let mut remembered = State::default();
        assert!(
            remembered
                .bookmarks
                .record(Path::new("/work/a"), &bookmarks)
        );

        let json = remembered.to_json().expect("serializes");

        assert!(
            json.contains(r#""bookmarks":[{"folder":"/work/a""#),
            "{json}"
        );
        let loaded = State::parse(&json).expect("loads");
        let kept = loaded.bookmarks.get(Path::new("/work/a"));
        assert_eq!(kept, bookmarks);
        assert_eq!(
            kept.at(file, 12),
            Some(&Bookmark {
                line: 12,
                label: Some("entry point".into()),
                text: "fn main() {".into()
            })
        );
        let none = State::default().to_json().expect("serializes");
        assert!(!none.contains("bookmarks"), "{none}");
        assert!(State::parse(r#"{"version":1}"#).is_ok());
    }

    #[test]
    fn the_exceptions_chosen_are_saved_and_older_files_still_load() {
        let mut remembered = State::default();
        let chosen = vec!["uncaught".to_owned()];
        assert!(
            remembered
                .exception_filters
                .record(Path::new("/work/a"), "js-debug", &chosen)
        );

        let json = remembered.to_json().expect("serializes");

        assert!(
            json.contains(r#""exception_filters":[{"folder":"/work/a""#),
            "{json}"
        );
        let loaded = State::parse(&json).expect("loads");
        assert_eq!(
            loaded
                .exception_filters
                .get(Path::new("/work/a"), "js-debug"),
            Some(chosen)
        );
        let none = State::default().to_json().expect("serializes");
        assert!(!none.contains("exception_filters"), "{none}");
    }

    #[test]
    fn an_unchanged_file_gets_its_state_back() {
        let buffer = Buffer::new(&text(30));
        let mut saved = state(&buffer, 25, 47);
        saved.top_line = 12.5;
        saved.folds = vec![(3, 9), (14, 20)];
        saved.preview = true;
        assert_eq!(
            saved.fit(&buffer),
            Restored {
                selections: vec![(25, 47)],
                newest: 0,
                top_line: Some(12.5),
                folds: vec![(3, 9), (14, 20)],
                preview: true,
            }
        );
    }

    #[test]
    fn several_selections_keep_their_directions_and_the_newest() {
        let buffer = Buffer::new(&text(10));
        let mut selections = Selections::single(Selection::new(40, 30));
        selections.add(Selection::new(2, 8));
        selections.add(Selection::cursor(60));
        selections.add(Selection::new(14, 12));
        let saved = FileState::of(&buffer, &selections);
        let restored = saved.fit(&buffer);
        assert_eq!(restored.selections, [(2, 8), (14, 12), (40, 30), (60, 60)]);
        assert_eq!(saved.newest, 1);
        assert_eq!(restored.selections[restored.newest], (14, 12));
    }

    #[test]
    fn a_changed_file_falls_back_to_lines_and_columns() {
        let before = Buffer::new(&text(30));
        // Line 5, column 3, and the end of line 20.
        let saved = state(&before, 53, 209);
        let after = Buffer::new(&format!("{}x\n", text(30)));
        assert_eq!(saved.fit(&after).selections, [(53, 209)]);
        // A line that got shorter moves the offset along with its start.
        let mut changed = text(30).replacen("line 0005", "ln 5", 1);
        changed.push('\n');
        let after = Buffer::new(&changed);
        let restored = saved.fit(&after);
        let (anchor, head) = restored.selections[0];
        assert_eq!(after.offset_to_point(anchor).row, 5);
        assert_eq!(after.offset_to_point(anchor).column, 3);
        assert_eq!(after.offset_to_point(head).row, 20);
    }

    #[test]
    fn columns_past_a_shortened_line_stop_at_its_end() {
        let before = Buffer::new("a long line\nsecond\n");
        let saved = state(&before, 10, 10);
        let after = Buffer::new("a\nsecond line\n");
        assert_eq!(saved.fit(&after).selections, [(1, 1)]);
    }

    #[test]
    fn offsets_move_back_to_character_boundaries() {
        let before = Buffer::new("aéb\n");
        // Inside the two bytes of é, as if the text had changed under it.
        let mut saved = state(&before, 0, 1);
        saved.carets[0].head.offset = 2;
        assert_eq!(saved.fit(&before).selections, [(0, 1)]);
        // The same through the fallback, where the column is in the middle.
        let mut other = saved.clone();
        other.len = 99;
        other.carets[0].head.column = 2;
        assert_eq!(other.fit(&before).selections, [(0, 1)]);
    }

    #[test]
    fn what_lies_beyond_the_text_is_dropped() {
        let before = Buffer::new(&text(30));
        let mut saved = state(&before, 250, 250);
        saved.top_line = 22.0;
        saved.folds = vec![(3, 9), (24, 28)];
        saved.preview = true;
        let after = Buffer::new(&text(10));
        let restored = saved.fit(&after);
        // What is not about lines stays.
        assert_eq!(
            restored,
            Restored {
                preview: true,
                ..Restored::default()
            }
        );
    }

    #[test]
    fn folds_stay_only_while_the_line_count_is_the_same() {
        let before = Buffer::new(&text(30));
        let mut saved = state(&before, 0, 0);
        saved.folds = vec![(3, 9), (29, 40)];
        // The fold that ends past the last line is dropped on its own.
        assert_eq!(saved.fit(&before).folds, [(3, 9)]);
        let longer = Buffer::new(&text(31));
        assert_eq!(saved.fit(&longer).folds, Vec::<(usize, usize)>::new());
    }

    #[test]
    fn nonsense_scrolls_are_dropped() {
        let buffer = Buffer::new(&text(5));
        for top_line in [f32::NAN, f32::INFINITY, -1.0, 6.0] {
            let saved = FileState {
                top_line,
                ..state(&buffer, 0, 0)
            };
            assert_eq!(saved.fit(&buffer).top_line, None, "{top_line}");
        }
    }

    #[test]
    fn a_file_left_as_new_is_forgotten() {
        let buffer = Buffer::new(&text(5));
        let mut files = Files::default();
        let scrolled = FileState {
            top_line: 2.0,
            ..state(&buffer, 0, 0)
        };
        assert!(files.record(&path("a.rs"), scrolled));
        assert!(files.get(&path("a.rs")).is_some());
        assert!(files.record(&path("a.rs"), state(&buffer, 0, 0)));
        assert!(files.get(&path("a.rs")).is_none());
        assert!(!files.record(&path("a.rs"), state(&buffer, 0, 0)));
    }

    #[test]
    fn recording_reports_changes_only() {
        let buffer = Buffer::new(&text(5));
        let mut files = Files::default();
        let moved = state(&buffer, 14, 14);
        assert!(files.record(&path("a.rs"), moved.clone()));
        assert!(!files.record(&path("a.rs"), moved));
        assert!(files.record(&path("a.rs"), state(&buffer, 15, 15)));
    }

    #[test]
    fn the_least_recently_used_files_are_forgotten() {
        let buffer = Buffer::new(&text(5));
        let moved = state(&buffer, 14, 14);
        let mut files = Files::default();
        for n in 0..MAX_FILES {
            files.record(&path(&format!("{n}.rs")), moved.clone());
        }
        assert!(files.get(&path("0.rs")).is_some());
        // Recording a file again makes it the most recent one.
        files.record(&path("0.rs"), moved.clone());
        files.record(&path("new.rs"), moved.clone());
        assert!(files.get(&path("0.rs")).is_some());
        assert!(files.get(&path("new.rs")).is_some());
        assert!(files.get(&path("1.rs")).is_none());
        assert!(files.get(&path("2.rs")).is_some());
        assert_eq!(files.entries.len(), MAX_FILES);
    }

    #[cfg(windows)]
    #[test]
    fn windows_paths_ignore_case() {
        let buffer = Buffer::new(&text(5));
        let mut files = Files::default();
        files.record(Path::new(r"C:\Work\A.rs"), state(&buffer, 14, 14));
        assert!(files.get(Path::new(r"c:\work\a.rs")).is_some());
    }

    #[test]
    fn the_state_survives_a_round_trip() {
        let buffer = Buffer::new(&text(30));
        let mut saved = state(&buffer, 25, 47);
        saved.top_line = 12.5;
        saved.folds = vec![(3, 9)];
        saved.preview = true;
        let mut remembered = State::default();
        remembered.files.record(&path("a.rs"), saved.clone());
        remembered.files.record(
            &path("b.rs"),
            FileState {
                top_line: 1.0,
                ..saved
            },
        );
        let json = remembered.to_json().expect("serializes");
        assert!(json.starts_with(r#"{"version":1,"files":["#), "{json}");
        assert_eq!(State::parse(&json), Ok(remembered));
    }

    #[test]
    fn a_tab_of_the_panel_that_an_extension_contributes_is_saved_by_its_id() {
        let tab = BottomPane::Extension(ViewId::new("acme.notes.log"));
        let json = serde_json::to_string(&tab).expect("serializes");
        assert_eq!(json, r#"{"extension":"acme.notes.log"}"#);
        assert_eq!(
            serde_json::from_str::<BottomPane>(&json).expect("loads"),
            tab
        );
        // A layout saved before panels had extension tabs still reads.
        assert_eq!(
            serde_json::from_str::<BottomPane>(r#""debug_console""#).expect("loads"),
            BottomPane::DebugConsole
        );
    }

    #[test]
    fn the_layout_survives_a_round_trip() {
        let layout = Layout {
            sidebar_visible: true,
            sidebar_width: 312.0,
            sidebar_pane: SidebarPane::SourceControl,
            bottom: Some(BottomPane::Terminal),
            bottom_height: 340.0,
            bottom_maximized: true,
            preview_share: 0.35,
            diff_share: 0.6,
            tab_list_width: 236.0,
            settings: OpenTab::Showing,
            commits: OpenTab::Open,
            commit_details_height: 360.0,
            commit_columns: CommitColumns {
                author: 180.0,
                hidden: vec![CommitColumn::Id],
                ..CommitColumns::default()
            },
            commit_place: CommitPlace {
                selected: Some("abc123".to_owned()),
                top: 40,
            },
            requests: RequestsLayout {
                share: 0.3,
                side_by_side: true,
            },
            welcome_more_recent: true,
            folded: Folded {
                debug: vec!["call-stack".to_owned(), "watch".to_owned()],
                scratchpad: vec!["Pinned".to_owned()],
                remote: vec!["group:Work".to_owned(), "ssh-config".to_owned()],
            },
            folders: vec![FolderLayout {
                root: PathBuf::from("/work/api"),
                open: vec![PathBuf::from("src"), PathBuf::from("src/ui")],
                changes: vec!["staged".to_owned()],
                collapsed: vec![SidebarPane::SourceControl],
            }],
        };
        let remembered = State {
            layout: Some(layout),
            ..State::default()
        };
        let json = remembered.to_json().expect("serializes");
        assert!(
            json.contains(r#""sidebar_pane":"source_control""#),
            "{json}"
        );
        assert!(json.contains(r#""settings":"showing""#), "{json}");
        assert!(json.contains(r#""bottom_maximized":true"#), "{json}");
        assert!(json.contains(r#""tab_list_width":236.0"#), "{json}");
        assert!(json.contains(r#""commits":"open""#), "{json}");
        assert!(json.contains(r#""hidden":["id"]"#), "{json}");
        assert!(json.contains(r#""changes":["staged"]"#), "{json}");
        assert!(
            json.contains(r#""remote":["group:Work","ssh-config"]"#),
            "{json}"
        );
        assert!(json.contains(r#""collapsed":["source_control"]"#), "{json}");
        // Nothing folded says nothing of the parts, and a layout from before them folds none.
        let open = State {
            layout: Some(Layout::default()),
            ..State::default()
        };
        let unfolded = open.to_json().expect("serializes");
        assert!(unfolded.contains(r#""folded":{}"#), "{unfolded}");
        assert_eq!(
            State::parse(r#"{"version":1,"layout":{}}"#).map(|s| s.layout),
            Ok(Some(Layout::default()))
        );
        assert_eq!(State::parse(&json), Ok(remembered));
        // Without one, nothing is said about it.
        let none = State::default().to_json().expect("serializes");
        assert!(!none.contains("layout"), "{none}");
    }

    #[test]
    fn a_partial_layout_takes_the_defaults_for_what_is_missing() {
        let parsed = State::parse(r#"{"version":1,"layout":{"sidebar_visible":true}}"#)
            .expect("a readable file");
        assert_eq!(
            parsed.layout,
            Some(Layout {
                sidebar_visible: true,
                ..Layout::default()
            })
        );
        assert_eq!(State::parse(r#"{"version":1}"#).map(|s| s.layout), Ok(None));
    }

    fn record(root: &str, open: &[&str], changes: &[&str]) -> FolderLayout {
        FolderLayout {
            root: PathBuf::from(root),
            open: open.iter().map(PathBuf::from).collect(),
            changes: changes.iter().map(|name| (*name).to_owned()).collect(),
            collapsed: Vec::new(),
        }
    }

    #[test]
    fn the_open_folders_of_an_explorer_are_told_from_what_the_layout_kept() {
        let layout = Layout {
            folders: vec![record("/srv/app", &["src", "src/ui"], &[])],
            ..Layout::default()
        };
        let root = Path::new("/srv/app");
        let open = |names: &[&str]| names.iter().map(PathBuf::from).collect::<Vec<_>>();
        assert!(!open_differs(
            Some(&layout),
            root,
            &open(&["src", "src/ui"])
        ));
        assert!(open_differs(Some(&layout), root, &open(&["src"])));
        assert!(open_differs(
            Some(&layout),
            root,
            &open(&["src", "src/ui", "docs"])
        ));
        // A folder the layout knows nothing of keeps nothing open, and an explorer with nothing
        // open is no change.
        assert!(open_differs(
            Some(&layout),
            Path::new("/srv/other"),
            &open(&["a"])
        ));
        assert!(!open_differs(Some(&layout), Path::new("/srv/other"), &[]));
        assert!(!open_differs(None, root, &[]));
        assert!(open_differs(None, root, &open(&["src"])));
    }

    #[test]
    fn open_folders_are_kept_shallow_first_once_each_and_below_the_root() {
        let open = bounded_open(
            [
                "src/ui/deep",
                "src",
                "",
                "src/ui",
                "src",
                "..",
                "../out",
                "docs",
            ]
            .into_iter()
            .map(PathBuf::from)
            .collect(),
        );
        let names: Vec<_> = open.iter().map(|path| path.to_string_lossy()).collect();
        assert_eq!(names, ["docs", "src", "src/ui", "src/ui/deep"]);
        // A folder is only shown open while the ones above it are, so the shallowest stay.
        let many: Vec<PathBuf> = (0..OPEN_FOLDERS + 50)
            .map(|index| PathBuf::from(format!("d{index:04}/inner")))
            .chain([PathBuf::from("top")])
            .collect();
        let kept = bounded_open(many);
        assert_eq!(kept.len(), OPEN_FOLDERS);
        assert_eq!(kept[0], PathBuf::from("top"));
    }

    #[test]
    fn the_same_folder_on_two_hosts_is_remembered_apart_and_across_a_restart() {
        let on = |host: &str, open: &str| FolderLayout {
            root: vireo_remote::root_for(host).join("srv"),
            open: vec![PathBuf::from(open)],
            ..FolderLayout::default()
        };
        let layout = Layout {
            folders: vec![on("box", "app"), on("lab", "logs")],
            ..Layout::default()
        }
        .sanitized();
        let remembered = State {
            layout: Some(layout.clone()),
            ..State::default()
        };

        let back = State::parse(&remembered.to_json().expect("serializes")).expect("reads");

        assert_eq!(back.layout, Some(layout));
        let kept = back.layout.expect("a layout").folders;
        let of = |host: &str| {
            let root = vireo_remote::root_for(host).join("srv");
            kept.iter().find(|record| record.root == root).cloned()
        };
        assert_eq!(of("box"), Some(on("box", "app")));
        assert_eq!(of("lab"), Some(on("lab", "logs")));
    }

    #[test]
    fn a_layout_remembers_each_folder_apart_and_no_more_than_a_few() {
        let layout = Layout {
            folders: vec![
                record("/a", &["x"], &[]),
                record("/b", &[], &[]),
                record("/a", &["y"], &[]),
                record("/c", &[], &["staged", "staged"]),
            ],
            ..Layout::default()
        }
        .sanitized();
        // The first record of a folder, and none of a folder with nothing to say.
        let roots: Vec<_> = layout.folders.iter().map(|r| r.root.clone()).collect();
        assert_eq!(roots, [PathBuf::from("/a"), PathBuf::from("/c")]);
        assert_eq!(layout.folders[0].open, [PathBuf::from("x")]);
        assert_eq!(layout.folders[1].changes, ["staged"]);
        let crowd = Layout {
            folders: (0..FOLDER_RECORDS + 5)
                .map(|index| record(&format!("/p{index}"), &["src"], &[]))
                .collect(),
            ..Layout::default()
        }
        .sanitized();
        assert_eq!(crowd.folders.len(), FOLDER_RECORDS);
    }

    #[test]
    fn what_other_windows_knew_of_their_folders_is_kept_behind_the_windows_own() {
        let earlier = [record("/a", &["old"], &[]), record("/b", &["kept"], &[])];
        let layout = Layout {
            folders: vec![record("/a", &["new"], &[])],
            ..Layout::default()
        };
        // The window has /a, which it knows better than the record of it.
        let merged = layout
            .clone()
            .keeping_folders(&earlier, &[PathBuf::from("/a")]);
        assert_eq!(
            merged.folders,
            [record("/a", &["new"], &[]), record("/b", &["kept"], &[])]
        );
        // A folder of the window that has nothing to say any more forgets what it said.
        let cleared = Layout::default().keeping_folders(&earlier, &[PathBuf::from("/a")]);
        assert_eq!(cleared.folders, [record("/b", &["kept"], &[])]);
    }

    #[test]
    fn the_older_recent_projects_start_folded_and_stay_open_once_opened() {
        // A layout from before the welcome page folded them has them folded.
        let parsed = State::parse(r#"{"version":1,"layout":{"sidebar_visible":true}}"#)
            .expect("a readable file");
        assert_eq!(
            parsed.layout.map(|layout| layout.welcome_more_recent),
            Some(false)
        );
        let open = State::parse(r#"{"version":1,"layout":{"welcome_more_recent":true}}"#)
            .expect("a readable file");
        assert_eq!(
            open.layout.map(|layout| layout.welcome_more_recent),
            Some(true)
        );
    }

    #[test]
    fn a_layout_from_before_the_panel_could_maximize_opens_restored() {
        let parsed =
            State::parse(r#"{"version":1,"layout":{"bottom":"terminal","bottom_height":300.0}}"#)
                .expect("a readable file");
        assert_eq!(parsed.layout.map(|l| l.bottom_maximized), Some(false));
    }

    #[test]
    fn sizes_that_make_no_sense_are_brought_into_range() {
        let layout = Layout {
            sidebar_width: 5000.0,
            bottom_height: -3.0,
            preview_share: f32::NAN,
            diff_share: 0.95,
            tab_list_width: 20.0,
            commit_details_height: 12.0,
            ..Layout::default()
        }
        .sanitized();
        assert!((layout.commit_details_height - 140.0).abs() < f32::EPSILON);
        assert!((layout.tab_list_width - 140.0).abs() < f32::EPSILON);
        assert!((layout.sidebar_width - 640.0).abs() < f32::EPSILON);
        assert!((layout.bottom_height - 100.0).abs() < f32::EPSILON);
        assert!((layout.preview_share - 0.5).abs() < f32::EPSILON);
        assert!((layout.diff_share - 0.8).abs() < f32::EPSILON);
        assert_eq!(layout.clone().sanitized(), layout);
        let parsed = State::parse(r#"{"version":1,"layout":{"sidebar_width":1.0}}"#)
            .expect("a readable file");
        assert_eq!(parsed.layout.map(|l| l.sidebar_width), Some(170.0));
    }

    #[test]
    fn a_layout_from_before_tab_lists_gives_them_the_default_width() {
        let parsed = State::parse(r#"{"version":1,"layout":{"sidebar_visible":true}}"#)
            .expect("a readable file");
        let width = parsed.layout.map(|layout| layout.tab_list_width);
        assert_eq!(width, Some(TAB_LIST_WIDTH_DEFAULT));
        // A width outside what a list can be is brought back into range.
        let wide = State::parse(r#"{"version":1,"layout":{"tab_list_width":9000.0}}"#)
            .expect("a readable file");
        assert_eq!(
            wide.layout.map(|layout| layout.tab_list_width),
            Some(*TAB_LIST_WIDTH.end())
        );
    }

    #[test]
    fn a_layout_from_before_the_commits_tab_opens_it_closed_with_the_default_pane() {
        let parsed = State::parse(r#"{"version":1,"layout":{"sidebar_visible":true}}"#)
            .expect("a readable file")
            .layout
            .expect("a layout");
        assert_eq!(parsed.commits, OpenTab::Closed);
        assert_eq!(parsed.commit_place, CommitPlace::default());
        assert!(
            (parsed.commit_details_height - COMMIT_DETAILS_HEIGHT_DEFAULT).abs() < f32::EPSILON
        );
        let tall = State::parse(r#"{"version":1,"layout":{"commit_details_height":1e9}}"#)
            .expect("a readable file");
        assert_eq!(
            tall.layout.map(|layout| layout.commit_details_height),
            Some(*COMMIT_DETAILS_HEIGHT.end())
        );
    }

    #[test]
    fn a_new_window_takes_the_sizes_of_a_layout_but_not_its_tabs() {
        let layout = Layout {
            sidebar_width: 300.0,
            settings: OpenTab::Showing,
            commits: OpenTab::Open,
            ..Layout::default()
        };
        let kept = layout.clone().without_tabs();
        assert_eq!(kept.settings, OpenTab::Closed);
        assert_eq!(kept.commits, OpenTab::Closed);
        assert_eq!(
            kept,
            Layout {
                settings: OpenTab::Closed,
                commits: OpenTab::Closed,
                ..layout
            }
        );
    }

    #[test]
    fn a_window_that_starts_with_a_folder_keeps_the_view_and_folds_but_shows_the_sidebar() {
        let layout = Layout {
            sidebar_visible: false,
            sidebar_width: 320.0,
            sidebar_pane: SidebarPane::Debug,
            bottom: Some(BottomPane::Problems),
            folded: Folded {
                debug: vec!["watch".to_owned()],
                ..Folded::default()
            },
            settings: OpenTab::Showing,
            ..Layout::default()
        };
        let start = layout.clone().for_folder_start();
        assert!(start.sidebar_visible);
        assert_eq!(start.settings, OpenTab::Closed);
        assert_eq!(
            start,
            Layout {
                sidebar_visible: true,
                settings: OpenTab::Closed,
                ..layout
            }
        );
    }

    #[test]
    fn a_layout_from_before_resizable_columns_gives_them_the_default_widths() {
        let parsed = State::parse(r#"{"version":1,"layout":{"commits":"open"}}"#)
            .expect("a readable file")
            .layout
            .expect("a layout");
        assert_eq!(parsed.commit_columns, CommitColumns::default());
        assert_eq!(parsed.commit_columns.enabled().count(), 3);
    }

    #[test]
    fn column_widths_that_make_no_sense_are_brought_into_range() {
        let parsed = State::parse(
            r#"{"version":1,"layout":{"commit_columns":{"author":5.0,"date":1e9,"id":-1.0,
            "hidden":["date","date"]}}}"#,
        )
        .expect("a readable file")
        .layout
        .expect("a layout")
        .commit_columns;
        assert!((parsed.author - 56.0).abs() < f32::EPSILON);
        assert!((parsed.date - 240.0).abs() < f32::EPSILON);
        assert!((parsed.id - 48.0).abs() < f32::EPSILON);
        assert_eq!(parsed.hidden, vec![CommitColumn::Date]);
    }

    #[test]
    fn a_column_is_put_away_and_brought_back() {
        let mut columns = CommitColumns::default();
        columns.toggle(CommitColumn::Date);
        assert!(columns.is_hidden(CommitColumn::Date));
        assert_eq!(
            columns.enabled().collect::<Vec<_>>(),
            [CommitColumn::Author, CommitColumn::Id]
        );
        columns.toggle(CommitColumn::Date);
        assert_eq!(columns.enabled().count(), 3);
    }

    #[test]
    fn unknown_versions_and_damaged_text_are_refused() {
        assert!(State::parse(r#"{"version":2,"files":[]}"#).is_err());
        assert!(State::parse(r#"{"files":[]}"#).is_err());
        assert!(State::parse("").is_err());
        assert!(State::parse("{").is_err());
        assert!(State::parse(r#"{"version":1,"files":"many"}"#).is_err());
    }

    #[test]
    fn missing_and_unknown_fields_are_tolerated() {
        let parsed = State::parse(
            r#"{"version":1,"extra":true,"files":[{"path":"/a","top_line":3.0,"later":[1]}]}"#,
        )
        .expect("a readable file");
        let file = parsed.files.get(Path::new("/a")).expect("the file");
        assert!((file.top_line - 3.0).abs() < f32::EPSILON);
        assert!(file.carets.is_empty() && file.folds.is_empty());
        // Nothing but a version is an empty state.
        assert_eq!(State::parse(r#"{"version":1}"#), Ok(State::default()));
    }

    #[test]
    fn a_long_list_is_cut_to_the_limit_when_read() {
        let entries: Vec<String> = (0..MAX_FILES + 20)
            .map(|n| format!(r#"{{"path":"/{n}","top_line":1.0}}"#))
            .collect();
        let json = format!(r#"{{"version":1,"files":[{}]}}"#, entries.join(","));
        let parsed = State::parse(&json).expect("a readable file");
        assert_eq!(parsed.files.entries.len(), MAX_FILES);
        assert!(parsed.files.get(Path::new("/0")).is_some());
        assert!(parsed.files.get(Path::new("/519")).is_none());
    }

    #[test]
    fn the_state_is_written_through_the_writer_each_time() {
        let dir = tempfile::tempdir().expect("a temporary folder");
        let target = dir.path().join("nested").join(STATE_FILE);
        let buffer = Buffer::new(&text(5));
        let mut remembered = State::default();
        remembered
            .files
            .record(&path("a.rs"), state_at(&buffer, 14));
        let writer = persist::Writer::new();
        let write = |state: &State| {
            let state = state.clone();
            writer.write(target.clone(), move || state.render());
            writer.flush();
        };
        write(&remembered);
        assert_eq!(State::read(&target), remembered);
        remembered
            .files
            .record(&path("b.rs"), state_at(&buffer, 15));
        write(&remembered);
        assert_eq!(State::read(&target), remembered);
        let names: Vec<_> = std::fs::read_dir(target.parent().expect("a folder"))
            .expect("listing")
            .map(|entry| entry.expect("an entry").file_name())
            .collect();
        assert_eq!(names, [STATE_FILE]);
    }

    fn state_at(buffer: &Buffer, offset: usize) -> FileState {
        state(buffer, offset, offset)
    }

    #[test]
    fn a_missing_or_damaged_file_reads_as_empty() {
        let dir = tempfile::tempdir().expect("a temporary folder");
        let target = dir.path().join(STATE_FILE);
        assert_eq!(State::read(&target), State::default());
        std::fs::write(&target, "not json").expect("written");
        assert_eq!(State::read(&target), State::default());
        std::fs::write(&target, r#"{"version":7,"files":[]}"#).expect("written");
        assert_eq!(State::read(&target), State::default());
    }
}
