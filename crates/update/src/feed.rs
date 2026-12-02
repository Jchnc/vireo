//! The feed: a JSON file listing the releases and the files of each.
//!
//! ```json
//! {
//!   "schema": 2,
//!   "releases": [
//!     {
//!       "version": "0.29.0",
//!       "date": "2026-11-24",
//!       "notes": "## What's new\n- Faster startup",
//!       "notes_url": "https://example.org/releases/0.29.0",
//!       "assets": [
//!         {
//!           "platform": "windows-x86_64",
//!           "kind": "installer",
//!           "url": "Vireo-Setup-0.29.0-x64.exe",
//!           "size": 31457280,
//!           "sha256": "9f86d081…",
//!           "signature": "3045a1…"
//!         }
//!       ]
//!     }
//!   ]
//! }
//! ```
//!
//! One feed lists the files of every platform of a release: a copy takes the
//! one of its own platform and of the kind that suits how it was installed
//! (see [`AssetKind`]), and skips a file of a kind it does not know. A link
//! without a scheme is relative to the feed's own address, so a feed and its
//! files can be moved together. A version with a pre-release part, such as
//! `0.30.0-preview.2`, belongs to the preview channel.

use std::fmt;

use semver::Version;
use serde::{Deserialize, Serialize};
use url::Url;

use crate::error::{Error, Result};

/// The newest layout of the feed this build reads and writes.
pub const SCHEMA: u32 = 2;

/// The oldest layout of the feed this build still reads: the one Vireo 0.29.0
/// wrote, which a feed of the user's own may still be in.
pub const OLDEST_SCHEMA: u32 = 1;

/// The file of the feed that lists the files of every system, in layout
/// [`SCHEMA`]. Builds look for it beside the release; a later layout gets a
/// file name of its own, so that the older files go on being published.
pub const FEED_FILE: &str = "feed-2.json";

/// The file Vireo 0.29.0 looks for, which every release publishes still. It
/// lists only the kinds of file that version knows (see
/// [`AssetKind::in_legacy_feed`]), in layout [`OLDEST_SCHEMA`]. Copies of that
/// version are in the wild and cannot be changed, so this file must never stop
/// being readable by them: see "Never break an older copy's feed" in
/// CONTRIBUTING.md.
pub const LEGACY_FEED_FILE: &str = "feed.json";

/// Which releases a person wants to hear about, as the `update.channel`
/// setting names it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Channel {
    /// Releases that have no pre-release part.
    #[default]
    Stable,
    /// Every release, pre-releases included.
    Preview,
    /// Never look for updates.
    #[serde(rename = "none")]
    Off,
}

impl Channel {
    /// Whether a release of `version` is offered on this channel.
    pub fn accepts(self, version: &Version) -> bool {
        match self {
            Self::Stable => version.pre.is_empty(),
            Self::Preview => true,
            Self::Off => false,
        }
    }
}

/// The way a file updates Vireo.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AssetKind {
    /// The installer, run silently over an installed Vireo.
    Installer,
    /// The zip of the portable build, whose files replace those of a
    /// portable Vireo.
    Portable,
    /// The `.tar.gz` of a Linux release, whose program replaces the one of a
    /// copy that its `install.sh` put in place.
    Archive,
    /// The zip of the macOS application, which replaces the one of a copy.
    Bundle,
    /// The `.deb` of a Linux release, which the system's installer applies.
    Package,
}

impl AssetKind {
    /// How the feed and the signed message write it.
    pub fn name(self) -> &'static str {
        match self {
            Self::Installer => "installer",
            Self::Portable => "portable",
            Self::Archive => "archive",
            Self::Bundle => "bundle",
            Self::Package => "package",
        }
    }

    /// Whether Vireo 0.29.0, which fails to read a feed that lists any other
    /// kind of file, understands it. Only these are written to
    /// [`LEGACY_FEED_FILE`].
    pub fn in_legacy_feed(self) -> bool {
        matches!(self, Self::Installer | Self::Portable)
    }
}

impl fmt::Display for AssetKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

/// One file of a release.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Asset {
    /// `windows-x86_64`: the operating system and architecture it runs on.
    pub platform: String,
    /// How it updates.
    pub kind: AssetKind,
    /// Where to download it; relative to the feed when it has no scheme.
    pub url: String,
    /// Its size in bytes, which lets a download be resumed and checked.
    pub size: u64,
    /// The SHA-256 digest of the file, in hexadecimal.
    pub sha256: String,
    /// The Ed25519 signature, in hexadecimal, of [`crate::signature::message`].
    pub signature: String,
}

/// A version of Vireo.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Release {
    /// Its version.
    pub version: Version,
    /// The day it came out, as `2026-11-24`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub date: Option<String>,
    /// What changed, in Markdown.
    #[serde(default)]
    pub notes: String,
    /// A page about the release, for the notes that do not fit the feed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notes_url: Option<String>,
    /// The files that install it. A file this build does not understand,
    /// such as one of a kind that a later version invented, is left out, so
    /// that it never keeps the rest of the feed from being read.
    #[serde(default, deserialize_with = "known_assets")]
    pub assets: Vec<Asset>,
}

/// The files of `deserializer` that read as an [`Asset`].
fn known_assets<'de, D>(deserializer: D) -> std::result::Result<Vec<Asset>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let all = Vec::<serde_json::Value>::deserialize(deserializer)?;
    Ok(all
        .into_iter()
        .filter_map(|value| serde_json::from_value(value).ok())
        .collect())
}

/// What the feed lists.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Feed {
    /// The layout of the file, [`SCHEMA`].
    pub schema: u32,
    /// The releases, in any order.
    #[serde(default)]
    pub releases: Vec<Release>,
}

/// A release newer than the running one, with the file that installs it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Update {
    /// The release.
    pub release: Release,
    /// The file to download, its link made absolute. `None` when the
    /// release has no file for this machine and this kind of install.
    pub asset: Option<Asset>,
}

/// What a machine can install, which picks the file of a release.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Target<'a> {
    /// `windows-x86_64`, as [`platform`] gives it.
    pub platform: &'a str,
    /// The kind of file this install updates from; `None` accepts either,
    /// preferring the installer.
    pub kind: Option<AssetKind>,
}

/// The operating system and architecture of this build, written as the feed
/// writes them.
pub fn platform() -> String {
    format!("{}-{}", std::env::consts::OS, std::env::consts::ARCH)
}

impl Feed {
    /// Reads a feed, refusing one of a layout this build does not know.
    /// Fields, kinds of file and systems that this build has never heard of
    /// are left out rather than refused, so that a feed can grow without
    /// breaking the copies that read it.
    pub fn parse(text: &str) -> Result<Self> {
        let feed: Self = serde_json::from_str(text).map_err(|err| Error::Feed(err.to_string()))?;
        if !(OLDEST_SCHEMA..=SCHEMA).contains(&feed.schema) {
            return Err(Error::Feed(format!(
                "its layout is version {}, and this Vireo reads versions {OLDEST_SCHEMA} to {SCHEMA}",
                feed.schema
            )));
        }
        Ok(feed)
    }

    /// The feed as Vireo 0.29.0 reads it: layout [`OLDEST_SCHEMA`] and only
    /// the files of the kinds that version knows.
    #[must_use]
    pub fn legacy(&self) -> Self {
        Self {
            schema: OLDEST_SCHEMA,
            releases: self
                .releases
                .iter()
                .map(|release| Release {
                    assets: release
                        .assets
                        .iter()
                        .filter(|asset| asset.kind.in_legacy_feed())
                        .cloned()
                        .collect(),
                    ..release.clone()
                })
                .collect(),
        }
    }

    /// The newest release of `channel` that is newer than `current`, with
    /// the file of `target` that installs it, its link resolved against
    /// `feed_url`.
    pub fn newest(
        &self,
        channel: Channel,
        current: &Version,
        target: Target<'_>,
        feed_url: &Url,
    ) -> Result<Option<Update>> {
        let Some(release) = self
            .releases
            .iter()
            .filter(|release| channel.accepts(&release.version) && release.version > *current)
            .max_by(|a, b| a.version.cmp(&b.version))
        else {
            return Ok(None);
        };
        let asset = pick_asset(&release.assets, target)
            .map(|asset| {
                let url = resolve(feed_url, &asset.url)?;
                Ok::<_, Error>(Asset {
                    url: url.into(),
                    ..asset.clone()
                })
            })
            .transpose()?;
        Ok(Some(Update {
            release: release.clone(),
            asset,
        }))
    }
}

/// The file of `assets` that suits `target`; the installer when either would.
fn pick_asset<'a>(assets: &'a [Asset], target: Target<'_>) -> Option<&'a Asset> {
    assets
        .iter()
        .filter(|asset| asset.platform == target.platform)
        .filter(|asset| target.kind.is_none_or(|kind| asset.kind == kind))
        .min_by_key(|asset| asset.kind != AssetKind::Installer)
}

/// `link` made absolute against the feed's address.
pub(crate) fn resolve(feed_url: &Url, link: &str) -> Result<Url> {
    feed_url
        .join(link)
        .map_err(|err| Error::Url(format!("the link {link:?} of the feed is not valid: {err}")))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn asset(kind: AssetKind, url: &str) -> Asset {
        Asset {
            platform: "windows-x86_64".into(),
            kind,
            url: url.into(),
            size: 10,
            sha256: "00".into(),
            signature: "00".into(),
        }
    }

    fn release(version: &str, assets: Vec<Asset>) -> Release {
        Release {
            version: version.parse().expect("a version"),
            date: None,
            notes: String::new(),
            notes_url: None,
            assets,
        }
    }

    fn feed(releases: Vec<Release>) -> Feed {
        Feed {
            schema: SCHEMA,
            releases,
        }
    }

    fn newest(
        feed: &Feed,
        channel: Channel,
        current: &str,
        kind: Option<AssetKind>,
    ) -> Option<Update> {
        let url = Url::parse("https://updates.example.org/vireo/feed.json").expect("a url");
        feed.newest(
            channel,
            &current.parse().expect("a version"),
            Target {
                platform: "windows-x86_64",
                kind,
            },
            &url,
        )
        .expect("a valid feed")
    }

    #[test]
    fn channels_decide_which_versions_are_offered() {
        let stable: Version = "1.2.3".parse().expect("a version");
        let preview: Version = "1.3.0-preview.1".parse().expect("a version");
        assert!(Channel::Stable.accepts(&stable));
        assert!(!Channel::Stable.accepts(&preview));
        assert!(Channel::Preview.accepts(&stable));
        assert!(Channel::Preview.accepts(&preview));
        assert!(!Channel::Off.accepts(&stable));
    }

    #[test]
    fn channels_are_named_as_the_setting_names_them() {
        let read = |name: &str| serde_json::from_str::<Channel>(&format!("\"{name}\""));
        assert_eq!(read("stable").ok(), Some(Channel::Stable));
        assert_eq!(read("preview").ok(), Some(Channel::Preview));
        assert_eq!(read("none").ok(), Some(Channel::Off));
        assert!(read("nightly").is_err());
    }

    #[test]
    fn the_newest_release_wins_whatever_the_order() {
        let assets = || vec![asset(AssetKind::Installer, "a.exe")];
        let feed = feed(vec![
            release("0.28.0", assets()),
            release("0.30.1", assets()),
            release("0.29.9", assets()),
        ]);
        let update = newest(&feed, Channel::Stable, "0.28.0", None).expect("an update");
        assert_eq!(update.release.version.to_string(), "0.30.1");
    }

    #[test]
    fn nothing_is_offered_that_is_not_newer() {
        let feed = feed(vec![release("0.28.0", vec![])]);
        assert!(newest(&feed, Channel::Stable, "0.28.0", None).is_none());
        assert!(newest(&feed, Channel::Stable, "0.28.1", None).is_none());
        assert!(newest(&feed, Channel::Stable, "1.0.0-preview.1", None).is_none());
    }

    #[test]
    fn a_stable_release_is_newer_than_its_own_preview() {
        let feed = feed(vec![release("0.29.0", vec![])]);
        assert!(newest(&feed, Channel::Stable, "0.29.0-preview.3", None).is_some());
    }

    #[test]
    fn previews_reach_only_the_preview_channel() {
        let feed = feed(vec![
            release("0.28.0", vec![]),
            release("0.29.0-preview.1", vec![]),
        ]);
        assert!(
            newest(&feed, Channel::Stable, "0.27.0", None).is_some_and(|update| update
                .release
                .version
                .to_string()
                == "0.28.0")
        );
        assert!(
            newest(&feed, Channel::Preview, "0.28.0", None).is_some_and(|update| update
                .release
                .version
                .to_string()
                == "0.29.0-preview.1")
        );
        assert!(newest(&feed, Channel::Off, "0.1.0", None).is_none());
    }

    #[test]
    fn relative_links_are_resolved_against_the_feed() {
        let feed = feed(vec![release(
            "0.29.0",
            vec![
                asset(AssetKind::Installer, "files/Vireo-Setup.exe"),
                asset(AssetKind::Portable, "https://cdn.example.org/Vireo.zip"),
            ],
        )]);
        let installer = newest(&feed, Channel::Stable, "0.1.0", Some(AssetKind::Installer))
            .and_then(|update| update.asset)
            .expect("an installer");
        assert_eq!(
            installer.url,
            "https://updates.example.org/vireo/files/Vireo-Setup.exe"
        );
        let portable = newest(&feed, Channel::Stable, "0.1.0", Some(AssetKind::Portable))
            .and_then(|update| update.asset)
            .expect("a portable zip");
        assert_eq!(portable.url, "https://cdn.example.org/Vireo.zip");
    }

    #[test]
    fn the_file_must_suit_the_machine_and_the_install() {
        let mut other = asset(AssetKind::Installer, "mac.dmg");
        other.platform = "macos-aarch64".into();
        let feed = feed(vec![release(
            "0.29.0",
            vec![other, asset(AssetKind::Portable, "p.zip")],
        )]);
        let update =
            newest(&feed, Channel::Stable, "0.1.0", Some(AssetKind::Installer)).expect("an update");
        assert_eq!(update.asset, None, "the release is known, its file is not");
        let any = newest(&feed, Channel::Stable, "0.1.0", None).expect("an update");
        assert_eq!(any.asset.map(|asset| asset.kind), Some(AssetKind::Portable));
    }

    #[test]
    fn an_installer_is_preferred_when_either_would_do() {
        let feed = feed(vec![release(
            "0.29.0",
            vec![
                asset(AssetKind::Portable, "p.zip"),
                asset(AssetKind::Installer, "i.exe"),
            ],
        )]);
        let update = newest(&feed, Channel::Stable, "0.1.0", None).expect("an update");
        assert_eq!(
            update.asset.map(|asset| asset.kind),
            Some(AssetKind::Installer)
        );
    }

    #[test]
    fn parses_a_feed_and_ignores_extra_fields() {
        let text = r###"{
            "schema": 1,
            "generated": "today",
            "releases": [{
                "version": "0.29.0",
                "notes": "## New",
                "assets": [{
                    "platform": "windows-x86_64", "kind": "portable", "url": "a.zip",
                    "size": 5, "sha256": "ab", "signature": "cd"
                }]
            }]
        }"###;
        let feed = Feed::parse(text).expect("a feed");
        assert_eq!(feed.releases.len(), 1);
        assert_eq!(feed.releases[0].notes, "## New");
        assert_eq!(feed.releases[0].assets[0].kind, AssetKind::Portable);
    }

    fn on(platform: &str, kind: AssetKind, url: &str) -> Asset {
        Asset {
            platform: platform.into(),
            ..asset(kind, url)
        }
    }

    /// A release that has a file for each system, as the release workflow's
    /// one feed lists them.
    fn every_platform() -> Feed {
        feed(vec![release(
            "0.30.0",
            vec![
                on("windows-x86_64", AssetKind::Installer, "setup.exe"),
                on("windows-x86_64", AssetKind::Portable, "win.zip"),
                on("linux-x86_64", AssetKind::Archive, "linux.tar.gz"),
                on("linux-x86_64", AssetKind::Package, "vireo.deb"),
                on("macos-aarch64", AssetKind::Bundle, "arm.zip"),
                on("macos-x86_64", AssetKind::Bundle, "intel.zip"),
            ],
        )])
    }

    fn file_for(platform: &str, kind: Option<AssetKind>) -> Option<String> {
        let url = Url::parse("https://updates.example.org/feed.json").expect("a url");
        every_platform()
            .newest(
                Channel::Stable,
                &"0.29.0".parse().expect("a version"),
                Target { platform, kind },
                &url,
            )
            .expect("a valid feed")
            .and_then(|update| update.asset)
            .map(|asset| asset.url)
    }

    #[test]
    fn each_system_gets_the_file_of_its_own_platform() {
        let url = |name: &str| Some(format!("https://updates.example.org/{name}"));
        assert_eq!(file_for("windows-x86_64", None), url("setup.exe"));
        assert_eq!(
            file_for("windows-x86_64", Some(AssetKind::Portable)),
            url("win.zip")
        );
        assert_eq!(
            file_for("linux-x86_64", Some(AssetKind::Archive)),
            url("linux.tar.gz")
        );
        assert_eq!(
            file_for("linux-x86_64", Some(AssetKind::Package)),
            url("vireo.deb")
        );
        assert_eq!(
            file_for("macos-aarch64", Some(AssetKind::Bundle)),
            url("arm.zip")
        );
        assert_eq!(
            file_for("macos-x86_64", Some(AssetKind::Bundle)),
            url("intel.zip")
        );
    }

    #[test]
    fn a_system_gets_nothing_of_another_kind_or_another_platform() {
        assert_eq!(file_for("linux-x86_64", Some(AssetKind::Bundle)), None);
        assert_eq!(file_for("macos-aarch64", Some(AssetKind::Archive)), None);
        assert_eq!(file_for("linux-aarch64", None), None);
    }

    #[test]
    fn every_kind_is_written_as_the_feed_and_the_signature_name_it() {
        for (kind, name) in [
            (AssetKind::Installer, "installer"),
            (AssetKind::Portable, "portable"),
            (AssetKind::Archive, "archive"),
            (AssetKind::Bundle, "bundle"),
            (AssetKind::Package, "package"),
        ] {
            assert_eq!(kind.name(), name);
            assert_eq!(
                serde_json::to_string(&kind).expect("text"),
                format!("\"{name}\"")
            );
        }
    }

    #[test]
    fn a_file_of_a_kind_nobody_knows_yet_does_not_spoil_the_feed() {
        let text = r#"{
            "schema": 1,
            "releases": [{
                "version": "0.30.0",
                "assets": [
                    {"platform": "linux-x86_64", "kind": "snap", "url": "a.snap",
                     "size": 1, "sha256": "ab", "signature": "cd"},
                    {"platform": "linux-x86_64", "kind": "archive", "url": "a.tar.gz",
                     "size": 1, "sha256": "ab", "signature": "cd"}
                ]
            }]
        }"#;
        let feed = Feed::parse(text).expect("a feed");
        let assets = &feed.releases[0].assets;
        assert_eq!(assets.len(), 1);
        assert_eq!(assets[0].kind, AssetKind::Archive);
    }

    #[test]
    fn refuses_what_is_not_a_feed() {
        assert!(Feed::parse("<html>").is_err());
        assert!(Feed::parse(r#"{"schema": 3, "releases": []}"#).is_err());
        assert!(Feed::parse(r#"{"schema": 0, "releases": []}"#).is_err());
        assert!(Feed::parse(r#"{"releases": []}"#).is_err());
        assert!(Feed::parse(r#"{"schema": 2, "releases": [{"version": "latest"}]}"#).is_err());
    }

    #[test]
    fn the_layout_of_the_first_release_is_still_read() {
        let text = r#"{"schema": 1, "releases": [{"version": "0.29.0", "assets": []}]}"#;
        assert_eq!(Feed::parse(text).expect("a feed").schema, 1);
    }

    #[test]
    fn what_a_later_version_adds_is_ignored_wherever_it_is() {
        let text = r#"{
            "schema": 2,
            "channel_hint": {"stable": true},
            "releases": [{
                "version": "0.31.0",
                "yanked": false,
                "assets": [
                    {"platform": "freebsd-x86_64", "kind": "archive", "url": "a.tgz",
                     "size": 1, "sha256": "ab", "signature": "cd", "mirrors": ["x"]},
                    {"platform": "linux-riscv64", "kind": "delta", "url": "d",
                     "size": 1, "sha256": "ab", "signature": "cd"},
                    {"platform": "windows-x86_64", "kind": "installer", "url": "i.exe",
                     "size": 1, "sha256": "ab", "signature": "cd", "min_os": "11"}
                ]
            }]
        }"#;
        let feed = Feed::parse(text).expect("a feed");
        let assets = &feed.releases[0].assets;
        // The unknown platform is kept, since it only never matches; the
        // unknown kind is dropped; the unknown field changes nothing.
        assert_eq!(assets.len(), 2);
        assert_eq!(assets[1].kind, AssetKind::Installer);
    }

    #[test]
    fn the_legacy_feed_lists_only_what_version_0_29_0_reads() {
        let legacy = every_platform().legacy();
        assert_eq!(legacy.schema, OLDEST_SCHEMA);
        let kinds: Vec<_> = legacy.releases[0]
            .assets
            .iter()
            .map(|asset| asset.kind)
            .collect();
        assert_eq!(kinds, [AssetKind::Installer, AssetKind::Portable]);
        // The release, its notes and its version are the same.
        assert_eq!(
            legacy.releases[0].version,
            every_platform().releases[0].version
        );
        // A newer build still reads it.
        let text = serde_json::to_string(&legacy).expect("text");
        assert_eq!(Feed::parse(&text).expect("a feed"), legacy);
    }
}
