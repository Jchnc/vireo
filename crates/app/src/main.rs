mod themes;

use std::ffi::OsString;
use std::path::PathBuf;
use std::time::Instant;

use anyhow::{Result, bail};
use tracing::{Level, debug, error, info};
use vireo_theme::Appearance;
use vireo_ui::gpui::{App, WindowAppearance};

use crate::themes::Themes;

const STARTUP_TIME_FLAG: &str = "--startup-time";

fn main() -> Result<()> {
    let started = Instant::now();

    // Cargo tasks run this program once more, to show cargo's output and
    // keep its problems apart; it has no window.
    let args: Vec<OsString> = std::env::args_os().skip(1).collect();
    if let Some(code) = vireo_workspace::run_cargo_task(&args) {
        std::process::exit(code);
    }

    init_tracing();
    record_crashes();

    let Args {
        print_startup_only,
        path,
    } = parse_args(args.into_iter())?;

    let phase = Phases(started);
    let themes = phase.time("themes loaded", || {
        Themes::load(vireo_platform::config_dir().map(|dir| dir.join("themes")))
    });

    vireo_ui::application().run(move |cx| {
        phase.time("interface initialised", || vireo_ui::init(cx));
        phase.time("workspace initialised", || vireo_workspace::init(cx));
        let themes = phase.time("theme applied", || {
            themes.activate(system_appearance(cx), cx)
        });

        let window = match phase.time("window opened", || {
            vireo_workspace::open_main_window(path, cx)
        }) {
            Ok(window) => window,
            Err(err) => {
                error!("failed to open the main window: {err:#}");
                cx.quit();
                return;
            }
        };

        let _ = window.update(cx, move |_, window, _| {
            window.on_next_frame(move |_, cx| {
                let elapsed = started.elapsed();
                if print_startup_only {
                    println!("{}", elapsed.as_micros());
                    cx.quit();
                    return;
                }
                info!(
                    startup_ms = elapsed.as_secs_f64() * 1000.0,
                    "ready in {} ms",
                    elapsed.as_millis()
                );
                themes.watch(cx);
                vireo_workspace::load_extensions(cx);
            });
        });
    });
    Ok(())
}

/// Logs how long each step of startup takes and when it ended, from the
/// start of the process, at debug level.
#[derive(Clone, Copy)]
struct Phases(Instant);

impl Phases {
    fn time<T>(self, name: &str, step: impl FnOnce() -> T) -> T {
        let begun = Instant::now();
        let result = step();
        debug!(
            took_ms = begun.elapsed().as_secs_f64() * 1000.0,
            at_ms = self.0.elapsed().as_secs_f64() * 1000.0,
            "{name}"
        );
        result
    }
}

struct Args {
    print_startup_only: bool,
    path: Option<PathBuf>,
}

fn parse_args(args: impl Iterator<Item = OsString>) -> Result<Args> {
    let mut parsed = Args {
        print_startup_only: false,
        path: None,
    };
    for arg in args {
        if arg == STARTUP_TIME_FLAG {
            parsed.print_startup_only = true;
        } else if arg.to_string_lossy().starts_with("--") {
            bail!("unknown option: {}", arg.to_string_lossy());
        } else if parsed.path.is_some() {
            bail!("only one file can be opened: {}", arg.to_string_lossy());
        } else {
            parsed.path = Some(PathBuf::from(arg));
        }
    }
    Ok(parsed)
}

fn system_appearance(cx: &App) -> Appearance {
    match cx.window_appearance() {
        WindowAppearance::Light | WindowAppearance::VibrantLight => Appearance::Light,
        WindowAppearance::Dark | WindowAppearance::VibrantDark => Appearance::Dark,
    }
}

/// Writes the message and backtrace of a crash to `crash.log` in the
/// configuration directory, which a window-only program would otherwise
/// lose, then lets the default handler run.
fn record_crashes() {
    let default = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let backtrace = std::backtrace::Backtrace::force_capture();
        let report = format!(
            "Vireo {} crashed\n{info}\n\n{backtrace}\n",
            env!("CARGO_PKG_VERSION")
        );
        error!("{info}");
        if let Some(dir) = vireo_platform::config_dir() {
            let _ = std::fs::create_dir_all(&dir);
            let _ = std::fs::write(dir.join("crash.log"), report);
        }
        default(info);
    }));
}

fn init_tracing() {
    let level = match std::env::var("VIREO_LOG").as_deref() {
        Ok("trace") => Level::TRACE,
        Ok("debug") => Level::DEBUG,
        Ok("warn") => Level::WARN,
        Ok("error") => Level::ERROR,
        _ => Level::INFO,
    };
    tracing_subscriber::fmt().with_max_level(level).init();
}
