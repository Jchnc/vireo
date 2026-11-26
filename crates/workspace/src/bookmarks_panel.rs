//! The Bookmarks view of the sidebar: the lines the person marked, and under
//! them the things left to do, the comments of the whole folder that start
//! with `TODO`, `FIXME` or another listed tag.
//!
//! The view shows what the window gives it, by file, and asks the window to do
//! what is clicked. The things to do are found here, by a search of the
//! folders in the background that reads the comment of each line it finds.

mod todo;

use std::collections::HashSet;
use std::ops::Range;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, TryRecvError};
use std::time::Duration;

use vireo_editor_view::AccentColor;
use vireo_language::LanguageRegistry;
use vireo_search::{
    FileMatches, MultiSearch, SearchError, SearchOptions, SearchSummary, TextSearch,
};
use vireo_ui::ActiveVireoTheme as _;
use vireo_ui::form::IconButton;
use vireo_ui::gpui::assets::IconName;
use vireo_ui::gpui::component::{ActiveTheme as _, h_flex, v_flex};
use vireo_ui::gpui::prelude::FluentBuilder as _;
use vireo_ui::gpui::{
    AnyElement, App, AppContext as _, Context, Entity, EventEmitter, FocusHandle, Focusable,
    FontWeight, Hsla, InteractiveElement as _, IntoElement, ParentElement as _, Render,
    SharedString, StatefulInteractiveElement as _, Styled as _, Task, UniformListScrollHandle,
    Window, div, uniform_list,
};
use vireo_ui::list::{CountBadge, Disclosure, ListRow};
use vireo_ui::loading::Loading;
use vireo_ui::scrolled;
use vireo_ui::tool_strip::Tool;
use vireo_ui::zoom::zoomed;

use crate::actions::ToggleBookmark;
use crate::bookmarks::{Bookmark, caption};
use crate::file_icons;
use crate::keybindings::shortcut;
use crate::roots;
use crate::search_panel::SearchRoot;
use todo::Item;

/// How often the view looks for the results of a scan that is running.
const POLL: Duration = Duration::from_millis(60);

/// How long after a file was saved the things to do are looked for again.
const RESCAN_DELAY: Duration = Duration::from_millis(1500);

/// How far the rows of a file are set in, to stand under its name.
const ITEM_INDENT: f32 = 18.0;

/// The width kept for the tag at the start of a thing to do, so the messages line up.
const TAG_WIDTH: f32 = 46.0;

/// The width kept for the line number at the end of an item.
const LINE_WIDTH: f32 = 34.0;

/// A listed tag: how it is written and what it is tinted in.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ListedTag {
    pub name: String,
    pub color: AccentColor,
}

/// The two parts of the view.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Section {
    Bookmarks,
    Todo,
}

impl Section {
    fn title(self) -> &'static str {
        match self {
            Self::Bookmarks => "Bookmarks",
            Self::Todo => "To Do",
        }
    }
}

/// What can be folded away.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
enum Fold {
    Section(Section),
    File(Section, PathBuf),
}

/// The items of one file, as the view lists them.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Group<T> {
    path: PathBuf,
    /// The file's name, and where it is.
    name: SharedString,
    dir: SharedString,
    items: Vec<T>,
}

/// A bookmark as a row shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Mark {
    line: usize,
    /// What it is called, or the text of its line.
    caption: SharedString,
    /// The text of the line, when the caption is a label.
    text: Option<SharedString>,
}

fn mark_of(bookmark: &Bookmark) -> Mark {
    let own = bookmark.label.is_some();
    let text = bookmark.text.as_str();
    let shown = match caption(bookmark, text) {
        "" => format!("Line {}", bookmark.line + 1),
        caption => caption.to_owned(),
    };
    Mark {
        line: bookmark.line,
        caption: shown.into(),
        text: (own && !text.is_empty()).then(|| text.to_owned().into()),
    }
}

/// A bookmarked file for the view, with how it is named.
pub(crate) struct MarkedFile {
    pub path: PathBuf,
    pub name: String,
    pub dir: String,
    pub bookmarks: Vec<Bookmark>,
}

/// What the view asks of the window.
pub(crate) enum BookmarksEvent {
    /// Open `path` at `line`, counted from zero.
    Open { path: PathBuf, line: usize },
    /// Ask for a new label for the bookmark on `line` of `path`.
    EditLabel { path: PathBuf, line: usize },
    /// Take the bookmark on `line` of `path` away.
    Remove { path: PathBuf, line: usize },
    /// Take the bookmarks of `path` away.
    ClearFile(PathBuf),
    /// Take every bookmark away.
    ClearAll,
}

/// A row of the list.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Row {
    Section(Section),
    File(Section, usize),
    Bookmark {
        file: usize,
        item: usize,
    },
    Todo {
        file: usize,
        item: usize,
    },
    /// What a section that has nothing in it says.
    Empty(Section),
}

/// The rows of the list, top to bottom. `todo` is `None` while the things to do are not listed.
fn rows_of(
    bookmarks: &[Group<Mark>],
    todo: Option<&[Group<Item>]>,
    folded: &HashSet<Fold>,
) -> Vec<Row> {
    let mut rows = vec![Row::Section(Section::Bookmarks)];
    if !folded.contains(&Fold::Section(Section::Bookmarks)) {
        if bookmarks.is_empty() {
            rows.push(Row::Empty(Section::Bookmarks));
        }
        for (file, group) in bookmarks.iter().enumerate() {
            rows.push(Row::File(Section::Bookmarks, file));
            if !folded.contains(&Fold::File(Section::Bookmarks, group.path.clone())) {
                rows.extend((0..group.items.len()).map(|item| Row::Bookmark { file, item }));
            }
        }
    }
    let Some(todo) = todo else {
        return rows;
    };
    rows.push(Row::Section(Section::Todo));
    if folded.contains(&Fold::Section(Section::Todo)) {
        return rows;
    }
    if todo.is_empty() {
        rows.push(Row::Empty(Section::Todo));
    }
    for (file, group) in todo.iter().enumerate() {
        rows.push(Row::File(Section::Todo, file));
        if !folded.contains(&Fold::File(Section::Todo, group.path.clone())) {
            rows.extend((0..group.items.len()).map(|item| Row::Todo { file, item }));
        }
    }
    rows
}

/// What folds each of the files of `groups`.
fn files_of<T>(groups: &[Group<T>], section: Section) -> impl Iterator<Item = Fold> + '_ {
    groups
        .iter()
        .map(move |group| Fold::File(section, group.path.clone()))
}

/// How a file of the scan is named in the list: its name, and where it is, led by the
/// folder's name when the window has several.
fn place_of(relative: &str, folder: Option<&str>) -> (String, String) {
    let (dir, name) = relative.rsplit_once('/').unwrap_or(("", relative));
    let dir = match folder {
        Some(folder) if dir.is_empty() => folder.to_owned(),
        Some(folder) => format!("{folder} \u{b7} {dir}"),
        None => dir.to_owned(),
    };
    (name.to_owned(), dir)
}

/// The files of a scan as groups, in the order of the folders and then of their paths.
fn groups_of(files: Vec<(Vec<Item>, FileMatches)>, searched: &[SearchRoot]) -> Vec<Group<Item>> {
    let several = searched.len() > 1;
    let mut groups: Vec<(usize, String, Group<Item>)> = files
        .into_iter()
        .map(|(items, file)| {
            let root =
                roots::innermost(searched.iter().map(|root| root.root.as_path()), &file.path)
                    .unwrap_or_default();
            let folder = searched
                .get(root)
                .map(|root| root.name.as_str())
                .filter(|_| several);
            let (name, dir) = place_of(&file.relative, folder);
            let group = Group {
                path: file.path,
                name: name.into(),
                dir: dir.into(),
                items,
            };
            (root, file.relative, group)
        })
        .collect();
    groups.sort_by(|a, b| (a.0, &a.1).cmp(&(b.0, &b.1)));
    groups.into_iter().map(|(_, _, group)| group).collect()
}

/// How many of each listed tag the things to do hold, as `3 TODO · 1 FIXME`, the tags in the
/// order they were listed and those that nothing starts with left out.
fn summary_of(todos: &[Group<Item>], tags: &[ListedTag]) -> String {
    tags.iter()
        .enumerate()
        .filter_map(|(index, tag)| {
            let count: usize = todos
                .iter()
                .flat_map(|group| &group.items)
                .filter(|item| item.tag == index)
                .count();
            (count > 0).then(|| format!("{count} {}", tag.name))
        })
        .collect::<Vec<_>>()
        .join(" \u{b7} ")
}

/// Where a scan of the folders stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Scan {
    /// Not asked yet.
    Idle,
    Running,
    Done {
        /// There were more lines than the scan reads.
        truncated: bool,
    },
    Failed,
}

/// What the scan sends back.
enum Message {
    File(Vec<Item>, FileMatches),
    Done(Result<SearchSummary, SearchError>),
}

/// A scan in flight. Dropping the poll task detaches the view from the worker,
/// and `cancel` makes the worker stop walking.
struct Run {
    cancel: Arc<AtomicBool>,
    _poll: Task<()>,
}

pub(crate) struct BookmarksPanel {
    bookmarks: Vec<Group<Mark>>,
    todos: Vec<Group<Item>>,
    /// The folders whose files are scanned.
    roots: Vec<SearchRoot>,
    tags: Vec<ListedTag>,
    languages: Arc<LanguageRegistry>,
    /// Whether the things to do are listed at all.
    todo_on: bool,
    scan: Scan,
    run: Option<Run>,
    /// What waits to scan again after a file was saved.
    pending: Option<Task<()>>,
    /// Whether the view is on screen, which is when it looks.
    shown: bool,
    folded: HashSet<Fold>,
    rows: Vec<Row>,
    scroll: UniformListScrollHandle,
    focus_handle: FocusHandle,
}

impl EventEmitter<BookmarksEvent> for BookmarksPanel {}

impl Focusable for BookmarksPanel {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

/// The tools over the list, for the sidebar's header.
pub(crate) fn tools(panel: &Entity<BookmarksPanel>) -> Vec<Tool> {
    vec![
        Tool::new(
            "bookmarks-rescan",
            IconName::RefreshCw,
            "Look for Things To Do Again",
        )
        .on_view(panel, |this, _, cx| this.scan(cx)),
        Tool::new("bookmarks-clear", IconName::ListX, "Clear All Bookmarks")
            .on_view(panel, |_, _, cx| cx.emit(BookmarksEvent::ClearAll)),
        Tool::new(
            "bookmarks-collapse",
            IconName::ChevronsDownUp,
            "Collapse All",
        )
        .on_view(panel, |this, _, cx| this.fold_all(true, cx)),
        Tool::new("bookmarks-expand", IconName::ChevronsUpDown, "Expand All")
            .on_view(panel, |this, _, cx| this.fold_all(false, cx)),
    ]
}

impl BookmarksPanel {
    pub(crate) fn new(languages: Arc<LanguageRegistry>, cx: &mut Context<Self>) -> Self {
        Self {
            bookmarks: Vec::new(),
            todos: Vec::new(),
            roots: Vec::new(),
            tags: Vec::new(),
            languages,
            todo_on: true,
            scan: Scan::Idle,
            run: None,
            pending: None,
            shown: false,
            folded: HashSet::new(),
            rows: Vec::new(),
            scroll: UniformListScrollHandle::new(),
            focus_handle: cx.focus_handle(),
        }
    }

    /// Lists the bookmarks of `files`, in the order given.
    pub(crate) fn set_bookmarks(&mut self, files: Vec<MarkedFile>, cx: &mut Context<Self>) {
        self.bookmarks = files
            .into_iter()
            .map(|file| Group {
                path: file.path,
                name: file.name.into(),
                dir: file.dir.into(),
                items: file.bookmarks.iter().map(mark_of).collect(),
            })
            .collect();
        self.rebuild(cx);
    }

    /// Sets which folders are scanned and for which tags, and whether the things to do are
    /// listed at all. What was found before is dropped; the scan starts again when the view is
    /// on screen.
    pub(crate) fn set_todo(
        &mut self,
        roots: Vec<SearchRoot>,
        tags: Vec<ListedTag>,
        on: bool,
        cx: &mut Context<Self>,
    ) {
        self.stop();
        self.pending = None;
        self.roots = roots;
        self.tags = tags;
        self.todo_on = on;
        self.todos.clear();
        self.scan = Scan::Idle;
        self.rebuild(cx);
        if self.shown {
            self.scan(cx);
        }
    }

    /// Tells whether the view is on screen. It looks for the things to do when it comes on
    /// screen for the first time, and not while it is hidden.
    pub(crate) fn set_shown(&mut self, shown: bool, cx: &mut Context<Self>) {
        self.shown = shown;
        if shown && self.scan == Scan::Idle {
            self.scan(cx);
        }
    }

    /// A file was saved: the things to do are looked for again soon, if they are listed.
    pub(crate) fn file_saved(&mut self, cx: &mut Context<Self>) {
        if !self.shown || !self.todo_on || self.scan == Scan::Idle {
            return;
        }
        self.pending = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(RESCAN_DELAY).await;
            let _ = this.update(cx, |this, cx| {
                this.pending = None;
                this.scan(cx);
            });
        }));
    }

    fn stop(&mut self) {
        if let Some(run) = self.run.take() {
            run.cancel.store(true, Ordering::Relaxed);
        }
    }

    /// Looks for the things to do in the files of the folders, in the background. What is found
    /// replaces what was listed once the scan is done, so the list does not flicker.
    fn scan(&mut self, cx: &mut Context<Self>) {
        self.stop();
        let words: Vec<String> = self.tags.iter().map(|tag| tag.name.clone()).collect();
        let parts: Vec<Arc<dyn TextSearch>> = self
            .roots
            .iter()
            .map(|searched| Arc::clone(&searched.search))
            .collect();
        let query = todo::query_for(&words).filter(|_| self.todo_on && !parts.is_empty());
        let Some(query) = query else {
            self.todos.clear();
            self.scan = Scan::Idle;
            self.rebuild(cx);
            return;
        };
        let search = MultiSearch::new(parts);
        let options = SearchOptions {
            max_results: todo::MAX_RESULTS,
            ..SearchOptions::default()
        };
        let cancel = Arc::new(AtomicBool::new(false));
        let (sender, receiver) = mpsc::channel();
        let (worker_cancel, languages) = (Arc::clone(&cancel), Arc::clone(&self.languages));
        cx.background_spawn(async move {
            let result = search.search(&query, &options, &worker_cancel, &|file| {
                let items = todo::items_of(&file, &languages, &words);
                if !items.is_empty() {
                    let _ = sender.send(Message::File(items, file));
                }
            });
            let _ = sender.send(Message::Done(result));
        })
        .detach();
        self.scan = Scan::Running;
        // The search has no async interface, so the view polls the channel.
        let poll = cx.spawn(async move |this, cx| {
            let mut found: Vec<(Vec<Item>, FileMatches)> = Vec::new();
            loop {
                cx.background_executor().timer(POLL).await;
                let done = loop {
                    match receiver.try_recv() {
                        Ok(Message::File(items, file)) => found.push((items, file)),
                        Ok(Message::Done(result)) => break Some(result),
                        Err(TryRecvError::Empty) => break None,
                        Err(TryRecvError::Disconnected) => {
                            break Some(Ok(SearchSummary::default()));
                        }
                    }
                };
                if let Some(result) = done {
                    let files = std::mem::take(&mut found);
                    let _ = this.update(cx, |this, cx| this.scanned(files, &result, cx));
                    break;
                }
            }
        });
        self.run = Some(Run {
            cancel,
            _poll: poll,
        });
        cx.notify();
    }

    /// A scan is done: what it found is the list of things to do.
    fn scanned(
        &mut self,
        files: Vec<(Vec<Item>, FileMatches)>,
        result: &Result<SearchSummary, SearchError>,
        cx: &mut Context<Self>,
    ) {
        self.run = None;
        self.scan = match result {
            Ok(summary) => {
                self.todos = groups_of(files, &self.roots);
                Scan::Done {
                    truncated: summary.truncated,
                }
            }
            Err(_) => Scan::Failed,
        };
        self.rebuild(cx);
    }

    fn rebuild(&mut self, cx: &mut Context<Self>) {
        let todo = self.todo_on.then_some(self.todos.as_slice());
        self.rows = rows_of(&self.bookmarks, todo, &self.folded);
        cx.notify();
    }

    fn toggle(&mut self, fold: Fold, cx: &mut Context<Self>) {
        if !self.folded.remove(&fold) {
            self.folded.insert(fold);
        }
        self.rebuild(cx);
    }

    /// Folds the files away, or lists their items again.
    fn fold_all(&mut self, fold: bool, cx: &mut Context<Self>) {
        self.folded.clear();
        if fold {
            self.folded
                .extend(files_of(&self.bookmarks, Section::Bookmarks));
            if self.todo_on {
                self.folded.extend(files_of(&self.todos, Section::Todo));
            }
        }
        self.rebuild(cx);
    }

    /// What a tag is tinted in, as it reads on the sidebar.
    fn tag_color(&self, tag: usize, cx: &App) -> Hsla {
        let theme = cx.vireo_theme();
        self.tags
            .get(tag)
            .map_or(cx.theme().muted_foreground, |tag| {
                tag.color
                    .on(theme, theme.colors.sidebar_background, theme.colors.text)
            })
    }

    fn render_rows(&self, range: Range<usize>, cx: &mut Context<Self>) -> Vec<AnyElement> {
        range
            .filter_map(|at| {
                let row = ListRow::new(("bookmark-row", at)).w_full();
                Some(match *self.rows.get(at)? {
                    Row::Section(section) => self.render_section(row, section, cx),
                    Row::File(section, file) => self.render_file(row, section, file, cx),
                    Row::Bookmark { file, item } => self.render_bookmark(row, (file, item), cx),
                    Row::Todo { file, item } => self.render_todo(row, (file, item), cx),
                    Row::Empty(section) => self.render_empty(row, section, cx),
                })
            })
            .collect()
    }

    /// The row that heads a part of the view: its name, and how many it holds; for the things to
    /// do how many of each tag.
    fn render_section(&self, row: ListRow, section: Section, cx: &mut Context<Self>) -> AnyElement {
        let fold = Fold::Section(section);
        let open = !self.folded.contains(&fold);
        let (count, detail) = match section {
            Section::Bookmarks => (self.bookmarks.iter().map(|g| g.items.len()).sum(), None),
            Section::Todo => (
                self.todos.iter().map(|g| g.items.len()).sum(),
                Some(summary_of(&self.todos, &self.tags)).filter(|summary| !summary.is_empty()),
            ),
        };
        let row = row
            .disclosure(if open {
                Disclosure::Expanded
            } else {
                Disclosure::Collapsed
            })
            .label(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(cx.theme().foreground)
                    .child(section.title()),
            )
            .when(count > 0, |row| {
                row.trailing(CountBadge::new(count).quiet())
            })
            .on_click(cx.listener(move |this, _, _, cx| this.toggle(fold.clone(), cx)));
        match detail {
            Some(detail) => row.detail(detail).into_any_element(),
            None => row.into_any_element(),
        }
    }

    /// The row of a file: its name, where it is and how many items it holds.
    fn render_file(
        &self,
        row: ListRow,
        section: Section,
        file: usize,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (group_path, name, dir, count) = match section {
            Section::Bookmarks => {
                let group = &self.bookmarks[file];
                (&group.path, &group.name, &group.dir, group.items.len())
            }
            Section::Todo => {
                let group = &self.todos[file];
                (&group.path, &group.name, &group.dir, group.items.len())
            }
        };
        let fold = Fold::File(section, group_path.clone());
        let open = !self.folded.contains(&fold);
        let path = group_path.clone();
        let row = row
            .indent(ITEM_INDENT / 2.0)
            .disclosure(if open {
                Disclosure::Expanded
            } else {
                Disclosure::Collapsed
            })
            .file_icon(file_icons::of_name(name, IconName::File, cx))
            .label(div().font_weight(FontWeight::MEDIUM).child(name.clone()))
            .detail(dir.clone())
            .trailing(CountBadge::new(count).quiet())
            .on_click(cx.listener(move |this, _, _, cx| this.toggle(fold.clone(), cx)));
        if section == Section::Bookmarks {
            let clear = IconButton::new(("bookmarks-clear-file", file as u64), IconName::X)
                .tooltip("Clear the Bookmarks of This File")
                .on_click(cx.listener(move |_, _, _, cx| {
                    cx.emit(BookmarksEvent::ClearFile(path.clone()));
                }));
            return row.actions([clear]).into_any_element();
        }
        row.into_any_element()
    }

    /// The row of a bookmark: its label, or the line it marks, with the line's number; the
    /// buttons that name it and take it away show under the pointer.
    fn render_bookmark(
        &self,
        row: ListRow,
        (file, item): (usize, usize),
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let group = &self.bookmarks[file];
        let mark = &group.items[item];
        let (path, line) = (group.path.clone(), mark.line);
        let id = (file * 10_000 + item) as u64;
        let edit = IconButton::new(("bookmark-label", id), IconName::Pencil)
            .tooltip("Name This Bookmark")
            .on_click(cx.listener({
                let path = path.clone();
                move |_, _, _, cx| {
                    cx.emit(BookmarksEvent::EditLabel {
                        path: path.clone(),
                        line,
                    });
                }
            }));
        let remove = IconButton::new(("bookmark-remove", id), IconName::X)
            .tooltip("Remove Bookmark")
            .on_click(cx.listener({
                let path = path.clone();
                move |_, _, _, cx| {
                    cx.emit(BookmarksEvent::Remove {
                        path: path.clone(),
                        line,
                    });
                }
            }));
        let row = row
            .indent(ITEM_INDENT)
            .disclosure(Disclosure::Leaf)
            .icon(IconName::Bookmark)
            .icon_color(cx.theme().primary)
            .label(mark.caption.clone())
            .trailing(line_number(line, cx))
            .actions([edit, remove])
            .on_click(cx.listener(move |_, _, _, cx| {
                cx.emit(BookmarksEvent::Open {
                    path: path.clone(),
                    line,
                });
            }));
        match &mark.text {
            Some(text) => row.detail(text.clone()).into_any_element(),
            None => row.into_any_element(),
        }
    }

    /// The row of a thing to do: its tag in the color of the tag, what the comment says and the
    /// line it is on.
    fn render_todo(
        &self,
        row: ListRow,
        (file, item): (usize, usize),
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let group = &self.todos[file];
        let todo = &group.items[item];
        let (path, line) = (group.path.clone(), todo.line);
        let tag = self.tags.get(todo.tag).map_or("", |tag| tag.name.as_str());
        let label = h_flex()
            .gap_1p5()
            .min_w_0()
            .child(
                div()
                    .flex_none()
                    .w(zoomed(TAG_WIDTH))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(self.tag_color(todo.tag, cx))
                    .child(tag.to_owned()),
            )
            .child(div().min_w_0().truncate().child(todo.message.clone()));
        row.indent(ITEM_INDENT)
            .disclosure(Disclosure::Leaf)
            .label(label)
            .trailing(line_number(line, cx))
            .on_click(cx.listener(move |_, _, _, cx| {
                cx.emit(BookmarksEvent::Open {
                    path: path.clone(),
                    line,
                });
            }))
            .into_any_element()
    }

    /// What a section says when it holds nothing.
    fn render_empty(&self, row: ListRow, section: Section, cx: &mut Context<Self>) -> AnyElement {
        let text = match (section, self.scan) {
            (Section::Bookmarks, _) => match shortcut(&ToggleBookmark, cx) {
                Some(keys) => format!("Mark a line with {keys}."),
                None => "Mark a line with Toggle Bookmark.".to_owned(),
            },
            (Section::Todo, Scan::Running | Scan::Idle) => {
                return row
                    .clickable(false)
                    .indent(ITEM_INDENT / 2.0)
                    .blank_icon()
                    .label(Loading::new("Looking through the files"))
                    .into_any_element();
            }
            (Section::Todo, Scan::Failed) => "The files could not be read.".to_owned(),
            (Section::Todo, Scan::Done { .. }) => "Nothing is left to do.".to_owned(),
        };
        row.clickable(false)
            .indent(ITEM_INDENT / 2.0)
            .blank_icon()
            .label(div().text_color(cx.theme().muted_foreground).child(text))
            .into_any_element()
    }
}

/// The number of the line at the end of an item, which counts from one.
fn line_number(line: usize, cx: &App) -> AnyElement {
    div()
        .w(zoomed(LINE_WIDTH))
        .text_color(cx.theme().muted_foreground)
        .child(format!(":{}", line + 1))
        .into_any_element()
}

impl Render for BookmarksPanel {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let truncated = matches!(self.scan, Scan::Done { truncated: true });
        let note = truncated.then(|| {
            div()
                .px_3()
                .py_1()
                .text_color(cx.theme().muted_foreground)
                .child("More things to do than are listed.")
        });
        v_flex()
            .track_focus(&self.focus_handle)
            .size_full()
            .text_size(zoomed(12.5))
            .child(
                div().flex_1().min_h_0().child(scrolled(
                    uniform_list(
                        "bookmark-rows",
                        self.rows.len(),
                        cx.processor(|this, range, _window, cx| this.render_rows(range, cx)),
                    )
                    .track_scroll(&self.scroll)
                    .size_full()
                    .p_1(),
                    &self.scroll,
                )),
            )
            .children(note)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn group<T>(name: &str, items: Vec<T>) -> Group<T> {
        Group {
            path: PathBuf::from(name),
            name: name.to_owned().into(),
            dir: SharedString::default(),
            items,
        }
    }

    fn marks(lines: &[usize]) -> Vec<Mark> {
        lines
            .iter()
            .map(|line| mark_of(&Bookmark::new(*line, "code")))
            .collect()
    }

    fn item(line: usize, tag: usize) -> Item {
        Item {
            line,
            tag,
            message: String::new(),
        }
    }

    #[test]
    fn a_bookmark_shows_its_label_or_its_line_and_keeps_the_text_beside_a_label() {
        let mut bookmark = Bookmark::new(41, "  let x = 1;");
        let plain = mark_of(&bookmark);
        assert_eq!(plain.caption, "let x = 1;");
        assert_eq!(plain.text, None);
        bookmark.label = Some("entry".into());
        let named = mark_of(&bookmark);
        assert_eq!((named.caption.as_ref(), named.line), ("entry", 41));
        assert_eq!(named.text.as_deref(), Some("let x = 1;"));
        // A blank line is told by its number.
        assert_eq!(mark_of(&Bookmark::new(6, "   ")).caption, "Line 7");
    }

    #[test]
    fn the_rows_list_each_file_under_its_section_and_its_items_under_the_file() {
        let bookmarks = [group("a.rs", marks(&[1, 2])), group("b.rs", marks(&[3]))];
        let todos = [group("c.rs", vec![item(4, 0)])];
        assert_eq!(
            rows_of(&bookmarks, Some(&todos), &HashSet::new()),
            [
                Row::Section(Section::Bookmarks),
                Row::File(Section::Bookmarks, 0),
                Row::Bookmark { file: 0, item: 0 },
                Row::Bookmark { file: 0, item: 1 },
                Row::File(Section::Bookmarks, 1),
                Row::Bookmark { file: 1, item: 0 },
                Row::Section(Section::Todo),
                Row::File(Section::Todo, 0),
                Row::Todo { file: 0, item: 0 },
            ]
        );
    }

    #[test]
    fn a_section_with_nothing_in_it_says_so_and_things_to_do_that_are_off_have_no_section() {
        assert_eq!(
            rows_of(&[], Some(&[]), &HashSet::new()),
            [
                Row::Section(Section::Bookmarks),
                Row::Empty(Section::Bookmarks),
                Row::Section(Section::Todo),
                Row::Empty(Section::Todo),
            ]
        );
        assert_eq!(
            rows_of(&[], None, &HashSet::new()),
            [
                Row::Section(Section::Bookmarks),
                Row::Empty(Section::Bookmarks)
            ]
        );
    }

    #[test]
    fn folding_a_file_or_a_section_leaves_out_what_is_under_it() {
        let bookmarks = [group("a.rs", marks(&[1])), group("b.rs", marks(&[2]))];
        let todos = [group("c.rs", vec![item(4, 0)])];
        let folded = HashSet::from([Fold::File(Section::Bookmarks, PathBuf::from("a.rs"))]);
        let rows = rows_of(&bookmarks, Some(&todos), &folded);
        assert!(!rows.contains(&Row::Bookmark { file: 0, item: 0 }));
        assert!(rows.contains(&Row::File(Section::Bookmarks, 0)));
        assert!(rows.contains(&Row::Bookmark { file: 1, item: 0 }));
        let folded = HashSet::from([
            Fold::Section(Section::Bookmarks),
            Fold::Section(Section::Todo),
        ]);
        assert_eq!(
            rows_of(&bookmarks, Some(&todos), &folded),
            [
                Row::Section(Section::Bookmarks),
                Row::Section(Section::Todo)
            ]
        );
        // The same file is not folded in the other section.
        let both = [group("a.rs", vec![item(1, 0)])];
        let folded = HashSet::from([Fold::File(Section::Todo, PathBuf::from("a.rs"))]);
        let rows = rows_of(&bookmarks, Some(&both), &folded);
        assert!(rows.contains(&Row::Bookmark { file: 0, item: 0 }));
        assert!(!rows.contains(&Row::Todo { file: 0, item: 0 }));
    }

    #[test]
    fn a_file_is_named_by_its_name_and_where_it_is_with_the_folder_when_there_are_several() {
        assert_eq!(
            place_of("src/ui/list.rs", None),
            ("list.rs".to_owned(), "src/ui".to_owned())
        );
        assert_eq!(
            place_of("main.rs", None),
            ("main.rs".to_owned(), String::new())
        );
        assert_eq!(
            place_of("src/lib.rs", Some("api")),
            ("lib.rs".to_owned(), "api \u{b7} src".to_owned())
        );
        assert_eq!(
            place_of("lib.rs", Some("api")),
            ("lib.rs".to_owned(), "api".to_owned())
        );
    }

    #[test]
    fn the_summary_counts_each_tag_that_something_starts_with() {
        let tags = [
            ListedTag {
                name: "TODO".into(),
                color: AccentColor::Warning,
            },
            ListedTag {
                name: "FIXME".into(),
                color: AccentColor::Error,
            },
            ListedTag {
                name: "HACK".into(),
                color: AccentColor::Orange,
            },
        ];
        let todos = [
            group("a.rs", vec![item(1, 0), item(2, 1), item(3, 0)]),
            group("b.rs", vec![item(1, 0)]),
        ];
        assert_eq!(summary_of(&todos, &tags), "3 TODO \u{b7} 1 FIXME");
        assert_eq!(summary_of(&[], &tags), "");
    }
}
