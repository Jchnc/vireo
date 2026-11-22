use std::time::Instant;

use anyhow::{Result, bail};
use tracing::{Level, info};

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

    let elapsed = started.elapsed();
    if print_startup_only {
        println!("{}", elapsed.as_micros());
        return Ok(());
    }

    info!(startup_ms = elapsed.as_secs_f64() * 1000.0, "ready");
    Ok(())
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
