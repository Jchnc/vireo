mod themes;

use std::time::Instant;

use anyhow::{Result, bail};
use tracing::{Level, error, info};
use vireo_theme::Appearance;
use vireo_ui::gpui::{App, WindowAppearance};

use crate::themes::Themes;

const STARTUP_TIME_FLAG: &str = "--startup-time";

fn main() -> Result<()> {
    let started = Instant::now();

    init_tracing();

    let mut args = std::env::args().skip(1);
    let print_startup_only = match args.next().as_deref() {
        None => false,
        Some(STARTUP_TIME_FLAG) => true,
        Some(other) => bail!("unknown argument: {other}"),
    };
    if let Some(extra) = args.next() {
        bail!("unexpected argument: {extra}");
    }

    let themes = Themes::load(vireo_platform::config_dir().map(|dir| dir.join("themes")));

    vireo_ui::application().run(move |cx| {
        vireo_ui::init(cx);
        let themes = themes.activate(system_appearance(cx), cx);

        let window = match vireo_workspace::open_main_window(cx) {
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
                info!(startup_ms = elapsed.as_secs_f64() * 1000.0, "first frame");
                themes.watch(cx);
            });
        });
    });
    Ok(())
}

fn system_appearance(cx: &App) -> Appearance {
    match cx.window_appearance() {
        WindowAppearance::Light | WindowAppearance::VibrantLight => Appearance::Light,
        WindowAppearance::Dark | WindowAppearance::VibrantDark => Appearance::Dark,
    }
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
