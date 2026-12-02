//! `cargo xtask feed`: the update feed of a release, signed once for every system.
//!
//! Each `cargo xtask dist` describes the files it made in `assets-<platform>.json`, with their
//! digests and sizes but no signatures: a build holds no key. A release is built on several
//! machines, so a last step takes those descriptions together and writes `feed.json`, listing
//! the files of every system, each signed with the key that only this step is given. Two files
//! are written, because copies of Vireo 0.29.0 are in the wild and read only `feed.json`, in a
//! layout that fails on any kind of file they do not know: `feed-2.json` lists everything, and
//! `feed.json` the Windows files alone, as they have always been listed. See "Never break an
//! older copy's feed" in CONTRIBUTING.md.
//!
//! ```text
//! cargo xtask feed --version 0.30.0 --sign-key vireo-update.key \
//!     --assets-url https://example.org/download/v0.30.0 assets-*.json
//! ```
//!
//! A system that is not built, as a Linux or a macOS build that failed, is simply not listed.
//! `dist` with `--sign-key` makes the same feed from the files it made itself.

use std::env;
use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, anyhow, bail};
use serde::{Deserialize, Serialize};
use vireo_update::feed::{Asset, AssetKind, FEED_FILE, Feed, LEGACY_FEED_FILE, Release, SCHEMA};
use vireo_update::signature::{PUBLIC_KEY_VAR, Subject};
use vireo_update::{KeyPair, Version, sha256_file};

use crate::keys;

/// What a release is published with, from the options of `dist` and of `feed`.
#[derive(Debug, PartialEq, Eq)]
pub struct Publishing {
    pub version: Version,
    pub sign_key: Option<PathBuf>,
    pub notes: Option<PathBuf>,
    /// Where the feed says the release notes can be read.
    pub notes_url: Option<String>,
    /// The folder the feed links the files to, instead of the feed's own.
    pub assets_url: Option<String>,
}

impl Publishing {
    /// A release of `version` with nothing said about its notes or its links.
    pub fn new(version: Version, sign_key: Option<PathBuf>) -> Self {
        Self {
            version,
            sign_key,
            notes: None,
            notes_url: None,
            assets_url: None,
        }
    }

    /// What the environment says, before any option: the version of the build and the key file.
    pub fn from_env(default_version: &str) -> Result<Self> {
        let version = env::var(vireo_update::VERSION_VAR)
            .unwrap_or_else(|_| default_version.to_owned())
            .parse()
            .context("the version is not a semantic version")?;
        Ok(Self::new(
            version,
            env::var_os("VIREO_UPDATE_SIGNING_KEY").map(PathBuf::from),
        ))
    }

    /// Takes the option `arg` and its value from `rest` if it is one of these; whether it was.
    pub fn option(&mut self, arg: &str, rest: &mut impl Iterator<Item = String>) -> Result<bool> {
        let mut value = |name: &str| rest.next().ok_or_else(|| anyhow!("{name} needs a value"));
        match arg {
            "--version" => {
                self.version = value("--version")?
                    .parse()
                    .context("the version is not a semantic version")?;
            }
            "--sign-key" => self.sign_key = Some(PathBuf::from(value("--sign-key")?)),
            "--notes" => self.notes = Some(PathBuf::from(value("--notes")?)),
            "--notes-url" => {
                self.notes_url = Some(web_address("--notes-url", value("--notes-url")?)?);
            }
            "--assets-url" => {
                self.assets_url = Some(web_address("--assets-url", value("--assets-url")?)?);
            }
            _ => return Ok(false),
        }
        Ok(true)
    }

    /// The signing key, read and checked against the public key built into the program: found
    /// out before a long build, not after it.
    pub fn keys(&self) -> Result<Option<KeyPair>> {
        self.keys_for(env::var(PUBLIC_KEY_VAR).ok().as_deref())
    }

    /// [`Self::keys`] for a program that is built with the public key `built_in`.
    fn keys_for(&self, built_in: Option<&str>) -> Result<Option<KeyPair>> {
        let keys = self
            .sign_key
            .as_deref()
            .map(keys::read_private)
            .transpose()?;
        if let Some(keys) = &keys {
            check_key_pair(keys, built_in)?;
        }
        Ok(keys)
    }
}

/// `address` if it is an `https` link, which is what a feed may point at.
fn web_address(option: &str, address: String) -> Result<String> {
    if address.starts_with("https://") {
        Ok(address)
    } else {
        bail!("{option} must be an https link, not {address:?}")
    }
}

/// Refuses a signing key whose public half is not the one built into the
/// program: a release it signed could never be installed by that program.
pub fn check_key_pair(keys: &KeyPair, built_in: Option<&str>) -> Result<()> {
    let Some(built_in) = built_in.map(str::trim).filter(|key| !key.is_empty()) else {
        return Ok(());
    };
    let public = keys.public().to_hex();
    if built_in.eq_ignore_ascii_case(&public) {
        return Ok(());
    }
    bail!(
        "the signing key's public half is {public}, but {PUBLIC_KEY_VAR} is {built_in}; \
         the program would refuse the updates this key signs"
    )
}

/// One file of a release, as a build describes it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Part {
    /// `linux-x86_64`.
    pub platform: String,
    /// How the file updates Vireo.
    pub kind: AssetKind,
    /// The name of the file, which the feed links to.
    pub file: String,
    pub size: u64,
    pub sha256: String,
}

impl Part {
    fn of_file(platform: &str, kind: AssetKind, path: &Path) -> Result<Self> {
        Ok(Self {
            platform: platform.to_owned(),
            kind,
            file: path
                .file_name()
                .ok_or_else(|| anyhow!("{} has no name", path.display()))?
                .to_string_lossy()
                .into_owned(),
            size: fs::metadata(path)?.len(),
            sha256: sha256_file(path)?,
        })
    }
}

/// What a build writes: the version it built and the files it made.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Parts {
    pub version: Version,
    pub assets: Vec<Part>,
}

/// The name of the file that describes what the build of `platform` made.
fn parts_name(platform: &str) -> String {
    format!("assets-{platform}.json")
}

/// Describes `files`, the update files of the build for `platform`, in `dist`, for the step that
/// writes the feed; what it wrote.
pub fn write_parts(
    dist: &Path,
    version: &Version,
    platform: &str,
    files: &[(AssetKind, PathBuf)],
) -> Result<Parts> {
    let parts = Parts {
        version: version.clone(),
        assets: files
            .iter()
            .map(|(kind, path)| Part::of_file(platform, *kind, path))
            .collect::<Result<_>>()?,
    };
    let path = dist.join(parts_name(platform));
    fs::write(&path, serde_json::to_string_pretty(&parts)? + "\n")
        .with_context(|| format!("could not write {}", path.display()))?;
    println!("-- {}", parts_name(platform));
    Ok(parts)
}

/// The files of all of `sources`, each the description of a build of `version`, in the order a
/// feed lists them. Two builds that make the same kind of file for a platform are a mistake,
/// since a copy could not tell which to take.
fn merge(sources: &[(PathBuf, Parts)], version: &Version) -> Result<Vec<Part>> {
    let mut merged: Vec<Part> = Vec::new();
    for (path, parts) in sources {
        if &parts.version != version {
            bail!(
                "{} describes version {}, not {version}",
                path.display(),
                parts.version
            );
        }
        for part in &parts.assets {
            if merged
                .iter()
                .any(|known| known.platform == part.platform && known.kind == part.kind)
            {
                bail!(
                    "{} lists a {} file for {} that another file lists as well",
                    path.display(),
                    part.kind,
                    part.platform
                );
            }
            merged.push(part.clone());
        }
    }
    if merged.is_empty() {
        bail!("there are no files to list in the feed");
    }
    merged.sort_by(|a, b| (&a.platform, a.kind.name()).cmp(&(&b.platform, b.kind.name())));
    Ok(merged)
}

/// The link to a file of the release: in the folder `assets_url` names, or
/// else just its name, which the feed reads as beside itself.
fn asset_link(assets_url: Option<&str>, name: &str) -> String {
    match assets_url {
        Some(folder) => format!("{}/{name}", folder.trim_end_matches('/')),
        None => name.to_owned(),
    }
}

/// The feed that lists the one release, its files linked by name and each signed.
fn release_feed(
    publishing: &Publishing,
    parts: &[Part],
    keys: &KeyPair,
    notes: String,
    date: String,
) -> Feed {
    let version = &publishing.version;
    let assets = parts
        .iter()
        .map(|part| Asset {
            platform: part.platform.clone(),
            kind: part.kind,
            url: asset_link(publishing.assets_url.as_deref(), &part.file),
            size: part.size,
            signature: keys.sign(&Subject {
                version,
                platform: &part.platform,
                kind: part.kind,
                sha256: &part.sha256,
            }),
            sha256: part.sha256.clone(),
        })
        .collect();
    Feed {
        schema: SCHEMA,
        releases: vec![Release {
            version: version.clone(),
            date: Some(date),
            notes,
            notes_url: publishing.notes_url.clone(),
            assets,
        }],
    }
}

/// Writes the feeds of `parts` into the folder `out`: the one of every system, and the one that
/// the oldest copies read.
fn write_feed(publishing: &Publishing, parts: &[Part], keys: &KeyPair, out: &Path) -> Result<()> {
    let notes = publishing
        .notes
        .as_deref()
        .map(fs::read_to_string)
        .transpose()
        .context("could not read the release notes")?
        .unwrap_or_default();
    let feed = release_feed(publishing, parts, keys, notes, utc_date());
    fs::create_dir_all(out).with_context(|| format!("could not create {}", out.display()))?;
    for (name, feed) in [(FEED_FILE, &feed), (LEGACY_FEED_FILE, &feed.legacy())] {
        let path = out.join(name);
        fs::write(&path, serde_json::to_string_pretty(feed)? + "\n")
            .with_context(|| format!("could not write {}", path.display()))?;
        let listed = feed
            .releases
            .iter()
            .map(|release| release.assets.len())
            .sum::<usize>();
        println!(
            "-- {name} lists {listed} file(s), signed with the key whose public half is {}",
            keys.public().to_hex()
        );
    }
    Ok(())
}

/// Finishes what a build of `dist` publishes: describes its files for the feed of the release,
/// and with a signing key writes a feed of its own that lists them.
pub fn finish(
    dist: &Path,
    publishing: &Publishing,
    keys: Option<&KeyPair>,
    platform: &str,
    files: &[(AssetKind, PathBuf)],
) -> Result<()> {
    let parts = write_parts(dist, &publishing.version, platform, files)?;
    let Some(keys) = keys else {
        println!(
            "-- the feeds are not written: pass --sign-key <file> (see `cargo xtask keygen`) to sign the release"
        );
        return Ok(());
    };
    let path = dist.join(parts_name(platform));
    let merged = merge(&[(path, parts)], &publishing.version)?;
    write_feed(publishing, &merged, keys, dist)
}

fn read_parts(path: &Path) -> Result<Parts> {
    let text =
        fs::read_to_string(path).with_context(|| format!("could not read {}", path.display()))?;
    serde_json::from_str(&text).with_context(|| format!("{} is not a description", path.display()))
}

/// What `cargo xtask feed` does, with the arguments after `feed`.
pub fn run(target: &Path, args: impl Iterator<Item = String>, default_version: &str) -> Result<()> {
    let publishing = Publishing::from_env(default_version)?;
    run_with(
        target,
        args,
        publishing,
        env::var(PUBLIC_KEY_VAR).ok().as_deref(),
    )
}

/// [`run`] for a release that starts out as `publishing`, signed for a program built with the
/// public key `built_in`.
fn run_with(
    target: &Path,
    args: impl Iterator<Item = String>,
    mut publishing: Publishing,
    built_in: Option<&str>,
) -> Result<()> {
    let mut out = target.join("dist");
    let mut files = Vec::new();
    let mut args = args;
    while let Some(arg) = args.next() {
        if publishing.option(&arg, &mut args)? {
            continue;
        }
        match arg.as_str() {
            "--out" => {
                out = PathBuf::from(args.next().ok_or_else(|| anyhow!("--out needs a value"))?);
            }
            option if option.starts_with("--") => bail!("unknown option for feed: {option}"),
            file => files.push(PathBuf::from(file)),
        }
    }
    let Some(keys) = publishing.keys_for(built_in)? else {
        bail!("feed needs the key that signs the release: --sign-key <file>");
    };
    let sources = files
        .into_iter()
        .map(|path| read_parts(&path).map(|parts| (path, parts)))
        .collect::<Result<Vec<_>>>()?;
    let merged = merge(&sources, &publishing.version)?;
    write_feed(&publishing, &merged, &keys, &out)
}

/// Today in UTC, as `2026-11-24`.
fn utc_date() -> String {
    let seconds = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_secs());
    civil_date(seconds / 86_400)
}

/// The proleptic Gregorian date `days` after 1970-01-01, as `YYYY-MM-DD`.
fn civil_date(days: u64) -> String {
    let z = i64::try_from(days).unwrap_or(0) + 719_468;
    let era = z.div_euclid(146_097);
    let day_of_era = z.rem_euclid(146_097);
    let year_of_era =
        (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let shifted_month = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * shifted_month + 2) / 5 + 1;
    let month = if shifted_month < 10 {
        shifted_month + 3
    } else {
        shifted_month - 9
    };
    let year = year_of_era + era * 400 + i64::from(month <= 2);
    format!("{year:04}-{month:02}-{day:02}")
}

#[cfg(test)]
mod v0_29_0;

#[cfg(test)]
mod tests {
    use super::*;

    fn os(args: &[&str]) -> impl Iterator<Item = String> {
        args.iter()
            .map(|arg| (*arg).to_owned())
            .collect::<Vec<_>>()
            .into_iter()
    }

    fn version() -> Version {
        "0.30.0".parse().expect("a version")
    }

    fn publishing() -> Publishing {
        Publishing {
            notes_url: Some("https://example.org/notes".to_owned()),
            assets_url: Some("https://example.org/download/v0.30.0/".to_owned()),
            ..Publishing::new(version(), None)
        }
    }

    fn part(platform: &str, kind: AssetKind, file: &str) -> Part {
        Part {
            platform: platform.to_owned(),
            kind,
            file: file.to_owned(),
            size: 7,
            sha256: format!("{:064x}", file.len()),
        }
    }

    fn parts(assets: Vec<Part>) -> Parts {
        Parts {
            version: version(),
            assets,
        }
    }

    fn source(name: &str, assets: Vec<Part>) -> (PathBuf, Parts) {
        (PathBuf::from(name), parts(assets))
    }

    #[test]
    fn the_options_of_a_release_are_read_and_the_rest_left_alone() {
        let mut publishing = Publishing::new(version(), None);
        let mut rest = os(&["1.2.3-preview.4", "n.md", "--skip-installer"]);
        assert!(publishing.option("--version", &mut rest).expect("read"));
        assert!(publishing.option("--notes", &mut rest).expect("read"));
        assert!(
            !publishing
                .option("--skip-installer", &mut rest)
                .expect("read")
        );
        assert_eq!(publishing.version.to_string(), "1.2.3-preview.4");
        assert_eq!(publishing.notes, Some(PathBuf::from("n.md")));
    }

    #[test]
    fn bad_options_are_refused() {
        let mut publishing = Publishing::new(version(), None);
        let mut take = |args: &[&str]| {
            let mut args = os(args);
            let first = args.next().expect("an option");
            publishing.option(&first, &mut args)
        };
        assert!(take(&["--version", "latest"]).is_err());
        assert!(take(&["--sign-key"]).is_err());
        assert!(take(&["--assets-url", "http://example.org/"]).is_err());
        assert!(take(&["--notes-url", "releases/0.29.0"]).is_err());
    }

    #[test]
    fn the_signing_key_must_be_the_one_built_in() {
        let keys = KeyPair::generate().expect("a key");
        let other = KeyPair::generate().expect("a key");
        let public = keys.public().to_hex();
        assert!(check_key_pair(&keys, None).is_ok());
        assert!(check_key_pair(&keys, Some("  ")).is_ok());
        assert!(check_key_pair(&keys, Some(&public)).is_ok());
        assert!(check_key_pair(&keys, Some(&public.to_uppercase())).is_ok());
        assert!(check_key_pair(&keys, Some(&other.public().to_hex())).is_err());
    }

    #[test]
    fn links_in_the_feed_can_point_elsewhere() {
        assert_eq!(
            asset_link(Some("https://example.org/download/v0.29.0/"), "Vireo.zip"),
            "https://example.org/download/v0.29.0/Vireo.zip"
        );
        assert_eq!(asset_link(None, "Vireo.zip"), "Vireo.zip");
    }

    #[test]
    fn the_files_of_every_build_are_listed_in_one_order() {
        let windows = source(
            "assets-windows.json",
            vec![
                part("windows-x86_64", AssetKind::Portable, "w.zip"),
                part("windows-x86_64", AssetKind::Installer, "w.exe"),
            ],
        );
        let linux = source(
            "assets-linux.json",
            vec![
                part("linux-x86_64", AssetKind::Package, "l.deb"),
                part("linux-x86_64", AssetKind::Archive, "l.tar.gz"),
            ],
        );
        let mac = source(
            "assets-mac.json",
            vec![part("macos-aarch64", AssetKind::Bundle, "m.zip")],
        );
        let order = |sources: &[(PathBuf, Parts)]| -> Vec<String> {
            merge(sources, &version())
                .expect("a merge")
                .into_iter()
                .map(|part| part.file)
                .collect()
        };
        let expected = ["l.tar.gz", "l.deb", "m.zip", "w.exe", "w.zip"];
        assert_eq!(
            order(&[windows.clone(), linux.clone(), mac.clone()]),
            expected
        );
        assert_eq!(
            order(&[mac, linux, windows]),
            expected,
            "whatever order they come in"
        );
    }

    #[test]
    fn a_build_that_is_missing_is_just_not_listed() {
        let only_windows = source(
            "assets-windows.json",
            vec![part("windows-x86_64", AssetKind::Installer, "w.exe")],
        );
        let merged = merge(&[only_windows], &version()).expect("a merge");
        assert_eq!(merged.len(), 1);
        assert!(
            merge(&[], &version()).is_err(),
            "nothing at all is a mistake"
        );
    }

    #[test]
    fn a_description_of_another_version_or_a_repeated_file_is_refused() {
        let stale = (
            PathBuf::from("assets-linux.json"),
            Parts {
                version: "0.29.0".parse().expect("a version"),
                assets: vec![part("linux-x86_64", AssetKind::Archive, "l.tar.gz")],
            },
        );
        let error = merge(&[stale], &version()).expect_err("a stale file");
        assert!(error.to_string().contains("0.29.0"), "{error}");
        let twice = [
            source(
                "a.json",
                vec![part("linux-x86_64", AssetKind::Archive, "a")],
            ),
            source(
                "b.json",
                vec![part("linux-x86_64", AssetKind::Archive, "b")],
            ),
        ];
        assert!(merge(&twice, &version()).is_err());
        // The same kind on another platform is not a repeat.
        let both = [
            source(
                "a.json",
                vec![part("macos-aarch64", AssetKind::Bundle, "a")],
            ),
            source("b.json", vec![part("macos-x86_64", AssetKind::Bundle, "b")]),
        ];
        assert_eq!(merge(&both, &version()).expect("a merge").len(), 2);
    }

    #[test]
    fn the_feed_signs_every_file_for_its_own_platform_and_release() {
        let keys = KeyPair::generate().expect("a key");
        let merged = merge(
            &[
                source(
                    "assets-linux.json",
                    vec![part("linux-x86_64", AssetKind::Package, "l.deb")],
                ),
                source(
                    "assets-mac.json",
                    vec![part("macos-x86_64", AssetKind::Bundle, "m.zip")],
                ),
            ],
            &version(),
        )
        .expect("a merge");
        let feed = release_feed(
            &publishing(),
            &merged,
            &keys,
            "## Notes".into(),
            "2026-12-02".into(),
        );
        let release = &feed.releases[0];
        assert_eq!(release.version, version());
        assert_eq!(release.notes, "## Notes");
        assert_eq!(
            release.notes_url.as_deref(),
            Some("https://example.org/notes")
        );
        assert_eq!(release.assets.len(), 2);
        for asset in &release.assets {
            let subject = Subject {
                version: &version(),
                platform: &asset.platform,
                kind: asset.kind,
                sha256: &asset.sha256,
            };
            assert!(keys.public().verify(&subject, &asset.signature).is_ok());
            // A signature is good for the platform it was made for only.
            let elsewhere = Subject {
                platform: "windows-x86_64",
                ..subject
            };
            assert!(keys.public().verify(&elsewhere, &asset.signature).is_err());
        }
        assert_eq!(
            release.assets[0].url,
            "https://example.org/download/v0.30.0/l.deb"
        );
        // The text of the feed is one that the updater reads.
        let text = serde_json::to_string(&feed).expect("text");
        assert_eq!(Feed::parse(&text).expect("a feed"), feed);
    }

    #[test]
    fn a_build_describes_its_files_by_digest_and_size() {
        let dir = tempfile::tempdir().expect("a folder");
        let archive = dir.path().join("Vireo-0.30.0-x86_64-linux.tar.gz");
        fs::write(&archive, b"hello").expect("a file");
        let written = write_parts(
            dir.path(),
            &version(),
            "linux-x86_64",
            &[(AssetKind::Archive, archive.clone())],
        )
        .expect("a description");
        let path = dir.path().join("assets-linux-x86_64.json");
        let read = read_parts(&path).expect("parts");
        assert_eq!(read, written);
        assert_eq!(read.version, version());
        let part = &read.assets[0];
        assert_eq!(part.file, "Vireo-0.30.0-x86_64-linux.tar.gz");
        assert_eq!(part.size, 5);
        assert_eq!(part.sha256, sha256_file(&archive).expect("a digest"));
        assert!(
            !fs::read_to_string(&path)
                .expect("text")
                .contains("signature")
        );
    }

    #[test]
    fn the_feed_command_signs_what_the_builds_described() {
        let dir = tempfile::tempdir().expect("a folder");
        let outside = tempfile::tempdir().expect("a folder");
        keys::run(dir.path(), Some(outside.path().join("keys"))).expect("keys");
        let key = outside.path().join("keys").join("vireo-update.key");
        let file = dir.path().join("w.exe");
        fs::write(&file, b"installer").expect("a file");
        write_parts(
            dir.path(),
            &version(),
            "windows-x86_64",
            &[(AssetKind::Installer, file)],
        )
        .expect("a description");
        let out = dir.path().join("feed");
        let described = dir.path().join("assets-windows-x86_64.json");
        let args = [
            "--version",
            "0.30.0",
            "--sign-key",
            key.to_str().expect("a path"),
            "--out",
            out.to_str().expect("a path"),
            described.to_str().expect("a path"),
        ];
        let run = |args: &[&str], built_in: Option<&str>| {
            run_with(
                dir.path(),
                os(args),
                Publishing::new(version(), None),
                built_in,
            )
        };
        run(&args, None).expect("a feed");
        let feed =
            Feed::parse(&fs::read_to_string(out.join(FEED_FILE)).expect("a file")).expect("a feed");
        assert_eq!(feed.releases[0].assets[0].platform, "windows-x86_64");
        assert!(out.join(LEGACY_FEED_FILE).is_file());
        // A program built with another public key would refuse what this key signs.
        let other = KeyPair::generate().expect("a key").public().to_hex();
        assert!(run(&args, Some(&other)).is_err());
        // Without the key there is nothing to sign with.
        assert!(run(&["a.json"], None).is_err());
        assert!(run(&["--publish"], None).is_err());
    }

    /// The two feeds of a release that has a file for every system, written as a release writes
    /// them.
    fn written_feeds(folder: &Path) -> (String, String) {
        let keys = KeyPair::generate().expect("a key");
        let merged = merge(
            &[
                source(
                    "assets-windows.json",
                    vec![
                        part("windows-x86_64", AssetKind::Installer, "w.exe"),
                        part("windows-x86_64", AssetKind::Portable, "w.zip"),
                    ],
                ),
                source(
                    "assets-linux.json",
                    vec![
                        part("linux-x86_64", AssetKind::Package, "l.deb"),
                        part("linux-x86_64", AssetKind::Archive, "l.tar.gz"),
                    ],
                ),
                source(
                    "assets-mac.json",
                    vec![part("macos-aarch64", AssetKind::Bundle, "m.zip")],
                ),
            ],
            &version(),
        )
        .expect("a merge");
        write_feed(&publishing(), &merged, &keys, folder).expect("feeds");
        let read = |name: &str| fs::read_to_string(folder.join(name)).expect("a feed");
        (read(LEGACY_FEED_FILE), read(FEED_FILE))
    }

    /// Copies of Vireo 0.29.0 read `feed.json` and nothing else, and must go on reading it.
    #[test]
    fn the_file_that_version_0_29_0_reads_is_readable_by_it() {
        let dir = tempfile::tempdir().expect("a folder");
        let (legacy, _) = written_feeds(dir.path());
        let feed = v0_29_0::Feed::parse(&legacy).expect("0.29.0 reads the legacy feed");
        let release = &feed.releases[0];
        assert_eq!(release.version, version());
        let files: Vec<&str> = release
            .assets
            .iter()
            .map(|asset| asset.url.as_str())
            .collect();
        assert_eq!(
            files,
            [
                "https://example.org/download/v0.30.0/w.exe",
                "https://example.org/download/v0.30.0/w.zip"
            ]
        );
        // What it lists is what it always listed: the files are the same, and signed the same.
        for asset in &release.assets {
            assert_eq!(asset.platform, "windows-x86_64");
        }
        // Today's build reads it as well, so that a custom address of the old kind works.
        assert_eq!(Feed::parse(&legacy).expect("a feed").schema, 1);
    }

    /// The reason there are two files: the reader of 0.29.0 fails on a kind it does not know.
    #[test]
    fn the_feed_of_every_system_is_not_for_version_0_29_0() {
        let dir = tempfile::tempdir().expect("a folder");
        let (_, every) = written_feeds(dir.path());
        assert!(v0_29_0::Feed::parse(&every).is_err());
        let feed = Feed::parse(&every).expect("today's build reads it");
        assert_eq!(feed.schema, SCHEMA);
        assert_eq!(feed.releases[0].assets.len(), 5);
    }

    #[test]
    fn dates_are_counted_from_1970() {
        assert_eq!(civil_date(0), "1970-01-01");
        assert_eq!(civil_date(59), "1970-03-01");
        assert_eq!(civil_date(11_016), "2000-02-29");
        assert_eq!(civil_date(20_453), "2025-12-31");
        assert_eq!(civil_date(20_781), "2026-11-24");
    }
}
