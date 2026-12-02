//! `vireo update`: looking for a newer version, downloading it, checking it and
//! putting it in place from a terminal, with the very steps a window takes
//! ([`Updater::check`], [`Updater::download`] and [`Downloaded::apply`]), and
//! the same words for what cannot be done.
//!
//! ```text
//! Usage: vireo update [--check] [--channel stable|preview] [--feed-url <address>]
//! ```
//!
//! The exit code says how it ended, for scripts and for CI:
//!
//! | Code | Meaning |
//! | ---: | --- |
//! | 0 | This copy is up to date, or the update was installed. |
//! | 1 | It failed: the feed could not be read, the download was damaged or not signed by the release key, or the installation did not work. The copy is as it was. |
//! | 2 | The command line was wrong. |
//! | 3 | An update exists that this copy does not install itself: what to do about it is printed. |
//! | 10 | With `--check`: an update is available. |
//!
//! On Windows a program in use cannot be replaced, so the installation happens
//! a moment after the command ends; everywhere else it is done when the
//! command returns. Vireo is not started again.

use std::ffi::OsString;
use std::io::{IsTerminal as _, Write};
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;

use semver::Version;

use crate::advice;
use crate::download::Progress;
use crate::error::Error;
use crate::feed::{Channel, Update};
use crate::install::Flavor;
use crate::signature::{PublicKey, trusted_public_key};
use crate::updater::{Config, Install, Updater};
use crate::{current_version, default_feed_url};

/// The command is done and there is nothing to do.
pub const EXIT_DONE: i32 = 0;
/// It failed, and the copy is as it was.
pub const EXIT_FAILED: i32 = 1;
/// The command line was wrong.
pub const EXIT_USAGE: i32 = 2;
/// An update exists that this copy does not install itself.
pub const EXIT_MANUAL: i32 = 3;
/// With `--check`, an update is available.
pub const EXIT_AVAILABLE: i32 = 10;

const USAGE: &str = "\
Usage: vireo update [--check] [--channel stable|preview] [--feed-url <address>]

Looks for a newer version of Vireo, downloads it, checks its digest and its
signature, and installs it.

Options:
  --check                 only say whether a newer version exists
  --channel <name>        look for stable releases or for previews as well
  --feed-url <address>    look at this feed instead of the one in the settings

Exit codes:
  0   up to date, or the update was installed
  1   it failed; this copy is as it was
  2   the command line is wrong
  3   a newer version exists that this copy cannot install by itself
  10  with --check: a newer version is available
";

/// What the settings and the person say before the command line does.
#[derive(Debug, Clone)]
pub struct Defaults {
    /// The feed the settings name; empty for the one built into the program.
    pub feed_url: String,
    /// The channel the settings name.
    pub channel: Channel,
    /// Where an update that went wrong says why, for the next start.
    pub log: Option<PathBuf>,
}

/// What the command works on: this copy, which tests replace.
pub struct Context {
    /// The settings.
    pub defaults: Defaults,
    /// How this copy came to be.
    pub flavor: Flavor,
    /// What signatures are checked against.
    pub key: Option<PublicKey>,
    /// The version that runs.
    pub current: Version,
    /// The running program.
    pub exe: PathBuf,
    /// Where downloads wait.
    pub downloads: PathBuf,
}

impl Context {
    /// The running copy of Vireo.
    pub fn this_copy(defaults: Defaults) -> Self {
        Self {
            defaults,
            flavor: Flavor::current(),
            key: trusted_public_key(),
            current: current_version(),
            exe: std::env::current_exe().unwrap_or_default(),
            downloads: crate::download_dir(),
        }
    }
}

/// Runs `vireo update` with the arguments after `update`, on the terminal;
/// the exit code.
pub fn run(args: &[OsString], defaults: Defaults) -> i32 {
    let args: Vec<String> = args
        .iter()
        .map(|arg| arg.to_string_lossy().into_owned())
        .collect();
    execute(
        &args,
        &Context::this_copy(defaults),
        &mut std::io::stdout(),
        &mut std::io::stderr(),
    )
}

/// What the arguments ask for.
#[derive(Debug, Default, PartialEq, Eq)]
struct Options {
    check_only: bool,
    channel: Option<Channel>,
    feed_url: Option<String>,
    help: bool,
}

fn parse(args: &[String]) -> Result<Options, String> {
    let mut options = Options::default();
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        let mut value = |name: &str| {
            args.next()
                .cloned()
                .ok_or_else(|| format!("{name} needs a value"))
        };
        match arg.as_str() {
            "--check" => options.check_only = true,
            "-h" | "--help" => options.help = true,
            "--channel" => {
                options.channel = Some(match value("--channel")?.as_str() {
                    "stable" => Channel::Stable,
                    "preview" => Channel::Preview,
                    other => return Err(format!("the channel is stable or preview, not {other}")),
                });
            }
            "--feed-url" => options.feed_url = Some(value("--feed-url")?),
            other => return Err(format!("unknown option: {other}")),
        }
    }
    Ok(options)
}

/// [`run`] on `context`, writing to `out` and `err`.
pub fn execute(
    args: &[String],
    context: &Context,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> i32 {
    let options = match parse(args) {
        Ok(options) => options,
        Err(message) => {
            let _ = writeln!(err, "vireo update: {message}\n\n{USAGE}");
            return EXIT_USAGE;
        }
    };
    if options.help {
        let _ = write!(out, "{USAGE}");
        return EXIT_DONE;
    }
    let config = Config {
        feed_url: options
            .feed_url
            .clone()
            .filter(|url| !url.trim().is_empty())
            .or_else(|| {
                Some(context.defaults.feed_url.clone()).filter(|url| !url.trim().is_empty())
            })
            .or_else(|| default_feed_url().map(str::to_owned))
            .unwrap_or_default(),
        channel: options.channel.unwrap_or(context.defaults.channel),
        current: context.current.clone(),
        flavor: context.flavor,
        key: context.key.clone(),
    };
    if let Some(reason) = config.unconfigured() {
        let _ = writeln!(err, "{reason}");
        return EXIT_FAILED;
    }
    update(&options, config, context, out, err)
}

fn update(
    options: &Options,
    config: Config,
    context: &Context,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> i32 {
    let updater = Updater::new(config);
    let found = match updater.check() {
        Ok(Some(update)) => update,
        Ok(None) => {
            crate::clear_old_downloads(&context.downloads, &context.current);
            let _ = writeln!(out, "Vireo {} is up to date.", context.current);
            return EXIT_DONE;
        }
        Err(error) => return failed(err, &error),
    };
    let version = &found.release.version;
    let _ = writeln!(
        out,
        "Vireo {version} is available (this is {}).",
        context.current
    );
    if options.check_only {
        return EXIT_AVAILABLE;
    }
    if context.flavor.asset_kind().is_none() || found.asset.is_none() {
        let _ = writeln!(
            err,
            "{}",
            advice::why_not_automatic(context.flavor, &found, &context.exe)
        );
        return EXIT_MANUAL;
    }
    let downloaded = match download(&updater, &found, context, out) {
        Ok(downloaded) => downloaded,
        Err(error) => return failed(err, &error),
    };
    if !context.flavor.replaces_itself() {
        let _ = writeln!(
            err,
            "Vireo {version} is downloaded and checked: {}\n{}",
            downloaded.path.display(),
            advice::manual_steps(downloaded.kind)
        );
        if let Some(command) = downloaded.install_command() {
            let _ = writeln!(err, "To install it: {command}");
        }
        return EXIT_MANUAL;
    }
    let _ = writeln!(out, "Installing Vireo {version}…");
    let install = Install::from_command_line(context.exe.clone(), context.defaults.log.clone());
    match downloaded.apply(&install) {
        Ok(()) if cfg!(windows) => {
            let _ = writeln!(
                out,
                "Vireo {version} is being installed and is in place a moment after this command ends."
            );
            EXIT_DONE
        }
        Ok(()) => {
            let _ = writeln!(out, "Vireo {version} is installed.");
            EXIT_DONE
        }
        Err(error) => failed(err, &error),
    }
}

/// Downloads and checks the file of `update`, saying how far it has come.
fn download(
    updater: &Updater,
    update: &Update,
    context: &Context,
    out: &mut dyn Write,
) -> Result<crate::updater::Downloaded, Error> {
    let live = std::io::stderr().is_terminal();
    let mut shown = None;
    let _ = writeln!(out, "Downloading…");
    let downloaded = updater.download(
        update,
        &context.downloads,
        &AtomicBool::new(false),
        |progress| {
            let percent = percent_of(progress);
            // A line for each tenth, or the same line again when a person watches.
            if percent / 10 != shown.unwrap_or(u8::MAX) / 10 || shown.is_none() {
                shown = Some(percent);
                if !live {
                    let _ = writeln!(out, "  {percent}%");
                }
            }
        },
    )?;
    let _ = writeln!(out, "Checked the digest and the signature.");
    Ok(downloaded)
}

fn percent_of(progress: Progress) -> u8 {
    if progress.total == 0 {
        return 0;
    }
    u8::try_from((progress.received.saturating_mul(100) / progress.total).min(100)).unwrap_or(100)
}

fn failed(err: &mut dyn Write, error: &Error) -> i32 {
    let _ = writeln!(
        err,
        "The update did not work: {error}. This copy of Vireo is as it was."
    );
    EXIT_FAILED
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(list: &[&str]) -> Vec<String> {
        list.iter().map(|arg| (*arg).to_owned()).collect()
    }

    #[test]
    fn the_options_are_read() {
        assert_eq!(parse(&[]), Ok(Options::default()));
        let options = parse(&args(&[
            "--check",
            "--channel",
            "preview",
            "--feed-url",
            "x",
        ]))
        .expect("options");
        assert!(options.check_only);
        assert_eq!(options.channel, Some(Channel::Preview));
        assert_eq!(options.feed_url.as_deref(), Some("x"));
        assert!(parse(&args(&["--channel", "nightly"])).is_err());
        assert!(parse(&args(&["--channel"])).is_err());
        assert!(parse(&args(&["--yes"])).is_err());
    }
}
