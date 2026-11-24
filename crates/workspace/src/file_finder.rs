//! Quick-open file finder: a query box over a fuzzy-ranked list of the
//! project's files.

use std::ops::Range;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};

use vireo_search::{Boost, PathMatch, PathSearch};
use vireo_ui::form::FieldSize;
use vireo_ui::gpui;
use vireo_ui::gpui::component::input::{InputEvent, InputState};
use vireo_ui::gpui::component::{ActiveTheme as _, IconName, v_flex};
use vireo_ui::gpui::{
    App, AppContext as _, Context, Entity, EventEmitter, FocusHandle, Focusable, FontWeight,
    HighlightStyle, InteractiveElement as _, IntoElement, KeyBinding, ParentElement as _, Render,
    ScrollStrategy, SharedString, StatefulInteractiveElement as _, Styled, StyledText,
    Subscription, Task, UniformListScrollHandle, Window, actions, div, px, uniform_list,
};
use vireo_ui::list::ListRow;

use crate::go_to::query::{Jump, split_jump};
use crate::quick_input::palette_field;

const KEY_CONTEXT: &str = "FileFinder";
const WIDTH: f32 = 560.0;
const INPUT_HEIGHT: f32 = 36.0;
const ROW_HEIGHT: f32 = FieldSize::Medium.height();
// Inset of the list from the panel edge, so the selected row floats free of
// the border.
const LIST_INSET: f32 = 4.0;
const VISIBLE_ROWS: usize = 12;
const RESULT_LIMIT: usize = 200;
const PAGE: isize = 10;

actions!(
    file_finder,
    [
        SelectNext,
        SelectPrevious,
        SelectNextPage,
        SelectPreviousPage,
        Confirm,
        Cancel
    ]
);

/// Registers the finder's key bindings. Call once at startup.
///
/// The bindings live in the `FileFinder` context, which is an ancestor of the
/// query input. The input binds the same keys in its own `Input` context; its
/// handlers either do nothing for a single-line field or let the action
/// propagate, and gpui then tries the next matching binding, ours.
pub(crate) fn init(cx: &mut App) {
    let context = Some(KEY_CONTEXT);
    cx.bind_keys([
        KeyBinding::new("down", SelectNext, context),
        KeyBinding::new("up", SelectPrevious, context),
        KeyBinding::new("pagedown", SelectNextPage, context),
        KeyBinding::new("pageup", SelectPreviousPage, context),
        KeyBinding::new("enter", Confirm, context),
        KeyBinding::new("escape", Cancel, context),
    ]);
}

/// What the finder asks of the workspace.
pub(crate) enum FileFinderEvent {
    /// The user chose a file; the path is absolute. A query such as
    /// `main.rs:42` also names where to land.
    Confirmed(PathBuf, Option<Jump>),
    /// The finder lost focus or was cancelled.
    Dismissed,
}

// One row of the result list, ready to draw.
struct Entry {
    index: usize,
    name: SharedString,
    dir: SharedString,
    name_ranges: Vec<Range<usize>>,
    dir_ranges: Vec<Range<usize>>,
}

/// Quick-open panel over the project's relative file paths.
pub(crate) struct FileFinder {
    root: PathBuf,
    paths: Arc<[Arc<str>]>,
    search: Arc<Mutex<PathSearch>>,
    boosts: Arc<[Boost]>,
    // Indices of the files visited most, best first, listed before a query.
    recent: Vec<usize>,
    input: Entity<InputState>,
    entries: Vec<Entry>,
    selected: usize,
    // Where the query says to land, as in `main.rs:42`.
    jump: Option<Jump>,
    scroll: UniformListScrollHandle,
    // Replacing the task cancels the previous search, so only the latest
    // query ever delivers results.
    ranking: Task<()>,
    // Set once an event is out; a confirmed finder loses focus right after
    // and must not also report a dismissal.
    finished: bool,
    _subscriptions: [Subscription; 2],
}

impl EventEmitter<FileFinderEvent> for FileFinder {}

impl Focusable for FileFinder {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.input.focus_handle(cx)
    }
}

impl FileFinder {
    /// Creates a finder over `paths`, relative to `root`, `/`-separated and
    /// sorted. `boosts` raise the files that were visited or are open, and
    /// `recent` lists the indices of the files visited most, which an empty
    /// query shows first. The query input is not focused yet.
    pub(crate) fn new(
        root: PathBuf,
        paths: Arc<[Arc<str>]>,
        boosts: Arc<[Boost]>,
        recent: Vec<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let input = cx.new(|cx| {
            InputState::new(window, cx).placeholder("Search files, name:line goes to a line")
        });
        let changed = cx.subscribe(&input, |this, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                this.query_changed(cx);
            }
        });
        let handle = input.focus_handle(cx);
        let blurred = cx.on_focus_out(&handle, window, |this, _, _, cx| this.dismiss(cx));

        let mut this = Self {
            root,
            paths,
            search: Arc::new(Mutex::new(PathSearch::new())),
            boosts,
            recent,
            input,
            entries: Vec::new(),
            selected: 0,
            jump: None,
            scroll: UniformListScrollHandle::new(),
            ranking: Task::ready(()),
            finished: false,
            _subscriptions: [changed, blurred],
        };
        this.query_changed(cx);
        this
    }

    fn query_changed(&mut self, cx: &mut Context<Self>) {
        let typed = self.input.read(cx).value().to_string();
        let (query, jump) = split_jump(&typed);
        let query = query.to_owned();
        self.jump = jump;
        let paths = Arc::clone(&self.paths);
        let search = Arc::clone(&self.search);
        let boosts = Arc::clone(&self.boosts);

        // An empty query only lists the files used lately and then the
        // first ones; doing it in the foreground avoids an empty frame when
        // the finder opens.
        if query.trim().is_empty() {
            let listed = listing(&self.recent, paths.len());
            self.ranking = Task::ready(());
            self.set_matches(&listed, cx);
            return;
        }

        self.ranking = cx.spawn(async move |this, cx| {
            let ranked = {
                let paths = Arc::clone(&paths);
                cx.background_executor()
                    .spawn(async move { rank(&search, &query, &paths, &boosts) })
                    .await
            };
            this.update(cx, |this, cx| this.set_matches(&ranked, cx))
                .ok();
        });
    }

    fn set_matches(&mut self, matches: &[PathMatch], cx: &mut Context<Self>) {
        self.entries = matches
            .iter()
            .map(|found| entry(found.index, &self.paths[found.index], &found.positions))
            .collect();
        self.selected = 0;
        if !self.entries.is_empty() {
            self.scroll.scroll_to_item(0, ScrollStrategy::Top);
        }
        cx.notify();
    }

    fn select(&mut self, index: usize, cx: &mut Context<Self>) {
        if index != self.selected && index < self.entries.len() {
            self.selected = index;
            self.scroll.scroll_to_item(index, ScrollStrategy::Nearest);
            cx.notify();
        }
    }

    fn move_selection(&mut self, delta: isize, cx: &mut Context<Self>) {
        let last = self.entries.len().saturating_sub(1);
        self.select(self.selected.saturating_add_signed(delta).min(last), cx);
    }

    fn confirm_at(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(entry) = self.entries.get(index) else {
            return;
        };
        if self.finished {
            return;
        }
        self.finished = true;
        let path = absolute(&self.root, &self.paths[entry.index]);
        cx.emit(FileFinderEvent::Confirmed(path, self.jump));
    }

    fn dismiss(&mut self, cx: &mut Context<Self>) {
        if !self.finished {
            self.finished = true;
            cx.emit(FileFinderEvent::Dismissed);
        }
    }

    fn select_next(&mut self, _: &SelectNext, _: &mut Window, cx: &mut Context<Self>) {
        self.move_selection(1, cx);
    }

    fn select_previous(&mut self, _: &SelectPrevious, _: &mut Window, cx: &mut Context<Self>) {
        self.move_selection(-1, cx);
    }

    fn select_next_page(&mut self, _: &SelectNextPage, _: &mut Window, cx: &mut Context<Self>) {
        self.move_selection(PAGE, cx);
    }

    fn select_previous_page(
        &mut self,
        _: &SelectPreviousPage,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.move_selection(-PAGE, cx);
    }

    fn confirm(&mut self, _: &Confirm, _: &mut Window, cx: &mut Context<Self>) {
        self.confirm_at(self.selected, cx);
    }

    fn cancel(&mut self, _: &Cancel, _: &mut Window, cx: &mut Context<Self>) {
        self.dismiss(cx);
    }

    fn render_rows(
        &self,
        range: Range<usize>,
        cx: &mut Context<Self>,
    ) -> Vec<impl IntoElement + use<>> {
        let theme = cx.theme();
        let foreground = theme.popover_foreground;
        let matched = HighlightStyle {
            color: Some(theme.primary),
            font_weight: Some(FontWeight::SEMIBOLD),
            ..HighlightStyle::default()
        };

        range
            .filter_map(|ix| self.entries.get(ix).map(|entry| (ix, entry)))
            .map(|(ix, entry)| {
                let highlights = |ranges: &[Range<usize>]| {
                    ranges
                        .iter()
                        .map(|range| (range.clone(), matched))
                        .collect::<Vec<_>>()
                };
                let name = StyledText::new(entry.name.clone())
                    .with_highlights(highlights(&entry.name_ranges));
                let dir = StyledText::new(entry.dir.clone())
                    .with_highlights(highlights(&entry.dir_ranges));

                ListRow::new(("result", ix))
                    .size(FieldSize::Medium)
                    .w_full()
                    .selected(ix == self.selected)
                    .icon(IconName::File)
                    .label(div().text_color(foreground).child(name))
                    .detail(dir)
                    .on_click(cx.listener(move |this, _, _, cx| this.confirm_at(ix, cx)))
            })
            .collect()
    }
}

impl Render for FileFinder {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let (border, muted) = (theme.border, theme.muted_foreground);

        let input = palette_field("file-finder", &self.input, true, INPUT_HEIGHT - 1.0);

        let body = if self.entries.is_empty() {
            div()
                .h(px(ROW_HEIGHT))
                .px_2()
                .flex()
                .items_center()
                .text_size(px(12.0))
                .text_color(muted)
                .child("No matching files")
                .into_any_element()
        } else {
            let rows = self.entries.len().min(VISIBLE_ROWS);
            #[expect(clippy::cast_precision_loss, reason = "at most a dozen rows")]
            let height = rows as f32 * ROW_HEIGHT;
            uniform_list(
                "file-finder-results",
                self.entries.len(),
                cx.processor(|this, range, _window, cx| this.render_rows(range, cx)),
            )
            .track_scroll(&self.scroll)
            .h(px(height))
            .into_any_element()
        };

        v_flex()
            .key_context(KEY_CONTEXT)
            .on_action(cx.listener(Self::select_next))
            .on_action(cx.listener(Self::select_previous))
            .on_action(cx.listener(Self::select_next_page))
            .on_action(cx.listener(Self::select_previous_page))
            .on_action(cx.listener(Self::confirm))
            .on_action(cx.listener(Self::cancel))
            // A modal: clicks and the wheel never reach what it covers.
            .occlude()
            .w(px(WIDTH))
            .overflow_hidden()
            .rounded(px(6.0))
            .border_1()
            .border_color(border)
            .bg(theme.popover)
            .text_color(theme.popover_foreground)
            .shadow_lg()
            .child(
                div()
                    .h(px(INPUT_HEIGHT))
                    .w_full()
                    .flex_none()
                    .border_b_1()
                    .border_color(border)
                    .child(input),
            )
            .child(div().w_full().p(px(LIST_INSET)).child(body))
    }
}

fn rank(
    search: &Mutex<PathSearch>,
    query: &str,
    paths: &[Arc<str>],
    boosts: &[Boost],
) -> Vec<PathMatch> {
    // A poisoned lock only means a ranking panicked midway; the search
    // starts from every path again when its last query is not a prefix of
    // the next, and a half-updated one never is, so it stays usable.
    search
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .search(query, paths, boosts, RESULT_LIMIT)
}

/// What an empty query lists: the files used lately, best first, then the
/// others in order, up to the limit.
fn listing(recent: &[usize], count: usize) -> Vec<PathMatch> {
    let mut seen = std::collections::HashSet::new();
    recent
        .iter()
        .copied()
        .filter(|&index| index < count)
        .chain(0..count)
        .filter(|&index| seen.insert(index))
        .take(RESULT_LIMIT)
        .map(|index| PathMatch {
            index,
            score: 0,
            positions: Vec::new(),
        })
        .collect()
}

fn entry(index: usize, path: &str, positions: &[u32]) -> Entry {
    let parts = split(path, positions);
    Entry {
        index,
        name: parts.name.to_owned().into(),
        dir: parts.dir.to_owned().into(),
        name_ranges: parts.name_ranges,
        dir_ranges: parts.dir_ranges,
    }
}

/// A relative path split for display, with match highlights as byte ranges
/// into each part.
#[derive(Debug, PartialEq, Eq)]
struct Parts<'a> {
    dir: &'a str,
    name: &'a str,
    dir_ranges: Vec<Range<usize>>,
    name_ranges: Vec<Range<usize>>,
}

// `positions` are sorted character indices into the whole path; the `/`
// between directory and name belongs to neither part.
fn split<'a>(path: &'a str, positions: &[u32]) -> Parts<'a> {
    // A file at the root has no separator in front of its name.
    let (dir, name, name_start) = match path.rsplit_once('/') {
        Some((dir, name)) => (dir, name, dir.chars().count() + 1),
        None => ("", path, 0),
    };
    let dir_chars = name_start.saturating_sub(1);
    let in_dir = positions
        .iter()
        .copied()
        .take_while(|&position| (position as usize) < dir_chars);
    let in_name = positions
        .iter()
        .filter_map(|&position| (position as usize).checked_sub(name_start));

    Parts {
        dir,
        name,
        dir_ranges: byte_ranges(dir, in_dir.map(|position| position as usize)),
        name_ranges: byte_ranges(name, in_name),
    }
}

// Converts sorted character indices into merged byte ranges, so highlights
// stay valid on multi-byte text. Indices past the end are ignored.
fn byte_ranges(text: &str, positions: impl IntoIterator<Item = usize>) -> Vec<Range<usize>> {
    let mut ranges: Vec<Range<usize>> = Vec::new();
    let mut chars = text.char_indices().enumerate().peekable();
    for position in positions {
        while chars.next_if(|&(index, _)| index < position).is_some() {}
        let Some((_, (start, ch))) = chars.next_if(|&(index, _)| index == position) else {
            continue;
        };
        let end = start + ch.len_utf8();
        match ranges.last_mut() {
            Some(last) if last.end == start => last.end = end,
            _ => ranges.push(start..end),
        }
    }
    ranges
}

// Joined component by component: a plain `join` of the `/`-separated path
// would leave mixed separators on Windows and break path equality.
fn absolute(root: &std::path::Path, relative: &str) -> PathBuf {
    relative
        .split('/')
        .fold(root.to_path_buf(), |path, part| path.join(part))
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::*;

    fn none() -> Vec<Range<usize>> {
        Vec::new()
    }

    #[test]
    fn splits_matches_between_name_and_directory() {
        // "src/main.rs": s r c / m a i n . r s -> highlight "rc" and "ai".
        let parts = split("src/main.rs", &[1, 2, 5, 6]);
        assert_eq!(parts.dir, "src");
        assert_eq!(parts.name, "main.rs");
        assert_eq!(parts.dir_ranges, vec![1..3]);
        assert_eq!(parts.name_ranges, vec![1..3]);
    }

    #[test]
    fn a_match_on_the_separator_is_dropped() {
        let parts = split("a/b", &[1, 2]);
        assert_eq!(parts.dir_ranges, none());
        assert_eq!(parts.name_ranges, vec![0..1]);
    }

    #[test]
    fn path_without_directory_has_an_empty_dir() {
        let parts = split("lib.rs", &[0, 1]);
        assert_eq!(parts.dir, "");
        assert_eq!(parts.name, "lib.rs");
        assert_eq!(parts.dir_ranges, none());
        assert_eq!(parts.name_ranges, vec![0..2]);
    }

    #[test]
    fn nested_directories_stay_together() {
        let parts = split("a/b/c.rs", &[0, 2, 4]);
        assert_eq!(parts.dir, "a/b");
        assert_eq!(parts.dir_ranges, vec![0..1, 2..3]);
        assert_eq!(parts.name_ranges, vec![0..1]);
    }

    #[test]
    fn character_indices_become_byte_offsets() {
        // 日 and 本 take three bytes each, ñ two.
        assert_eq!(byte_ranges("日本ñx", [1, 2]), vec![3..8]);
        assert_eq!(byte_ranges("日本ñx", [0, 3]), vec![0..3, 8..9]);
    }

    #[test]
    fn unicode_paths_split_on_character_positions() {
        // Characters: 日 本 語 / ñ a n d ú . r s
        let parts = split("日本語/ñandú.rs", &[4, 5, 6, 7, 8]);
        assert_eq!(parts.dir, "日本語");
        assert_eq!(parts.dir_ranges, none());
        assert_eq!(parts.name_ranges, vec![0..7]);
    }

    #[test]
    fn out_of_range_positions_are_ignored() {
        assert_eq!(byte_ranges("ab", [1, 7]), vec![1..2]);
        assert_eq!(split("ab", &[9]).name_ranges, none());
    }

    #[test]
    fn an_empty_query_lists_recent_files_first_then_the_rest_once() {
        let order: Vec<usize> = listing(&[3, 1, 9], 5).iter().map(|m| m.index).collect();
        assert_eq!(order, [3, 1, 0, 2, 4]);
        assert_eq!(listing(&[], RESULT_LIMIT + 50).len(), RESULT_LIMIT);
        assert_eq!(listing(&[2], 0).len(), 0);
    }

    #[test]
    fn joins_relative_paths_with_native_separators() {
        let root = Path::new("project");
        let expected: PathBuf = ["project", "src", "main.rs"].iter().collect();
        assert_eq!(absolute(root, "src/main.rs"), expected);
    }
}
