//! `cargo xtask dist`: the release of the system it runs on.
//!
//! On Windows it builds the release program, gives it its manifest, builds the console launcher
//! that is the `vireo` command of a terminal (`bin/vireo.exe`), collects the licenses of what it
//! is made of, and makes what is shipped: a portable zip and, when Inno Setup is installed, a
//! per-user installer.
//!
//! Every system also describes the files that update it in `assets-<platform>.json`, which
//! `cargo xtask feed` puts together with those of the other systems into one signed update
//! feed (see [`crate::feed`]). With a signing key `dist` writes a feed of its own that lists
//! just the files it made.
//!
//! Everything lands in `dist` under the target folder:
//!
//! ```text
//! Vireo-0.29.0-x64-portable.zip
//! Vireo-Setup-0.29.0-x64.exe
//! Vireo-0.29.0-x64-symbols.zip   (vireo.pdb, which names the frames of crash.log)
//! SHA256SUMS.txt
//! assets-windows-x86_64.json     (what the update feed is made from)
//! feed-2.json, feed.json          (with --sign-key)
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
use vireo_update::feed::AssetKind;
use vireo_update::signature::PUBLIC_KEY_VAR;
use vireo_update::{Version, platform, sha256_file};

use crate::feed::{self, Publishing};
use crate::tools;

mod deb;
mod dmg;
mod linux;
mod macos;

/// The variable that sets the version a build reports, in the program, in
/// its version resource and in the names of the files.
const VERSION_VAR: &str = vireo_update::VERSION_VAR;

/// Gives the installer an identity of its own, so that a copy made to test updates never
/// replaces or removes a Vireo that is installed for real. Only for testing.
const TEST_ID_VAR: &str = "VIREO_INSTALLER_TEST_ID";

/// Makes the program a window application instead of a console one.
const GUI_VAR: &str = "VIREO_GUI_SUBSYSTEM";

/// What the person who runs the command asked for.
#[derive(Debug, PartialEq, Eq)]
struct Options {
    /// The version, the key and the links of the release.
    publishing: Publishing,
    skip_installer: bool,
    /// The Rust target to build for, where the build runs on another kind of the same system:
    /// `x86_64-apple-darwin` on a Mac of Apple silicon.
    target: Option<String>,
}

fn parse(args: impl Iterator<Item = String>, default_version: &str) -> Result<Options> {
    let mut options = Options {
        publishing: Publishing::from_env(default_version)?,
        skip_installer: false,
        target: None,
    };
    let mut args = args;
    while let Some(arg) = args.next() {
        if options.publishing.option(&arg, &mut args)? {
            continue;
        }
        match arg.as_str() {
            "--skip-installer" => options.skip_installer = true,
            "--target" => {
                options.target = Some(
                    args.next()
                        .ok_or_else(|| anyhow!("--target needs a value"))?,
                );
            }
            other => bail!("unknown option for dist: {other}"),
        }
    }
    Ok(options)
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
    let version = &options.publishing.version;
    // Found out before the long build, not after it.
    let keys = options.publishing.keys()?;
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
    let launcher = stage.join(LAUNCHER);
    fs::create_dir_all(launcher.parent().unwrap_or(&stage))?;
    let built_launcher = build_launcher(root, target, version)?;
    fs::copy(&built_launcher, &launcher)
        .with_context(|| format!("could not copy {}", built_launcher.display()))?;
    verify_launcher(&launcher)?;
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
    feed::finish(
        &dist,
        &options.publishing,
        keys.as_ref(),
        &platform(),
        &artifacts,
    )?;
    if env::var_os(PUBLIC_KEY_VAR).is_none() {
        println!(
            "-- {PUBLIC_KEY_VAR} was not set: this build cannot install updates; see README.md"
        );
    }
    println!("== done: {}", dist.display());
    Ok(())
}

/// Where the console launcher is in the stage and in the copies that are made of it: the folder
/// `bin` of the copy, whose `vireo.exe` is what the installer puts on the `PATH`.
const LAUNCHER: &str = "bin/vireo.exe";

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

/// Builds the console launcher, which is a console program: it has nothing of the window program
/// to turn off, and gives back its path.
fn build_launcher(root: &Path, target: &Path, version: &Version) -> Result<PathBuf> {
    println!("-- building the console launcher");
    let status = Command::new("cargo")
        .args([
            "build",
            "--release",
            "--package",
            "vireo-cli",
            "--bin",
            "vireo-launcher",
        ])
        .env(VERSION_VAR, version.to_string())
        .env_remove(GUI_VAR)
        .current_dir(root)
        .status()
        .context("failed to run cargo")?;
    if !status.success() {
        bail!("`cargo build --release` exited with {status}");
    }
    let exe = target.join("release").join("vireo-launcher.exe");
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

/// What the console launcher must carry: it has no window to be aware of the DPI of.
const REQUIRED_OF_LAUNCHER: [(&str, &str); 1] = [("FileDescription", "the version information")];

/// Which of the things in `required` are missing from `bytes`.
fn missing_parts(bytes: &[u8], required: &[(&str, &'static str)]) -> Vec<&'static str> {
    let wide = |text: &str| -> Vec<u8> { text.encode_utf16().flat_map(u16::to_le_bytes).collect() };
    let contains = |needle: &[u8]| {
        !needle.is_empty() && bytes.windows(needle.len()).any(|window| window == needle)
    };
    required
        .iter()
        .filter(|(text, _)| !(contains(text.as_bytes()) || contains(&wide(text))))
        .map(|(_, what)| *what)
        .collect()
}

/// Checks that the program has its manifest and its version information.
fn verify_program(exe: &Path) -> Result<()> {
    verify(exe, &REQUIRED)
}

/// Checks that the console launcher has its version information.
fn verify_launcher(exe: &Path) -> Result<()> {
    verify(exe, &REQUIRED_OF_LAUNCHER)
}

fn verify(exe: &Path, required: &[(&str, &'static str)]) -> Result<()> {
    let missing = missing_parts(&fs::read(exe)?, required);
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
vireo.portable tells it that it may; delete that file to stop it.\r\n\r\n\
To use the vireo command in a terminal, add the folder bin of this one to your PATH. It opens\r\n\
files and folders in Vireo, and its answers (vireo --version, vireo ext, vireo update) can be\r\n\
read by scripts.\r\n";

/// Zips the program, the command for a terminal, its licenses and the marker that makes it
/// portable.
fn portable_zip(zip: &Path, stage: &Path) -> Result<PathBuf> {
    println!(
        "-- {}",
        zip.file_name().unwrap_or_default().to_string_lossy()
    );
    let mut entries = Vec::new();
    for name in [
        "vireo.exe",
        LAUNCHER,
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
    let mut command = Command::new(iscc);
    command.arg("/Q");
    // An installer for testing updates has an identity of its own.
    if let Some(id) = env::var(TEST_ID_VAR).ok().filter(|id| !id.is_empty()) {
        command.arg(format!("/DTestId={id}"));
    }
    let status = command
        .arg(format!("/DAppVersion={version}"))
        .arg(format!("/DNumericVersion={major}.{minor}.{patch}.0"))
        .arg(format!("/DSourceDir={}", stage.display()))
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
        assert_eq!(options.publishing.version.to_string(), "1.2.3-preview.4");
        assert!(options.skip_installer);
        assert_eq!(options.publishing.notes, Some(PathBuf::from("n.md")));
        assert_eq!(options.target, None);
    }

    #[test]
    fn bad_options_are_refused() {
        assert!(parse(os(&["--version", "latest"]), "0.0.0").is_err());
        assert!(parse(os(&["--sign-key"]), "0.0.0").is_err());
        assert!(parse(os(&["--publish"]), "0.0.0").is_err());
        assert!(parse(os(&["--target"]), "0.0.0").is_err());
        assert!(parse(os(&["--assets-url", "http://example.org/"]), "0.0.0").is_err());
        assert!(parse(os(&["--notes-url", "releases/0.29.0"]), "0.0.0").is_err());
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
        assert_eq!(
            missing_parts(&bytes, &REQUIRED),
            ["the version information"]
        );
        bytes.extend("FileDescription".encode_utf16().flat_map(u16::to_le_bytes));
        assert_eq!(missing_parts(&bytes, &REQUIRED), Vec::<&str>::new());
        assert_eq!(missing_parts(b"", &REQUIRED).len(), 3);
    }

    #[test]
    fn the_launcher_needs_only_its_version_information() {
        assert_eq!(
            missing_parts(b"", &REQUIRED_OF_LAUNCHER),
            ["the version information"]
        );
        let bytes: Vec<u8> = "FileDescription"
            .encode_utf16()
            .flat_map(u16::to_le_bytes)
            .collect();
        assert_eq!(
            missing_parts(&bytes, &REQUIRED_OF_LAUNCHER),
            Vec::<&str>::new()
        );
    }

    #[test]
    fn the_portable_zip_holds_the_program_and_the_command_for_a_terminal() {
        let dir = tempfile::tempdir().expect("a folder");
        let stage = dir.path().join("stage");
        fs::create_dir_all(stage.join("bin")).expect("a folder");
        for name in [
            "vireo.exe",
            LAUNCHER,
            "LICENSE-MIT",
            "LICENSE-APACHE",
            "THIRD-PARTY-LICENSES.html",
        ] {
            fs::write(stage.join(name), name).expect("a file");
        }
        let zip = portable_zip(&dir.path().join("portable.zip"), &stage).expect("a zip");
        let mut archive = zip::ZipArchive::new(File::open(zip).expect("a file")).expect("a zip");
        let mut names: Vec<String> = (0..archive.len())
            .map(|index| {
                let entry = archive.by_index(index).expect("an entry");
                entry.name().expect("a name").into_owned()
            })
            .collect();
        names.sort();
        assert_eq!(
            names,
            [
                "LICENSE-APACHE",
                "LICENSE-MIT",
                "README.txt",
                "THIRD-PARTY-LICENSES.html",
                "bin/vireo.exe",
                "vireo.exe",
                vireo_update::PORTABLE_MARKER,
            ]
        );
        let mut readme = String::new();
        std::io::Read::read_to_string(
            &mut archive.by_name("README.txt").expect("an entry"),
            &mut readme,
        )
        .expect("text");
        assert!(readme.contains("folder bin"), "{readme}");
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
