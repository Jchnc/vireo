//! Inline blame: who last changed the line at the cursor, as muted text after it once the cursor
//! has rested, and the commit's details in a card when the pointer rests on that text.
//!
//! The view knows nothing about git. The workspace answers [`EditorEvent::BlameRequested`] with
//! [`EditorView::set_blame`], and the view keeps the answer valid through the edits made since by
//! mapping the cursor's line back to the text the blame was made for.

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use vireo_editor_core::TextChange;
use vireo_ui::form::{Button, FieldSize, IconButton};
use vireo_ui::gpui::assets::IconName;
use vireo_ui::gpui::component::{ActiveTheme as _, h_flex, v_flex};
use vireo_ui::gpui::{
    Anchor, AnyElement, Bounds, ClipboardItem, Context, Div, FontWeight, InteractiveElement as _,
    IntoElement, MouseButton, ParentElement as _, Pixels, Point, SharedString, Stateful,
    StatefulInteractiveElement as _, Styled as _, Task, Window, anchored, canvas, deferred, div,
    point, px,
};

use crate::actions::CollapseSelections;
use crate::view::{EditorEvent, EditorView};

/// How long the cursor rests before the blame text shows.
const REST_DELAY: Duration = Duration::from_millis(500);
/// How long the pointer rests on the text before the card opens, and how long it may stray from
/// the text and the card before the card closes.
const OPEN_DELAY: Duration = Duration::from_millis(300);
const CLOSE_DELAY: Duration = Duration::from_millis(250);
/// Characters of the subject shown inline.
const MAX_SUBJECT_CHARS: usize = 80;
const CARD_WIDTH: f32 = 380.0;
const CARD_MAX_MESSAGE_HEIGHT: f32 = 200.0;

/// A commit that last changed some lines of a file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BlameCommit {
    /// Full object id; all zeros for changes that are not committed yet.
    pub id: String,
    /// Name of the author.
    pub author: String,
    /// When it was authored, in seconds since the Unix epoch.
    pub time: i64,
    /// First line of the message.
    pub summary: String,
    /// The file's path at this commit.
    pub path: String,
    /// The file's path in the commit's parent, when it holds the file.
    pub previous_path: Option<String>,
    /// Whether the user wrote it, which the text words as "You".
    pub by_user: bool,
}

impl BlameCommit {
    /// Whether this stands for changes that are not committed.
    #[must_use]
    pub fn is_uncommitted(&self) -> bool {
        !self.id.is_empty() && self.id.bytes().all(|b| b == b'0')
    }

    fn short_id(&self) -> &str {
        &self.id[..self.id.len().min(7)]
    }
}

/// The commit behind every line of a text, as of buffer `version`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Blame {
    /// Buffer version of the text that was blamed.
    pub version: u64,
    /// The distinct commits.
    pub commits: Vec<BlameCommit>,
    /// For each line, 0-based, the index of its commit in `commits`.
    pub lines: Vec<u32>,
}

/// What a commit's card shows beyond what the blame holds.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommitDetails {
    /// The whole message.
    pub message: String,
    /// When it was authored, as the card words it.
    pub date: String,
}

/// What a line of the text is blamed on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Shown {
    /// The commit with this index in the blame.
    Commit(usize),
    /// The line was written since the blame was made, or never committed.
    Local,
}

/// The line last resolved, kept until the text or the cursor moves.
#[derive(Clone, Copy)]
struct Resolved {
    version: u64,
    row: usize,
    shown: Option<Shown>,
}

/// The card with a commit's details.
struct Card {
    commit: BlameCommit,
    /// Where it was drawn last frame, which keeps it open while the pointer is over it.
    bounds: Option<Bounds<Pixels>>,
    copied: bool,
}

/// Everything a view keeps about inline blame.
#[derive(Default)]
pub(crate) struct InlineBlame {
    enabled: bool,
    data: Option<Blame>,
    /// Buffer version a blame was last asked for.
    requested: Option<u64>,
    /// Whether the cursor has rested long enough for the text to show.
    rested: bool,
    resolved: Option<Resolved>,
    /// Where the text was drawn last frame, for the pointer.
    pub(crate) text: Option<Bounds<Pixels>>,
    card: Option<Card>,
    details: Option<(String, CommitDetails)>,
    /// The cursor's rest timer, or the card's open or close timer.
    rest: Option<Task<()>>,
    card_timer: Option<Task<()>>,
}

impl EditorView {
    /// Turns the blame text on or off.
    pub fn set_inline_blame(&mut self, enabled: bool, cx: &mut Context<Self>) {
        if self.blame.enabled == enabled {
            return;
        }
        self.blame = InlineBlame {
            enabled,
            ..InlineBlame::default()
        };
        if enabled {
            self.blame_moved(cx);
        }
        cx.notify();
    }

    /// Takes the blame of the text at `blame.version`, which later edits are mapped through. An
    /// older blame than the one held is dropped.
    pub fn set_blame(&mut self, blame: Blame, cx: &mut Context<Self>) {
        if !self.blame.enabled
            || self
                .blame
                .data
                .as_ref()
                .is_some_and(|d| d.version > blame.version)
        {
            return;
        }
        self.blame.data = Some(blame);
        self.blame.resolved = None;
        cx.notify();
    }

    /// Whether a blame is held, which the workspace refreshes when the file is saved or `HEAD`
    /// moves.
    #[must_use]
    pub fn has_blame(&self) -> bool {
        self.blame.data.is_some()
    }

    /// Takes the full message of commit `id`, for the card.
    pub fn set_commit_details(&mut self, id: &str, details: CommitDetails, cx: &mut Context<Self>) {
        self.blame.details = Some((id.to_owned(), details));
        cx.notify();
    }

    /// The cursor or the text moved: the blame text hides, and shows again once the cursor rests.
    pub(crate) fn blame_moved(&mut self, cx: &mut Context<Self>) {
        let blame = &mut self.blame;
        blame.card = None;
        blame.card_timer = None;
        if !blame.enabled {
            return;
        }
        blame.rested = false;
        blame.rest = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(REST_DELAY).await;
            let _ = this.update(cx, Self::blame_rested);
        }));
    }

    fn blame_rested(&mut self, cx: &mut Context<Self>) {
        self.blame.rested = true;
        let version = self.editor().buffer().version();
        let held = self
            .blame
            .data
            .as_ref()
            .is_some_and(|data| self.editor().buffer().changes_since(data.version).is_some());
        if !held && self.blame.requested != Some(version) && self.path().is_some() {
            self.blame.requested = Some(version);
            cx.emit(EditorEvent::BlameRequested);
        }
        cx.notify();
    }

    /// What the line `row` is blamed on, once the cursor has rested.
    fn shown_at(&mut self, row: usize) -> Option<Shown> {
        let version = self.editor().buffer().version();
        if let Some(resolved) = self.blame.resolved
            && resolved.version == version
            && resolved.row == row
        {
            return resolved.shown;
        }
        let data = self.blame.data.as_ref()?;
        let changes = self.editor().buffer().changes_since(data.version)?;
        let shown = match map_row(&changes, row) {
            None => Some(Shown::Local),
            Some(old) => data
                .lines
                .get(old)
                .map(|index| *index as usize)
                .map(Shown::Commit),
        };
        self.blame.resolved = Some(Resolved {
            version,
            row,
            shown,
        });
        shown
    }

    /// The text to show after line `row`, if the cursor is on it and has rested.
    pub(crate) fn blame_text(&mut self, row: usize) -> Option<String> {
        if !self.blame.enabled || !self.blame.rested || row != self.newest_cursor_row() {
            return None;
        }
        let shown = self.shown_at(row)?;
        let commit = match shown {
            Shown::Commit(index) => self.blame.data.as_ref()?.commits.get(index),
            Shown::Local => None,
        };
        Some(inline_text(commit, now()))
    }

    fn newest_cursor_row(&self) -> usize {
        let head = self.editor().selections().newest().head;
        self.editor().buffer().offset_to_point(head).row
    }

    /// The commit under the blame text, for the card.
    fn card_commit(&mut self) -> Option<BlameCommit> {
        let row = self.newest_cursor_row();
        match self.shown_at(row)? {
            Shown::Commit(index) => self.blame.data.as_ref()?.commits.get(index).cloned(),
            Shown::Local => Some(local_commit()),
        }
    }

    /// The pointer moved over the editor: the card opens once it rests on the blame text and
    /// closes once it strays from both.
    pub(crate) fn blame_pointer(&mut self, position: Point<Pixels>, cx: &mut Context<Self>) {
        let blame = &self.blame;
        let over_text = blame.text.is_some_and(|text| text.contains(&position));
        let over_card = blame
            .card
            .as_ref()
            .and_then(|card| card.bounds)
            .is_some_and(|bounds| bounds.contains(&position));
        if over_card || (over_text && blame.card.is_some()) {
            self.blame.card_timer = None;
        } else if over_text {
            if self.blame.card_timer.is_none() {
                self.after(OPEN_DELAY, cx, Self::open_card);
            }
        } else if self.blame.card.is_some() {
            if self.blame.card_timer.is_none() {
                self.after(CLOSE_DELAY, cx, Self::close_card);
            }
        } else {
            self.blame.card_timer = None;
        }
    }

    /// The pointer left the editor, perhaps for the card.
    pub(crate) fn blame_pointer_left(&mut self, window: &Window, cx: &mut Context<Self>) {
        let position = window.mouse_position();
        self.blame_pointer(position, cx);
    }

    /// Runs `step` on the view once `delay` has passed, in place of any timer running.
    fn after(
        &mut self,
        delay: Duration,
        cx: &mut Context<Self>,
        step: fn(&mut Self, &mut Context<Self>),
    ) {
        self.blame.card_timer = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(delay).await;
            let _ = this.update(cx, |this, cx| {
                this.blame.card_timer = None;
                step(this, cx);
            });
        }));
    }

    fn open_card(&mut self, cx: &mut Context<Self>) {
        if self.blame.text.is_none() {
            return;
        }
        let Some(commit) = self.card_commit() else {
            return;
        };
        if !commit.is_uncommitted()
            && self
                .blame
                .details
                .as_ref()
                .is_none_or(|(id, _)| *id != commit.id)
        {
            cx.emit(EditorEvent::CommitDetailsRequested {
                id: commit.id.clone(),
            });
        }
        self.blame.card = Some(Card {
            commit,
            bounds: None,
            copied: false,
        });
        cx.notify();
    }

    fn close_card(&mut self, cx: &mut Context<Self>) {
        if self.blame.card.take().is_some() {
            cx.notify();
        }
    }

    /// Closes the card; whether it was open.
    pub(crate) fn dismiss_blame_card(&mut self) -> bool {
        self.blame.card_timer = None;
        self.blame.card.take().is_some()
    }

    /// The card with the commit's details, hung under the blame text.
    pub(crate) fn render_blame_card(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let text = self.blame.text?;
        let card = self.blame.card.as_ref()?;
        let commit = card.commit.clone();
        let copied = card.copied;
        let details = self
            .blame
            .details
            .as_ref()
            .filter(|(id, _)| *id == commit.id)
            .map(|(_, details)| details.clone());
        let view = cx.entity().downgrade();
        // Where the card lands is only known once it is laid out.
        let probe = canvas(
            |_, _, _| {},
            move |bounds, (), _, cx| {
                let _ = view.update(cx, |this, _| {
                    if let Some(card) = this.blame.card.as_mut() {
                        card.bounds = Some(bounds);
                    }
                });
            },
        )
        .absolute()
        .size_full();
        let theme = cx.theme().clone();
        let content = Self::card_content(&commit, details.as_ref(), copied, cx);
        Some(
            deferred(
                anchored()
                    .attach(text, Anchor::BottomLeft)
                    .anchor(Anchor::TopLeft)
                    .offset(point(px(0.0), px(2.0)))
                    .snap_to_window_with_margin(px(8.0))
                    .child(
                        div()
                            .id("blame-card")
                            .relative()
                            .occlude()
                            .w(px(CARD_WIDTH))
                            .bg(theme.popover)
                            .text_color(theme.popover_foreground)
                            .border_1()
                            .border_color(theme.border)
                            .rounded(px(8.0))
                            .shadow_lg()
                            .text_size(px(13.0))
                            // Nothing else tells that the pointer left, as the editor no longer sees it.
                            .on_hover(cx.listener(|this, hovered: &bool, window, cx| {
                                if !*hovered {
                                    this.blame_pointer_left(window, cx);
                                }
                            }))
                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                            .child(probe)
                            .child(content),
                    ),
            )
            .with_priority(1)
            .into_any_element(),
        )
    }

    /// Who, when, what and the buttons of the card.
    fn card_content(
        commit: &BlameCommit,
        details: Option<&CommitDetails>,
        copied: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let theme = cx.theme().clone();
        let muted = theme.muted_foreground;
        let uncommitted = commit.is_uncommitted();
        let when = if uncommitted {
            "now".to_owned()
        } else {
            let relative = relative_time(now(), commit.time);
            match details {
                Some(details) if !details.date.is_empty() => {
                    format!("{relative} ({})", details.date)
                }
                _ => relative,
            }
        };
        let message = if uncommitted {
            "Uncommitted changes".to_owned()
        } else {
            details.map_or_else(|| commit.summary.clone(), |details| details.message.clone())
        };
        let header = h_flex()
            .gap_2()
            .items_center()
            .child(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(author_name(commit)),
            )
            .child(div().text_size(px(12.0)).text_color(muted).child(when));
        let body = div()
            .id("blame-message")
            .max_h(px(CARD_MAX_MESSAGE_HEIGHT))
            .overflow_y_scroll()
            .whitespace_normal()
            .child(message);
        let mut footer = h_flex().gap_2().items_center();
        if !uncommitted {
            footer = footer
                .child(
                    div()
                        .px_1p5()
                        .py_0p5()
                        .rounded(px(4.0))
                        .bg(muted.opacity(0.14))
                        .font_family(theme.mono_font_family.clone())
                        .text_size(px(12.0))
                        .child(SharedString::from(commit.short_id().to_owned())),
                )
                .child(copy_button(commit.id.clone(), copied, cx));
        }
        footer = footer.child(div().flex_1()).child(
            Button::new("blame-open-changes", "Open Changes")
                .icon(IconName::GitCompare)
                .size(FieldSize::Small)
                .on_click(cx.listener({
                    let commit = commit.clone();
                    move |this, _, _, cx| {
                        this.dismiss_blame_card();
                        cx.emit(EditorEvent::CommitChangesRequested {
                            commit: commit.clone(),
                        });
                        cx.notify();
                    }
                })),
        );
        v_flex()
            .gap_2()
            .p_3()
            .child(header)
            .child(body)
            .child(div().h(px(1.0)).bg(theme.border))
            .child(footer)
    }
}

/// The button that copies the commit's id.
fn copy_button(id: String, copied: bool, cx: &mut Context<EditorView>) -> IconButton {
    IconButton::new(
        "blame-copy",
        if copied {
            IconName::Check
        } else {
            IconName::Copy
        },
    )
    .size(FieldSize::Small)
    .tooltip("Copy Commit Hash")
    .on_click(cx.listener(move |this, _, _, cx| {
        cx.write_to_clipboard(ClipboardItem::new_string(id.clone()));
        if let Some(card) = this.blame.card.as_mut() {
            card.copied = true;
        }
        cx.notify();
    }))
}

/// While the card is open, Escape closes it.
pub(crate) fn blame_keys(root: Stateful<Div>, cx: &mut Context<EditorView>) -> Stateful<Div> {
    root.capture_action(cx.listener(|this, _: &CollapseSelections, _, cx| {
        if this.dismiss_blame_card() {
            cx.notify();
            cx.stop_propagation();
        }
    }))
}

/// The commit of lines written since the last blame.
fn local_commit() -> BlameCommit {
    BlameCommit {
        id: "0".repeat(40),
        author: "You".to_owned(),
        time: now(),
        summary: "Uncommitted changes".to_owned(),
        path: String::new(),
        previous_path: None,
        by_user: true,
    }
}

fn author_name(commit: &BlameCommit) -> String {
    if commit.by_user || commit.is_uncommitted() {
        "You".to_owned()
    } else {
        commit.author.clone()
    }
}

/// The text after a line: `Author, 3 days ago • Subject`. `None` stands for a line that is not
/// committed.
fn inline_text(commit: Option<&BlameCommit>, now: i64) -> String {
    let Some(commit) = commit.filter(|commit| !commit.is_uncommitted()) else {
        return "You, now \u{2022} Uncommitted changes".to_owned();
    };
    format!(
        "{}, {} \u{2022} {}",
        author_name(commit),
        relative_time(now, commit.time),
        truncated(&commit.summary, MAX_SUBJECT_CHARS),
    )
}

/// `text` cut to `max` characters, with an ellipsis where it was.
fn truncated(text: &str, max: usize) -> String {
    match text.char_indices().nth(max) {
        Some((end, _)) => format!("{}\u{2026}", text[..end].trim_end()),
        None => text.to_owned(),
    }
}

/// Seconds since the Unix epoch.
fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| {
            i64::try_from(elapsed.as_secs()).unwrap_or(i64::MAX)
        })
}

/// How long before `now` `then` was, in the largest unit that fits: `now`, `5 minutes ago`,
/// `3 days ago`, `2 weeks ago`, `7 months ago`, `2 years ago`.
pub(crate) fn relative_time(now: i64, then: i64) -> String {
    const MINUTE: i64 = 60;
    const HOUR: i64 = 60 * MINUTE;
    const DAY: i64 = 24 * HOUR;
    let elapsed = now.saturating_sub(then);
    let (count, unit) = if elapsed < MINUTE {
        return "now".to_owned();
    } else if elapsed < HOUR {
        (elapsed / MINUTE, "minute")
    } else if elapsed < DAY {
        (elapsed / HOUR, "hour")
    } else if elapsed < 7 * DAY {
        (elapsed / DAY, "day")
    } else if elapsed < 30 * DAY {
        (elapsed / (7 * DAY), "week")
    } else if elapsed < 365 * DAY {
        (elapsed / (30 * DAY), "month")
    } else {
        (elapsed / (365 * DAY), "year")
    };
    format!("{count} {unit}{} ago", if count == 1 { "" } else { "s" })
}

/// The row of the text before `changes` that `row` of the text after them came from, or `None`
/// when the changes wrote the row.
///
/// A change is a replaced range: the rows it starts and ends on are touched, those below it move
/// by the rows it added or removed. A change that only inserts or removes whole lines leaves the
/// row where it ends alone.
pub(crate) fn map_row(changes: &[TextChange], row: usize) -> Option<usize> {
    let mut row = row;
    for change in changes.iter().rev() {
        let (start, old_end, new_end) = (
            change.start_point,
            change.old_end_point,
            change.new_end_point,
        );
        let whole_lines = start.column == 0 && old_end.column == 0 && new_end.column == 0;
        // The first row below what the change wrote.
        let below = if whole_lines {
            new_end.row
        } else {
            new_end.row + 1
        };
        if row >= below {
            row = row - new_end.row + old_end.row;
        } else if row >= start.row {
            return None;
        }
    }
    Some(row)
}

#[cfg(test)]
mod tests {
    use vireo_editor_core::Point as BufferPoint;

    use super::*;

    fn at(row: usize, column: usize) -> BufferPoint {
        BufferPoint { row, column }
    }

    /// A change from `start` that replaced text ending at `old_end` with text ending at
    /// `new_end`; offsets do not matter here.
    fn change(
        start: (usize, usize),
        old_end: (usize, usize),
        new_end: (usize, usize),
    ) -> TextChange {
        TextChange {
            start: 0,
            old_end: 0,
            new_end: 0,
            start_point: at(start.0, start.1),
            old_end_point: at(old_end.0, old_end.1),
            new_end_point: at(new_end.0, new_end.1),
        }
    }

    #[test]
    fn rows_are_unchanged_without_edits() {
        assert_eq!(map_row(&[], 7), Some(7));
    }

    #[test]
    fn typing_in_a_line_makes_only_that_line_local() {
        let typed = [change((3, 4), (3, 4), (3, 5))];
        assert_eq!(map_row(&typed, 2), Some(2));
        assert_eq!(map_row(&typed, 3), None);
        assert_eq!(map_row(&typed, 4), Some(4));
    }

    #[test]
    fn inserting_a_line_shifts_the_rows_below() {
        // A new line typed before row 3: whole lines in.
        let inserted = [change((3, 0), (3, 0), (4, 0))];
        assert_eq!(map_row(&inserted, 2), Some(2));
        assert_eq!(map_row(&inserted, 3), None);
        assert_eq!(map_row(&inserted, 4), Some(3));
        assert_eq!(map_row(&inserted, 10), Some(9));
    }

    #[test]
    fn removing_whole_lines_shifts_the_rows_below_up() {
        // Rows 3 and 4 deleted.
        let removed = [change((3, 0), (5, 0), (3, 0))];
        assert_eq!(map_row(&removed, 2), Some(2));
        assert_eq!(map_row(&removed, 3), Some(5));
        assert_eq!(map_row(&removed, 4), Some(6));
    }

    #[test]
    fn breaking_a_line_touches_both_halves() {
        // Enter in the middle of row 3.
        let split = [change((3, 5), (3, 5), (4, 0))];
        assert_eq!(map_row(&split, 3), None);
        assert_eq!(map_row(&split, 4), None);
        assert_eq!(map_row(&split, 5), Some(4));
    }

    #[test]
    fn joining_lines_touches_the_joined_line() {
        // Backspace at the start of row 4 joins it to row 3.
        let joined = [change((3, 8), (4, 0), (3, 8))];
        assert_eq!(map_row(&joined, 3), None);
        assert_eq!(map_row(&joined, 4), Some(5));
    }

    #[test]
    fn changes_compose_in_order() {
        // A line inserted at row 1, then typing on what is now row 5.
        let changes = [
            change((1, 0), (1, 0), (2, 0)),
            change((5, 0), (5, 0), (5, 1)),
        ];
        assert_eq!(map_row(&changes, 5), None);
        assert_eq!(map_row(&changes, 6), Some(5));
        assert_eq!(map_row(&changes, 1), None);
        assert_eq!(map_row(&changes, 0), Some(0));
        // The row typed on may be the one the inserted line pushed down.
        assert_eq!(map_row(&changes, 4), Some(3));
    }

    #[test]
    fn times_read_in_the_largest_unit() {
        let now = 1_000_000_000;
        let ago = |seconds: i64| relative_time(now, now - seconds);
        assert_eq!(ago(0), "now");
        assert_eq!(ago(59), "now");
        assert_eq!(ago(60), "1 minute ago");
        assert_eq!(ago(59 * 60), "59 minutes ago");
        assert_eq!(ago(3_600), "1 hour ago");
        assert_eq!(ago(23 * 3_600 + 59), "23 hours ago");
        assert_eq!(ago(86_400), "1 day ago");
        assert_eq!(ago(6 * 86_400), "6 days ago");
        assert_eq!(ago(7 * 86_400), "1 week ago");
        assert_eq!(ago(29 * 86_400), "4 weeks ago");
        assert_eq!(ago(30 * 86_400), "1 month ago");
        assert_eq!(ago(364 * 86_400), "12 months ago");
        assert_eq!(ago(365 * 86_400), "1 year ago");
        assert_eq!(ago(800 * 86_400), "2 years ago");
        // A clock that runs behind the commit's does not go negative.
        assert_eq!(relative_time(now, now + 500), "now");
    }

    fn commit(summary: &str, by_user: bool) -> BlameCommit {
        BlameCommit {
            id: "ab12cd34ef56ab12cd34ef56ab12cd34ef56ab12".to_owned(),
            author: "Ada Lovelace".to_owned(),
            time: 1_000_000_000 - 3 * 86_400,
            summary: summary.to_owned(),
            path: "a.txt".to_owned(),
            previous_path: None,
            by_user,
        }
    }

    #[test]
    fn the_text_names_the_author_the_age_and_the_subject() {
        let now = 1_000_000_000;
        assert_eq!(
            inline_text(Some(&commit("Tidy the greeting", false)), now),
            "Ada Lovelace, 3 days ago \u{2022} Tidy the greeting"
        );
        assert_eq!(
            inline_text(Some(&commit("Tidy the greeting", true)), now),
            "You, 3 days ago \u{2022} Tidy the greeting"
        );
        assert_eq!(
            inline_text(None, now),
            "You, now \u{2022} Uncommitted changes"
        );
    }

    #[test]
    fn uncommitted_lines_read_as_changes_not_as_a_commit() {
        let mut stand_in = commit("Version of a.txt from a.txt", false);
        stand_in.id = "0".repeat(40);
        assert!(stand_in.is_uncommitted());
        assert_eq!(
            inline_text(Some(&stand_in), 5),
            "You, now \u{2022} Uncommitted changes"
        );
        assert!(local_commit().is_uncommitted());
    }

    #[test]
    fn long_subjects_are_cut_with_an_ellipsis() {
        let subject = "word ".repeat(40);
        let text = inline_text(Some(&commit(&subject, false)), 1_000_000_000);
        assert!(text.ends_with('\u{2026}'), "{text}");
        let cut = text.split(" \u{2022} ").nth(1).expect("subject");
        assert!(cut.chars().count() <= MAX_SUBJECT_CHARS, "{cut}");
        assert!(!cut.trim_end_matches('\u{2026}').ends_with(' '), "{cut}");
        assert_eq!(truncated("short", 80), "short");
        assert_eq!(truncated("h\u{e9}llo w\u{f6}rld", 5), "h\u{e9}llo\u{2026}");
    }

    #[test]
    fn short_ids_are_seven_characters() {
        assert_eq!(commit("x", false).short_id(), "ab12cd3");
    }
}
