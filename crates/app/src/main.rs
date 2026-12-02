mod themes;

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::time::Instant;

use anyhow::{Result, bail};
use futures::StreamExt as _;
use futures::channel::mpsc::{UnboundedReceiver, unbounded};
use tracing::{Level, debug, error, info};
use vireo_platform::diagnostics;
use vireo_platform::instance::{self, Endpoint, Request, Role, Server};
use vireo_theme::Appearance;
use vireo_ui::gpui::{App, QuitMode, WindowAppearance};

use crate::themes::Themes;

const STARTUP_TIME_FLAG: &str = "--startup-time";
/// Starts a Vireo of its own even when one is already running.
const NEW_INSTANCE_FLAG: &str = "--new-instance";
/// Prints the version and quits; `-V` is the short form.
const VERSION_FLAG: &str = "--version";
/// Keeps the terminal the program was started from busy until it ends, and what it prints there.
const FOREGROUND_FLAG: &str = "--foreground";

fn main() -> Result<()> {
    let started = Instant::now();

    let args: Vec<OsString> = std::env::args_os().skip(1).collect();
    if let Some(code) = run_without_window(&args) {
        std::process::exit(code);
    }

    // A copy that Finder started has the path of the system, not the one of the person.
    vireo_platform::environment::adopt_login_path();

    init_tracing();
    record_crashes();
    diagnostics::watch_fatal_errors();

    let parsed = parse_args(args.iter().cloned())?;
    // Before anything is set up: the copy that stays does all of it.
    if free_the_terminal(&args, &parsed) {
        return Ok(());
    }
    let Args {
        print_startup_only,
        new_instance,
        path,
        urls,
        ..
    } = parsed;

    // Measuring the start and asking for another instance both leave a
    // running Vireo alone.
    let (_instance, requests) = if print_startup_only || new_instance {
        (None, None)
    } else {
        match claim_instance(path.as_deref(), &urls) {
            Launch::Delegated => {
                record_handoff(path.as_deref(), urls.len());
                return Ok(());
            }
            Launch::Instance(server, requests) => (Some(server), Some(requests)),
            Launch::Alone => (None, None),
        }
    };
    if !print_startup_only {
        if !new_instance {
            diagnostics::note_previous_run();
        }
        diagnostics::record_session(&diagnostics::start_event(
            vireo_update::VERSION,
            new_instance,
        ));
    }

    let phase = Phases(started);
    let themes = phase.time("themes loaded", || {
        Themes::load(vireo_platform::config_dir().map(|dir| dir.join("themes")))
    });

    // What the system opens with Vireo, which Finder does by handing over URLs once it runs.
    let application = vireo_ui::application();
    let (opened_sender, opened) = unbounded();
    application.on_open_urls(move |urls| {
        let paths = vireo_platform::open::paths_of_urls(&urls);
        if !paths.is_empty() {
            let _ = opened_sender.unbounded_send(paths);
        }
    });
    application.run(move |cx| {
        // Closing the last window ends the application on every platform.
        cx.set_quit_mode(QuitMode::LastWindowClosed);
        phase.time("interface initialised", || vireo_ui::init(cx));
        phase.time("workspace initialised", || vireo_workspace::init(cx));
        let themes = phase.time("theme applied", || {
            themes.activate(system_appearance(cx), cx)
        });

        let window = match phase.time("window opened", || {
            vireo_workspace::open_startup_windows(path, cx)
        }) {
            Ok(window) => window,
            Err(err) => {
                error!("failed to open the main window: {err:#}");
                diagnostics::record_session(&format!("failed to open the main window: {err:#}"));
                cx.quit();
                return;
            }
        };

        vireo_workspace::open_urls(urls, cx);
        if let Some(requests) = requests {
            serve_launches(requests, cx);
        }
        serve_opened(opened, cx);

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
                // Only when started by `cargo xtask perf`.
                vireo_workspace::run_perf_script(cx);
            });
        });
    });
    // The adapters of the debugger end with the application, however it quit.
    vireo_workspace::end_debug_adapters();
    if !print_startup_only {
        diagnostics::record_exit(started.elapsed().as_secs());
    }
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

/// Notes in the logs that this launch handed `path` and `urls` web addresses over, since without
/// a window of its own it looks like a window that vanished.
fn record_handoff(path: Option<&Path>, urls: usize) {
    let paths = usize::from(path.is_some());
    info!("handed {paths} path(s) and {urls} address(es) to the running Vireo");
    diagnostics::record_session(&format!(
        "handed {paths} path(s) and {urls} address(es) to the running Vireo and exited"
    ));
}

/// How this launch stands to a Vireo that may be running already.
enum Launch {
    /// The running Vireo took over what this launch was asked to open.
    Delegated,
    /// This is the Vireo; later launches arrive on the receiver.
    Instance(Server, UnboundedReceiver<Request>),
    /// Nothing can be shared, so this Vireo runs on its own.
    Alone,
}

/// Hands `path` and the web addresses `urls` to the running Vireo of this profile, or becomes it.
fn claim_instance(path: Option<&Path>, urls: &[String]) -> Launch {
    let Some(profile) = vireo_platform::config_dir() else {
        return Launch::Alone;
    };
    let request = Request::open(path.map(absolute_path)).with_urls(urls.iter().cloned());
    let (sender, receiver) = unbounded();
    let role = instance::claim(&Endpoint::for_profile(&profile), &request, move |request| {
        let _ = sender.unbounded_send(request);
    });
    match role {
        Role::Delegated => Launch::Delegated,
        Role::Primary(server) => Launch::Instance(server, receiver),
    }
}

/// `path` as the running Vireo, which has another working folder, must read it: relative to the
/// folder this launch was started in, so `vireo .` opens the folder of the terminal.
fn absolute_path(path: &Path) -> PathBuf {
    std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf())
}

/// Opens what the launches that come after this one ask for.
fn serve_launches(mut requests: UnboundedReceiver<Request>, cx: &mut App) {
    cx.spawn(async move |cx| {
        while let Some(request) = requests.next().await {
            let (paths, urls) = (request.open.len(), request.urls.len());
            info!("another launch handed over {paths} path(s) and {urls} address(es)");
            diagnostics::record_session(&format!(
                "another launch handed over {paths} path(s) and {urls} address(es) to this Vireo"
            ));
            cx.update(|cx| {
                // With only addresses to show, the window comes forward for them.
                if !request.open.is_empty() || request.urls.is_empty() {
                    vireo_workspace::open_requested(request.open, cx);
                }
                vireo_workspace::open_urls(request.urls, cx);
            });
        }
    })
    .detach();
}

/// Opens what the system hands over to the running Vireo to open.
fn serve_opened(mut opened: UnboundedReceiver<Vec<PathBuf>>, cx: &mut App) {
    cx.spawn(async move |cx| {
        while let Some(paths) = opened.next().await {
            info!("the system handed over {} path(s) to open", paths.len());
            cx.update(|cx| vireo_workspace::open_requested(paths, cx));
        }
    })
    .detach();
}

/// Runs the ways this program is started that have no window: it says its version, shows the
/// output of a cargo task, runs as the adapter that debugs Java and Kotlin or as the program a
/// task of theirs runs, answers `vireo ext` and `vireo update`, or, from another place once a portable copy has
/// quit, swaps the files of an update. The code it exits with, or `None` for any other start.
fn run_without_window(args: &[OsString]) -> Option<i32> {
    print_version(args)
        .or_else(|| vireo_workspace::run_cargo_task(args))
        .or_else(|| vireo_workspace::run_jvm_adapter(args))
        .or_else(|| vireo_workspace::run_jvm_program(args))
        .or_else(|| vireo_workspace::run_extensions_cli(args))
        .or_else(|| vireo_workspace::run_update_cli(args))
        .or_else(|| vireo_update::run_helper(args))
}

/// Says the version when that is all the program was started for; the code it exits with, or
/// `None` for any other start.
fn print_version(args: &[OsString]) -> Option<i32> {
    if !asks_for_version(args) {
        return None;
    }
    // A release build has no console of its own to print to.
    vireo_platform::console::attach_parent();
    println!("Vireo {}", vireo_update::VERSION);
    Some(0)
}

/// Whether the program was started only to say its version.
fn asks_for_version(args: &[OsString]) -> bool {
    matches!(args, [only] if only == VERSION_FLAG || only == "-V")
}

struct Args {
    print_startup_only: bool,
    new_instance: bool,
    foreground: bool,
    path: Option<PathBuf>,
    /// Web addresses to show in browser tabs, as `vireo https://localhost:5173` does.
    urls: Vec<String>,
}

/// Whether `arg` is a web address that Vireo's browser shows, rather than a file or a folder.
fn is_web_address(arg: &std::ffi::OsStr) -> bool {
    let arg = arg.to_string_lossy().to_ascii_lowercase();
    arg.starts_with("http://") || arg.starts_with("https://")
}

/// Gives the terminal this launch was started from back at once, when it is to, by running as
/// another process; whether that process was started and this one has nothing left to do.
fn free_the_terminal(args: &[OsString], parsed: &Args) -> bool {
    if !should_detach(parsed, vireo_platform::launch::started_from_terminal()) {
        return false;
    }
    match vireo_platform::launch::respawn_detached(args) {
        Ok(()) => true,
        Err(err) => {
            // Staying in the terminal is better than not starting.
            eprintln!("vireo: could not free the terminal: {err}");
            false
        }
    }
}

/// Whether this launch is to give the terminal it was started from back at once, by running as
/// another process that has no terminal. Only the programs of a release do: a build for
/// development stays in the terminal, where its log is. Measuring the start has nothing to give
/// back, and `--foreground` asks to stay.
fn should_detach(args: &Args, from_terminal: bool) -> bool {
    cfg!(all(unix, not(debug_assertions)))
        && from_terminal
        && !args.foreground
        && !args.print_startup_only
}

fn parse_args(args: impl Iterator<Item = OsString>) -> Result<Args> {
    let mut parsed = Args {
        print_startup_only: false,
        new_instance: false,
        foreground: false,
        path: None,
        urls: Vec::new(),
    };
    for arg in args {
        if is_web_address(&arg) {
            parsed.urls.push(arg.to_string_lossy().into_owned());
        } else if arg == STARTUP_TIME_FLAG {
            parsed.print_startup_only = true;
        } else if arg == NEW_INSTANCE_FLAG {
            parsed.new_instance = true;
        } else if arg == FOREGROUND_FLAG {
            parsed.foreground = true;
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

/// Writes the message and backtrace of a panic to `crash.log` in the configuration directory,
/// which a window-only program would otherwise lose, then lets the default handler run. A panic
/// that a thread survives, such as one in a script's callback, is written too: the log tells the
/// thread, so a panic on the interface's own thread stands out from the rest.
fn record_crashes() {
    let default = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let backtrace = std::backtrace::Backtrace::force_capture();
        let thread = std::thread::current();
        let report = format!(
            "Vireo {} panicked on thread '{}'
{info}

{backtrace}{}",
            vireo_update::VERSION,
            thread.name().unwrap_or("<unnamed>"),
            symbols_note(symbols_present(), vireo_update::VERSION)
        );
        error!("{info}");
        diagnostics::record_crash(&report);
        default(info);
    }));
}

/// Whether `vireo.pdb`, which names the frames of a backtrace, is beside the program.
fn symbols_present() -> bool {
    std::env::current_exe().is_ok_and(|exe| exe.with_extension("pdb").is_file())
}

/// What the end of a crash report says when the symbols are missing: where to get them. Nothing
/// when they are there, and nothing where the symbols are not a file of their own: only Windows
/// has a `vireo.pdb` to download.
fn symbols_note(present: bool, version: &str) -> String {
    if present || cfg!(not(windows)) {
        return String::new();
    }
    format!(
        "
The frames above have no names because vireo.pdb is not beside vireo.exe. Download          Vireo-{version}-x64-symbols.zip from the release of this version and unpack vireo.pdb          next to vireo.exe to read them.
"
    )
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

#[cfg(test)]
mod tests {
    use super::*;

    fn args(list: &[&str]) -> Vec<OsString> {
        list.iter().map(OsString::from).collect()
    }

    #[test]
    fn the_version_is_asked_for_alone() {
        assert!(asks_for_version(&args(&["--version"])));
        assert!(asks_for_version(&args(&["-V"])));
        assert!(!asks_for_version(&args(&[])));
        assert!(!asks_for_version(&args(&["--version", "notes.md"])));
        assert!(!asks_for_version(&args(&["ext", "--version"])));
    }

    fn parsed(list: &[&str]) -> Args {
        parse_args(args(list).into_iter()).expect("arguments")
    }

    #[test]
    fn the_flags_and_the_path_are_told_apart() {
        let launch = parsed(&["--new-instance", "--foreground", "project"]);
        assert!(launch.new_instance && launch.foreground && !launch.print_startup_only);
        assert_eq!(launch.path, Some(PathBuf::from("project")));
        assert!(parse_args(args(&["--wait"]).into_iter()).is_err());
        assert!(parse_args(args(&["a", "b"]).into_iter()).is_err());
    }

    #[test]
    fn web_addresses_open_in_the_browser_beside_a_path() {
        let launch = parsed(&[
            "project",
            "http://localhost:5173/",
            "HTTPS://example.com/a b",
        ]);
        assert_eq!(launch.path, Some(PathBuf::from("project")));
        assert_eq!(
            launch.urls,
            ["http://localhost:5173/", "HTTPS://example.com/a b"]
        );
        let only = parsed(&["https://example.com"]);
        assert_eq!(only.path, None);
        assert_eq!(only.urls.len(), 1);
        // A file that is only named like an address is still a file.
        assert_eq!(parsed(&["./https.md"]).urls.len(), 0);
        assert!(parse_args(args(&["a", "b", "https://c.example"]).into_iter()).is_err());
    }

    #[test]
    fn only_a_launch_from_a_terminal_gives_it_back() {
        let launch = parsed(&["."]);
        // Programs for development stay in the terminal, where their log is.
        let releases = cfg!(all(unix, not(debug_assertions)));
        assert_eq!(should_detach(&launch, true), releases);
        assert!(!should_detach(&launch, false));
        assert!(!should_detach(&parsed(&["--foreground", "."]), true));
        assert!(!should_detach(&parsed(&["--startup-time"]), true));
    }

    #[test]
    fn a_path_is_read_from_the_folder_the_launch_was_started_in() {
        let here = std::env::current_dir().expect("a working folder");
        assert_eq!(absolute_path(Path::new(".")), here);
        assert_eq!(
            absolute_path(Path::new("src/main.rs")),
            here.join("src/main.rs")
        );
        let elsewhere = here.join("elsewhere");
        assert_eq!(absolute_path(&elsewhere), elsewhere);
    }

    #[test]
    fn a_crash_without_symbols_says_where_to_get_them() {
        assert_eq!(symbols_note(true, "0.29.0"), "");
        if cfg!(not(windows)) {
            assert_eq!(symbols_note(false, "0.29.0"), "");
            return;
        }
        let note = symbols_note(false, "0.29.0");
        assert!(note.contains("Vireo-0.29.0-x64-symbols.zip"), "{note}");
        assert!(note.contains("next to vireo.exe"), "{note}");
    }
}
