//! The Debug Console in the bottom panel: what the program and the adapter print, the
//! expressions typed and what they came to, and the protocol traffic on a second page.

use std::cell::Cell;
use std::collections::VecDeque;
use std::rc::Rc;

use vireo_dap::Direction;
use vireo_ui::form::{FieldSize, IconButton, SearchField, TextField};
use vireo_ui::gpui::assets::IconName;
use vireo_ui::gpui::component::input::{InputEvent, InputState};
use vireo_ui::gpui::component::{ActiveTheme as _, Icon, Sizable as _, Theme, h_flex, v_flex};
use vireo_ui::gpui::prelude::FluentBuilder as _;
use vireo_ui::gpui::{
    AnyElement, App, AppContext as _, Context, Entity, EventEmitter, FocusHandle, Focusable,
    FollowMode, Hsla, IntoElement, ListAlignment, ListState, ParentElement as _, Render,
    Styled as _, Subscription, Window, canvas, div, list, px,
};
use vireo_ui::zoom::{unscale, zoomed};
use vireo_ui::{ScrollGutter as _, scrolled};

use crate::bottom_tabs;

mod extras;
use extras::{Extras, FILTER_MAX};

/// How many lines the console keeps; the oldest give way.
const MAX_LINES: usize = 5000;

/// How many lines of protocol traffic are kept.
const MAX_TRAFFIC: usize = 2000;

/// The height of a line, which one that wraps is a few of.
const LINE_HEIGHT: f32 = 20.0;

/// How far past the edge of the view the list lays out lines, so that scrolling does not show
/// them being drawn.
const OVERDRAW: f32 = 400.0;

/// The room the header has beside the tabs before it was measured, which is enough for all of it.
const ROOM_UNKNOWN: f32 = FILTER_MAX + 100.0;

/// What the console asks of the workspace.
pub(crate) enum ConsoleEvent {
    /// Evaluate an expression typed in the console.
    Evaluate(String),
}

/// What a line of the console is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Tone {
    /// Printed by the program.
    Output,
    /// Printed by the program on its error output.
    Error,
    /// Said by the debugger: the session starting and ending.
    Note,
    /// An expression the user typed.
    Input,
    /// What an expression came to.
    Result,
    /// Why an expression has no value.
    Failure,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Line {
    text: String,
    tone: Tone,
}

/// The lines of the console. What a program prints comes in pieces that end wherever the
/// program flushed, so the last line stays open for the next piece until a line break closes
/// it.
#[derive(Default)]
struct Transcript {
    lines: VecDeque<Line>,
    /// Whether the last line has not been ended by a line break yet.
    open: bool,
    /// How many lines went from the start, which moves the rest.
    dropped: usize,
}

impl Transcript {
    fn len(&self) -> usize {
        self.lines.len()
    }

    fn get(&self, at: usize) -> Option<&Line> {
        self.lines.get(at)
    }

    fn clear(&mut self) {
        self.dropped += self.lines.len();
        self.lines.clear();
        self.open = false;
    }

    /// Adds `text`, which is whole lines, as `tone`. Lines of output, such as the message of
    /// a logpoint, go above the line the program has not finished, which would be cut in two
    /// by them; anything else ends that line first.
    fn push(&mut self, text: &str, tone: Tone) {
        let unfinished = if self.open && tone == Tone::Output {
            self.lines.pop_back()
        } else {
            None
        };
        self.open = false;
        // An adapter ends its text with the line break, which is not a line of its own.
        for line in text.strip_suffix('\n').unwrap_or(text).split('\n') {
            self.push_line(line, tone);
        }
        if let Some(line) = unfinished {
            self.lines.push_back(line);
            self.open = true;
        }
    }

    /// Adds a piece of what a program prints: it goes on from where the last piece ended,
    /// when that was not the end of a line and was of the same kind.
    fn write(&mut self, text: &str, tone: Tone) {
        let text = strip_escapes(text);
        if text.is_empty() {
            return;
        }
        let mut pieces = text.split('\n');
        let first = pieces.next().unwrap_or_default();
        match self.lines.back_mut() {
            Some(last) if self.open && last.tone == tone => {
                last.text.push_str(without_return(first));
            }
            _ => self.push_line(first, tone),
        }
        self.open = true;
        for piece in pieces {
            self.push_line(piece, tone);
        }
        // A line break closes the line before it; the last piece stays open unless it is empty.
        if text.ends_with('\n') {
            self.lines.pop_back();
            self.open = false;
        }
    }

    fn push_line(&mut self, text: &str, tone: Tone) {
        if self.lines.len() == MAX_LINES {
            self.lines.pop_front();
            self.dropped += 1;
        }
        self.lines.push_back(Line {
            text: without_return(text).to_owned(),
            tone,
        });
    }
}

fn without_return(text: &str) -> &str {
    text.strip_suffix('\r').unwrap_or(text)
}

/// `text` without the escape sequences that color a terminal, which a list of lines cannot
/// show.
fn strip_escapes(text: &str) -> std::borrow::Cow<'_, str> {
    if !text.contains('\u{1b}') {
        return text.into();
    }
    let mut plain = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '\u{1b}' {
            plain.push(c);
        } else if chars.next_if_eq(&'[').is_some() {
            // A sequence ends with a letter or one of a few signs.
            for next in chars.by_ref() {
                if ('@'..='~').contains(&next) {
                    break;
                }
            }
        }
    }
    plain.into()
}

/// The text of the line `at` of `page`.
fn text_at<'a>(
    lines: &'a Transcript,
    traffic: &'a VecDeque<String>,
    page: Page,
    at: usize,
) -> Option<&'a str> {
    match page {
        Page::Console => lines.get(at).map(|line| line.text.as_str()),
        Page::Protocol => traffic.get(at).map(String::as_str),
    }
}

/// What the list of lines was made from, which tells whether a change only added to it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Listed {
    page: Page,
    filtering: bool,
    /// How many lines of the console had gone from its start.
    dropped: usize,
}

/// What the list has to do to show the lines as they are now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Change {
    /// Start over.
    Reset,
    /// Drop the `gone` lines at its start and take in what came at its end.
    Follow { gone: usize },
}

/// How to bring a list of `before` lines, made from `was`, to `count` lines made from `now`:
/// by following while the console shows all its lines and only the oldest went and more
/// came, and by starting over for anything else.
fn change_of(was: Listed, now: Listed, (before, count): (usize, usize)) -> Change {
    let plain =
        now.page == Page::Console && !now.filtering && was.page == now.page && !was.filtering;
    match now.dropped.checked_sub(was.dropped) {
        Some(gone) if plain && gone <= before && count + gone >= before => Change::Follow { gone },
        _ => Change::Reset,
    }
}

/// The lines of a page that have the text of the filter, kept as the page changes: a line that
/// comes is read once, where reading all of them again for each would make a console that
/// prints without end slower the longer a filter is on.
///
/// A line is known by its number from the first the page ever had, which does not move when
/// the oldest lines give way.
#[derive(Default)]
struct Matches {
    /// The page and the text, in lower case, that the lines were read for.
    read_for: Option<(Page, String)>,
    /// The lines before this number have been read.
    read_to: usize,
    /// The numbers of the lines that have the text.
    found: VecDeque<usize>,
}

/// What reading the page again did to the lines it found.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Found {
    /// They were found anew.
    Anew,
    /// The first `gone` went, the last `replaced` were read again, and the lines read again
    /// have `added` among them, as when a line grows or more come.
    Followed {
        gone: usize,
        replaced: usize,
        added: usize,
    },
}

impl Matches {
    fn len(&self) -> usize {
        self.found.len()
    }

    /// The number of the line that the `at`th one found is.
    fn number(&self, at: usize) -> Option<usize> {
        self.found.get(at).copied()
    }

    /// Forgets what was found, for a filter that went.
    fn clear(&mut self) {
        *self = Self::default();
    }

    /// Takes the page as it is now, which has `len` lines after the first `dropped` of its
    /// lines went, and reads the lines `text` gives that were not read, or that may have
    /// changed: only the last line grows, or has another put before it.
    fn update<'a>(
        &mut self,
        (page, wanted): (Page, &str),
        (dropped, len): (usize, usize),
        text: impl Fn(usize) -> Option<&'a str>,
    ) -> Found {
        let end = dropped + len;
        let same = self
            .read_for
            .as_ref()
            .is_some_and(|(was, words)| *was == page && words == wanted);
        let (from, gone, replaced) = if same {
            let before = self.found.len();
            while self.found.front().is_some_and(|number| *number < dropped) {
                self.found.pop_front();
            }
            let gone = before - self.found.len();
            let from = self.read_to.saturating_sub(1).max(dropped);
            let kept = self.found.len();
            while self.found.back().is_some_and(|number| *number >= from) {
                self.found.pop_back();
            }
            (from, gone, kept - self.found.len())
        } else {
            self.found.clear();
            self.read_for = Some((page, wanted.to_owned()));
            (dropped, 0, 0)
        };
        let kept = self.found.len();
        for number in from..end {
            if text(number - dropped).is_some_and(|line| line.to_lowercase().contains(wanted)) {
                self.found.push_back(number);
            }
        }
        self.read_to = end;
        if same {
            Found::Followed {
                gone,
                replaced,
                added: self.found.len() - kept,
            }
        } else {
            Found::Anew
        }
    }
}

/// Which page the console shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Page {
    Console,
    Protocol,
}

pub(crate) struct DebugConsole {
    lines: Transcript,
    traffic: VecDeque<String>,
    page: Page,
    input: Entity<InputState>,
    /// What was typed before, newest last, which the arrow keys walk through.
    history: Vec<String>,
    /// The lines of the page that show: all of them, or those that have the text of the filter.
    list: ListState,
    listed: Listed,
    /// The lines that have the text of the filter, while it has some.
    matches: Matches,
    /// How many lines of protocol traffic went from the start, as `Transcript::dropped` counts
    /// those of the console.
    traffic_dropped: usize,
    filter: Entity<InputState>,
    problem_count: usize,
    maximized: bool,
    /// How wide the row beside the tabs was drawn, in pixels at a zoom of one, which is what
    /// the header shows depends on.
    room: Rc<Cell<f32>>,
    _input_events: Subscription,
    _filter_events: Subscription,
}

impl EventEmitter<ConsoleEvent> for DebugConsole {}

impl Focusable for DebugConsole {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.input.focus_handle(cx)
    }
}

impl DebugConsole {
    pub(crate) fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let input = cx.new(|cx| {
            InputState::new(window, cx).placeholder("Evaluate an expression in the paused frame")
        });
        let events = cx.subscribe_in(&input, window, |this, _, event: &InputEvent, window, cx| {
            if matches!(event, InputEvent::PressEnter { .. }) {
                this.submit(window, cx);
            }
        });
        let filter = cx.new(|cx| InputState::new(window, cx).placeholder("Filter"));
        let filter_events =
            cx.subscribe_in(&filter, window, |this, _, event: &InputEvent, _, cx| {
                if matches!(event, InputEvent::Change) {
                    this.show_lines(cx);
                }
            });
        // Follows the end of what is printed until it is scrolled away from, and again once it is
        // scrolled back.
        let list = ListState::new(0, ListAlignment::Top, px(OVERDRAW));
        list.set_follow_mode(FollowMode::Tail);
        Self {
            lines: Transcript::default(),
            traffic: VecDeque::new(),
            page: Page::Console,
            input,
            history: Vec::new(),
            list,
            listed: Listed {
                page: Page::Console,
                filtering: false,
                dropped: 0,
            },
            matches: Matches::default(),
            traffic_dropped: 0,
            filter,
            problem_count: 0,
            maximized: false,
            room: Rc::new(Cell::new(ROOM_UNKNOWN)),
            _input_events: events,
            _filter_events: filter_events,
        }
    }

    /// Prints `text`, which may be several lines, as `tone`.
    pub(crate) fn print(&mut self, text: &str, tone: Tone, cx: &mut Context<Self>) {
        self.lines.push(text, tone);
        self.show_lines(cx);
    }

    /// Prints a piece of what the program writes, which may end in the middle of a line.
    pub(crate) fn write(&mut self, text: &str, tone: Tone, cx: &mut Context<Self>) {
        self.lines.write(text, tone);
        self.show_lines(cx);
    }

    /// Notes one line of the protocol traffic.
    pub(crate) fn log_traffic(&mut self, direction: Direction, text: &str, cx: &mut Context<Self>) {
        let arrow = match direction {
            Direction::Sent => "\u{2192}",
            Direction::Received => "\u{2190}",
            Direction::AdapterError => "!",
        };
        if self.traffic.len() == MAX_TRAFFIC {
            self.traffic.pop_front();
            self.traffic_dropped += 1;
        }
        self.traffic.push_back(format!("{arrow} {text}"));
        if self.page == Page::Protocol {
            self.show_lines(cx);
        }
    }

    /// Empties both pages, for a session that begins: what the one before printed is
    /// not about it.
    pub(crate) fn start_afresh(&mut self, cx: &mut Context<Self>) {
        self.lines.clear();
        self.clear_traffic();
        self.show_lines(cx);
    }

    pub(crate) fn clear(&mut self, cx: &mut Context<Self>) {
        match self.page {
            Page::Console => self.lines.clear(),
            Page::Protocol => self.clear_traffic(),
        }
        self.show_lines(cx);
    }

    /// Whether the panel fills the body, which the header's button shows.
    pub(crate) fn set_maximized(&mut self, maximized: bool, cx: &mut Context<Self>) {
        if self.maximized != maximized {
            self.maximized = maximized;
            cx.notify();
        }
    }

    /// The number shown on the Problems tab.
    pub(crate) fn set_problem_count(&mut self, count: usize, cx: &mut Context<Self>) {
        if self.problem_count != count {
            self.problem_count = count;
            cx.notify();
        }
    }

    /// How many lines the page has, whatever the filter.
    fn total(&self) -> usize {
        match self.page {
            Page::Console => self.lines.len(),
            Page::Protocol => self.traffic.len(),
        }
    }

    /// How many lines of the page went from its start.
    fn dropped(&self) -> usize {
        match self.page {
            Page::Console => self.lines.dropped,
            Page::Protocol => self.traffic_dropped,
        }
    }

    fn clear_traffic(&mut self) {
        self.traffic_dropped += self.traffic.len();
        self.traffic.clear();
    }

    /// Takes the lines of the page as they are now: the list is told what changed, which is only
    /// the end of it while the lines are all shown, or those that have the text of the filter,
    /// and only more came.
    fn show_lines(&mut self, cx: &mut Context<Self>) {
        let wanted = self.filter.read(cx).value().trim().to_lowercase();
        let now = Listed {
            page: self.page,
            filtering: !wanted.is_empty(),
            dropped: self.lines.dropped,
        };
        let before = self.list.item_count();
        if now.filtering {
            self.follow_matches(&wanted, before);
        } else {
            self.matches.clear();
            let count = self.total();
            if let Change::Follow { gone } = change_of(self.listed, now, (before, count)) {
                // The oldest lines went, the last line may have grown, and the ones after it are new.
                // Lines of a program that prints without end come this way thousands of times a
                // second, each of which would otherwise measure the list again.
                self.list.splice(0..gone, 0);
                let kept = before - gone;
                if kept > 0 {
                    self.list.remeasure_items(kept - 1..kept);
                }
                self.list.splice(kept..kept, count - kept);
            } else {
                self.list.reset(count);
                // A page or a filter that is new is read from its end, as it comes.
                self.list.set_follow_mode(FollowMode::Tail);
            }
        }
        self.listed = now;
        cx.notify();
    }

    /// Brings the list, which has `before` lines, to the lines that have the text `wanted`:
    /// only the lines that came are read, and the list follows them as long as it showed
    /// the same filter.
    fn follow_matches(&mut self, wanted: &str, before: usize) {
        let known = self.matches.len();
        let (page, dropped, total) = (self.page, self.dropped(), self.total());
        let (lines, traffic) = (&self.lines, &self.traffic);
        let found = self.matches.update((page, wanted), (dropped, total), |at| {
            text_at(lines, traffic, page, at)
        });
        match found {
            Found::Followed {
                gone,
                replaced,
                added,
            } if self.listed.filtering && before == known => {
                self.list.splice(0..gone, 0);
                let kept = before - gone;
                self.list.splice(kept - replaced..kept, added);
            }
            _ => {
                self.list.reset(self.matches.len());
                // A page or a filter that is new is read from its end, as it comes.
                self.list.set_follow_mode(FollowMode::Tail);
            }
        }
    }

    fn show(&mut self, page: Page, cx: &mut Context<Self>) {
        self.page = page;
        self.show_lines(cx);
    }

    fn submit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.input.read(cx).value().trim().to_owned();
        if text.is_empty() {
            return;
        }
        self.input
            .update(cx, |input, cx| input.set_value("", window, cx));
        self.print(&text, Tone::Input, cx);
        self.history.retain(|known| *known != text);
        self.history.push(text.clone());
        cx.emit(ConsoleEvent::Evaluate(text));
    }

    fn tone_color(tone: Tone, theme: &Theme) -> Hsla {
        match tone {
            Tone::Output | Tone::Input => theme.foreground,
            Tone::Error | Tone::Failure => theme.danger,
            Tone::Note => theme.muted_foreground,
            Tone::Result => theme.info,
        }
    }

    /// The line `at` of the list: wrapped, as long as it is, in the color of what it is.
    fn render_line(&self, at: usize, theme: &Theme) -> AnyElement {
        let at = if self.listed.filtering {
            let Some(number) = self.matches.number(at) else {
                return div().into_any_element();
            };
            number - self.dropped()
        } else {
            at
        };
        let (text, color, mark) = match self.page {
            Page::Console => {
                let Some(line) = self.lines.get(at) else {
                    return div().into_any_element();
                };
                let mark = match line.tone {
                    Tone::Input => Some(IconName::ChevronRight),
                    Tone::Result => Some(IconName::ArrowLeft),
                    _ => None,
                };
                (line.text.clone(), Self::tone_color(line.tone, theme), mark)
            }
            Page::Protocol => {
                let Some(text) = self.traffic.get(at) else {
                    return div().into_any_element();
                };
                let color = if text.starts_with('\u{2192}') {
                    theme.primary
                } else {
                    theme.muted_foreground
                };
                (text.clone(), color, None)
            }
        };
        h_flex()
            .w_full()
            .min_h(zoomed(LINE_HEIGHT))
            .px_3()
            .py(zoomed(1.0))
            .gap_1p5()
            .items_start()
            .font_family(theme.mono_font_family.clone())
            .text_size(zoomed(12.0))
            .line_height(zoomed(LINE_HEIGHT - 2.0))
            .text_color(color)
            .child(
                div()
                    .flex_none()
                    .w(zoomed(12.0))
                    .h(zoomed(LINE_HEIGHT - 2.0))
                    .flex()
                    .items_center()
                    .children(
                        mark.map(|icon| Icon::new(icon).with_size(zoomed(12.0)).text_color(color)),
                    ),
            )
            .child(div().min_w_0().flex_1().whitespace_normal().child(text))
            .into_any_element()
    }

    /// Measures the row beside the tabs as it is drawn, and draws again when its width has
    /// changed, as what fits in it depends on that.
    fn measure_room(&self, cx: &Context<Self>) -> impl IntoElement + use<> {
        let (room, view) = (Rc::clone(&self.room), cx.entity().downgrade());
        canvas(
            |_, _, _| (),
            move |bounds, (), _, cx| {
                let now = unscale(bounds.size.width.as_f32());
                if (room.get() - now).abs() > 0.5 {
                    room.set(now);
                    let view = view.clone();
                    cx.defer(move |cx| {
                        let _ = view.update(cx, |_, cx| cx.notify());
                    });
                }
            },
        )
        .absolute()
        .size_full()
    }

    /// The tabs of the panel, and the buttons of the console.
    fn render_header(&self, cx: &mut Context<Self>) -> AnyElement {
        let protocol = self.page == Page::Protocol;
        let filtering = self.listed.filtering;
        let shown = Extras::within(self.room.get(), filtering);
        let extra = h_flex()
            .relative()
            .w_full()
            .justify_end()
            .gap_0p5()
            .items_center()
            .when_some(shown.filter, |row, width| {
                row.child(
                    div().w(zoomed(width)).mr_1().child(
                        SearchField::new("console-filter", &self.filter)
                            .size(FieldSize::Small)
                            .w_full(),
                    ),
                )
            })
            .when(shown.mark, |row| row.child(self.filter_mark(cx)))
            .when(shown.protocol, |row| {
                row.child(
                    IconButton::new("console-protocol", IconName::Server)
                        .size(FieldSize::Small)
                        .toggled(protocol)
                        .tooltip(if protocol {
                            "Show the Console"
                        } else {
                            "Show the Protocol Traffic"
                        })
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.show(
                                if protocol {
                                    Page::Console
                                } else {
                                    Page::Protocol
                                },
                                cx,
                            );
                        })),
                )
            })
            .when(shown.clear, |row| {
                row.child(
                    IconButton::new("console-clear", IconName::Eraser)
                        .size(FieldSize::Small)
                        .tooltip("Clear")
                        .on_click(cx.listener(|this, _, _, cx| this.clear(cx))),
                )
            })
            .child(self.measure_room(cx))
            .into_any_element();
        bottom_tabs::header(bottom_tabs::Tab::DebugConsole, self.problem_count)
            .extra(extra, Extras::reserve(filtering))
            .maximized(self.maximized)
            .into_any_element()
    }

    /// The button that stands for the filter while its field has no room: it reads as on, with a
    /// dot, says what the lines are filtered by, and clears the filter, so that no line is left
    /// out without a sign of it.
    fn filter_mark(&self, cx: &Context<Self>) -> impl IntoElement + use<> {
        let theme = cx.theme();
        let wanted = self.filter.read(cx).value().trim().to_owned();
        div()
            .relative()
            .flex_none()
            .child(
                IconButton::new("console-filter-mark", IconName::ListFilter)
                    .size(FieldSize::Small)
                    .toggled(true)
                    .tooltip(format!(
                        "Showing lines with \u{201c}{wanted}\u{201d}. Clear the filter."
                    ))
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.filter
                            .update(cx, |filter, cx| filter.set_value("", window, cx));
                        this.show_lines(cx);
                    })),
            )
            .child(
                div()
                    .absolute()
                    .top(zoomed(4.0))
                    .right(zoomed(4.0))
                    .size(zoomed(6.0))
                    .rounded_full()
                    .bg(theme.primary),
            )
    }
}

impl Render for DebugConsole {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let count = self.list.item_count();
        let body: AnyElement = if count == 0 {
            let text = match (self.page, self.listed.filtering) {
                (_, true) => "No line has this text.",
                (Page::Console, false) => {
                    "The output of the program and the expressions you evaluate show here."
                }
                (Page::Protocol, false) => {
                    "The messages between Vireo and the debug adapter show here."
                }
            };
            div()
                .p_3()
                .text_color(theme.muted_foreground)
                .child(text)
                .into_any_element()
        } else {
            let (colors, console) = (theme.clone(), cx.weak_entity());
            scrolled(
                list(self.list.clone(), move |at, _, cx| {
                    console
                        .read_with(cx, |this, _| this.render_line(at, &colors))
                        .unwrap_or_else(|_| div().into_any_element())
                })
                .size_full()
                .scroll_gutter(),
                &self.list,
            )
            .into_any_element()
        };
        v_flex()
            .size_full()
            .bg(theme.background)
            .text_size(zoomed(12.5))
            .child(self.render_header(cx))
            .child(div().flex_1().min_h_0().py_1().child(body))
            .when(self.page == Page::Console, |el| {
                el.child(
                    h_flex()
                        .flex_none()
                        .px_2()
                        .py_1()
                        .gap_1p5()
                        .items_center()
                        .border_t_1()
                        .border_color(theme.border)
                        .child(
                            Icon::new(IconName::ChevronRight)
                                .with_size(zoomed(14.0))
                                .text_color(theme.muted_foreground),
                        )
                        .child(
                            div().flex_1().child(
                                TextField::new("debug-console-input", &self.input)
                                    .size(FieldSize::Small)
                                    .bare(true),
                            ),
                        ),
                )
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn texts(transcript: &Transcript) -> Vec<String> {
        (0..transcript.len())
            .filter_map(|at| transcript.get(at))
            .map(|line| line.text.clone())
            .collect()
    }

    #[test]
    fn output_that_arrives_in_pieces_is_put_back_into_lines() {
        let mut transcript = Transcript::default();

        // How `debugpy` sends `print("starting")` and the lines after it.
        transcript.write("starting", Tone::Output);
        transcript.write("\nloop 0\nloop 1\n", Tone::Output);
        transcript.write("bg tick", Tone::Output);
        transcript.write(" 0", Tone::Output);
        transcript.write("\n", Tone::Output);

        assert_eq!(
            texts(&transcript),
            ["starting", "loop 0", "loop 1", "bg tick 0"]
        );
    }

    #[test]
    fn a_line_stays_open_for_the_same_kind_of_output_only() {
        let mut transcript = Transcript::default();

        transcript.write("out", Tone::Output);
        transcript.write("err", Tone::Error);
        transcript.push("The program exited.", Tone::Note);
        transcript.write("more", Tone::Output);

        assert_eq!(
            texts(&transcript),
            ["out", "err", "The program exited.", "more"]
        );
    }

    #[test]
    fn a_logpoint_does_not_cut_a_line_the_program_is_in_the_middle_of() {
        let mut transcript = Transcript::default();

        transcript.write("loop", Tone::Output);
        transcript.push("loop 1\r\n", Tone::Output);
        transcript.write(" 1\n", Tone::Output);

        assert_eq!(texts(&transcript), ["loop 1", "loop 1"]);
    }

    #[test]
    fn blank_lines_the_program_prints_are_kept() {
        let mut transcript = Transcript::default();

        transcript.write("a\n\nb\n", Tone::Output);
        transcript.write("", Tone::Output);

        assert_eq!(texts(&transcript), ["a", "", "b"]);
    }

    #[test]
    fn colors_are_taken_out_and_carriage_returns_ended_lines_are_trimmed() {
        let mut transcript = Transcript::default();

        transcript.write("\u{1b}[31mred\u{1b}[0m text\r\n", Tone::Error);

        assert_eq!(texts(&transcript), ["red text"]);
    }

    fn listed(dropped: usize) -> Listed {
        Listed {
            page: Page::Console,
            filtering: false,
            dropped,
        }
    }

    #[test]
    fn a_console_that_only_gained_lines_is_followed_even_while_it_drops_the_oldest() {
        // More lines at the end.
        assert_eq!(
            change_of(listed(0), listed(0), (10, 12)),
            Change::Follow { gone: 0 }
        );
        // At the limit, each line that comes pushes the oldest out.
        assert_eq!(
            change_of(listed(40), listed(43), (5000, 5000)),
            Change::Follow { gone: 3 }
        );
        // Nothing new at all.
        assert_eq!(
            change_of(listed(0), listed(0), (5, 5)),
            Change::Follow { gone: 0 }
        );
    }

    #[test]
    fn anything_else_starts_the_list_over() {
        // Lines went that the list does not have, as when the console was cleared and filled.
        assert_eq!(change_of(listed(0), listed(30), (10, 5)), Change::Reset);
        // Fewer lines than are left of the old ones.
        assert_eq!(change_of(listed(0), listed(0), (10, 4)), Change::Reset);
        let filtering = Listed {
            filtering: true,
            ..listed(0)
        };
        assert_eq!(change_of(listed(0), filtering, (10, 4)), Change::Reset);
        assert_eq!(change_of(filtering, filtering, (4, 5)), Change::Reset);
        let protocol = Listed {
            page: Page::Protocol,
            ..listed(0)
        };
        assert_eq!(change_of(protocol, protocol, (4, 5)), Change::Reset);
        // The count that went never goes back.
        assert_eq!(change_of(listed(9), listed(3), (10, 10)), Change::Reset);
    }

    /// The numbers of the lines that have `wanted`, found by reading every line.
    fn found_by_reading_all(transcript: &Transcript, wanted: &str) -> Vec<usize> {
        (0..transcript.len())
            .filter(|at| {
                transcript
                    .get(*at)
                    .is_some_and(|line| line.text.to_lowercase().contains(wanted))
            })
            .map(|at| transcript.dropped + at)
            .collect()
    }

    #[test]
    fn matches_that_follow_a_console_are_those_of_reading_every_line_each_time() {
        let mut transcript = Transcript::default();
        let mut matches = Matches::default();
        let mut state = 7_u64;
        let mut next = move |bound: u64| {
            state = state
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            (state >> 33) % bound
        };
        let mut list_len = 0_usize;
        for step in 0..30_000 {
            let word =
                ["alpha", "Beta", "gamma", "al", "pha"][usize::try_from(next(5)).unwrap_or(0)];
            match next(40) {
                0 => transcript.clear(),
                1 => transcript.push(
                    &format!(
                        "{word}
{word} two"
                    ),
                    Tone::Output,
                ),
                2 => transcript.push(&format!("{word} typed"), Tone::Input),
                3 => transcript.write(
                    "
",
                    Tone::Output,
                ),
                _ => transcript.write(&format!("{word} {step}"), Tone::Output),
            }
            let found = matches.update(
                (Page::Console, "alpha"),
                (transcript.dropped, transcript.len()),
                |at| transcript.get(at).map(|line| line.text.as_str()),
            );
            // The list a view keeps in step with the matches, as `follow_matches` does.
            list_len = match found {
                Found::Anew => matches.len(),
                Found::Followed {
                    gone,
                    replaced,
                    added,
                } => list_len - gone - replaced + added,
            };
            assert_eq!(
                list_len,
                matches.len(),
                "step {step} {found:?} {:?} {:?}",
                matches.found,
                texts(&transcript)
            );
            assert_eq!(
                matches.found.iter().copied().collect::<Vec<_>>(),
                found_by_reading_all(&transcript, "alpha"),
                "step {step}"
            );
        }
        assert!(transcript.dropped > 0, "the console never filled up");
    }

    #[test]
    fn a_new_filter_or_page_is_read_from_the_start() {
        let mut transcript = Transcript::default();
        transcript.write(
            "one
two
three
",
            Tone::Output,
        );
        let text = |at: usize| transcript.get(at).map(|line| line.text.as_str());
        let mut matches = Matches::default();

        assert_eq!(
            matches.update((Page::Console, "t"), (0, 3), text),
            Found::Anew
        );
        assert_eq!(matches.len(), 2);
        assert_eq!(
            matches.update((Page::Console, "e"), (0, 3), text),
            Found::Anew
        );
        assert_eq!(matches.len(), 2);
        assert_eq!(
            matches.update((Page::Protocol, "e"), (0, 3), text),
            Found::Anew
        );
        assert_eq!(
            matches.update((Page::Protocol, "e"), (0, 3), text),
            Found::Followed {
                gone: 0,
                replaced: 1,
                added: 1
            }
        );
    }

    #[test]
    fn a_console_at_its_limit_reads_only_the_line_that_came() {
        let mut transcript = Transcript::default();
        for number in 0..MAX_LINES + 10 {
            transcript.write(
                &format!(
                    "line {number}
"
                ),
                Tone::Output,
            );
        }
        let mut matches = Matches::default();
        let reads = Cell::new(0_usize);
        let read = |transcript: &Transcript, matches: &mut Matches| {
            reads.set(0);
            matches.update(
                (Page::Console, "line"),
                (transcript.dropped, transcript.len()),
                |at| {
                    reads.set(reads.get() + 1);
                    transcript.get(at).map(|line| line.text.as_str())
                },
            )
        };
        assert_eq!(read(&transcript, &mut matches), Found::Anew);
        assert_eq!(reads.get(), transcript.len());

        transcript.write(
            "line more
",
            Tone::Output,
        );
        let found = read(&transcript, &mut matches);

        // The last line read before, which may have grown, and the one that came.
        assert_eq!(reads.get(), 2);
        assert_eq!(
            found,
            Found::Followed {
                gone: 1,
                replaced: 1,
                added: 2
            }
        );
        assert_eq!(matches.len(), transcript.len());
    }
}
