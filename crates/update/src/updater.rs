//! The steps of an update, from asking the feed to starting the new
//! version: [`Updater::check`], [`Updater::download`] and [`Downloaded::apply`].
//! Each blocks, so a window runs them off its interface thread.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::AtomicBool;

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
use crate::swap::{self, SwapPlan};

/// The arguments the installer is run with: no windows, no questions, no
/// restart of the machine, and a new Vireo when it is done.
const INSTALLER_ARGS: [&str; 4] = [
    "/VERYSILENT",
    "/SUPPRESSMSGBOXES",
    "/NORESTART",
    "/RELAUNCH=1",
];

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
        self.channel != Channel::Off && !self.feed_url.trim().is_empty()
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
}

/// Where a copy of Vireo is, and where it keeps a log.
#[derive(Debug, Clone)]
pub struct Install {
    /// The running program.
    pub exe: PathBuf,
    /// Where a failed update says why.
    pub log: Option<PathBuf>,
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
        let folder = dir.join(update.release.version.to_string());
        let file = folder.join(file_name(&url));
        let downloaded = Downloaded {
            version: update.release.version.clone(),
            kind: asset.kind,
            path: file.clone(),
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
    /// Applies the update by what its file is, and leaves the rest to a
    /// process that outlives this one: Vireo should quit right after. Only a
    /// copy that [replaces itself](Flavor::replaces_itself) calls this.
    ///
    /// An installer is run silently and starts Vireo when it is done. The
    /// files of a portable zip, the program of a Linux archive and the
    /// application of a macOS zip are unpacked beside the ones they replace,
    /// and a helper swaps them in once the program has quit, and starts it
    /// again.
    pub fn apply(&self, install: &Install) -> Result<()> {
        let exe = &install.exe;
        let log = install.log.clone();
        let plan = match self.kind {
            AssetKind::Installer => return launch_installer(&self.path),
            AssetKind::Portable => {
                let dir = exe
                    .parent()
                    .ok_or_else(|| Error::Unsupported("the program has no folder".into()))?;
                SwapPlan::prepare(&self.path, dir, exe, log)?
            }
            AssetKind::Archive => SwapPlan::prepare_archive(&self.path, exe, log)?,
            AssetKind::Bundle => {
                let bundle = bundle_of(exe).ok_or_else(|| {
                    Error::Unsupported("the program is not inside an application".into())
                })?;
                SwapPlan::prepare_bundle(&self.path, &bundle, exe, log)?
            }
            AssetKind::Package => {
                return Err(Error::Unsupported(
                    "a package is installed by the system, not by Vireo".into(),
                ));
            }
        };
        swap::spawn_helper(&plan, exe)
    }

    /// Shows the file to the system, for a copy that does not replace itself:
    /// a package opens in the software installer, which asks for what it
    /// needs, and a zip of the application is shown in Finder. Vireo goes on
    /// running.
    pub fn hand_over(&self) -> Result<()> {
        handoff::open(self.kind, &self.path)
    }

    /// The command that installs the file from a terminal, for the person to
    /// run themselves; `None` for what is not installed with one.
    pub fn install_command(&self) -> Option<String> {
        handoff::install_command(self.kind, &self.path)
    }
}

/// Runs the installer so that it outlives Vireo.
fn launch_installer(installer: &Path) -> Result<()> {
    let mut command = Command::new(installer);
    command
        .args(INSTALLER_ARGS)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    swap::detach(&mut command);
    command
        .spawn()
        .map(drop)
        .context(|| format!("could not start {}", installer.display()))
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
