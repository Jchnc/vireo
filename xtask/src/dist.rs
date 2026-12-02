//! `cargo xtask dist`: the release of the system it runs on.
//!
//! On Windows it builds the release program, gives it its manifest, collects
//! the licenses of what it is made of, and makes what is shipped: a portable
//! zip and, when Inno Setup is installed, a per-user installer. With a signing
//! key it also writes the update feed that lists both, each file signed.
//!
//! Everything lands in `dist` under the target folder:
//!
//! ```text
//! Vireo-0.29.0-x64-portable.zip
//! Vireo-Setup-0.29.0-x64.exe
//! Vireo-0.29.0-x64-symbols.zip   (vireo.pdb, which names the frames of crash.log)
//! SHA256SUMS.txt
//! feed.json                      (with --sign-key)
//! ```
//!
//! On Linux it makes an archive and a Debian package and their checksums, see [`linux`], and on
//! macOS a zip of an application bundle and a disk image of it, see [`macos`].

use std::env;
use std::ffi::OsString;
use std::fmt::Write as _;
use std::fs::{self, File};
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use anyhow::{Context, Result, anyhow, bail};
use vireo_update::feed::{Asset, AssetKind, Feed, Release, SCHEMA};
use vireo_update::signature::{PUBLIC_KEY_VAR, Subject};
use vireo_update::{KeyPair, Version, platform, sha256_file};

use crate::keys;
use crate::tools;

mod deb;
mod linux;
mod macos;

/// The variable that sets the version a build reports, in the program, in
/// its version resource and in the names of the files.
const VERSION_VAR: &str = vireo_update::VERSION_VAR;

/// Makes the program a window application instead of a console one.
const GUI_VAR: &str = "VIREO_GUI_SUBSYSTEM";

/// What the person who runs the command asked for.
#[derive(Debug, PartialEq, Eq)]
struct Options {
    version: Version,
    sign_key: Option<PathBuf>,
    notes: Option<PathBuf>,
    /// Where the feed says the release notes can be read.
    notes_url: Option<String>,
    /// The folder the feed links the files to, instead of the feed's own.
    assets_url: Option<String>,
    skip_installer: bool,
    /// The Rust target to build for, where the build runs on another kind of the same system:
    /// `x86_64-apple-darwin` on a Mac of Apple silicon.
    target: Option<String>,
}

fn parse(args: impl Iterator<Item = String>, default_version: &str) -> Result<Options> {
    let mut options = Options {
        version: env::var(VERSION_VAR)
            .unwrap_or_else(|_| default_version.to_owned())
            .parse()
            .context("the version is not a semantic version")?,
        sign_key: env::var_os("VIREO_UPDATE_SIGNING_KEY").map(PathBuf::from),
        notes: None,
        notes_url: None,
        assets_url: None,
        skip_installer: false,
        target: None,
    };
    let mut args = args;
    while let Some(arg) = args.next() {
        let mut value = |name: &str| args.next().ok_or_else(|| anyhow!("{name} needs a value"));
        match arg.as_str() {
            "--version" => {
                options.version = value("--version")?
                    .parse()
                    .context("the version is not a semantic version")?;
            }
            "--sign-key" => options.sign_key = Some(PathBuf::from(value("--sign-key")?)),
            "--notes" => options.notes = Some(PathBuf::from(value("--notes")?)),
            "--notes-url" => {
                options.notes_url = Some(web_address("--notes-url", value("--notes-url")?)?);
            }
            "--assets-url" => {
                options.assets_url = Some(web_address("--assets-url", value("--assets-url")?)?);
            }
            "--skip-installer" => options.skip_installer = true,
            "--target" => options.target = Some(value("--target")?),
            other => bail!("unknown option for dist: {other}"),
        }
    }
    Ok(options)
}

/// `address` if it is an `https` link, which is what a feed may point at.
fn web_address(option: &str, address: String) -> Result<String> {
    if address.starts_with("https://") {
        Ok(address)
    } else {
        bail!("{option} must be an https link, not {address:?}")
    }
}

/// The architecture as the names of the files write it.
fn arch_name() -> &'static str {
    match env::consts::ARCH {
        "x86_64" => "x64",
        "aarch64" => "arm64",
        other => other,
    }
}

fn portable_name(version: &Version) -> String {
    format!("Vireo-{version}-{}-portable.zip", arch_name())
}

fn symbols_name(version: &Version) -> String {
    format!("Vireo-{version}-{}-symbols.zip", arch_name())
}

fn installer_stem(version: &Version) -> String {
    format!("Vireo-Setup-{version}-{}", arch_name())
}

/// What `cargo xtask dist` does, with the arguments after `dist`.
pub fn run(
    root: &Path,
    target: &Path,
    args: impl Iterator<Item = String>,
    default_version: &str,
) -> Result<()> {
    if !cfg!(windows) && !cfg!(target_os = "linux") && !cfg!(target_os = "macos") {
        bail!("dist makes the Windows, the Linux and the macOS release and runs on those");
    }
    let options = parse(args, default_version)?;
    if cfg!(target_os = "linux") {
        return linux::run(root, target, &options);
    }
    if cfg!(target_os = "macos") {
        return macos::run(root, target, &options);
    }
    let version = &options.version;
    // Found out before the long build, not after it.
    let keys = options
        .sign_key
        .as_deref()
        .map(keys::read_private)
        .transpose()?;
    if let Some(keys) = &keys {
        check_key_pair(keys, env::var(PUBLIC_KEY_VAR).ok().as_deref())?;
    }
    let dist = target.join("dist");
    let stage = dist.join("stage");
    for folder in [&dist, &stage] {
        if folder.exists() && folder == &stage {
            fs::remove_dir_all(folder)?;
        }
        fs::create_dir_all(folder)?;
    }
    println!("== Vireo {version}");

    let built = build(root, target, version, None)?;
    let exe = stage.join("vireo.exe");
    fs::copy(&built, &exe).with_context(|| format!("could not copy {}", built.display()))?;
    embed_manifest(root, &exe)?;
    verify_program(&exe)?;
    licenses(root, &stage)?;
    for license in ["LICENSE-MIT", "LICENSE-APACHE"] {
        fs::copy(root.join(license), stage.join(license))?;
    }

    let mut artifacts = vec![(
        AssetKind::Portable,
        portable_zip(&dist.join(portable_name(version)), &stage)?,
    )];
    match installer(root, &dist, &stage, version, options.skip_installer)? {
        Some(path) => artifacts.push((AssetKind::Installer, path)),
        None => println!("-- no installer was made"),
    }
    // The symbols the crash log's backtraces are read with. They are 150 MB, so they are a file
    // of their own that whoever reads a crash log fetches, not part of what everybody downloads.
    // They match the program by an id in it, which embedding the manifest leaves alone.
    let symbols = symbols_zip(
        &dist.join(symbols_name(version)),
        &built.with_extension("pdb"),
    )?;
    write_checksums(
        &dist,
        artifacts
            .iter()
            .map(|(_, path)| path.as_path())
            .chain([symbols.as_path()]),
    )?;
    match &keys {
        Some(keys) => write_feed(&dist, &options, &artifacts, keys)?,
        None => println!(
            "-- feed.json not written: pass --sign-key <file> (see `cargo xtask keygen`) to sign the release"
        ),
    }
    if env::var_os(PUBLIC_KEY_VAR).is_none() {
        println!(
            "-- {PUBLIC_KEY_VAR} was not set: this build cannot install updates; see README.md"
        );
    }
    println!("== done: {}", dist.display());
    Ok(())
}

/// Builds the release program and gives back its path.
///
/// With a `triple` the program is built for that target, which puts it in a folder of its own.
fn build(root: &Path, target: &Path, version: &Version, triple: Option<&str>) -> Result<PathBuf> {
    println!("-- building the release program");
    let mut command = Command::new("cargo");
    command.args(["build", "--release", "--package", "vireo-app"]);
    if let Some(triple) = triple {
        command.args(["--target", triple]);
    }
    let status = command
        .env(VERSION_VAR, version.to_string())
        // Only a Windows program has a console to turn off.
        .env(GUI_VAR, "1")
        .current_dir(root)
        .status()
        .context("failed to run cargo")?;
    if !status.success() {
        bail!("`cargo build --release` exited with {status}");
    }
    let release = triple.map_or_else(|| target.to_path_buf(), |triple| target.join(triple));
    let exe = release
        .join("release")
        .join(format!("vireo{}", env::consts::EXE_SUFFIX));
    if !exe.is_file() {
        bail!("{} was not built", exe.display());
    }
    Ok(exe)
}

/// Replaces the manifest of the program with Vireo's: per-monitor DPI
/// awareness, paths past 260 characters, UTF-8 and Windows 10 and 11.
/// The component library embeds one of its own that lacks those.
fn embed_manifest(root: &Path, exe: &Path) -> Result<()> {
    println!("-- embedding the manifest");
    let mt = tools::windows_sdk("mt.exe")
        .ok_or_else(|| anyhow!("mt.exe was not found; install the Windows SDK"))?;
    let manifest = root
        .join("crates")
        .join("app")
        .join("resources")
        .join("vireo.manifest");
    let mut output = OsString::from("-outputresource:");
    output.push(exe);
    output.push(";#1");
    let status = Command::new(mt)
        .arg("-nologo")
        .arg("-manifest")
        .arg(&manifest)
        .arg(output)
        .status()
        .context("failed to run mt.exe")?;
    if !status.success() {
        bail!("mt.exe exited with {status}");
    }
    Ok(())
}

/// What a finished program must carry, which is looked for in its bytes.
const REQUIRED: [(&str, &str); 3] = [
    ("PerMonitorV2", "the DPI awareness"),
    ("longPathAware", "the long path support"),
    ("FileDescription", "the version information"),
];

/// Which of the things a program must carry are missing from `bytes`.
fn missing_parts(bytes: &[u8]) -> Vec<&'static str> {
    let wide = |text: &str| -> Vec<u8> { text.encode_utf16().flat_map(u16::to_le_bytes).collect() };
    let contains = |needle: &[u8]| {
        !needle.is_empty() && bytes.windows(needle.len()).any(|window| window == needle)
    };
    REQUIRED
        .iter()
        .filter(|(text, _)| !(contains(text.as_bytes()) || contains(&wide(text))))
        .map(|(_, what)| *what)
        .collect()
}

/// Checks that the program has its manifest and its version information.
fn verify_program(exe: &Path) -> Result<()> {
    let missing = missing_parts(&fs::read(exe)?);
    if !missing.is_empty() {
        bail!("{} lacks {}", exe.display(), missing.join(" and "));
    }
    Ok(())
}

/// Writes the licenses of what Vireo is made of into `stage`.
fn licenses(root: &Path, stage: &Path) -> Result<()> {
    println!("-- collecting licenses");
    if !tools::cargo_subcommand("about") {
        bail!("cargo-about is not installed; run `cargo install cargo-about`");
    }
    let output = stage.join("THIRD-PARTY-LICENSES.html");
    let status = Command::new("cargo")
        .args(["about", "generate", "about.hbs", "--manifest-path"])
        .arg(root.join("crates").join("app").join("Cargo.toml"))
        .arg("--output-file")
        .arg(&output)
        .current_dir(root)
        .status()
        .context("failed to run cargo about")?;
    if !status.success() {
        bail!("`cargo about` exited with {status}");
    }
    Ok(())
}

/// The README that goes in the portable zip.
const PORTABLE_README: &str = "Vireo, portable\r\n\r\n\
Run vireo.exe. Nothing is installed: delete this folder to remove Vireo.\r\n\
Settings, themes and extensions are kept in %APPDATA%\\Vireo, as for an installed copy.\r\n\r\n\
Vireo updates this folder in place when you choose Restart to Update. The file\r\n\
vireo.portable tells it that it may; delete that file to stop it.\r\n";

/// Zips the program, its licenses and the marker that makes it portable.
fn portable_zip(zip: &Path, stage: &Path) -> Result<PathBuf> {
    println!(
        "-- {}",
        zip.file_name().unwrap_or_default().to_string_lossy()
    );
    let mut entries = Vec::new();
    for name in [
        "vireo.exe",
        "LICENSE-MIT",
        "LICENSE-APACHE",
        "THIRD-PARTY-LICENSES.html",
    ] {
        entries.push((name.to_owned(), fs::read(stage.join(name))?));
    }
    entries.push((
        vireo_update::PORTABLE_MARKER.to_owned(),
        b"This file makes Vireo update the folder it is in.\r\n".to_vec(),
    ));
    entries.push(("README.txt".to_owned(), PORTABLE_README.as_bytes().to_vec()));
    write_zip(zip, &entries)?;
    Ok(zip.to_path_buf())
}

/// Zips the symbols of the program, `pdb`, under the name the program looks for them by.
fn symbols_zip(zip: &Path, pdb: &Path) -> Result<PathBuf> {
    println!(
        "-- {}",
        zip.file_name().unwrap_or_default().to_string_lossy()
    );
    let bytes = fs::read(pdb).with_context(|| {
        format!(
            "could not read {}; the release is built with debug = \"line-tables-only\"",
            pdb.display()
        )
    })?;
    write_zip(zip, &[("vireo.pdb".to_owned(), bytes)])?;
    Ok(zip.to_path_buf())
}

fn write_zip(path: &Path, entries: &[(String, Vec<u8>)]) -> Result<()> {
    let mut zip = zip::ZipWriter::new(File::create(path)?);
    let options = zip::write::SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated)
        .compression_level(Some(9));
    for (name, bytes) in entries {
        zip.start_file(name, options)?;
        zip.write_all(bytes)?;
    }
    zip.finish()?;
    Ok(())
}

/// Makes the installer with Inno Setup, if it is installed.
fn installer(
    root: &Path,
    dist: &Path,
    stage: &Path,
    version: &Version,
    skip: bool,
) -> Result<Option<PathBuf>> {
    if skip {
        return Ok(None);
    }
    let Some(iscc) = tools::inno_setup() else {
        println!(
            "-- Inno Setup 6 was not found, so no installer is made; install it from https://jrsoftware.org/isdl.php (the script is packaging/windows/vireo.iss)"
        );
        return Ok(None);
    };
    let stem = installer_stem(version);
    println!("-- {stem}.exe");
    let windows = root.join("packaging").join("windows");
    let [major, minor, patch] = [version.major, version.minor, version.patch];
    let status = Command::new(iscc)
        .arg("/Q")
        .arg(format!("/DAppVersion={version}"))
        .arg(format!("/DNumericVersion={major}.{minor}.{patch}.0"))
        .arg(format!("/DSourceDir={}", stage.display()))
        .arg(format!("/DShimDir={}", windows.display()))
        .arg(format!("/DOutputDir={}", dist.display()))
        .arg(format!("/DOutputBase={stem}"))
        .arg(format!(
            "/DIconFile={}",
            root.join("crates")
                .join("app")
                .join("resources")
                .join("vireo.ico")
                .display()
        ))
        .arg(windows.join("vireo.iss"))
        .stdout(Stdio::inherit())
        .status()
        .context("failed to run ISCC")?;
    if !status.success() {
        bail!("Inno Setup exited with {status}");
    }
    Ok(Some(dist.join(format!("{stem}.exe"))))
}

/// Writes `SHA256SUMS.txt`, one line for each of `files`.
fn write_checksums<'a>(dist: &Path, files: impl IntoIterator<Item = &'a Path>) -> Result<()> {
    let mut text = String::new();
    for path in files {
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        writeln!(text, "{}  {name}", sha256_file(path)?)?;
    }
    fs::write(dist.join("SHA256SUMS.txt"), text)?;
    Ok(())
}

/// Refuses a signing key whose public half is not the one built into the
/// program: a release it signed could never be installed by that program.
fn check_key_pair(keys: &KeyPair, built_in: Option<&str>) -> Result<()> {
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

/// Writes `feed.json`, listing this release with each file signed.
fn write_feed(
    dist: &Path,
    options: &Options,
    artifacts: &[(AssetKind, PathBuf)],
    keys: &KeyPair,
) -> Result<()> {
    let notes = options
        .notes
        .as_deref()
        .map(fs::read_to_string)
        .transpose()
        .context("could not read the release notes")?
        .unwrap_or_default();
    let feed = feed_for(options, artifacts, keys, notes, utc_date())?;
    let text = serde_json::to_string_pretty(&feed)?;
    fs::write(dist.join("feed.json"), text + "\n")?;
    println!(
        "-- feed.json, signed with the key whose public half is {}",
        keys.public().to_hex()
    );
    Ok(())
}

/// The link to a file of the release: in the folder `assets_url` names, or
/// else just its name, which the feed reads as beside itself.
fn asset_link(assets_url: Option<&str>, name: &str) -> String {
    match assets_url {
        Some(folder) => format!("{}/{name}", folder.trim_end_matches('/')),
        None => name.to_owned(),
    }
}

/// The feed that lists the one release, its files linked by name.
fn feed_for(
    options: &Options,
    artifacts: &[(AssetKind, PathBuf)],
    keys: &KeyPair,
    notes: String,
    date: String,
) -> Result<Feed> {
    let version = &options.version;
    let platform = platform();
    let assets = artifacts
        .iter()
        .map(|(kind, path)| {
            let sha256 = sha256_file(path)?;
            let signature = keys.sign(&Subject {
                version,
                platform: &platform,
                kind: *kind,
                sha256: &sha256,
            });
            let name = path.file_name().unwrap_or_default().to_string_lossy();
            Ok(Asset {
                platform: platform.clone(),
                kind: *kind,
                url: asset_link(options.assets_url.as_deref(), &name),
                size: fs::metadata(path)?.len(),
                sha256,
                signature,
            })
        })
        .collect::<Result<Vec<_>>>()?;
    Ok(Feed {
        schema: SCHEMA,
        releases: vec![Release {
            version: version.clone(),
            date: Some(date),
            notes,
            notes_url: options.notes_url.clone(),
            assets,
        }],
    })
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
mod tests {
    use super::*;

    fn os(args: &[&str]) -> impl Iterator<Item = String> {
        args.iter()
            .map(|arg| (*arg).to_owned())
            .collect::<Vec<_>>()
            .into_iter()
    }

    #[test]
    fn options_are_read_from_the_arguments() {
        let options = parse(
            os(&[
                "--version",
                "1.2.3-preview.4",
                "--skip-installer",
                "--notes",
                "n.md",
            ]),
            "0.0.0",
        )
        .expect("options");
        assert_eq!(options.version.to_string(), "1.2.3-preview.4");
        assert!(options.skip_installer);
        assert_eq!(options.notes, Some(PathBuf::from("n.md")));
    }

    #[test]
    fn bad_options_are_refused() {
        assert!(parse(os(&["--version", "latest"]), "0.0.0").is_err());
        assert!(parse(os(&["--sign-key"]), "0.0.0").is_err());
        assert!(parse(os(&["--publish"]), "0.0.0").is_err());
        assert!(parse(os(&["--assets-url", "http://example.org/"]), "0.0.0").is_err());
        assert!(parse(os(&["--notes-url", "releases/0.29.0"]), "0.0.0").is_err());
    }

    #[test]
    fn links_in_the_feed_can_point_elsewhere() {
        let options = parse(
            os(&[
                "--assets-url",
                "https://example.org/download/v0.29.0/",
                "--notes-url",
                "https://example.org/releases/v0.29.0",
            ]),
            "0.29.0",
        )
        .expect("options");
        assert_eq!(
            asset_link(options.assets_url.as_deref(), "Vireo.zip"),
            "https://example.org/download/v0.29.0/Vireo.zip"
        );
        assert_eq!(asset_link(None, "Vireo.zip"), "Vireo.zip");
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
    fn files_are_named_for_their_version() {
        let version: Version = "0.29.0".parse().expect("a version");
        assert!(portable_name(&version).starts_with("Vireo-0.29.0-"));
        assert!(portable_name(&version).ends_with("-portable.zip"));
        assert!(symbols_name(&version).starts_with("Vireo-0.29.0-"));
        assert!(symbols_name(&version).ends_with("-symbols.zip"));
        assert!(installer_stem(&version).starts_with("Vireo-Setup-0.29.0-"));
    }

    #[test]
    fn a_program_must_carry_its_manifest_and_version_information() {
        let mut bytes = b"..PerMonitorV2..longPathAware..".to_vec();
        assert_eq!(missing_parts(&bytes), ["the version information"]);
        bytes.extend("FileDescription".encode_utf16().flat_map(u16::to_le_bytes));
        assert_eq!(missing_parts(&bytes), Vec::<&str>::new());
        assert_eq!(missing_parts(b"").len(), 3);
    }

    #[test]
    fn dates_are_counted_from_1970() {
        assert_eq!(civil_date(0), "1970-01-01");
        assert_eq!(civil_date(59), "1970-03-01");
        assert_eq!(civil_date(11_016), "2000-02-29");
        assert_eq!(civil_date(20_453), "2025-12-31");
        assert_eq!(civil_date(20_781), "2026-11-24");
    }

    #[test]
    fn the_feed_signs_each_file_for_this_release() {
        let dir = tempfile::tempdir().expect("a folder");
        let zip = dir.path().join("Vireo-0.29.0-x64-portable.zip");
        write_zip(&zip, &[("a.txt".to_owned(), b"hello".to_vec())]).expect("a zip");
        let keys = KeyPair::generate().expect("a key");
        let options =
            parse(os(&["--notes-url", "https://example.org/notes"]), "0.29.0").expect("options");
        let version = options.version.clone();
        let feed = feed_for(
            &options,
            &[(AssetKind::Portable, zip.clone())],
            &keys,
            "## Notes".into(),
            "2026-11-24".into(),
        )
        .expect("a feed");
        let release = &feed.releases[0];
        assert_eq!(release.notes, "## Notes");
        assert_eq!(
            release.notes_url.as_deref(),
            Some("https://example.org/notes")
        );
        let asset = &release.assets[0];
        assert_eq!(asset.url, "Vireo-0.29.0-x64-portable.zip");
        assert_eq!(asset.size, fs::metadata(&zip).expect("a file").len());
        let subject = Subject {
            version: &version,
            platform: &asset.platform,
            kind: AssetKind::Portable,
            sha256: &asset.sha256,
        };
        assert!(keys.public().verify(&subject, &asset.signature).is_ok());
        // The text of the feed is one this build of the updater reads.
        let text = serde_json::to_string(&feed).expect("text");
        assert_eq!(Feed::parse(&text).expect("a feed"), feed);
    }

    #[test]
    fn the_symbols_are_zipped_under_the_name_the_program_looks_for() {
        let dir = tempfile::tempdir().expect("a folder");
        let pdb = dir.path().join("vireo.pdb");
        fs::write(&pdb, [7, 8, 9]).expect("symbols");
        let zip = symbols_zip(&dir.path().join("symbols.zip"), &pdb).expect("a zip");
        let mut archive = zip::ZipArchive::new(File::open(zip).expect("a file")).expect("a zip");
        let mut bytes = Vec::new();
        std::io::copy(
            &mut archive.by_name("vireo.pdb").expect("an entry"),
            &mut bytes,
        )
        .expect("bytes");
        assert_eq!(bytes, [7, 8, 9]);
        let missing = symbols_zip(&dir.path().join("none.zip"), &dir.path().join("none.pdb"));
        assert!(missing.is_err());
    }

    #[test]
    fn a_zip_holds_what_it_was_given() {
        let dir = tempfile::tempdir().expect("a folder");
        let path = dir.path().join("a.zip");
        write_zip(&path, &[("vireo.exe".to_owned(), vec![1, 2, 3])]).expect("a zip");
        let mut archive = zip::ZipArchive::new(File::open(&path).expect("a file")).expect("a zip");
        let mut bytes = Vec::new();
        std::io::copy(
            &mut archive.by_name("vireo.exe").expect("an entry"),
            &mut bytes,
        )
        .expect("bytes");
        assert_eq!(bytes, [1, 2, 3]);
    }
}
