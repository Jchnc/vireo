//! A scripted run that measures, in a real window, what no benchmark can: how long a large file
//! takes to show, how long frames take while one scrolls, how soon a key shows on screen, and
//! what the program costs at rest. `cargo xtask perf` starts Vireo with `VIREO_PERF_RUN` set to
//! the path of a report, opens a folder (the medium project), and reads the report when the
//! window quits.
//!
//! The run drives the window from inside, through the paths a hand takes: the file is opened
//! like a file picked in the explorer, the editor is scrolled the way its scroll bar scrolls it,
//! and keys go through the window's own key dispatch, so each one passes the performance
//! overlay's clock. A frame is the whole of `Workspace::render` to the last paint, as the
//! overlay times it, and the program draws every one as it would for a person. The figures at
//! rest are taken first, with the overlay off, so they are those of a window nobody watches.
//!
//! * `VIREO_PERF_RUN`: where to write the report; its presence turns the run on.
//! * `VIREO_PERF_FILE`: a file to open, scroll through and type into after the figures at rest.

#![expect(
    clippy::cast_precision_loss,
    reason = "counts and sizes of a report, which are far under what a float keeps exactly"
)]

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use futures::channel::oneshot;
use serde_json::{Map, Value, json};
use vireo_search::IndexStatus;
use vireo_ui::gpui::{AnyWindowHandle, App, AsyncApp, Context, Keystroke, Window};

use crate::perf_overlay::Capture;
use crate::windows::{self, Target};
use crate::workspace::Workspace;

/// Where the report goes; the run happens only when this is set.
const REPORT_VAR: &str = "VIREO_PERF_RUN";
/// The file to open and work in.
const FILE_VAR: &str = "VIREO_PERF_FILE";

/// How long the project may take to be indexed before the run goes on without it.
const INDEX_WAIT: Duration = Duration::from_secs(60);
/// What the window is left to do after the index is ready (the extensions, the git status)
/// before it counts as at rest.
const SETTLE: Duration = Duration::from_secs(3);
/// How long the window is watched at rest.
const IDLE: Duration = Duration::from_secs(6);
/// How long a file may take to show before the run gives up on it.
const OPEN_WAIT: Duration = Duration::from_secs(120);
/// Frames of the scroll, each a step down the file.
const SCROLL_FRAMES: usize = 600;
/// How far each frame of the scroll moves, in lines: a fast wheel.
const SCROLL_LINES: f32 = 4.5;
/// Keys typed, one for each frame.
const KEYS: usize = 120;
/// A frame that took longer than this was too late for a screen of 120 Hz.
const FRAME: Duration = Duration::from_micros(8_333);
/// How long a frame may take to come before the run goes on without it, as when the window is
/// minimised or covered and the system stops drawing it.
const FRAME_WAIT: Duration = Duration::from_secs(2);
/// How often the run looks at a file that is being opened.
const POLL: Duration = Duration::from_millis(1);

/// Runs the script when the process was started for it. Call after the first frame.
pub fn start_if_asked(cx: &mut App) {
    let Some(report) = std::env::var_os(REPORT_VAR).map(PathBuf::from) else {
        return;
    };
    let file = std::env::var_os(FILE_VAR).map(PathBuf::from);
    cx.spawn(async move |cx| {
        let Some(target) = cx.update(|cx| windows::last_used(cx)) else {
            tracing::error!("the scripted run found no window");
            cx.update(|cx| cx.quit());
            return;
        };
        let mut metrics = Metrics::default();
        run(&mut metrics, &target, file.as_deref(), cx).await;
        if let Err(err) = std::fs::write(&report, metrics.report().to_string()) {
            tracing::error!(
                "the report could not be written to {}: {err}",
                report.display()
            );
        }
        cx.update(|cx| cx.quit());
    })
    .detach();
}

/// The steps of the run, each adding the figures it can.
async fn run(metrics: &mut Metrics, target: &Target, file: Option<&Path>, cx: &mut AsyncApp) {
    wait_for_index(target, cx).await;
    cx.background_executor().timer(SETTLE).await;
    at_rest(metrics, cx).await;
    let Some(file) = file else { return };
    ask(cx, target, |workspace, _, cx| {
        workspace.set_performance_overlay(true, cx);
    });
    let Some(lines) = open(metrics, target, file, cx).await else {
        return;
    };
    scroll(metrics, target, cx).await;
    typing(metrics, target, lines, cx).await;
}

/// Runs `then` on the workspace in its window; `None` when the window is gone.
fn ask<R>(
    cx: &AsyncApp,
    target: &Target,
    then: impl FnOnce(&mut Workspace, &mut Window, &mut Context<Workspace>) -> R,
) -> Option<R> {
    cx.update(|cx| target.update(cx, then))
}

/// Waits for the next frame of the window, or for `FRAME_WAIT` when none comes.
async fn next_frame(cx: &mut AsyncApp, window: AnyWindowHandle) {
    let (sender, receiver) = oneshot::channel();
    cx.update(|cx| {
        let _ = window.update(cx, |_, window, _| {
            window.on_next_frame(move |_, _| {
                let _ = sender.send(());
            });
        });
    });
    let timeout = cx.background_executor().timer(FRAME_WAIT);
    futures::future::select(receiver, timeout).await;
}

/// Waits until the folder's files are indexed, or the index is off, or it takes too long.
async fn wait_for_index(target: &Target, cx: &mut AsyncApp) {
    let started = Instant::now();
    while started.elapsed() < INDEX_WAIT {
        let status = ask(cx, target, |workspace, _, _| {
            workspace.perf_services().index
        });
        if matches!(
            status,
            Some(IndexStatus::Ready(_) | IndexStatus::Off) | None
        ) {
            return;
        }
        cx.background_executor()
            .timer(Duration::from_millis(100))
            .await;
    }
}

/// Memory and processor use of a window at rest.
async fn at_rest(metrics: &mut Metrics, cx: &mut AsyncApp) {
    let Some(before) = vireo_platform::usage::current() else {
        metrics.note("this system cannot say what the process uses");
        return;
    };
    let started = Instant::now();
    cx.background_executor().timer(IDLE).await;
    let Some(after) = vireo_platform::usage::current() else {
        return;
    };
    let share = after.cpu_share_since(&before, started.elapsed());
    metrics.add("idle_resident_mb", mebibytes(after.resident_bytes), "MiB");
    metrics.add("idle_private_mb", mebibytes(after.private_bytes), "MiB");
    metrics.add("idle_cpu_percent", share * 100.0, "%");
}

/// Opens `file` and times it to the first frame that draws it, and to the moment the whole of it
/// is there, which is the same for a file that is read before it is shown, and times the frame in
/// which the whole of a large file takes the place of its start. The number of its lines once it
/// is all there.
async fn open(
    metrics: &mut Metrics,
    target: &Target,
    file: &Path,
    cx: &mut AsyncApp,
) -> Option<usize> {
    let started = Instant::now();
    let path = file.to_path_buf();
    ask(cx, target, |workspace, window, cx| {
        workspace.perf_start_capture(cx);
        workspace.perf_open(path, window, cx);
    })?;
    let mut shown = false;
    let lines = loop {
        let state = ask(cx, target, |workspace, _, cx| {
            workspace.perf_file_state(file, cx)
        })
        .flatten();
        if let Some(state) = state {
            if state.drawn && !shown {
                shown = true;
                metrics.add(
                    "large_file_first_screen_ms",
                    millis(started.elapsed()),
                    "ms",
                );
            }
            if shown && !state.loading {
                metrics.add("large_file_loaded_ms", millis(started.elapsed()), "ms");
                break state.lines;
            }
        }
        if started.elapsed() > OPEN_WAIT {
            metrics.note("the file was not shown in full in time");
            return None;
        }
        cx.background_executor().timer(POLL).await;
    };
    // The frame that draws the whole text is the first after it arrives: wait for it and for the
    // one after, so that the capture holds it among its last two, and take the longer.
    if let Some(window) = ask(cx, target, |_, window, _| window.window_handle()) {
        next_frame(cx, window).await;
        next_frame(cx, window).await;
    }
    let capture = ask(cx, target, |workspace, _, cx| {
        workspace.perf_finish_capture(cx)
    })
    .unwrap_or_default();
    metrics.add_frames("open", &capture);
    let tail = capture.frames.len().saturating_sub(2);
    if let Some(swap) = capture.frames[tail..].iter().max() {
        metrics.add("large_file_swap_frame_ms", millis(*swap), "ms");
    }
    Some(lines)
}

/// Scrolls down the file a few lines for each frame, as a wheel spun hard does.
async fn scroll(metrics: &mut Metrics, target: &Target, cx: &mut AsyncApp) {
    ask(cx, target, |workspace, _, cx| {
        workspace.perf_start_capture(cx);
    });
    for step in 0..SCROLL_FRAMES {
        let line = step as f32 * SCROLL_LINES;
        let Some(window) = ask(cx, target, |workspace, window, cx| {
            workspace.perf_scroll_to(line, cx);
            window.window_handle()
        }) else {
            return;
        };
        next_frame(cx, window).await;
    }
    let capture = ask(cx, target, |workspace, _, cx| {
        workspace.perf_finish_capture(cx)
    });
    metrics.add_frames("scroll", &capture.unwrap_or_default());
}

/// Types into the middle of the file, one key for each frame.
async fn typing(metrics: &mut Metrics, target: &Target, lines: usize, cx: &mut AsyncApp) {
    let middle = lines / 2;
    ask(cx, target, |workspace, _, cx| {
        workspace.perf_put_cursor_at(middle, cx);
        workspace.perf_start_capture(cx);
    });
    for _ in 0..KEYS {
        let Some(window) = ask(cx, target, |_, window, _| window.window_handle()) else {
            return;
        };
        cx.update(|cx| {
            let _ = window.update(cx, |_, window, cx| {
                window.dispatch_keystroke(Keystroke::parse("a").expect("a key"), cx)
            });
        });
        next_frame(cx, window).await;
    }
    let capture = ask(cx, target, |workspace, _, cx| {
        workspace.perf_finish_capture(cx)
    });
    metrics.add_keys(&capture.unwrap_or_default());
}

/// The figures of a run and what went wrong in it.
#[derive(Default)]
struct Metrics {
    values: Map<String, Value>,
    notes: Vec<String>,
}

impl Metrics {
    fn add(&mut self, name: &str, value: f64, unit: &str) {
        let value = (value * 1000.0).round() / 1000.0;
        self.values
            .insert(name.to_owned(), json!({ "value": value, "unit": unit }));
    }

    fn note(&mut self, note: &str) {
        tracing::warn!("{note}");
        self.notes.push(note.to_owned());
    }

    /// The frames of a stretch of scrolling: how long the typical, the slow and the slowest
    /// took, and how many missed the frame of a screen of 120 Hz.
    fn add_frames(&mut self, name: &str, capture: &Capture) {
        let Some(summary) = Summary::of(&capture.frames) else {
            self.note(&format!("no frame was drawn while the run measured {name}"));
            return;
        };
        self.add(
            &format!("{name}_frame_median_ms"),
            millis(summary.median),
            "ms",
        );
        self.add(&format!("{name}_frame_p95_ms"), millis(summary.p95), "ms");
        self.add(&format!("{name}_frame_p99_ms"), millis(summary.p99), "ms");
        self.add(
            &format!("{name}_frame_worst_ms"),
            millis(summary.worst),
            "ms",
        );
        self.add(
            &format!("{name}_late_frames_percent"),
            summary.share_over(FRAME) * 100.0,
            "%",
        );
        self.add(
            &format!("{name}_frames"),
            capture.frames.len() as f64,
            "frames",
        );
    }

    /// The time from each key to the end of the frame that showed it.
    fn add_keys(&mut self, capture: &Capture) {
        let Some(summary) = Summary::of(&capture.keys) else {
            self.note("no key was shown while the run typed");
            return;
        };
        self.add("key_to_paint_first_ms", millis(capture.keys[0]), "ms");
        self.add("key_to_paint_median_ms", millis(summary.median), "ms");
        self.add("key_to_paint_p95_ms", millis(summary.p95), "ms");
        self.add("key_to_paint_worst_ms", millis(summary.worst), "ms");
        self.add(
            "key_frame_p95_ms",
            millis(Summary::of(&capture.frames).map_or(Duration::ZERO, |s| s.p95)),
            "ms",
        );
    }

    fn report(&self) -> Value {
        json!({
            "schema": 1,
            "source": "window",
            "os": std::env::consts::OS,
            "metrics": self.values,
            "notes": self.notes,
        })
    }
}

/// How a stretch of times was distributed.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Summary {
    median: Duration,
    p95: Duration,
    p99: Duration,
    worst: Duration,
    /// Every time, shortest first.
    sorted: Vec<Duration>,
}

impl Summary {
    /// `None` for no times at all.
    fn of(times: &[Duration]) -> Option<Self> {
        let mut sorted = times.to_vec();
        sorted.sort_unstable();
        let at = |percent: usize| {
            let rank = (percent * sorted.len()).div_ceil(100).max(1);
            sorted.get(rank - 1).copied()
        };
        Some(Self {
            median: at(50)?,
            p95: at(95)?,
            p99: at(99)?,
            worst: *sorted.last()?,
            sorted: sorted.clone(),
        })
    }

    /// The share of the times that were longer than `limit`, from 0 to 1.
    fn share_over(&self, limit: Duration) -> f64 {
        let over = self.sorted.iter().filter(|&&time| time > limit).count();
        over as f64 / self.sorted.len() as f64
    }
}

fn millis(time: Duration) -> f64 {
    time.as_secs_f64() * 1000.0
}

fn mebibytes(bytes: u64) -> f64 {
    bytes as f64 / f64::from(1_u32 << 20)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ms(millis: u64) -> Duration {
        Duration::from_millis(millis)
    }

    #[test]
    fn a_stretch_is_summed_up_by_nearest_rank() {
        assert_eq!(Summary::of(&[]), None);
        let times: Vec<Duration> = (1..=100).rev().map(ms).collect();
        let summary = Summary::of(&times).expect("some times");
        assert_eq!(
            (summary.median, summary.p95, summary.p99, summary.worst),
            (ms(50), ms(95), ms(99), ms(100))
        );
        assert!((summary.share_over(ms(90)) - 0.10).abs() < 1e-9);
        assert!(summary.share_over(ms(100)).abs() < 1e-9);
    }

    #[test]
    fn frames_that_missed_a_screen_of_120_hertz_are_counted() {
        let capture = Capture {
            frames: vec![ms(2), ms(3), ms(9), ms(4)],
            keys: Vec::new(),
            editor_frames: 4,
        };
        let mut metrics = Metrics::default();
        metrics.add_frames("scroll", &capture);
        assert_eq!(
            metrics.values["scroll_late_frames_percent"]["value"],
            json!(25.0)
        );
        assert_eq!(metrics.values["scroll_frame_worst_ms"]["value"], json!(9.0));
        assert_eq!(metrics.values["scroll_frames"]["unit"], json!("frames"));
    }

    #[test]
    fn a_run_that_drew_nothing_says_so_instead_of_reporting_zero() {
        let mut metrics = Metrics::default();
        metrics.add_frames("scroll", &Capture::default());
        metrics.add_keys(&Capture::default());
        assert!(metrics.values.is_empty());
        assert_eq!(metrics.notes.len(), 2);
        assert_eq!(metrics.report()["notes"].as_array().map(Vec::len), Some(2));
    }
}
