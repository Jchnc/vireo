//! The page that lists every extension with what it does while it runs: how it stands, what
//! started it, how often and how long its script ran, the memory it holds, what it has
//! registered, and the last minute of its call time as a small chart. A row opens to the errors
//! it raised and a profile that counts calls by function.
//!
//! The page reads the counters the extensions' own threads keep once a second, and only draws
//! again when they changed; it runs nothing of the extensions.

use std::cmp::Ordering;
use std::time::{Duration, Instant};

use vireo_extensions::{Activity, FunctionCost, Holdings, RecentError};
use vireo_ui::form::{Button, ButtonKind, IconButton};
use vireo_ui::gpui::assets::IconName;
use vireo_ui::gpui::component::{ActiveTheme as _, Icon, h_flex, v_flex};
use vireo_ui::gpui::prelude::FluentBuilder as _;
use vireo_ui::gpui::{
    AnyElement, App, Context, EventEmitter, FocusHandle, Focusable, FontWeight, Hsla,
    InteractiveElement as _, IntoElement, ParentElement as _, Render, ScrollHandle, SharedString,
    StatefulInteractiveElement as _, Styled as _, Task, Window, div,
};
use vireo_ui::scrolled;
use vireo_ui::tip::Tipped;
use vireo_ui::zoom::{crisp, zoomed};

use crate::extensions::catalog::State;
use crate::extensions::details::{duration_text, size_text};
use crate::extensions::{self, MonitorRow};

/// How often the page reads the counters.
const REFRESH: Duration = Duration::from_secs(1);

/// How long "Profile" counts calls for.
const PROFILE_FOR: Duration = Duration::from_secs(10);

/// Widest the page is drawn.
const MAX_WIDTH: f32 = 1040.0;

/// Widths of the columns beside the name, which takes what is left.
const STATE_WIDTH: f32 = 92.0;
const CALLS_WIDTH: f32 = 56.0;
const TIME_WIDTH: f32 = 96.0;
const MEMORY_WIDTH: f32 = 72.0;
const HOLDS_WIDTH: f32 = 104.0;
const TREND_WIDTH: f32 = 96.0;
const ACTIONS_WIDTH: f32 = 92.0;
const GAP: f32 = 12.0;

/// Height of the chart of a row and of the bars in it.
const TREND_HEIGHT: f32 = 20.0;

/// What the page asks of the window. Keys are those of [`MonitorRow::key`].
pub(crate) enum MonitorEvent {
    /// Start the extension over from what is on disk.
    Restart(String),
    /// Switch the extension on or off.
    Toggle(String),
    /// Show the extension's page.
    OpenDetails(String),
}

impl EventEmitter<MonitorEvent> for ExtensionMonitor {}

/// What the rows can be ordered by.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Sort {
    Name,
    State,
    Calls,
    Time,
    Memory,
}

/// The count of a profile that is running, or the last one that ended.
enum Profiling {
    Running {
        id: String,
        since: Instant,
    },
    Done {
        id: String,
        costs: Vec<FunctionCost>,
    },
}

pub(crate) struct ExtensionMonitor {
    rows: Vec<MonitorRow>,
    sort: Sort,
    descending: bool,
    /// The key of the row that is open.
    open: Option<String>,
    profiling: Option<Profiling>,
    scroll: ScrollHandle,
    focus: FocusHandle,
    /// Reads the counters while the page is open.
    watch: Task<()>,
}

impl Focusable for ExtensionMonitor {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl ExtensionMonitor {
    pub(crate) fn new(cx: &mut Context<Self>) -> Self {
        let mut monitor = Self {
            rows: extensions::monitor_rows(cx),
            sort: Sort::State,
            descending: false,
            open: None,
            profiling: None,
            scroll: ScrollHandle::new(),
            focus: cx.focus_handle(),
            watch: Task::ready(()),
        };
        monitor.watch(cx);
        monitor
    }

    /// Reads the counters once a second, and draws only what changed.
    fn watch(&mut self, cx: &mut Context<Self>) {
        self.watch = cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(REFRESH).await;
                if this.update(cx, Self::refresh).is_err() {
                    break;
                }
            }
        });
    }

    /// Reads the rows again, and ends the profile when its time is up.
    pub(crate) fn refresh(&mut self, cx: &mut Context<Self>) {
        let rows = extensions::monitor_rows(cx);
        let mut changed = rows != self.rows;
        self.rows = rows;
        if let Some(Profiling::Running { id, since }) = &self.profiling {
            // The countdown on the button moves every second.
            changed = true;
            if since.elapsed() >= PROFILE_FOR {
                let costs = extensions::end_capture(id, cx);
                self.profiling = Some(Profiling::Done {
                    id: id.clone(),
                    costs,
                });
            }
        }
        if changed {
            cx.notify();
        }
    }

    fn sort_by(&mut self, sort: Sort, cx: &mut Context<Self>) {
        if self.sort == sort {
            self.descending = !self.descending;
        } else {
            self.sort = sort;
            // Numbers start with the biggest, names with the first.
            self.descending = !matches!(sort, Sort::Name | Sort::State);
        }
        cx.notify();
    }

    fn toggle_open(&mut self, key: &str, cx: &mut Context<Self>) {
        self.open = (self.open.as_deref() != Some(key)).then(|| key.to_owned());
        cx.notify();
    }

    /// Counts the calls of the extension by function for [`PROFILE_FOR`].
    fn start_profile(&mut self, id: &str, cx: &mut Context<Self>) {
        if let Some(Profiling::Running { id: running, .. }) = &self.profiling {
            extensions::end_capture(running, cx);
        }
        extensions::begin_capture(id, cx);
        self.profiling = Some(Profiling::Running {
            id: id.to_owned(),
            since: Instant::now(),
        });
        cx.notify();
    }

    /// The rows in the order the page is sorted by.
    fn ordered(&self) -> Vec<&MonitorRow> {
        let mut rows: Vec<&MonitorRow> = self.rows.iter().collect();
        rows.sort_by(|a, b| {
            let order = compare(self.sort, a, b);
            let order = if self.descending {
                order.reverse()
            } else {
                order
            };
            order.then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
        });
        rows
    }
}

/// How two rows are ordered by `sort`, from the smallest.
fn compare(sort: Sort, a: &MonitorRow, b: &MonitorRow) -> Ordering {
    let profile = |row: &MonitorRow| row.activity.as_ref().map(|activity| activity.profile);
    match sort {
        Sort::Name => a.name.to_lowercase().cmp(&b.name.to_lowercase()),
        Sort::State => rank(a).cmp(&rank(b)),
        Sort::Calls => profile(a)
            .map(|p| p.calls)
            .cmp(&profile(b).map(|p| p.calls)),
        Sort::Time => profile(a)
            .map(|p| p.total)
            .cmp(&profile(b).map(|p| p.total)),
        Sort::Memory => profile(a)
            .map(|p| p.memory_bytes)
            .cmp(&profile(b).map(|p| p.memory_bytes)),
    }
}

/// Where a row stands among the others when ordered by state: what needs a look comes first,
/// then what runs, then what waits, then what is off.
fn rank(row: &MonitorRow) -> u8 {
    match &row.state {
        State::Failed(_) => 0,
        State::Active if row.slow => 1,
        State::Active => 2,
        State::Idle => 3,
        State::Disabled => 4,
    }
}

/// The heights of the bars of a chart as fractions of its height, the tallest one being whole.
/// A second without calls is `0.0`; the tiniest second is still visible.
fn bar_heights(history: &[Duration]) -> Vec<f32> {
    let tallest = history.iter().max().copied().unwrap_or_default();
    history
        .iter()
        .map(|second| {
            if second.is_zero() || tallest.is_zero() {
                0.0
            } else {
                (second.as_secs_f32() / tallest.as_secs_f32()).max(0.08)
            }
        })
        .collect()
}

/// What started an extension, in words.
fn reason_text(reason: &str) -> String {
    if reason.is_empty() {
        return "Started by Vireo".to_owned();
    }
    match reason.split_once(':') {
        Some(("onCommand", id)) => format!("Command {id}"),
        Some(("onLanguage", language)) => format!("{language} file opened"),
        Some(("onView", id)) => format!("View {id}"),
        Some(("onDebug", kind)) => format!("Debugging {kind}"),
        _ => match reason {
            "onStartup" => "Vireo started".to_owned(),
            "onSave" => "First file saved".to_owned(),
            "onTests" => "Testing view".to_owned(),
            other => other.to_owned(),
        },
    }
}

/// The word and the color a state is told by.
fn state_word(row: &MonitorRow, theme: &vireo_ui::gpui::component::Theme) -> (&'static str, Hsla) {
    match &row.state {
        State::Active if row.slow => ("Slow", theme.warning),
        State::Active => ("Running", theme.success),
        State::Idle => ("Waiting", theme.muted_foreground),
        State::Disabled => ("Off", theme.muted_foreground),
        State::Failed(_) => ("Failed", theme.danger),
    }
}

/// How long ago something was, briefly.
fn ago_text(ago: Duration) -> String {
    let seconds = ago.as_secs();
    match seconds {
        0..=1 => "just now".to_owned(),
        2..=59 => format!("{seconds} s ago"),
        60..=3599 => format!("{} min ago", seconds / 60),
        _ => format!("{} h ago", seconds / 3600),
    }
}

impl ExtensionMonitor {
    fn header_cell(
        &self,
        id: &'static str,
        title: &'static str,
        sort: Option<Sort>,
        right: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = cx.theme();
        let active = sort.is_some_and(|sort| sort == self.sort);
        let color = if active {
            theme.foreground
        } else {
            theme.muted_foreground
        };
        let arrow = active.then(|| {
            Icon::new(if self.descending {
                IconName::ChevronDown
            } else {
                IconName::ChevronUp
            })
            .size(zoomed(12.0))
            .text_color(color)
        });
        let cell = h_flex()
            .id(id)
            .gap_0p5()
            .items_center()
            .when(right, vireo_ui::gpui::Styled::justify_end)
            .text_size(zoomed(11.5))
            .font_weight(FontWeight::MEDIUM)
            .text_color(color)
            .child(title)
            .children(arrow);
        match sort {
            Some(sort) => cell
                .cursor_pointer()
                .hover(|cell| cell.text_color(theme.foreground))
                .on_click(cx.listener(move |this, _, _, cx| this.sort_by(sort, cx)))
                .into_any_element(),
            None => cell.into_any_element(),
        }
    }

    fn render_header(&self, cx: &mut Context<Self>) -> AnyElement {
        let cells = [
            (
                self.header_cell("monitor-name", "Extension", Some(Sort::Name), false, cx),
                None,
            ),
            (
                self.header_cell("monitor-state", "State", Some(Sort::State), false, cx),
                Some(STATE_WIDTH),
            ),
            (
                self.header_cell("monitor-calls", "Calls", Some(Sort::Calls), true, cx),
                Some(CALLS_WIDTH),
            ),
            (
                self.header_cell("monitor-time", "Time", Some(Sort::Time), true, cx),
                Some(TIME_WIDTH),
            ),
            (
                self.header_cell("monitor-memory", "Memory", Some(Sort::Memory), true, cx),
                Some(MEMORY_WIDTH),
            ),
            (
                self.header_cell("monitor-holds", "Holds", None, false, cx),
                Some(HOLDS_WIDTH),
            ),
            (
                self.header_cell("monitor-trend", "Last minute", None, false, cx),
                Some(TREND_WIDTH),
            ),
            (div().into_any_element(), Some(ACTIONS_WIDTH)),
        ];
        columns(cells)
            .px_3()
            .py_1p5()
            .border_b(crisp(1.0))
            .border_color(cx.theme().border)
            .into_any_element()
    }

    fn render_row(&self, at: usize, row: &MonitorRow, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let open = self.open.as_deref() == Some(row.key.as_str());
        let (word, tone) = state_word(row, &theme);
        let dimmed = matches!(row.state, State::Disabled);
        let activity = row.activity.as_ref();
        let name_color = if dimmed {
            theme.muted_foreground
        } else {
            theme.foreground
        };
        let key = row.key.clone();
        let line = columns([
            (name_cell(row, activity, name_color, &theme), None),
            (state_cell(word, tone), Some(STATE_WIDTH)),
            (
                number_cell(activity.map(|a| a.profile.calls.to_string()), &theme),
                Some(CALLS_WIDTH),
            ),
            (time_cell(activity, &theme), Some(TIME_WIDTH)),
            (
                number_cell(activity.map(|a| size_text(a.profile.memory_bytes)), &theme),
                Some(MEMORY_WIDTH),
            ),
            (holds_cell(at, activity, &theme), Some(HOLDS_WIDTH)),
            (trend_cell(activity, tone, &theme), Some(TREND_WIDTH)),
            (Self::action_cell(at, row, cx), Some(ACTIONS_WIDTH)),
        ])
        .px_3()
        .py_2()
        .min_h(zoomed(48.0));
        let head = div()
            .id(("monitor-row", at))
            .cursor_pointer()
            .bg(if open {
                theme.list_active
            } else {
                Hsla::transparent_black()
            })
            .hover(|row| {
                row.bg(if open {
                    theme.list_active
                } else {
                    theme.list_hover
                })
            })
            .on_click(cx.listener(move |this, _, _, cx| this.toggle_open(&key, cx)))
            .child(line);
        v_flex()
            .child(head)
            .when(open, |rows| rows.child(self.render_detail(row, cx)))
            .into_any_element()
    }

    /// The buttons that start an extension over, switch it and show its page.
    fn action_cell(at: usize, row: &MonitorRow, cx: &mut Context<Self>) -> AnyElement {
        let emit = |event: fn(String) -> MonitorEvent| {
            let key = row.key.clone();
            cx.listener(move |_, _, _, cx| cx.emit(event(key.clone())))
        };
        h_flex()
            .gap_0p5()
            .justify_end()
            .when(row.loaded, |cell| {
                cell.child(
                    IconButton::new(("monitor-restart", at), IconName::RotateCw)
                        .tooltip("Restart")
                        .on_click(emit(MonitorEvent::Restart)),
                )
                .child(
                    IconButton::new(
                        ("monitor-toggle", at),
                        if row.enabled {
                            IconName::PowerOff
                        } else {
                            IconName::Power
                        },
                    )
                    .tooltip(if row.enabled { "Disable" } else { "Enable" })
                    .on_click(emit(MonitorEvent::Toggle)),
                )
            })
            .child(
                IconButton::new(("monitor-details", at), IconName::Info)
                    .tooltip("Open details")
                    .on_click(emit(MonitorEvent::OpenDetails)),
            )
            .into_any_element()
    }

    /// Under an open row: what the extension failed with, and the profile.
    fn render_detail(&self, row: &MonitorRow, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let mut sections: Vec<AnyElement> = Vec::new();
        if let State::Failed(reason) = &row.state {
            sections.push(failure_section(reason, &theme));
        }
        match row.activity.as_ref() {
            Some(activity) => {
                if !activity.errors.is_empty() {
                    sections.push(errors_section(&activity.errors, &theme));
                }
                sections.push(self.profile_section(row, activity, cx));
            }
            None => sections.push(note(
                if row.enabled {
                    "It has not started yet. It starts when what it waits for happens, so it costs nothing until then."
                } else {
                    "It is switched off, so it costs nothing."
                },
                &theme,
            )),
        }
        v_flex()
            .gap_4()
            .px_3()
            .pb_4()
            .pt_1()
            .pl(zoomed(40.0))
            .bg(theme.list_active.opacity(0.35))
            .children(sections)
            .into_any_element()
    }

    fn profile_section(
        &self,
        row: &MonitorRow,
        activity: &Activity,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = cx.theme().clone();
        let id = row.id.clone();
        let running = match &self.profiling {
            Some(Profiling::Running { id: running, since }) if *running == row.id => {
                Some(PROFILE_FOR.saturating_sub(since.elapsed()).as_secs() + 1)
            }
            _ => None,
        };
        let busy = running.is_some();
        let label = match running {
            Some(left) => format!("Profiling… {left} s"),
            None => "Profile for 10 s".to_owned(),
        };
        let button = Button::new(("monitor-profile", row.key.len()), label)
            .kind(ButtonKind::Secondary)
            .icon(IconName::Timer)
            .busy(busy)
            .on_click(cx.listener(move |this, _, _, cx| this.start_profile(&id, cx)));
        let result = match &self.profiling {
            Some(Profiling::Done { id, costs }) if *id == row.id => Some(costs),
            _ => None,
        };
        let holds = holds_text(&activity.holds);
        v_flex()
            .gap_2()
            .child(section_title("Profile", &theme))
            .child(
                h_flex().gap_3().items_center().child(button).child(
                    div()
                        .text_size(zoomed(12.5))
                        .text_color(theme.muted_foreground)
                        .child(SharedString::from(match (running, result) {
                            (Some(_), _) => {
                                "Counting the calls of every function. Use the extension now."
                                    .to_owned()
                            }
                            (None, Some(costs)) if costs.is_empty() => {
                                "It was not called in these 10 seconds.".to_owned()
                            }
                            (None, Some(_)) => "The last 10 seconds, by function.".to_owned(),
                            (None, None) => {
                                "Counts its calls by function for 10 seconds.".to_owned()
                            }
                        })),
                ),
            )
            .children(
                result
                    .filter(|costs| !costs.is_empty())
                    .map(|costs| cost_table(costs, &theme)),
            )
            .children(holds.map(|text| {
                div()
                    .text_size(zoomed(12.5))
                    .text_color(theme.muted_foreground)
                    .child(SharedString::from(text))
            }))
            .into_any_element()
    }

    fn render_summary(&self, cx: &App) -> AnyElement {
        let theme = cx.theme();
        let running = self
            .rows
            .iter()
            .filter(|row| row.activity.is_some())
            .count();
        let memory: usize = self
            .rows
            .iter()
            .filter_map(|row| row.activity.as_ref())
            .map(|activity| activity.profile.memory_bytes)
            .sum();
        let slow = self.rows.iter().filter(|row| row.slow).count();
        let mut parts = vec![
            format!("{running} running"),
            format!("{} in all", self.rows.len()),
            format!("{} of memory", size_text(memory)),
        ];
        if slow > 0 {
            parts.push(format!("{slow} slow"));
        }
        div()
            .text_size(zoomed(13.0))
            .text_color(theme.muted_foreground)
            .child(SharedString::from(parts.join(" · ")))
            .into_any_element()
    }
}

/// A line of cells: the first takes what is left, the others have the widths given.
fn columns(cells: impl IntoIterator<Item = (AnyElement, Option<f32>)>) -> vireo_ui::gpui::Div {
    h_flex()
        .gap(zoomed(GAP))
        .items_center()
        .children(cells.into_iter().map(|(cell, width)| match width {
            Some(width) => div().flex_none().w(zoomed(width)).child(cell),
            None => div().flex_1().min_w_0().child(cell),
        }))
}

fn name_cell(
    row: &MonitorRow,
    activity: Option<&Activity>,
    color: Hsla,
    theme: &vireo_ui::gpui::component::Theme,
) -> AnyElement {
    let second = match (&row.state, activity) {
        (State::Failed(reason), _) => first_line(reason),
        (_, Some(activity)) => format!(
            "{} · started in {}",
            reason_text(&activity.reason),
            duration_text(activity.profile.activation)
        ),
        (State::Disabled, None) => format!("{} · switched off", row.id),
        (_, None) => format!("{} · starts when needed", row.id),
    };
    v_flex()
        .min_w_0()
        .child(
            h_flex()
                .gap_1p5()
                .items_center()
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .text_size(zoomed(13.5))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(color)
                        .child(SharedString::from(row.name.clone())),
                )
                .when(row.slow, |line| {
                    line.child(
                        Icon::new(IconName::TriangleAlert)
                            .size(zoomed(13.0))
                            .text_color(theme.warning),
                    )
                }),
        )
        .child(
            div()
                .truncate()
                .text_size(zoomed(11.5))
                .text_color(if matches!(row.state, State::Failed(_)) {
                    theme.danger
                } else {
                    theme.muted_foreground
                })
                .child(SharedString::from(second)),
        )
        .into_any_element()
}

fn state_cell(word: &'static str, tone: Hsla) -> AnyElement {
    h_flex()
        .gap_1p5()
        .items_center()
        .text_size(zoomed(12.5))
        .child(div().flex_none().size(zoomed(7.0)).rounded_full().bg(tone))
        .child(word)
        .into_any_element()
}

fn number_cell(text: Option<String>, theme: &vireo_ui::gpui::component::Theme) -> AnyElement {
    div()
        .text_size(zoomed(12.5))
        .text_right()
        .text_color(if text.is_some() {
            theme.foreground
        } else {
            theme.muted_foreground
        })
        .child(SharedString::from(text.unwrap_or_else(|| "–".to_owned())))
        .into_any_element()
}

/// The time spent in calls, with the longest one under it.
fn time_cell(activity: Option<&Activity>, theme: &vireo_ui::gpui::component::Theme) -> AnyElement {
    let Some(activity) = activity.filter(|activity| activity.profile.calls > 0) else {
        return number_cell(None, theme);
    };
    let profile = activity.profile;
    v_flex()
        .items_end()
        .child(
            div()
                .text_size(zoomed(12.5))
                .child(SharedString::from(duration_text(profile.total))),
        )
        .child(
            div()
                .text_size(zoomed(11.0))
                .text_color(theme.muted_foreground)
                .child(SharedString::from(format!(
                    "max {}",
                    duration_text(profile.max)
                ))),
        )
        .into_any_element()
}

/// The things an extension holds on to that are more than none, each as an icon and a number.
fn holds_cell(
    at: usize,
    activity: Option<&Activity>,
    theme: &vireo_ui::gpui::component::Theme,
) -> AnyElement {
    let holds = activity.map(|activity| activity.holds).unwrap_or_default();
    let kinds = [
        (IconName::Lightbulb, holds.providers, "language providers"),
        (IconName::PanelLeft, holds.views, "views"),
        (IconName::AppWindow, holds.pages, "pages"),
        (IconName::Globe, holds.web_pages, "web pages"),
        (IconName::Timer, holds.timers, "timers"),
        (IconName::SquareTerminal, holds.terminals, "terminals"),
        (IconName::Eye, holds.watches, "file watches"),
    ];
    if holds.is_empty() {
        return div()
            .text_size(zoomed(12.5))
            .text_color(theme.muted_foreground)
            .child("–")
            .into_any_element();
    }
    h_flex()
        .gap_2()
        .flex_wrap()
        .children(
            kinds
                .into_iter()
                .enumerate()
                .filter(|(_, (_, count, _))| *count > 0)
                .map(|(index, (icon, count, name))| {
                    let id = ("monitor-hold", at * 8 + index);
                    Tipped::new(
                        id,
                        format!("{count} {name}"),
                        h_flex()
                            .id(id)
                            .gap_0p5()
                            .items_center()
                            .text_size(zoomed(12.0))
                            .child(
                                Icon::new(icon)
                                    .size(zoomed(13.0))
                                    .text_color(theme.muted_foreground),
                            )
                            .child(count.to_string()),
                    )
                }),
        )
        .into_any_element()
}

/// The last minute as bars, one for each second, oldest on the left.
fn trend_cell(
    activity: Option<&Activity>,
    tone: Hsla,
    theme: &vireo_ui::gpui::component::Theme,
) -> AnyElement {
    let Some(activity) = activity else {
        return div().into_any_element();
    };
    let heights = bar_heights(&activity.history);
    h_flex()
        .h(zoomed(TREND_HEIGHT))
        .items_end()
        .gap(crisp(0.5))
        .children(heights.into_iter().map(|height| {
            let bar = div().flex_1();
            if height == 0.0 {
                bar.h(crisp(1.0)).bg(theme.border)
            } else {
                bar.h(zoomed(TREND_HEIGHT * height)).bg(tone.opacity(0.85))
            }
        }))
        .into_any_element()
}

fn section_title(title: &'static str, theme: &vireo_ui::gpui::component::Theme) -> AnyElement {
    div()
        .text_size(zoomed(11.5))
        .font_weight(FontWeight::MEDIUM)
        .text_color(theme.muted_foreground)
        .child(title)
        .into_any_element()
}

fn note(text: &'static str, theme: &vireo_ui::gpui::component::Theme) -> AnyElement {
    div()
        .text_size(zoomed(12.5))
        .text_color(theme.muted_foreground)
        .child(text)
        .into_any_element()
}

fn failure_section(reason: &str, theme: &vireo_ui::gpui::component::Theme) -> AnyElement {
    v_flex()
        .gap_1p5()
        .child(section_title("Failed", theme))
        .child(
            div()
                .text_size(zoomed(12.5))
                .text_color(theme.danger)
                .child(SharedString::from(reason.to_owned())),
        )
        .into_any_element()
}

fn errors_section(errors: &[RecentError], theme: &vireo_ui::gpui::component::Theme) -> AnyElement {
    v_flex()
        .gap_1p5()
        .child(section_title("Recent errors", theme))
        .children(errors.iter().rev().map(|error| {
            h_flex()
                .gap_2()
                .items_start()
                .text_size(zoomed(12.5))
                .child(
                    Icon::new(IconName::CircleX)
                        .size(zoomed(14.0))
                        .mt(zoomed(1.0))
                        .text_color(theme.danger),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(SharedString::from(error.message.clone())),
                )
                .child(
                    div()
                        .flex_none()
                        .text_color(theme.muted_foreground)
                        .child(SharedString::from(ago_text(error.ago))),
                )
        }))
        .into_any_element()
}

/// The calls of a profile, the function that took longest first, each with its share of the time.
fn cost_table(costs: &[FunctionCost], theme: &vireo_ui::gpui::component::Theme) -> AnyElement {
    let all: Duration = costs.iter().map(|cost| cost.total).sum();
    let head = columns([
        (small_muted("Function", theme), None),
        (right_muted("Calls", theme), Some(56.0)),
        (right_muted("Total", theme), Some(72.0)),
        (right_muted("Mean", theme), Some(72.0)),
        (right_muted("Max", theme), Some(72.0)),
        (div().into_any_element(), Some(96.0)),
    ]);
    v_flex()
        .max_w(zoomed(720.0))
        .child(head.pb_1().border_b(crisp(1.0)).border_color(theme.border))
        .children(costs.iter().map(|cost| {
            let share = if all.is_zero() {
                0.0
            } else {
                cost.total.as_secs_f32() / all.as_secs_f32()
            };
            let mean = u32::try_from(cost.calls)
                .ok()
                .filter(|calls| *calls > 0)
                .map_or(Duration::ZERO, |calls| cost.total / calls);
            columns([
                (
                    div()
                        .truncate()
                        .text_size(zoomed(12.5))
                        .child(SharedString::from(cost.name.clone()))
                        .into_any_element(),
                    None,
                ),
                (
                    right_text(cost.calls.to_string(), theme.foreground),
                    Some(56.0),
                ),
                (
                    right_text(duration_text(cost.total), theme.foreground),
                    Some(72.0),
                ),
                (
                    right_text(duration_text(mean), theme.muted_foreground),
                    Some(72.0),
                ),
                (
                    right_text(duration_text(cost.max), theme.muted_foreground),
                    Some(72.0),
                ),
                (share_bar(share, theme), Some(96.0)),
            ])
            .py_1()
        }))
        .into_any_element()
}

fn small_muted(text: &'static str, theme: &vireo_ui::gpui::component::Theme) -> AnyElement {
    div()
        .text_size(zoomed(11.5))
        .text_color(theme.muted_foreground)
        .child(text)
        .into_any_element()
}

fn right_muted(text: &'static str, theme: &vireo_ui::gpui::component::Theme) -> AnyElement {
    div()
        .text_size(zoomed(11.5))
        .text_right()
        .text_color(theme.muted_foreground)
        .child(text)
        .into_any_element()
}

fn right_text(text: String, color: Hsla) -> AnyElement {
    div()
        .text_size(zoomed(12.5))
        .text_right()
        .text_color(color)
        .child(SharedString::from(text))
        .into_any_element()
}

/// A thin bar as long as `share` of its track.
fn share_bar(share: f32, theme: &vireo_ui::gpui::component::Theme) -> AnyElement {
    div()
        .h(zoomed(4.0))
        .w_full()
        .rounded_full()
        .bg(theme.border)
        .child(
            div()
                .h_full()
                .w(vireo_ui::gpui::relative(share.clamp(0.0, 1.0)))
                .rounded_full()
                .bg(theme.primary),
        )
        .into_any_element()
}

/// What an extension holds on to, as a sentence; `None` when it holds nothing.
fn holds_text(holds: &Holdings) -> Option<String> {
    let kinds = [
        (holds.providers, "language provider"),
        (holds.views, "view"),
        (holds.pages, "page"),
        (holds.web_pages, "web page"),
        (holds.timers, "timer"),
        (holds.terminals, "terminal"),
        (holds.watches, "file watch"),
    ];
    let parts: Vec<String> = kinds
        .into_iter()
        .filter(|(count, _)| *count > 0)
        .map(|(count, name)| format!("{count} {name}{}", if count == 1 { "" } else { "s" }))
        .collect();
    (!parts.is_empty()).then(|| format!("Holds {}.", parts.join(", ")))
}

fn first_line(text: &str) -> String {
    text.lines().next().unwrap_or_default().to_owned()
}

impl Render for ExtensionMonitor {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let rows: Vec<AnyElement> = self
            .ordered()
            .into_iter()
            .cloned()
            .collect::<Vec<_>>()
            .iter()
            .enumerate()
            .map(|(at, row)| self.render_row(at, row, cx))
            .collect();
        let empty = rows.is_empty();
        let content =
            v_flex()
                .w_full()
                .max_w(zoomed(MAX_WIDTH))
                .mx_auto()
                .px_8()
                .py_8()
                .gap_5()
                .child(
                    v_flex()
                        .gap_1()
                        .child(
                            div()
                                .text_size(zoomed(22.0))
                                .font_weight(FontWeight::SEMIBOLD)
                                .child("Running Extensions"),
                        )
                        .child(self.render_summary(cx)),
                )
                .child(v_flex().child(self.render_header(cx)).children(rows).when(
                    empty,
                    |table| {
                        table.child(
                            div()
                                .py_6()
                                .text_size(zoomed(13.0))
                                .text_color(theme.muted_foreground)
                                .child("No extensions are installed."),
                        )
                    },
                ));
        v_flex()
            .id("extension-monitor")
            .track_focus(&self.focus)
            .size_full()
            .bg(theme.background)
            .text_color(theme.foreground)
            .child(scrolled(
                div()
                    .id("extension-monitor-body")
                    .size_full()
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll)
                    .child(content),
                &self.scroll,
            ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(name: &str, state: State, slow: bool, calls: u64) -> MonitorRow {
        MonitorRow {
            key: name.to_owned(),
            id: name.to_owned(),
            name: name.to_owned(),
            state,
            enabled: true,
            loaded: true,
            activity: (calls > 0).then(|| {
                let mut activity = Activity::default();
                activity.profile.calls = calls;
                activity
            }),
            slow,
        }
    }

    #[test]
    fn what_needs_a_look_comes_first_when_sorted_by_state() {
        let mut rows = [
            row("off", State::Disabled, false, 0),
            row("waiting", State::Idle, false, 0),
            row("fine", State::Active, false, 3),
            row("slow", State::Active, true, 9),
            row("broken", State::Failed("x".to_owned()), false, 0),
        ];
        rows.sort_by_key(rank);
        let names: Vec<&str> = rows.iter().map(|row| row.name.as_str()).collect();
        assert_eq!(names, ["broken", "slow", "fine", "waiting", "off"]);
    }

    #[test]
    fn extensions_that_never_ran_sort_below_those_that_did_by_calls() {
        let busy = row("busy", State::Active, false, 5);
        let quiet = row("quiet", State::Idle, false, 0);
        assert_eq!(compare(Sort::Calls, &quiet, &busy), Ordering::Less);
        assert_eq!(compare(Sort::Name, &busy, &quiet), Ordering::Less);
    }

    #[test]
    fn the_chart_scales_to_its_busiest_second_and_keeps_small_ones_visible() {
        let ms = Duration::from_millis;
        assert_eq!(bar_heights(&[ms(0), ms(0)]), [0.0, 0.0]);
        let heights = bar_heights(&[ms(0), ms(50), ms(100), ms(1)]);
        assert!((heights[2] - 1.0).abs() < f32::EPSILON);
        assert!((heights[1] - 0.5).abs() < 1e-6);
        assert!((heights[3] - 0.08).abs() < 1e-6);
        assert!(heights[0].abs() < f32::EPSILON);
    }

    #[test]
    fn what_started_an_extension_reads_as_words() {
        assert_eq!(reason_text("onStartup"), "Vireo started");
        assert_eq!(reason_text("onCommand:a.go"), "Command a.go");
        assert_eq!(reason_text("onLanguage:Rust"), "Rust file opened");
        assert_eq!(reason_text("Needed by Foo"), "Needed by Foo");
        assert_eq!(reason_text(""), "Started by Vireo");
    }

    #[test]
    fn what_an_extension_holds_is_listed_without_the_zeros() {
        assert_eq!(holds_text(&Holdings::default()), None);
        let holds = Holdings {
            providers: 3,
            pages: 2,
            timers: 1,
            ..Holdings::default()
        };
        assert_eq!(
            holds_text(&holds).as_deref(),
            Some("Holds 3 language providers, 2 pages, 1 timer.")
        );
    }

    #[test]
    fn times_are_told_briefly() {
        assert_eq!(ago_text(Duration::from_secs(1)), "just now");
        assert_eq!(ago_text(Duration::from_secs(30)), "30 s ago");
        assert_eq!(ago_text(Duration::from_secs(300)), "5 min ago");
        assert_eq!(ago_text(Duration::from_secs(7300)), "2 h ago");
    }
}
