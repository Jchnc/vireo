//! The steps of an update, from asking the feed to starting the new
//! version: [`Updater::check`], [`Updater::download`] and [`Downloaded::apply`].
//! Each blocks, so a window runs them off its interface thread.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::AtomicBool;
use std::time::{Duration, Instant};

use semver::Version;
use tracing::info;
use url::Url;

use crate::digest::sha256_file;
use crate::download::{self, Progress};
use crate::error::{Context as _, Error, Result};
use crate::feed::{Asset, AssetKind, Channel, Feed, Target, Update, platform};
use crate::handoff;
use crate::install::{Flavor, bundle_of};
use crate::signature::{PublicKey, Subject};
use crate::swap::{self, Program, SwapPlan};

/// The arguments the installer is run with: no windows, no questions and no
/// restart of the machine. The helper that runs it starts Vireo again, so the
/// installer is not asked to.
const INSTALLER_ARGS: [&str; 3] = ["/VERYSILENT", "/SUPPRESSMSGBOXES", "/NORESTART"];

/// How long the new program has to say its version before it is trusted with
/// the place of the old one.
const VERSION_CHECK_TIMEOUT: Duration = Duration::from_secs(30);

/// The largest file an update may have, which the feed says and does not sign.
const MAX_DOWNLOAD_BYTES: u64 = 1 << 30;

/// What an update needs to know about the copy that asks for it.
#[derive(Debug, Clone)]
pub struct Config {
    /// Where the feed is; empty when there is none, which turns updating off.
    pub feed_url: String,
    /// The releases to look for.
    pub channel: Channel,
    /// The version that runs.
    pub current: Version,
    /// How this copy came to be.
    pub flavor: Flavor,
    /// What signatures are checked against; `None` for a build without one.
    pub key: Option<PublicKey>,
}

impl Config {
    /// Whether there is anywhere to look for updates.
    pub fn enabled(&self) -> bool {
        self.unconfigured().is_none()
    }

    /// Why a check cannot be made, for the settings that stop it.
    pub fn unconfigured(&self) -> Option<String> {
        if self.channel == Channel::Off {
            Some("Updates are turned off. Set update.channel to stable or preview in the settings to look for them.".to_owned())
        } else if self.feed_url.trim().is_empty() {
            Some("This copy of Vireo has no address to look for updates at. Set update.feed_url in the settings.".to_owned())
        } else {
            None
        }
    }
}

/// Looks for updates and fetches them.
pub struct Updater {
    config: Config,
    agent: ureq::Agent,
}

/// A file that was downloaded and found to be what the feed describes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Downloaded {
    /// The release it installs.
    pub version: Version,
    /// How it installs.
    pub kind: AssetKind,
    /// Where it is.
    pub path: PathBuf,
    /// What the file was checked against, to check it once more before it is
    /// used: it waited, maybe for a long time, since it was.
    proof: Proof,
}

/// The digest and the signature a downloaded file is trusted by, and the key
/// they were checked with.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Proof {
    asset: Asset,
    key: PublicKey,
}

/// When an update is put in place.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    /// By a helper once this program has quit, which starts it again: what a
    /// window does, since the program is in use while it runs.
    AfterQuit,
    /// Now, before [`Downloaded::apply`] returns, without starting anything
    /// again: what a command in a terminal does, so that it can say how it
    /// ended. Where a running program cannot be replaced, Windows, this is the
    /// same as `AfterQuit` without the restart.
    Now,
}

/// Where a copy of Vireo is, and where it keeps a log.
#[derive(Debug, Clone)]
pub struct Install {
    /// The running program.
    pub exe: PathBuf,
    /// Where a failed update says why.
    pub log: Option<PathBuf>,
    /// When the update is put in place.
    pub mode: Mode,
}

impl Install {
    /// The copy whose program is `exe`, updated by a helper once it has quit.
    pub fn after_quit(exe: PathBuf, log: Option<PathBuf>) -> Self {
        Self {
            exe,
            log,
            mode: Mode::AfterQuit,
        }
    }

    /// The copy whose program is `exe`, updated from a command line.
    pub fn from_command_line(exe: PathBuf, log: Option<PathBuf>) -> Self {
        Self {
            exe,
            log,
            mode: Mode::Now,
        }
    }
}

impl Updater {
    /// An updater for the copy `config` describes.
    pub fn new(config: Config) -> Self {
        Self {
            config,
            agent: download::agent(),
        }
    }

    /// Asks the feed for a release newer than the running one: `None` when
    /// updating is off or the copy is up to date.
    pub fn check(&self) -> Result<Option<Update>> {
        if !self.config.enabled() {
            return Ok(None);
        }
        let url = Url::parse(self.config.feed_url.trim())
            .map_err(|err| Error::Url(format!("the update feed address is not valid: {err}")))?;
        let text = download::fetch_text(&self.agent, &url)?;
        let feed = Feed::parse(&text)?;
        let platform = platform();
        feed.newest(
            self.config.channel,
            &self.config.current,
            Target {
                platform: &platform,
                kind: self.config.flavor.asset_kind(),
            },
            &url,
        )
    }

    /// Downloads the file of `update` into a folder of `dir` named for its
    /// version, goes on from what an earlier try left there, and checks the
    /// digest and the signature before it is called a download.
    pub fn download(
        &self,
        update: &Update,
        dir: &Path,
        cancel: &AtomicBool,
        mut on_progress: impl FnMut(Progress),
    ) -> Result<Downloaded> {
        let key = self.config.key.as_ref().ok_or(Error::NoKey)?;
        let Some(asset) = &update.asset else {
            return Err(Error::Unsupported(
                "the release has no file for this computer".into(),
            ));
        };
        let url = Url::parse(&asset.url)
            .map_err(|err| Error::Url(format!("the link of the update is not valid: {err}")))?;
        // The feed is not signed, so its word on the size is not trusted to
        // fill the disk with.
        if asset.size > MAX_DOWNLOAD_BYTES {
            return Err(Error::Feed(format!(
                "the file of the update is {} bytes, more than the {MAX_DOWNLOAD_BYTES} an update may have",
                asset.size
            )));
        }
        let folder = dir.join(update.release.version.to_string());
        let file = folder.join(file_name(&url));
        // What is downloaded is run later; it is kept where only this user
        // can put a file.
        vireo_platform::private::make_private_dir(dir)
            .context(|| format!("could not use {}", dir.display()))?;
        vireo_platform::private::make_private_dir(&folder)
            .context(|| format!("could not use {}", folder.display()))?;
        let downloaded = Downloaded {
            version: update.release.version.clone(),
            kind: asset.kind,
            path: file.clone(),
            proof: Proof {
                asset: asset.clone(),
                key: key.clone(),
            },
        };
        // A file that is there and sound was fetched before.
        if file.is_file() && verify(&file, asset, &update.release.version, key).is_ok() {
            return Ok(downloaded);
        }
        let part = {
            let mut name = file.clone().into_os_string();
            name.push(".part");
            PathBuf::from(name)
        };
        download::fetch_file(
            &self.agent,
            &url,
            &part,
            asset.size,
            cancel,
            &mut on_progress,
        )?;
        if let Err(err) = verify(&part, asset, &update.release.version, key) {
            // Resuming a file that is wrong would only be wrong again.
            let _ = fs::remove_file(&part);
            return Err(err);
        }
        fs::rename(&part, &file).context(|| format!("could not keep {}", file.display()))?;
        info!(version = %downloaded.version, "downloaded the update");
        Ok(downloaded)
    }
}

/// Checks the file against the digest and the signature of its asset.
fn verify(path: &Path, asset: &Asset, version: &Version, key: &PublicKey) -> Result<()> {
    let actual = sha256_file(path)?;
    if !actual.eq_ignore_ascii_case(asset.sha256.trim()) {
        return Err(Error::Digest {
            expected: asset.sha256.clone(),
            actual,
        });
    }
    key.verify(
        &Subject {
            version,
            platform: &asset.platform,
            kind: asset.kind,
            sha256: &asset.sha256,
        },
        &asset.signature,
    )
}

/// The name of the file a link points to, safe to create in a folder.
fn file_name(url: &Url) -> String {
    let name = url
        .path_segments()
        .and_then(|mut segments| segments.next_back())
        .filter(|name| !name.is_empty() && !name.contains(['\\', ':']) && *name != "..")
        .unwrap_or("vireo-update");
    name.to_owned()
}

impl Downloaded {
    /// Applies the update by what its file is. With [`Mode::AfterQuit`] the
    /// work is left to a process that outlives this one, and Vireo should quit
    /// right after: it is started again when the work is done, whether it
    /// worked or not.
    ///
    /// An installer is run silently. The files of a portable zip, the
    /// program of a Linux archive and the application of a macOS zip are
    /// unpacked beside the ones they replace, and the new program has to say
    /// its version before anything is swapped, so that a download that does
    /// not run never replaces one that does. A package is installed by the
    /// tools of the system, with the right to that which they ask for.
    ///
    /// Whatever fails leaves the copy as it was.
    pub fn apply(&self, install: &Install) -> Result<()> {
        // Days may have passed since the download was checked.
        verify(
            &self.path,
            &self.proof.asset,
            &self.version,
            &self.proof.key,
        )?;
        let mut plan = self.plan(install)?;
        plan.restart = install.mode == Mode::AfterQuit;
        let now = install.mode == Mode::Now && cfg!(unix);
        if now {
            plan.execute()
        } else {
            swap::spawn_helper(&plan, &install.exe)
        }
    }

    /// What has to be done to put the file in place.
    fn plan(&self, install: &Install) -> Result<SwapPlan> {
        let exe = &install.exe;
        let log = install.log.clone();
        let (plan, staged) = match self.kind {
            AssetKind::Installer => {
                let program = Program {
                    path: self.path.clone(),
                    args: INSTALLER_ARGS.map(str::to_owned).to_vec(),
                };
                return SwapPlan::run_command(program, exe, log);
            }
            AssetKind::Portable => {
                let dir = exe
                    .parent()
                    .ok_or_else(|| Error::Unsupported("the program has no folder".into()))?;
                let plan = SwapPlan::prepare(&self.path, dir, exe, log)?;
                let staged = plan.staged_dir.join(exe.file_name().unwrap_or_default());
                (plan, staged)
            }
            AssetKind::Archive => {
                let plan = SwapPlan::prepare_archive(&self.path, exe, log)?;
                let staged = plan.staged_dir.join(exe.file_name().unwrap_or_default());
                (plan, staged)
            }
            AssetKind::Bundle => {
                let bundle = bundle_of(exe).ok_or_else(|| {
                    Error::Unsupported("the program is not inside an application".into())
                })?;
                let plan = SwapPlan::prepare_bundle(&self.path, &bundle, exe, log)?;
                let inside = exe.strip_prefix(&bundle).unwrap_or(exe);
                let staged = plan
                    .staged_dir
                    .join(bundle.file_name().unwrap_or_default())
                    .join(inside);
                (plan, staged)
            }
            AssetKind::Package => {
                let privilege = handoff::privilege().ok_or_else(|| {
                    Error::Unsupported(
                        "there is no way to ask for the right to install a package here".into(),
                    )
                })?;
                let program = handoff::package_install(&privilege, &self.path);
                return SwapPlan::run_command(program, exe, log);
            }
        };
        if let Err(err) = check_program(&staged, &self.version) {
            let _ = fs::remove_dir_all(&plan.staged_dir);
            return Err(err);
        }
        Ok(plan)
    }

    /// The command that installs the file from a terminal, for the person to
    /// run themselves; `None` for what is not installed with one.
    pub fn install_command(&self) -> Option<String> {
        handoff::install_command(self.kind, &self.path)
    }
}

/// Starts `program` to see that it runs and is the version it should be.
fn check_program(program: &Path, version: &Version) -> Result<()> {
    let wrong = |what: String| Error::Install(format!("the new version cannot be used: {what}"));
    let mut child = Command::new(program)
        .arg("--version")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|err| wrong(format!("{} does not start: {err}", program.display())))?;
    let begun = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if begun.elapsed() < VERSION_CHECK_TIMEOUT => {
                std::thread::sleep(Duration::from_millis(40));
            }
            Ok(None) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(wrong("it did not answer in time".into()));
            }
            Err(err) => return Err(wrong(err.to_string())),
        }
    };
    let said = {
        let mut said = String::new();
        if let Some(mut out) = child.stdout.take() {
            let _ = std::io::Read::read_to_string(&mut out, &mut said);
        }
        said.trim().to_owned()
    };
    let expected = format!("Vireo {version}");
    if !status.success() || said != expected {
        return Err(wrong(format!(
            "it says {said:?} and ended with {status}, not {expected:?}"
        )));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn file_names_are_safe_to_create() {
        let name = |text: &str| file_name(&Url::parse(text).expect("a url"));
        assert_eq!(
            name("https://x.org/a/Vireo-Setup-1.0.0.exe"),
            "Vireo-Setup-1.0.0.exe"
        );
        assert_eq!(name("https://x.org/a/b.zip?token=1"), "b.zip");
        assert_eq!(name("https://x.org/"), "vireo-update");
        assert_eq!(name("https://x.org"), "vireo-update");
    }

    #[test]
    fn updating_is_off_without_a_feed_or_a_channel() {
        let mut config = Config {
            feed_url: String::new(),
            channel: Channel::Stable,
            current: Version::new(0, 1, 0),
            flavor: Flavor::Portable,
            key: None,
        };
        assert!(!config.enabled());
        config.feed_url = "https://updates.example.org/feed.json".into();
        assert!(config.enabled());
        config.channel = Channel::Off;
        assert!(!config.enabled());
        assert!(matches!(Updater::new(config).check(), Ok(None)));
    }
}
