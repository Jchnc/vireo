//! Measures the speed budgets of Vireo that need no window, and prints them as JSON.
//!
//! `cargo xtask perf` runs this release build and compares what it prints with the budgets of
//! `ARCHITECTURE.md`. Everything here runs on any machine: a file system, a processor, nothing
//! else. What needs a window (the first frame, scrolling, keys, memory at rest) is measured by
//! Vireo itself, started with `VIREO_PERF_RUN`; see `vireo_workspace::perf_run`.

use std::fs::File;
use std::io::{BufWriter, Write as _};
use std::path::Path;
use std::time::{Duration, Instant};

use anyhow::{Context as _, Result};
use serde_json::{Value, json};
use vireo_editor_core::{Buffer, Editor};
use vireo_language::LanguageRegistry;
use vireo_theme::ThemeRegistry;

/// The size of the large file, in MiB, when `--large-mb` does not say.
const LARGE_MB: usize = 1024;
/// What the first screen of a file is read from: a few hundred lines.
const FIRST_SCREEN_BYTES: usize = 256 * 1024;
/// Repeats of the quick measurements, after one that is thrown away.
const RUNS: usize = 21;
/// Cursors of the multi-cursor edit, as in the benchmarks of `vireo-editor-core`.
const CURSORS: usize = 1_000;

fn main() -> Result<()> {
    let mut large_mb = LARGE_MB;
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--large-mb" => {
                large_mb = args
                    .next()
                    .and_then(|value| value.parse().ok())
                    .context("--large-mb takes a number of MiB")?;
            }
            other => anyhow::bail!("unknown option: {other}"),
        }
    }
    let mut metrics = Vec::new();
    metrics.extend(startup_steps());
    metrics.extend(editing());
    metrics.extend(large_file(large_mb)?);
    let report = json!({
        "schema": 1,
        "source": "headless",
        "os": std::env::consts::OS,
        "metrics": Value::Object(metrics.into_iter().collect()),
    });
    println!("{}", serde_json::to_string_pretty(&report)?);
    Ok(())
}

/// A measurement in the form the report holds it.
type Metric = (String, Value);

fn metric(name: &str, value: f64, unit: &str) -> Metric {
    // Microsecond resolution is more than these have.
    let value = (value * 1000.0).round() / 1000.0;
    (name.to_owned(), json!({ "value": value, "unit": unit }))
}

fn millis(time: Duration) -> f64 {
    time.as_secs_f64() * 1000.0
}

/// The time of `step`, `RUNS` times after a first run that is not counted, sorted.
fn timed<T>(mut step: impl FnMut() -> T) -> Vec<Duration> {
    drop(std::hint::black_box(step()));
    let mut times: Vec<Duration> = (0..RUNS)
        .map(|_| {
            let started = Instant::now();
            drop(std::hint::black_box(step()));
            started.elapsed()
        })
        .collect();
    times.sort_unstable();
    times
}

fn median(sorted: &[Duration]) -> Duration {
    sorted[sorted.len() / 2]
}

/// The value that `percent` of the sorted samples are at or under.
fn percentile(sorted: &[Duration], percent: usize) -> Duration {
    let rank = (percent * sorted.len()).div_ceil(100).max(1);
    sorted[rank - 1]
}

/// What the first frame waits for besides the window that needs no window to measure: the
/// themes and the languages.
fn startup_steps() -> Vec<Metric> {
    let themes = median(&timed(ThemeRegistry::with_builtins));
    let languages = median(&timed(LanguageRegistry::new));
    vec![
        metric("startup_steps_ms", millis(themes + languages), "ms"),
        metric("startup_themes_ms", millis(themes), "ms"),
        metric("startup_languages_ms", millis(languages), "ms"),
    ]
}

/// A source file of about `bytes`, made of long enough lines to look like code.
fn source(bytes: usize) -> String {
    let line = "let value = compute(index, offset) + 42; // padding\n";
    line.repeat(bytes / line.len())
}

/// How long the editing core takes to apply a key, which is all of a key's cost that does not
/// depend on a window: one cursor, and a thousand, in a file of 10 MB.
fn editing() -> Vec<Metric> {
    let text = source(10 << 20);
    let mut single = Editor::new(Buffer::new(&text));
    let middle = single
        .buffer()
        .rope()
        .line_to_byte(single.buffer().line_count() / 2);
    single.set_cursor(middle, false);
    let one = timed(|| {
        single.type_text("x");
        single.backspace();
    });

    let mut many = Editor::new(Buffer::new(&text));
    let step = many.buffer().line_count() / CURSORS;
    for index in 0..CURSORS {
        let offset = many.buffer().rope().line_to_byte(index * step) + 4;
        many.add_cursor(offset);
    }
    let thousand = timed(|| {
        many.type_text("x");
        many.backspace();
    });
    vec![
        metric("edit_one_cursor_ms", millis(percentile(&one, 95)), "ms"),
        metric(
            "edit_thousand_cursors_ms",
            millis(percentile(&thousand, 95)),
            "ms",
        ),
    ]
}

/// Opening a file of `megabytes`: how long its first screen takes to read, how long all of it
/// does, and what a key costs once it is open.
fn large_file(megabytes: usize) -> Result<Vec<Metric>> {
    let dir = tempfile::tempdir().context("a folder for the large file")?;
    let path = dir.path().join("large.rs");
    generate(&path, megabytes)?;
    // What the window shows first: the start of the file, cut at a line.
    let first_screen = timed(|| {
        Editor::new(
            Buffer::open_start(&path, FIRST_SCREEN_BYTES).expect("the file was just written"),
        )
    });
    let started = Instant::now();
    let whole = Buffer::open(&path).context("reading the large file")?;
    let full = started.elapsed();
    let mut editor = Editor::new(whole);
    let middle = editor
        .buffer()
        .rope()
        .line_to_byte(editor.buffer().line_count() / 2);
    editor.set_cursor(middle, false);
    let keys = timed(|| {
        editor.type_text("x");
        editor.backspace();
    });
    Ok(vec![
        metric(
            "large_file_first_screen_ms",
            millis(median(&first_screen)),
            "ms",
        ),
        metric("large_file_full_load_ms", millis(full), "ms"),
        metric("large_file_edit_ms", millis(percentile(&keys, 95)), "ms"),
    ])
}

/// Writes `megabytes` MiB of lines of code to `path`.
fn generate(path: &Path, megabytes: usize) -> Result<()> {
    let mut writer = BufWriter::new(File::create(path).context("creating the large file")?);
    let target = megabytes * 1024 * 1024;
    let (mut written, mut number) = (0, 0_usize);
    while written < target {
        let line = format!(
            "    let value_{number} = compute(&context, {number}, \"item\").unwrap_or_default(); // héllo\n"
        );
        writer.write_all(line.as_bytes())?;
        written += line.len();
        number += 1;
    }
    writer.flush()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn percentiles_take_the_nearest_rank() {
        let sorted: Vec<Duration> = (1..=20).map(Duration::from_millis).collect();
        assert_eq!(median(&sorted), Duration::from_millis(11));
        assert_eq!(percentile(&sorted, 95), Duration::from_millis(19));
        assert_eq!(percentile(&sorted, 100), Duration::from_millis(20));
        assert_eq!(percentile(&sorted, 1), Duration::from_millis(1));
    }

    #[test]
    fn a_metric_is_rounded_to_microseconds() {
        let (name, value) = metric("a", 1.234_567_8, "ms");
        assert_eq!(name, "a");
        assert_eq!(value["value"], json!(1.235));
        assert_eq!(value["unit"], json!("ms"));
    }

    #[test]
    fn a_small_large_file_reports_every_measure() {
        let metrics = large_file(2).expect("measured");
        let names: Vec<&str> = metrics.iter().map(|(name, _)| name.as_str()).collect();
        assert_eq!(
            names,
            [
                "large_file_first_screen_ms",
                "large_file_full_load_ms",
                "large_file_edit_ms"
            ]
        );
    }
}
