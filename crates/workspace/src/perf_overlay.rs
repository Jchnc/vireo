//! A small panel in a corner of the window with what a developer wants to
//! know about the running editor: how long frames take, how soon a key shows
//! on screen, and what the search index and the language servers are doing.
//!
//! The panel is built only while it is on. A hidden overlay is no view, no
//! key observer and no timer; the editors' layout is timed only while it
//! shows, and the workspace pays one `Option` check per frame. Frames are
//! observed passively, so showing it does not make the window redraw more
//! than it would.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::{Duration, Instant};

use vireo_editor_view::probe;
use vireo_search::{IndexStats, IndexStatus};
use vireo_ui::form::{FieldSize, IconButton};
use vireo_ui::gpui::assets::IconName;
use vireo_ui::gpui::component::{ActiveTheme as _, h_flex, v_flex};
use vireo_ui::gpui::prelude::FluentBuilder as _;
use vireo_ui::gpui::{
    AnyElement, Bounds, Context, DispatchPhase, Div, Entity, FontWeight, Hsla,
    InteractiveElement as _, IntoElement, MouseButton, MouseDownEvent, MouseMoveEvent,
    MouseUpEvent, ParentElement as _, Pixels, Point, Render, SharedString, Size, Styled as _,
    Subscription, Task, WeakEntity, Window, canvas, div, fill, point, px,
};

use crate::actions::TogglePerformanceOverlay;
use crate::workspace::Workspace;

mod stats;

pub(crate) use stats::Capture;
use stats::Stats;
use vireo_ui::zoom::zoomed;

/// How often the index and the language servers are asked about.
const REFRESH: Duration = Duration::from_millis(500);
/// Width of the panel.
const WIDTH: f32 = 236.0;
/// Space between the panel and the window's edge.
const MARGIN: f32 = 12.0;
/// Room kept for the status bar below a panel in a bottom corner.
const BOTTOM_CLEARANCE: f32 = 26.0;
/// Frames drawn in the sparkline, newest at the right.
const SPARK_FRAMES: u16 = 60;
const SPARK_BAR: f32 = 2.0;
const SPARK_GAP: f32 = 1.0;
const SPARK_HEIGHT: f32 = 26.0;
/// The frame rate the sparkline's full height stands for.
const SPARK_FULL_FPS: f32 = 120.0;
/// Frame times up to these are good and acceptable, at 120 and 60 Hz.
const GOOD_FRAME: Duration = Duration::from_micros(8_400);
const OK_FRAME: Duration = Duration::from_micros(16_700);
/// Most language server names listed before the rest are counted.
const LISTED_SERVERS: usize = 3;

/// Where the panel sits.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Corner {
    TopLeft,
    TopRight,
    BottomLeft,
    BottomRight,
}

impl Corner {
    /// The corner nearest to `at` in a window of `viewport`.
    fn nearest(at: Point<Pixels>, viewport: Size<Pixels>) -> Self {
        let right = at.x > viewport.width / 2.0;
        let bottom = at.y > viewport.height / 2.0;
        match (right, bottom) {
            (false, false) => Self::TopLeft,
            (true, false) => Self::TopRight,
            (false, true) => Self::BottomLeft,
            (true, true) => Self::BottomRight,
        }
    }

    fn is_right(self) -> bool {
        matches!(self, Self::TopRight | Self::BottomRight)
    }

    fn is_bottom(self) -> bool {
        matches!(self, Self::BottomLeft | Self::BottomRight)
    }
}

/// What the workspace tells the overlay about services it cannot see itself.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Services {
    pub index: IndexStatus,
    /// Names of the language servers that are running.
    pub servers: Vec<String>,
}

/// The panel being moved by hand.
struct Drag {
    /// Where in the panel it was picked up.
    grab: Point<Pixels>,
    /// Where the pointer is.
    at: Point<Pixels>,
}

pub(crate) struct PerfOverlay {
    stats: Rc<RefCell<Stats>>,
    services: Services,
    corner: Corner,
    drag: Option<Drag>,
    /// Where the panel was last painted, for picking it up by its header.
    bounds: Rc<Cell<Bounds<Pixels>>>,
    _keys: Subscription,
    _refresh: Task<()>,
    /// Keeps the editors timing their layout and paint.
    _probe: probe::Guard,
}

impl PerfOverlay {
    pub(crate) fn new(
        workspace: WeakEntity<Workspace>,
        services: Services,
        cx: &mut Context<Self>,
    ) -> Self {
        let stats = Rc::new(RefCell::new(Stats::default()));
        let keys = {
            let stats = Rc::clone(&stats);
            // Before anything handles the key, so the clock starts as early
            // as it can.
            cx.intercept_keystrokes(move |_, _, _| {
                stats.borrow_mut().key_pressed(Instant::now());
            })
        };
        let refresh = cx.spawn({
            async move |this, cx| {
                loop {
                    cx.background_executor().timer(REFRESH).await;
                    let Ok(services) =
                        workspace.read_with(cx, |workspace, _| workspace.perf_services())
                    else {
                        break;
                    };
                    let alive = this.update(cx, |this, cx| {
                        this.log_frames();
                        if this.services != services {
                            this.services = services;
                            cx.notify();
                        }
                    });
                    if alive.is_err() {
                        break;
                    }
                }
            }
        });
        Self {
            stats,
            services,
            corner: Corner::TopRight,
            drag: None,
            bounds: Rc::new(Cell::new(Bounds::default())),
            _keys: keys,
            _refresh: refresh,
            _probe: probe::enable(),
        }
    }

    /// Writes what the frames since the last call were like to the log, at
    /// debug level, for measuring a window that nobody watches. Silent while
    /// the window is idle.
    fn log_frames(&self) {
        if let Some(report) = self.stats.borrow_mut().take_report() {
            tracing::debug!(
                target: "vireo::perf",
                "frames {} median {:.2} ms p95 {:.2} ms worst {:.2} ms key {:.2} ms",
                report.frames,
                millis(report.median),
                millis(report.p95),
                millis(report.worst),
                report.worst_key.map_or(-1.0, millis),
            );
        }
    }

    /// Starts keeping every frame and key from now on, for a scripted run that measures a stretch
    /// of work; [`PerfOverlay::finish_capture`] hands them over.
    pub(crate) fn start_capture(&self) {
        self.stats.borrow_mut().start_capture();
    }

    /// Everything seen since [`PerfOverlay::start_capture`].
    pub(crate) fn finish_capture(&self) -> Capture {
        self.stats.borrow_mut().finish_capture()
    }

    /// How many frames that drew an editor the capture has seen so far.
    pub(crate) fn captured_editor_frames(&self) -> usize {
        self.stats.borrow().captured_editor_frames()
    }

    /// A frame is about to be built.
    pub(crate) fn frame_started(&self) {
        self.stats.borrow_mut().frame_started(Instant::now());
    }

    fn pick_up(&mut self, at: Point<Pixels>, cx: &mut Context<Self>) {
        let origin = self.bounds.get().origin;
        self.drag = Some(Drag {
            grab: at - origin,
            at,
        });
        cx.notify();
    }

    fn drag_to(&mut self, at: Point<Pixels>, cx: &mut Context<Self>) {
        if let Some(drag) = &mut self.drag {
            drag.at = at;
            cx.notify();
        }
    }

    /// Lets go of the panel, which settles in the corner nearest to it.
    fn drop_at(&mut self, viewport: Size<Pixels>, cx: &mut Context<Self>) {
        if let Some(drag) = self.drag.take() {
            let size = self.bounds.get().size;
            let center = drag.at - drag.grab + point(size.width / 2.0, size.height / 2.0);
            self.corner = Corner::nearest(center, viewport);
            cx.notify();
        }
    }
}

impl Render for PerfOverlay {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let mono = theme.mono_font_family.clone();
        let tones = Tones {
            muted: theme.muted_foreground,
            text: theme.foreground,
            good: theme.success,
            ok: theme.warning,
            bad: theme.danger,
        };
        let stats = self.stats.borrow();
        let dragging = self.drag.is_some();
        // The title's dot is the health of the latest frame.
        let pulse = stats
            .last_frame()
            .map_or(tones.muted, |time| tones.of_frame(time));

        let panel = v_flex()
            .id("performance-overlay")
            .relative()
            .w(zoomed(WIDTH))
            .gap_1p5()
            .px_3()
            .pt_1p5()
            .pb_2p5()
            .rounded(zoomed(10.0))
            .border_1()
            .border_color(theme.border)
            .bg(theme.popover.opacity(0.94))
            .shadow_lg()
            .text_size(zoomed(11.5))
            .text_color(tones.text)
            .child(Self::header(pulse, &tones, cx))
            .child(frame_section(&stats, &tones, &mono))
            .child(timing_section(&stats, &tones, &mono))
            .child(divider(theme.border))
            .child(services_section(&self.services, &tones, &mono))
            .child(self.probe(cx))
            // A web page under the panel is cut away where the panel lies.
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .child(vireo_ui::occlusion::occluder(zoomed(10.0))),
            );
        drop(stats);

        self.placed()
            .opacity(if dragging { 0.85 } else { 1.0 })
            .child(panel)
    }
}

impl PerfOverlay {
    /// The frame the panel sits in: at the pointer while it is carried,
    /// else in its corner.
    fn placed(&self) -> Div {
        let frame = div().absolute();
        if let Some(drag) = &self.drag {
            return frame
                .left(drag.at.x - drag.grab.x)
                .top(drag.at.y - drag.grab.y);
        }
        let corner = self.corner;
        // The bars above and below zoom with everything else, and the panel keeps clear of them.
        let top = zoomed(vireo_ui::title_bar::HEIGHT + MARGIN);
        let bottom = zoomed(BOTTOM_CLEARANCE + MARGIN);
        frame
            .when(corner.is_right(), |el| el.right(zoomed(MARGIN)))
            .when(!corner.is_right(), |el| el.left(zoomed(MARGIN)))
            .when(corner.is_bottom(), |el| el.bottom(bottom))
            .when(!corner.is_bottom(), |el| el.top(top))
    }

    /// The title, which also picks the panel up, and its close button.
    fn header(pulse: Hsla, tones: &Tones, cx: &mut Context<Self>) -> AnyElement {
        h_flex()
            .id("performance-overlay-header")
            .h(zoomed(24.0))
            .gap_1p5()
            .items_center()
            .cursor_grab()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, event: &MouseDownEvent, _, cx| this.pick_up(event.position, cx)),
            )
            .child(dot(pulse))
            .child(
                div()
                    .flex_1()
                    .text_size(zoomed(11.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(tones.muted)
                    .child("PERFORMANCE"),
            )
            .child(
                IconButton::new("performance-overlay-close", IconName::X)
                    .size(FieldSize::Small)
                    .tooltip("Hide")
                    .on_click(|_, window, cx| {
                        window.dispatch_action(Box::new(TogglePerformanceOverlay), cx);
                    }),
            )
            .into_any_element()
    }

    /// A zero-size element that is painted last: the end of the frame, for
    /// the clock, and the place the pointer is followed from while the panel
    /// is moved.
    fn probe(&self, cx: &mut Context<Self>) -> AnyElement {
        let (stats, bounds) = (Rc::clone(&self.stats), Rc::clone(&self.bounds));
        let overlay = cx.entity();
        let dragging = self.drag.is_some();
        canvas(
            |_, _, _| {},
            move |area, (), window, _| {
                bounds.set(area);
                let editor = probe::take();
                stats.borrow_mut().frame_painted(Instant::now(), editor);
                if dragging {
                    follow_pointer(&overlay, window);
                }
            },
        )
        .absolute()
        .size_full()
        .into_any_element()
    }
}

/// Moves the panel with the pointer until the button is let go.
fn follow_pointer(overlay: &Entity<PerfOverlay>, window: &mut Window) {
    let moving = overlay.clone();
    window.on_mouse_event(move |event: &MouseMoveEvent, phase, _, cx| {
        if phase == DispatchPhase::Capture {
            moving.update(cx, |this, cx| this.drag_to(event.position, cx));
        }
    });
    let dropping = overlay.clone();
    window.on_mouse_event(move |_: &MouseUpEvent, phase, window, cx| {
        if phase == DispatchPhase::Capture {
            let viewport = window.viewport_size();
            dropping.update(cx, |this, cx| this.drop_at(viewport, cx));
        }
    });
}

/// The colors the panel draws with, from the theme.
struct Tones {
    muted: Hsla,
    text: Hsla,
    good: Hsla,
    ok: Hsla,
    bad: Hsla,
}

impl Tones {
    /// The color of a frame that took `time`.
    fn of_frame(&self, time: Duration) -> Hsla {
        if time <= GOOD_FRAME {
            self.good
        } else if time <= OK_FRAME {
            self.ok
        } else {
            self.bad
        }
    }
}

fn divider(color: Hsla) -> AnyElement {
    div()
        .h(zoomed(1.0))
        .bg(color.opacity(0.7))
        .into_any_element()
}

/// One line: what it is, then its figure in the monospace face.
fn row(label: &'static str, value: impl IntoElement, tones: &Tones) -> AnyElement {
    h_flex()
        .h(zoomed(18.0))
        .items_center()
        .justify_between()
        .gap_2()
        .child(div().text_color(tones.muted).child(label))
        .child(value)
        .into_any_element()
}

/// A small line under a row, in the margin: what the figure above is made of.
fn detail(text: String, tones: &Tones, mono: &SharedString) -> AnyElement {
    div()
        .flex()
        .justify_end()
        .truncate()
        .font_family(mono.clone())
        .text_size(zoomed(10.5))
        .text_color(tones.muted)
        .child(text)
        .into_any_element()
}

fn dot(color: Hsla) -> AnyElement {
    div()
        .flex_none()
        .size(zoomed(6.0))
        .rounded_full()
        .bg(color)
        .into_any_element()
}

fn figure(text: impl Into<String>, color: Hsla, mono: &SharedString) -> AnyElement {
    div()
        .font_family(mono.clone())
        .text_color(color)
        .child(text.into())
        .into_any_element()
}

fn frame_section(stats: &Stats, tones: &Tones, mono: &SharedString) -> AnyElement {
    let last = stats.last_frame();
    let headline = last.map_or_else(
        || figure("\u{2014}", tones.muted, mono),
        |time| {
            h_flex()
                .items_baseline()
                .gap_1p5()
                .child(
                    div()
                        .font_family(mono.clone())
                        .text_size(zoomed(20.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(tones.of_frame(time))
                        .child(format!("{:.1}", millis(time))),
                )
                .child(div().text_color(tones.muted).child("ms"))
                .child(div().flex_1())
                .child(figure(
                    format!("up to {} fps", frame_rate_ceiling(time)),
                    tones.muted,
                    mono,
                ))
                .into_any_element()
        },
    );
    let spread = match (stats.frame_percentile(50), stats.frame_percentile(95)) {
        (Some(p50), Some(p95)) => figure(
            format!("{:.1} \u{00b7} {:.1} ms", millis(p50), millis(p95)),
            tones.text,
            mono,
        ),
        _ => figure("\u{2014}", tones.muted, mono),
    };
    v_flex()
        .gap_0p5()
        .child(headline)
        .child(sparkline(stats, tones))
        .child(row("p50 \u{00b7} p95", spread, tones))
        .into_any_element()
}

fn timing_section(stats: &Stats, tones: &Tones, mono: &SharedString) -> AnyElement {
    let editor = stats.editor().map_or_else(
        || figure("\u{2014}", tones.muted, mono),
        |time| figure(format!("{:.2} ms", millis(time)), tones.text, mono),
    );
    let key = stats.last_key().map_or_else(
        || figure("\u{2014}", tones.muted, mono),
        |time| {
            figure(
                format!("{:.1} ms", millis(time)),
                tones.of_frame(time),
                mono,
            )
        },
    );
    let key_detail = match (stats.average_key(), stats.worst_key()) {
        (Some(average), Some(worst)) => Some(detail(
            format!(
                "avg {:.1} \u{00b7} max {:.1} ms",
                millis(average),
                millis(worst)
            ),
            tones,
            mono,
        )),
        _ => None,
    };
    v_flex()
        .child(row("Editor layout + paint", editor, tones))
        .child(row("Key to paint", key, tones))
        .children(key_detail)
        .into_any_element()
}

fn services_section(services: &Services, tones: &Tones, mono: &SharedString) -> AnyElement {
    let (color, state, files) = match services.index {
        IndexStatus::Off => (tones.muted, "off", None),
        IndexStatus::Building => (tones.ok, "building\u{2026}", None),
        IndexStatus::Updating => (tones.ok, "updating\u{2026}", None),
        IndexStatus::Ready(stats) => (
            if stats.complete { tones.good } else { tones.ok },
            if stats.complete { "ready" } else { "partial" },
            Some(describe_index(&stats)),
        ),
    };
    let index = h_flex()
        .gap_1p5()
        .items_center()
        .child(dot(color))
        .child(figure(state, tones.text, mono));
    let count = services.servers.len();
    let servers = if count == 0 {
        figure("none", tones.muted, mono)
    } else {
        figure(format!("{count} running"), tones.text, mono)
    };
    v_flex()
        .child(row("Search index", index, tones))
        .children(files.map(|files| detail(files, tones, mono)))
        .child(row("Language servers", servers, tones))
        .children((count > 0).then(|| detail(describe_servers(&services.servers), tones, mono)))
        .into_any_element()
}

/// A bar for each of the latest frames: how many frames per second it could
/// have run at, so a slow frame is a short bar.
fn sparkline(stats: &Stats, tones: &Tones) -> AnyElement {
    let frames: Vec<Duration> = stats.frames().collect();
    let shown = frames.len().min(usize::from(SPARK_FRAMES));
    let recent: Vec<(f32, Hsla)> = frames[frames.len() - shown..]
        .iter()
        .map(|&time| {
            let height = (1000.0 / millis(time).max(0.1) / SPARK_FULL_FPS).clamp(0.08, 1.0);
            (height, tones.of_frame(time))
        })
        .collect();
    let width = f32::from(SPARK_FRAMES) * (SPARK_BAR + SPARK_GAP) - SPARK_GAP;
    div()
        .h(zoomed(SPARK_HEIGHT))
        .w(zoomed(width))
        .child(
            canvas(
                |_, _, _| {},
                move |area, (), window, _| {
                    // Newest at the right edge, so the line fills from there.
                    let mut right = area.right();
                    for (height, color) in recent.iter().rev() {
                        let left = right - px(SPARK_BAR);
                        let top = area.bottom() - area.size.height * *height;
                        let bar =
                            Bounds::from_corners(point(left, top), point(right, area.bottom()));
                        window.paint_quad(fill(bar, color.opacity(0.85)).corner_radii(px(1.0)));
                        right = left - px(SPARK_GAP);
                    }
                },
            )
            .size_full(),
        )
        .into_any_element()
}

fn millis(time: Duration) -> f32 {
    time.as_secs_f32() * 1000.0
}

/// The most frames a second that frames of `time` would allow: what one
/// frame costs, as a rate. It is not what is drawn, which an idle window
/// does not do every frame, so it is shown as a ceiling.
fn frame_rate_ceiling(time: Duration) -> u32 {
    let seconds = time.as_secs_f32();
    if seconds <= 0.0 {
        return 0;
    }
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "a positive rate, shown to the unit"
    )]
    let rate = (1.0 / seconds).round() as u32;
    rate.min(9_999)
}

/// `1,234 files \u{00b7} 51 MB`, or `< 1 MB` for an index that small.
fn describe_index(stats: &IndexStats) -> String {
    let megabytes = stats.memory >> 20;
    let size = if megabytes == 0 {
        "< 1 MB".to_owned()
    } else {
        format!("{megabytes} MB")
    };
    format!("{} files \u{00b7} {size}", with_thousands(stats.files))
}

fn with_thousands(number: usize) -> String {
    let digits = number.to_string();
    let mut grouped = String::with_capacity(digits.len() + digits.len() / 3);
    for (index, digit) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index).is_multiple_of(3) {
            grouped.push(',');
        }
        grouped.push(digit);
    }
    grouped
}

/// `rust-analyzer`, `a, b`, or `a, b, c +2`.
fn describe_servers(names: &[String]) -> String {
    let listed = names
        .iter()
        .take(LISTED_SERVERS)
        .map(String::as_str)
        .collect::<Vec<_>>()
        .join(", ");
    match names.len().checked_sub(LISTED_SERVERS) {
        Some(more) if more > 0 => format!("{listed} +{more}"),
        _ => listed,
    }
}

#[cfg(test)]
mod tests {
    use vireo_ui::gpui::size;

    use super::*;

    #[test]
    fn the_panel_settles_in_the_corner_nearest_to_it() {
        let viewport = size(px(1000.0), px(600.0));
        let at = |x, y| point(px(x), px(y));
        assert_eq!(Corner::nearest(at(10.0, 10.0), viewport), Corner::TopLeft);
        assert_eq!(Corner::nearest(at(990.0, 10.0), viewport), Corner::TopRight);
        assert_eq!(
            Corner::nearest(at(10.0, 590.0), viewport),
            Corner::BottomLeft
        );
        assert_eq!(
            Corner::nearest(at(600.0, 400.0), viewport),
            Corner::BottomRight
        );
    }

    #[test]
    fn numbers_are_grouped_and_rates_rounded() {
        assert_eq!(with_thousands(0), "0");
        assert_eq!(with_thousands(999), "999");
        assert_eq!(with_thousands(1_000), "1,000");
        assert_eq!(with_thousands(50_001), "50,001");
        assert_eq!(with_thousands(1_234_567), "1,234,567");
        assert_eq!(frame_rate_ceiling(Duration::from_micros(8_333)), 120);
        assert_eq!(frame_rate_ceiling(Duration::from_millis(20)), 50);
        assert_eq!(frame_rate_ceiling(Duration::ZERO), 0);
        assert_eq!(frame_rate_ceiling(Duration::from_nanos(1)), 9_999);
    }

    #[test]
    fn servers_are_named_up_to_a_few() {
        let names = |list: &[&str]| {
            list.iter()
                .map(|name| (*name).to_owned())
                .collect::<Vec<_>>()
        };
        assert_eq!(
            describe_servers(&names(&["rust-analyzer"])),
            "rust-analyzer"
        );
        assert_eq!(describe_servers(&names(&["a", "b"])), "a, b");
        assert_eq!(
            describe_servers(&names(&["a", "b", "c", "d", "e"])),
            "a, b, c +2"
        );
    }

    #[test]
    fn the_index_is_described_by_its_files_and_memory() {
        let stats = IndexStats {
            files: 50_001,
            memory: 51 << 20,
            ..IndexStats::default()
        };
        assert_eq!(describe_index(&stats), "50,001 files \u{00b7} 51 MB");
    }

    #[test]
    fn a_small_index_is_not_zero_megabytes() {
        let stats = IndexStats {
            files: 8,
            memory: 300 << 10,
            ..IndexStats::default()
        };
        assert_eq!(describe_index(&stats), "8 files \u{00b7} < 1 MB");
    }
}
