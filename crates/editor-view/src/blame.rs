//! Inline blame: who last changed the line at the cursor, as muted text after it once the cursor
//! has rested, and the commit's details in a card when the pointer rests on that text.
//!
//! The view knows nothing about git. The workspace answers [`EditorEvent::BlameRequested`] with
//! [`EditorView::set_blame`], and the view keeps the answer valid through the edits made since by
//! mapping the cursor's line back to the text the blame was made for.

use std::rc::Rc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use vireo_editor_core::TextChange;
use vireo_ui::form::{Button, FieldSize, IconButton};
use vireo_ui::gpui::assets::IconName;
use vireo_ui::gpui::component::{ActiveTheme as _, h_flex, v_flex};
use vireo_ui::gpui::{
    Anchor, AnyElement, Bounds, ClipboardItem, Context, Div, FocusHandle, Focusable as _, Font,
    FontWeight, InteractiveElement as _, IntoElement, KeyDownEvent, MouseButton,
    ParentElement as _, Pixels, Point, ScrollHandle, Stateful, StatefulInteractiveElement as _,
    Styled as _, Subscription, Task, Window, anchored, canvas, div, point, px,
};
use vireo_ui::overlay::overlay;

use crate::actions::{CollapseSelections, Copy as CopyAction};
use crate::hover::{Painter, Tone, replaces_popup};
use vireo_ui::popup::{Delay, Pointer, Step, Sticky, Target};
use vireo_ui::{popup_gutter, popup_scrollbar};

use crate::popup::copy_selection;
use crate::view::{EditorEvent, EditorView};
use vireo_ui::zoom::zoomed;

/// How long the cursor rests before the blame text shows.
const REST_DELAY: Duration = Duration::from_millis(500);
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
    copied: bool,
}

/// The blame text, which the card is for: there is only ever one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct OnText;

impl Target for OnText {
    fn same_as(&self, _: &Self) -> bool {
        true
    }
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
    /// When the card opens and closes, and where it was drawn.
    sticky: Sticky<OnText>,
    details: Option<(String, CommitDetails)>,
    /// The cursor's rest timer.
    rest: Option<Task<()>>,
    focus: Option<FocusHandle>,
    /// Closes the card once the focus it took leaves it.
    focus_out: Option<Subscription>,
    /// How far the card's message is scrolled.
    scroll: ScrollHandle,
}

impl InlineBlame {
    /// What describes the text, for another view of the document.
    pub(crate) fn shared(&self) -> Self {
        Self {
            enabled: self.enabled,
            data: self.data.clone(),
            ..Self::default()
        }
    }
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
        self.tell_peers(cx, {
            let blame = blame.clone();
            move |peer, cx| peer.take_blame(blame.clone(), cx)
        });
        self.take_blame(blame, cx);
    }

    fn take_blame(&mut self, blame: Blame, cx: &mut Context<Self>) {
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
        self.dismiss_blame_card();
        let blame = &mut self.blame;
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
        let version = self.editor.buffer().version();
        let held = self
            .blame
            .data
            .as_ref()
            .is_some_and(|data| self.editor.buffer().changes_since(data.version).is_some());
        if !held && self.blame.requested != Some(version) && self.path().is_some() {
            self.blame.requested = Some(version);
            cx.emit(EditorEvent::BlameRequested);
        }
        cx.notify();
    }

    /// What the line `row` is blamed on, once the cursor has rested.
    fn shown_at(&mut self, row: usize) -> Option<Shown> {
        let version = self.editor.buffer().version();
        if let Some(resolved) = self.blame.resolved
            && resolved.version == version
            && resolved.row == row
        {
            return resolved.shown;
        }
        let data = self.blame.data.as_ref()?;
        let changes = self.editor.buffer().changes_since(data.version)?;
        let shown = shown_for(data, &changes, row);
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
        self.editor.buffer().offset_to_point(head).row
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
    pub(crate) fn blame_pointer(
        &mut self,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let sticky = &self.blame.sticky;
        let pointer = match self.blame.text {
            _ if sticky.over_popup(position) => Pointer::Popup,
            Some(text) if text.contains(&position) => Pointer::Over(OnText),
            Some(text) if sticky.in_corridor(position, text) => Pointer::Corridor,
            _ => Pointer::Away,
        };
        let step = self.blame.sticky.tracker.pointer(pointer);
        self.blame_step(step, window, cx);
    }

    /// The pointer left the editor, perhaps for the card.
    pub(crate) fn blame_pointer_left(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let position = window.mouse_position();
        self.blame_pointer(position, window, cx);
    }

    /// Does what the tracker asked for.
    fn blame_step(&mut self, step: Step<OnText>, window: &mut Window, cx: &mut Context<Self>) {
        match self
            .blame
            .sticky
            .settle(step, window, cx, Self::blame_elapsed)
        {
            Some(Step::Open(_)) => self.open_card(cx),
            Some(Step::Close) => {
                self.dismiss_blame_card();
                cx.notify();
            }
            _ => {}
        }
    }

    fn blame_elapsed(&mut self, delay: Delay, window: &mut Window, cx: &mut Context<Self>) {
        let step = self.blame.sticky.elapsed(delay, window.mouse_position());
        self.blame_step(step, window, cx);
    }

    fn open_card(&mut self, cx: &mut Context<Self>) {
        let Some(commit) = self.blame.text.and_then(|_| self.card_commit()) else {
            self.dismiss_blame_card();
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
        // One popup at a time: the hover gives way.
        self.clear_hover();
        self.blame.card = Some(Card {
            commit,
            copied: false,
        });
        cx.notify();
    }

    /// Closes the card; whether it was open.
    pub(crate) fn dismiss_blame_card(&mut self) -> bool {
        self.blame.sticky.reset();
        self.blame.card.take().is_some()
    }

    /// A click in the card: it takes the focus and stays until dismissed.
    fn card_pressed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let step = self.blame.sticky.tracker.pin();
        self.blame_step(step, window, cx);
        if let Some(focus) = &self.blame.focus {
            window.focus(focus, cx);
        }
    }

    /// Whether the open card stays when a hover would take its place: it was clicked, or the
    /// pointer is on it.
    pub(crate) fn blame_card_holds(&self, window: &Window) -> bool {
        self.blame.card.is_some()
            && (self.blame.sticky.tracker.is_pinned()
                || self.blame.sticky.over_popup(window.mouse_position()))
    }

    /// Whether the focus is in the card, which is drawn beside the editor and not in it: the
    /// focus that went there did not leave the editor for something else.
    pub(crate) fn blame_card_focused(&self, window: &Window, cx: &Context<Self>) -> bool {
        self.blame
            .focus
            .as_ref()
            .is_some_and(|focus| focus.contains_focused(window, cx))
    }

    /// The card's focus handle, made with the first card. The card goes once the focus leaves
    /// it, for what took the focus, a picker or another panel, is over it now.
    fn card_focus(&mut self, window: &mut Window, cx: &mut Context<Self>) -> FocusHandle {
        if let Some(focus) = &self.blame.focus {
            return focus.clone();
        }
        let focus = cx.focus_handle();
        self.blame.focus_out = Some(cx.on_focus_out(&focus, window, |this, _, _, cx| {
            if this.dismiss_blame_card() {
                cx.notify();
            }
        }));
        self.blame.focus = Some(focus.clone());
        focus
    }

    /// Hands the focus back to the editor once the card it was in is gone.
    fn sync_card_focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.blame.card.is_none()
            && self
                .blame
                .focus
                .as_ref()
                .is_some_and(|focus| focus.is_focused(window))
        {
            window.focus(&self.focus_handle(cx), cx);
        }
    }

    /// The card with the commit's details, hung under the blame text.
    pub(crate) fn render_blame_card(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        self.sync_card_focus(window, cx);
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
                let _ = view.update(cx, |this, _| this.blame.sticky.set_bounds(Some(bounds)));
            },
        )
        .absolute()
        .size_full();
        let focus = self.card_focus(window, cx);
        let code_font = self.code_font(cx);
        let content = Self::card_content(
            &commit,
            details.as_ref(),
            copied,
            &self.blame.scroll,
            code_font,
            cx,
        );
        Some(
            overlay(
                anchored()
                    .attach(text, Anchor::BottomLeft)
                    .anchor(Anchor::TopLeft)
                    .offset(point(px(0.0), zoomed(2.0)))
                    .snap_to_window_with_margin(zoomed(8.0)),
                vireo_ui::motion::appear(
                    crate::popup::card("blame-card", cx)
                            .track_focus(&focus)
                            .w(zoomed(CARD_WIDTH))
                            // The editor no longer sees the pointer over the card, so nothing
                            // else tells that it left.
                            .on_hover(cx.listener(|this, hovered: &bool, window, cx| {
                                if !*hovered {
                                    this.blame_pointer_left(window, cx);
                                }
                            }))
                            .on_mouse_down(
                                MouseButton::Left,
                                // The press must go on to the window's text selection, which
                                // starts one only when it reaches it.
                                cx.listener(|this, _, window, cx| this.card_pressed(window, cx)),
                            )
                            .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                                if this.dismiss_blame_card() {
                                    cx.notify();
                                }
                            }))
                            // Escape cannot be left to the editor's key bindings: the card is
                            // beside the editor, and its context is not on the way up from it.
                            .on_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
                                let leaves = event.keystroke.key == "escape" || replaces_popup(event);
                                if leaves && this.dismiss_blame_card() {
                                    cx.notify();
                                }
                            }))
                            .child(probe)
                            .child(content),
                    "blame-in",
                    cx,
                ),
            )
            .with_priority(1)
            .into_any_element(),
        )
    }

    /// Who, when, what and the buttons of the card. The text can be selected and copied.
    fn card_content(
        commit: &BlameCommit,
        details: Option<&CommitDetails>,
        copied: bool,
        scroll: &ScrollHandle,
        code_font: Font,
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
        let painter = Painter::new("blame-text", code_font, Rc::new(|_, _, _| {}), cx);
        let header = h_flex()
            .gap_2()
            .items_center()
            .child(painter.label(
                &author_name(commit),
                Tone::Text,
                FontWeight::SEMIBOLD,
                false,
            ))
            .child(div().text_size(zoomed(12.0)).child(painter.label(
                &when,
                Tone::Muted,
                FontWeight::NORMAL,
                false,
            )));
        let body = div()
            .relative()
            .child(
                div()
                    .id("blame-message")
                    .max_h(zoomed(CARD_MAX_MESSAGE_HEIGHT))
                    .overflow_y_scroll()
                    .track_scroll(scroll)
                    .pr(popup_gutter(scroll))
                    .whitespace_normal()
                    .cursor_text()
                    .child(painter.label(&message, Tone::Text, FontWeight::NORMAL, false)),
            )
            .child(popup_scrollbar("blame-bar", scroll));
        let mut footer = h_flex().gap_2().items_center();
        if !uncommitted {
            footer = footer
                .child(
                    div()
                        .px_1p5()
                        .py_0p5()
                        .rounded(zoomed(4.0))
                        .bg(muted.opacity(0.14))
                        .text_size(zoomed(12.0))
                        .cursor_text()
                        .child(painter.label(
                            commit.short_id(),
                            Tone::Text,
                            FontWeight::NORMAL,
                            true,
                        )),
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

/// While the card is open, Escape closes it; once it has the focus, copying takes its selection.
pub(crate) fn blame_keys(root: Stateful<Div>, cx: &mut Context<EditorView>) -> Stateful<Div> {
    root.capture_action(cx.listener(|this, _: &CollapseSelections, _, cx| {
        if this.dismiss_blame_card() {
            cx.notify();
            cx.stop_propagation();
        }
    }))
    .capture_action(cx.listener(|this, _: &CopyAction, window, cx| {
        let focused = this
            .blame
            .focus
            .as_ref()
            .is_some_and(|focus| focus.is_focused(window));
        if focused && copy_selection(window, cx) {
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
/// What line `row` of the text, after `changes`, is blamed on. A blame with no commits is the one a
/// file outside any repository, or one git cannot blame, is given: it blames nothing, and a line
/// edited since is not an uncommitted change of a history it does not have.
fn shown_for(data: &Blame, changes: &[TextChange], row: usize) -> Option<Shown> {
    if data.commits.is_empty() {
        return None;
    }
    match map_row(changes, row) {
        None => Some(Shown::Local),
        Some(old) => data
            .lines
            .get(old)
            .map(|index| *index as usize)
            .map(Shown::Commit),
    }
}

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
    fn an_edited_line_is_local_only_in_a_file_with_history() {
        let typed = [change((1, 0), (1, 0), (1, 1))];
        let none = Blame::default();
        assert_eq!(shown_for(&none, &typed, 1), None);
        let history = Blame {
            version: 0,
            commits: vec![local_commit()],
            lines: vec![0, 0],
        };
        assert_eq!(shown_for(&history, &typed, 1), Some(Shown::Local));
        assert_eq!(shown_for(&history, &typed, 0), Some(Shown::Commit(0)));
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
