//! `cargo xtask perf`: measures the speed budgets of `ARCHITECTURE.md` on a release build and
//! fails when one is exceeded by more than a tolerance.
//!
//! Two kinds of figures are taken. The *headless* ones need no window (`vireo-perf`): the first
//! screen of a large file, the cost of a key in the editing core, the steps before the first
//! frame. The *window* ones start the release program: the time to its first frame
//! (`--startup-time`, the median of several launches) and a scripted run (`VIREO_PERF_RUN`, see
//! `vireo_workspace::perf_run`) that opens a folder and a large file in a window of its own and
//! reads off scrolling, keys, memory and processor use at rest. A window needs a display, so on
//! a machine without one only `--headless` works.
//!
//! The run is a gate, not a benchmark: each figure is compared with its budget and passes when it
//! is within it, is reported as over budget when it exceeds it by less than the tolerance, and
//! fails when it exceeds it by more. A figure of the window run is the median of the runs.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::fs::{self, File};
use std::io::{BufWriter, Write as _};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use serde_json::{Value, json};

use crate::cargo;

/// How much a figure may exceed its budget before the run fails, as a factor of it.
const DEFAULT_TOLERANCE: f64 = 1.25;
/// Launches measured for the time to the first frame, after two that are thrown away.
const DEFAULT_STARTUP_RUNS: usize = 15;
/// Scripted runs of the window; each figure is their median.
const DEFAULT_WINDOW_RUNS: usize = 3;
/// The size of the large file, in MiB.
const DEFAULT_LARGE_MB: usize = 1024;
/// How long a scripted run may take before it is stopped.
const WINDOW_TIMEOUT: Duration = Duration::from_secs(600);
/// How long one launch to the first frame may take.
const STARTUP_TIMEOUT: Duration = Duration::from_secs(60);
/// The variable that moves the program's configuration folder.
const CONFIG_VAR: &str = "VIREO_CONFIG_DIR";
/// A frame of a screen of 120 Hz, which is the budget of a key and of a scrolled frame.
const FRAME_MS: f64 = 8.33;

/// Where a figure comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Source {
    /// `vireo-perf`: needs no window.
    Headless,
    /// The release program, in a window.
    Window,
}

impl Source {
    fn name(self) -> &'static str {
        match self {
            Self::Headless => "headless",
            Self::Window => "window",
        }
    }
}

/// A budget: the figure `metric` of `source` must not exceed `limit`.
struct Gate {
    source: Source,
    metric: &'static str,
    limit: f64,
    /// What the figure is, as the table says it.
    what: &'static str,
}

/// The budgets of `ARCHITECTURE.md`, as figures. Idle memory is the private bytes of the process,
/// which is the memory a task manager lists for it: the working set counts pages of the graphics
/// driver and of the system's libraries that belong to no one.
const GATES: &[Gate] = &[
    Gate {
        source: Source::Window,
        metric: "startup_ms",
        limit: 150.0,
        what: "cold start to first frame (median of launches)",
    },
    Gate {
        source: Source::Window,
        metric: "key_to_paint_p95_ms",
        limit: FRAME_MS,
        what: "key press to the end of its frame (95th percentile)",
    },
    Gate {
        source: Source::Window,
        metric: "large_file_first_screen_ms",
        limit: 300.0,
        what: "open a 1 GB file, first screen",
    },
    Gate {
        source: Source::Window,
        metric: "scroll_frame_p99_ms",
        limit: FRAME_MS,
        what: "frame while scrolling a large file (99th percentile)",
    },
    Gate {
        source: Source::Window,
        metric: "idle_private_mb",
        limit: 150.0,
        what: "idle memory, medium project (private bytes)",
    },
    Gate {
        source: Source::Window,
        metric: "idle_cpu_percent",
        limit: 1.0,
        what: "idle processor, medium project (share of one core)",
    },
    Gate {
        source: Source::Headless,
        metric: "large_file_first_screen_ms",
        limit: 300.0,
        what: "read the first screen of a 1 GB file",
    },
    Gate {
        source: Source::Headless,
        metric: "edit_one_cursor_ms",
        limit: FRAME_MS,
        what: "type a character and delete it, 10 MB (95th percentile)",
    },
    Gate {
        source: Source::Headless,
        metric: "edit_thousand_cursors_ms",
        limit: FRAME_MS,
        what: "the same at 1,000 cursors (95th percentile)",
    },
    Gate {
        source: Source::Headless,
        metric: "startup_steps_ms",
        limit: 150.0,
        what: "themes and languages, before the first frame",
    },
];

/// What was asked of the command.
struct Options {
    headless_only: bool,
    tolerance: f64,
    startup_runs: usize,
    window_runs: usize,
    large_mb: usize,
    project: Option<PathBuf>,
    out: Option<PathBuf>,
    skip_build: bool,
}

impl Options {
    fn parse(args: impl Iterator<Item = String>) -> Result<Self> {
        let mut options = Self {
            headless_only: false,
            tolerance: DEFAULT_TOLERANCE,
            startup_runs: DEFAULT_STARTUP_RUNS,
            window_runs: DEFAULT_WINDOW_RUNS,
            large_mb: DEFAULT_LARGE_MB,
            project: None,
            out: None,
            skip_build: false,
        };
        let mut args = args.peekable();
        while let Some(arg) = args.next() {
            let mut value =
                |name: &str| args.next().with_context(|| format!("{name} needs a value"));
            match arg.as_str() {
                "--headless" => options.headless_only = true,
                "--no-build" => options.skip_build = true,
                "--tolerance" => options.tolerance = number(&value("--tolerance")?)?,
                "--startup-runs" => options.startup_runs = count(&value("--startup-runs")?)?,
                "--window-runs" => options.window_runs = count(&value("--window-runs")?)?,
                "--large-mb" => options.large_mb = count(&value("--large-mb")?)?,
                "--project" => options.project = Some(PathBuf::from(value("--project")?)),
                "--out" => options.out = Some(PathBuf::from(value("--out")?)),
                other => bail!("unknown option for perf: {other}"),
            }
        }
        if options.tolerance < 1.0 {
            bail!("--tolerance is a factor of the budget and cannot be under 1");
        }
        Ok(options)
    }
}

fn number(text: &str) -> Result<f64> {
    text.parse()
        .ok()
        .filter(|value: &f64| value.is_finite())
        .with_context(|| format!("{text} is not a number"))
}

fn count(text: &str) -> Result<usize> {
    text.parse()
        .ok()
        .filter(|&value| value > 0)
        .with_context(|| format!("{text} is not a count above zero"))
}

/// Builds the release programs, takes the figures and checks them against the budgets.
pub fn run(root: &Path, target: &Path, args: impl Iterator<Item = String>) -> Result<()> {
    let options = Options::parse(args)?;
    let out = options.out.clone().unwrap_or_else(|| target.join("perf"));
    fs::create_dir_all(&out).with_context(|| format!("could not create {}", out.display()))?;
    let release = target.join("release");

    if !options.skip_build {
        let mut build = vec!["build", "--release", "--package", "vireo-perf"];
        if !options.headless_only {
            build.extend(["--package", "vireo-app"]);
        }
        cargo(root, &build)?;
    }

    let mut readings: BTreeMap<(Source, String), Reading> = BTreeMap::new();
    let headless = headless(&release, &out, options.large_mb)?;
    readings.extend(metrics_of(&headless, Source::Headless));
    if !options.headless_only {
        let project = options
            .project
            .clone()
            .unwrap_or_else(|| root.to_path_buf());
        for (name, reading) in window(&release, &out, &project, &options)? {
            readings.insert((Source::Window, name), reading);
        }
    }

    let verdicts = judge(GATES, &readings, options.tolerance, options.headless_only);
    println!("{}", table(&verdicts, options.tolerance));
    let report = report_of(&readings, &verdicts, options.tolerance);
    let path = out.join("perf.json");
    fs::write(&path, serde_json::to_string_pretty(&report)?)
        .with_context(|| format!("could not write {}", path.display()))?;
    println!("report: {}", path.display());
    if verdicts.iter().any(|row| row.verdict == Verdict::Fail) {
        bail!(
            "a speed budget is exceeded by more than {:.0}%",
            (options.tolerance - 1.0) * 100.0
        );
    }
    Ok(())
}

/// A figure and its unit.
#[derive(Debug, Clone, PartialEq)]
struct Reading {
    value: f64,
    unit: String,
}

/// The figures of a report of `vireo-perf` or of a scripted run.
fn metrics_of(report: &Value, source: Source) -> Vec<((Source, String), Reading)> {
    let Some(metrics) = report["metrics"].as_object() else {
        return Vec::new();
    };
    metrics
        .iter()
        .filter_map(|(name, metric)| {
            let value = metric["value"].as_f64()?;
            let unit = metric["unit"].as_str().unwrap_or_default().to_owned();
            Some(((source, name.clone()), Reading { value, unit }))
        })
        .collect()
}

/// How a figure stands to its budget.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Verdict {
    /// Within the budget.
    Pass,
    /// Over the budget, but by less than the tolerance.
    Over,
    /// Over the budget by more than the tolerance.
    Fail,
    /// Not measured, for lack of a window or because the run did not get that far.
    Missing,
    /// Not asked for in this run.
    Skipped,
}

struct Row {
    gate: &'static Gate,
    reading: Option<Reading>,
    verdict: Verdict,
}

/// Compares each budget with its figure.
fn judge(
    gates: &'static [Gate],
    readings: &BTreeMap<(Source, String), Reading>,
    tolerance: f64,
    headless_only: bool,
) -> Vec<Row> {
    gates
        .iter()
        .map(|gate| {
            let reading = readings
                .get(&(gate.source, gate.metric.to_owned()))
                .cloned();
            let verdict = match &reading {
                _ if headless_only && gate.source == Source::Window => Verdict::Skipped,
                None => Verdict::Missing,
                Some(reading) if reading.value <= gate.limit => Verdict::Pass,
                Some(reading) if reading.value <= gate.limit * tolerance => Verdict::Over,
                Some(_) => Verdict::Fail,
            };
            Row {
                gate,
                reading,
                verdict,
            }
        })
        .collect()
}

/// A readable table of the verdicts.
fn table(rows: &[Row], tolerance: f64) -> String {
    let mut text = format!(
        "{:<8} {:<54} {:>12} {:>10}  {}\n",
        "from", "budget", "measured", "limit", "verdict"
    );
    for row in rows {
        let measured = row.reading.as_ref().map_or_else(
            || "-".to_owned(),
            |reading| format!("{} {}", shown(reading.value), reading.unit),
        );
        let verdict = match row.verdict {
            Verdict::Pass => "ok".to_owned(),
            Verdict::Over => format!(
                "over budget, within {:.0}% tolerance",
                (tolerance - 1.0) * 100.0
            ),
            Verdict::Fail => "FAILED".to_owned(),
            Verdict::Missing => "not measured".to_owned(),
            Verdict::Skipped => "skipped".to_owned(),
        };
        let _ = writeln!(
            text,
            "{:<8} {:<54} {:>12} {:>10.2}  {verdict}",
            row.gate.source.name(),
            row.gate.what,
            measured,
            row.gate.limit,
        );
    }
    text
}

/// A figure for the table: two decimals, and three for what is under a tenth, which would
/// otherwise read as zero.
fn shown(value: f64) -> String {
    if value != 0.0 && value.abs() < 0.1 {
        format!("{value:.3}")
    } else {
        format!("{value:.2}")
    }
}

/// Everything measured and every verdict, for a person to read and a job to keep.
fn report_of(
    readings: &BTreeMap<(Source, String), Reading>,
    rows: &[Row],
    tolerance: f64,
) -> Value {
    let mut figures = serde_json::Map::new();
    for ((source, name), reading) in readings {
        figures
            .entry(source.name())
            .or_insert_with(|| json!({}))
            .as_object_mut()
            .expect("an object was just made")
            .insert(
                name.clone(),
                json!({ "value": reading.value, "unit": reading.unit }),
            );
    }
    let gates: Vec<Value> = rows
        .iter()
        .map(|row| {
            json!({
                "source": row.gate.source.name(),
                "metric": row.gate.metric,
                "limit": row.gate.limit,
                "value": row.reading.as_ref().map(|reading| reading.value),
                "verdict": format!("{:?}", row.verdict).to_lowercase(),
            })
        })
        .collect();
    json!({
        "schema": 1,
        "os": std::env::consts::OS,
        "tolerance": tolerance,
        "passed": rows.iter().all(|row| row.verdict != Verdict::Fail),
        "figures": figures,
        "gates": gates,
    })
}

/// Runs `vireo-perf` and parses what it prints.
fn headless(release: &Path, out: &Path, large_mb: usize) -> Result<Value> {
    let program = release.join(format!("vireo-perf{}", std::env::consts::EXE_SUFFIX));
    println!("running: {} --large-mb {large_mb}", program.display());
    let output = Command::new(&program)
        .args(["--large-mb", &large_mb.to_string()])
        .stderr(Stdio::inherit())
        .output()
        .with_context(|| format!("could not run {}", program.display()))?;
    if !output.status.success() {
        bail!("{} exited with {}", program.display(), output.status);
    }
    fs::write(out.join("headless.json"), &output.stdout)?;
    serde_json::from_slice(&output.stdout).context("vireo-perf printed something else than JSON")
}

/// The figures of the release program in a window: the time to its first frame, then those of
/// the scripted runs.
fn window(
    release: &Path,
    out: &Path,
    project: &Path,
    options: &Options,
) -> Result<Vec<(String, Reading)>> {
    let program = release.join(format!("vireo{}", std::env::consts::EXE_SUFFIX));
    if !program.is_file() {
        bail!(
            "{} is missing; build it without --no-build",
            program.display()
        );
    }
    let mut figures = Vec::new();
    let startup = startup_times(&program, out, options.startup_runs)?;
    figures.push((
        "startup_ms".to_owned(),
        Reading {
            value: median(&startup),
            unit: "ms".to_owned(),
        },
    ));
    figures.push((
        "startup_worst_ms".to_owned(),
        Reading {
            value: startup.iter().copied().fold(0.0, f64::max),
            unit: "ms".to_owned(),
        },
    ));

    let large = large_file(out, options.large_mb)?;
    let mut runs: BTreeMap<String, Vec<Reading>> = BTreeMap::new();
    for number in 1..=options.window_runs {
        println!("scripted run {number} of {}", options.window_runs);
        let report = scripted_run(&program, out, project, &large, number)?;
        for notes in report["notes"].as_array().into_iter().flatten() {
            eprintln!("note: {}", notes.as_str().unwrap_or_default());
        }
        for ((_, name), reading) in metrics_of(&report, Source::Window) {
            runs.entry(name).or_default().push(reading);
        }
    }
    for (name, readings) in runs {
        let values: Vec<f64> = readings.iter().map(|reading| reading.value).collect();
        figures.push((
            name,
            Reading {
                value: median(&values),
                unit: readings[0].unit.clone(),
            },
        ));
    }
    Ok(figures)
}

/// The middle of `values`, the mean of the two middle ones when there is an even number.
fn median(values: &[f64]) -> f64 {
    let mut sorted = values.to_vec();
    sorted.sort_by(f64::total_cmp);
    match sorted.len() {
        0 => 0.0,
        len if len % 2 == 1 => sorted[len / 2],
        len => f64::midpoint(sorted[len / 2 - 1], sorted[len / 2]),
    }
}

/// A folder for the configuration of one launch, new each time so that no launch finds the
/// session, the web view's profile or the instance of another.
fn fresh_config(out: &Path, name: &str) -> Result<PathBuf> {
    let folder = out.join(name);
    if folder.exists() {
        fs::remove_dir_all(&folder)
            .with_context(|| format!("could not clear {}", folder.display()))?;
    }
    fs::create_dir_all(&folder)?;
    Ok(folder)
}

/// Milliseconds from the start of the program to its first frame, for each launch after two that
/// warm the system's caches.
fn startup_times(program: &Path, out: &Path, runs: usize) -> Result<Vec<f64>> {
    println!("measuring {runs} launches to the first frame");
    let mut times = Vec::new();
    for launch in 0..runs + 2 {
        let config = fresh_config(out, "config-startup")?;
        let printed = out.join("startup.txt");
        let mut command = Command::new(program);
        command
            .arg("--startup-time")
            .env(CONFIG_VAR, &config)
            .stdout(File::create(&printed)?)
            .stderr(Stdio::null());
        wait(command, STARTUP_TIMEOUT).context("a launch to the first frame did not finish")?;
        let micros: f64 = fs::read_to_string(&printed)?
            .trim()
            .parse()
            .context("the program printed no time")?;
        if launch >= 2 {
            times.push(micros / 1000.0);
        }
    }
    Ok(times)
}

/// The path of the large file in `out`, written when it is not there already with the right size.
fn large_file(out: &Path, megabytes: usize) -> Result<PathBuf> {
    let path = out.join("large.rs");
    let wanted = megabytes * 1024 * 1024;
    // The lines are not of one length, so the file is a little over the size asked for.
    if fs::metadata(&path).is_ok_and(|meta| {
        usize::try_from(meta.len()).is_ok_and(|len| len >= wanted && len < wanted + 4096)
    }) {
        return Ok(path);
    }
    println!("writing {megabytes} MiB to {}", path.display());
    let mut writer = BufWriter::new(File::create(&path)?);
    let (mut written, mut number) = (0_usize, 0_usize);
    while written < wanted {
        let line = format!(
            "    let value_{number} = compute(&context, {number}, \"item\").unwrap_or_default(); // héllo\n"
        );
        writer.write_all(line.as_bytes())?;
        written += line.len();
        number += 1;
    }
    writer.flush()?;
    Ok(path)
}

/// One scripted run of the program on `project`, with `file` to work in; its report.
fn scripted_run(
    program: &Path,
    out: &Path,
    project: &Path,
    file: &Path,
    number: usize,
) -> Result<Value> {
    let config = fresh_config(out, "config-run")?;
    let report = out.join(format!("window-{number}.json"));
    drop(fs::remove_file(&report));
    let mut command = Command::new(program);
    command
        .args(["--new-instance"])
        .arg(project)
        .env(CONFIG_VAR, &config)
        .env("VIREO_PERF_RUN", &report)
        .env("VIREO_PERF_FILE", file)
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    wait(command, WINDOW_TIMEOUT).context("a scripted run did not finish")?;
    let text = fs::read_to_string(&report)
        .with_context(|| format!("the run wrote no report to {}", report.display()))?;
    serde_json::from_str(&text).context("the report of the run is not JSON")
}

/// Runs `command` and waits for it; stops it, and says so, when it takes longer than `limit`.
fn wait(mut command: Command, limit: Duration) -> Result<()> {
    let mut child = command.spawn().context("could not start the program")?;
    let started = Instant::now();
    loop {
        if let Some(status) = child.try_wait()? {
            if status.success() {
                return Ok(());
            }
            bail!("the program exited with {status}");
        }
        if started.elapsed() > limit {
            drop(child.kill());
            drop(child.wait());
            bail!("the program was stopped after {} s", limit.as_secs());
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn readings(list: &[(Source, &str, f64)]) -> BTreeMap<(Source, String), Reading> {
        list.iter()
            .map(|&(source, name, value)| {
                (
                    (source, name.to_owned()),
                    Reading {
                        value,
                        unit: "ms".to_owned(),
                    },
                )
            })
            .collect()
    }

    fn verdict_of(rows: &[Row], source: Source, metric: &str) -> Verdict {
        rows.iter()
            .find(|row| row.gate.source == source && row.gate.metric == metric)
            .map(|row| row.verdict)
            .expect("a gate for it")
    }

    #[test]
    fn a_figure_within_its_budget_passes_and_one_beyond_the_tolerance_fails() {
        let figures = readings(&[
            (Source::Window, "startup_ms", 150.0),
            (Source::Window, "large_file_first_screen_ms", 360.0),
            (Source::Window, "key_to_paint_p95_ms", 12.0),
        ]);
        let rows = judge(GATES, &figures, 1.25, false);
        assert_eq!(
            verdict_of(&rows, Source::Window, "startup_ms"),
            Verdict::Pass
        );
        // 360 is over 300 by 20%.
        assert_eq!(
            verdict_of(&rows, Source::Window, "large_file_first_screen_ms"),
            Verdict::Over
        );
        // 12 is over 8.33 by 44%.
        assert_eq!(
            verdict_of(&rows, Source::Window, "key_to_paint_p95_ms"),
            Verdict::Fail
        );
        assert_eq!(
            verdict_of(&rows, Source::Window, "idle_private_mb"),
            Verdict::Missing
        );
    }

    #[test]
    fn a_looser_tolerance_forgives_what_a_tighter_one_does_not() {
        let figures = readings(&[(Source::Headless, "edit_one_cursor_ms", 20.0)]);
        let tight = judge(GATES, &figures, 1.25, true);
        let loose = judge(GATES, &figures, 3.0, true);
        assert_eq!(
            verdict_of(&tight, Source::Headless, "edit_one_cursor_ms"),
            Verdict::Fail
        );
        assert_eq!(
            verdict_of(&loose, Source::Headless, "edit_one_cursor_ms"),
            Verdict::Over
        );
    }

    #[test]
    fn a_headless_run_leaves_the_window_budgets_out() {
        let rows = judge(GATES, &BTreeMap::new(), 1.25, true);
        assert_eq!(
            verdict_of(&rows, Source::Window, "startup_ms"),
            Verdict::Skipped
        );
        assert_eq!(
            verdict_of(&rows, Source::Headless, "edit_one_cursor_ms"),
            Verdict::Missing
        );
    }

    #[test]
    fn the_figures_of_a_report_are_read_with_their_units() {
        let report = json!({
            "metrics": {
                "idle_private_mb": { "value": 91.5, "unit": "MiB" },
                "broken": { "unit": "ms" },
            }
        });
        let figures = metrics_of(&report, Source::Window);
        assert_eq!(figures.len(), 1);
        assert_eq!(figures[0].0, (Source::Window, "idle_private_mb".to_owned()));
        assert_eq!(figures[0].1.unit, "MiB");
        assert_eq!(metrics_of(&json!({}), Source::Window).len(), 0);
    }

    #[test]
    fn the_median_of_runs_is_the_middle_one() {
        assert!((median(&[9.0, 1.0, 5.0]) - 5.0).abs() < 1e-9);
        assert!((median(&[4.0, 1.0, 2.0, 8.0]) - 3.0).abs() < 1e-9);
        assert!(median(&[]).abs() < 1e-9);
    }

    #[test]
    fn options_are_checked() {
        let parse = |list: &[&str]| Options::parse(list.iter().map(|s| (*s).to_owned()));
        let options =
            parse(&["--headless", "--tolerance", "3", "--large-mb", "64"]).expect("valid");
        assert!(options.headless_only);
        assert!((options.tolerance - 3.0).abs() < 1e-9);
        assert_eq!(options.large_mb, 64);
        assert!(parse(&["--tolerance", "0.5"]).is_err());
        assert!(parse(&["--window-runs", "0"]).is_err());
        assert!(parse(&["--large-mb"]).is_err());
        assert!(parse(&["--nonsense"]).is_err());
    }

    #[test]
    fn the_report_says_whether_the_run_passed() {
        let figures = readings(&[(Source::Headless, "edit_one_cursor_ms", 1.0)]);
        let rows = judge(GATES, &figures, 1.25, true);
        let report = report_of(&figures, &rows, 1.25);
        assert_eq!(report["passed"], json!(true));
        assert_eq!(
            report["figures"]["headless"]["edit_one_cursor_ms"]["value"],
            json!(1.0)
        );
        let failed = readings(&[(Source::Headless, "edit_one_cursor_ms", 99.0)]);
        let rows = judge(GATES, &failed, 1.25, true);
        assert_eq!(report_of(&failed, &rows, 1.25)["passed"], json!(false));
    }

    #[test]
    fn small_figures_keep_their_digits() {
        assert_eq!(shown(0.004), "0.004");
        assert_eq!(shown(0.0), "0.00");
        assert_eq!(shown(119.1049), "119.10");
        assert_eq!(shown(0.52), "0.52");
    }

    #[test]
    fn the_table_names_every_budget() {
        let rows = judge(GATES, &BTreeMap::new(), 1.25, true);
        let text = table(&rows, 1.25);
        assert_eq!(text.lines().count(), GATES.len() + 1);
        assert!(text.contains("skipped"));
        assert!(text.contains("not measured"));
    }
}
