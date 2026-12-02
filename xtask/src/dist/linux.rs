//! The Linux release: an archive that holds the program, its licenses, a desktop entry, its
//! icons and a script that installs them, and the same files as a Debian package, see [`deb`].
//!
//! ```text
//! Vireo-0.29.0-x86_64-linux.tar.gz
//! Vireo-0.29.0-amd64.deb
//! SHA256SUMS.txt
//! ```
//!
//! A copy that `install.sh` put in place updates itself from the archive, and one that the
//! package installed hands its update to the system's installer; the checksums and the
//! description of both for the update feed (see [`crate::feed`]) are made beside them.

use std::env;
use std::fs::{self, File};
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result, anyhow, bail};
use flate2::Compression;
use flate2::write::GzEncoder;
use vireo_update::feed::AssetKind;
use vireo_update::{Version, platform};

use super::{Options, build, deb, licenses, write_checksums};
use crate::{feed, icon};

/// The sizes of the icon the desktop picks from, by where it shows it.
const ICON_SIZES: [u32; 8] = [16, 24, 32, 48, 64, 128, 256, 512];

/// The mode of a file anyone may read, and of one anyone may run.
pub(super) const FILE: u32 = 0o644;
pub(super) const PROGRAM: u32 = 0o755;

/// One file of the archive.
pub(super) struct Entry {
    /// Where it lies in the folder the archive unpacks to.
    pub(super) path: String,
    pub(super) bytes: Vec<u8>,
    pub(super) mode: u32,
}

impl Entry {
    pub(super) fn new(path: impl Into<String>, bytes: Vec<u8>, mode: u32) -> Self {
        Self {
            path: path.into(),
            bytes,
            mode,
        }
    }
}

/// The name of the archive, and of the folder it unpacks to.
fn stem(version: &Version) -> String {
    format!("Vireo-{version}-{}-linux", env::consts::ARCH)
}

/// What `cargo xtask dist` does on Linux.
pub(super) fn run(root: &Path, target: &Path, options: &Options) -> Result<()> {
    let version = &options.publishing.version;
    // Found out before the long build, not after it.
    let keys = options.publishing.keys()?;
    let dist = target.join("dist");
    let stage = dist.join("stage");
    if stage.exists() {
        fs::remove_dir_all(&stage)?;
    }
    fs::create_dir_all(&stage)?;
    println!("== Vireo {version}");

    let built = build(root, target, version, None)?;
    fs::copy(&built, stage.join("vireo"))
        .with_context(|| format!("could not copy {}", built.display()))?;
    licenses(root, &stage)?;

    let name = format!("{}.tar.gz", stem(version));
    println!("-- {name}");
    let archive = dist.join(&name);
    let entries = entries(root, &stage)?;
    write_tar_gz(&archive, &stem(version), &entries)?;
    let mut files = vec![(AssetKind::Archive, archive)];
    if let Some(package) = deb::write(&dist, version, entries)? {
        files.push((AssetKind::Package, package));
    }
    write_checksums(&dist, files.iter().map(|(_, path)| path.as_path()))?;
    feed::finish(
        &dist,
        &options.publishing,
        keys.as_ref(),
        &platform(),
        &files,
    )?;
    println!("== done: {}", dist.display());
    Ok(())
}

/// Everything the archive holds, from the program and the licenses in `stage` and the files of
/// `packaging/linux`.
pub(super) fn entries(root: &Path, stage: &Path) -> Result<Vec<Entry>> {
    let packaging = root.join("packaging").join("linux");
    let read = |folder: &Path, name: &str| {
        fs::read(folder.join(name))
            .with_context(|| format!("could not read {}", folder.join(name).display()))
    };
    let mut entries = vec![
        Entry::new("vireo", read(stage, "vireo")?, PROGRAM),
        Entry::new("install.sh", read(&packaging, "install.sh")?, PROGRAM),
        Entry::new("README.txt", read(&packaging, "README.txt")?, FILE),
        Entry::new(
            "share/applications/vireo.desktop",
            read(&packaging, "vireo.desktop")?,
            FILE,
        ),
        Entry::new("share/man/man1/vireo.1", read(&packaging, "vireo.1")?, FILE),
        Entry::new(
            "share/icons/hicolor/scalable/apps/vireo.svg",
            read(
                &root.join("crates").join("app").join("resources"),
                "icon.svg",
            )?,
            FILE,
        ),
    ];
    for name in ["LICENSE-MIT", "LICENSE-APACHE"] {
        entries.push(Entry::new(name, read(root, name)?, FILE));
    }
    entries.push(Entry::new(
        "THIRD-PARTY-LICENSES.html",
        read(stage, "THIRD-PARTY-LICENSES.html")?,
        FILE,
    ));
    for (size, png) in icon::pngs(root, &ICON_SIZES)? {
        entries.push(Entry::new(
            format!("share/icons/hicolor/{size}x{size}/apps/vireo.png"),
            png,
            FILE,
        ));
    }
    Ok(entries)
}

/// When the files of the archive say they were made: `SOURCE_DATE_EPOCH` for a build that is
/// meant to be reproduced, else now.
pub(super) fn made_at() -> u64 {
    env::var("SOURCE_DATE_EPOCH")
        .ok()
        .and_then(|seconds| seconds.trim().parse().ok())
        .unwrap_or_else(|| {
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_or(0, |elapsed| elapsed.as_secs())
        })
}

/// The header of a tar entry of the given kind, owned by root and made at `time`.
pub(super) fn tar_header(
    size: usize,
    mode: u32,
    kind: tar::EntryType,
    time: u64,
) -> Result<tar::Header> {
    let mut header = tar::Header::new_gnu();
    header.set_size(u64::try_from(size)?);
    header.set_mode(mode);
    header.set_mtime(time);
    header.set_uid(0);
    header.set_gid(0);
    header.set_username("root")?;
    header.set_groupname("root")?;
    header.set_entry_type(kind);
    Ok(header)
}

/// Writes `entries` to a gzip-compressed tar at `path`, all in a folder named `top`, owned by root.
fn write_tar_gz(path: &Path, top: &str, entries: &[Entry]) -> Result<()> {
    if entries.is_empty() {
        bail!("the archive has no files");
    }
    let file =
        File::create(path).with_context(|| format!("could not create {}", path.display()))?;
    let mut tar = tar::Builder::new(GzEncoder::new(file, Compression::best()));
    let time = made_at();
    for entry in entries {
        let mut header = tar_header(entry.bytes.len(), entry.mode, tar::EntryType::Regular, time)?;
        tar.append_data(
            &mut header,
            format!("{top}/{}", entry.path),
            entry.bytes.as_slice(),
        )
        .with_context(|| format!("could not add {}", entry.path))?;
    }
    tar.into_inner()?
        .finish()
        .map_err(|err| anyhow!("could not finish the archive: {err}"))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::io::Read as _;
    use std::path::PathBuf;

    use flate2::read::GzDecoder;

    use super::*;

    fn root() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .expect("the workspace")
            .to_path_buf()
    }

    /// The names, modes and bytes of the files of a `.tar.gz`.
    fn unpack(path: &Path) -> Vec<(String, u32, Vec<u8>)> {
        let mut archive = tar::Archive::new(GzDecoder::new(File::open(path).expect("a file")));
        archive
            .entries()
            .expect("entries")
            .map(|entry| {
                let mut entry = entry.expect("an entry");
                let name = entry.path().expect("a path").to_string_lossy().into_owned();
                let mode = entry.header().mode().expect("a mode");
                let mut bytes = Vec::new();
                entry.read_to_end(&mut bytes).expect("bytes");
                (name, mode, bytes)
            })
            .collect()
    }

    #[test]
    fn the_archive_is_named_for_the_version_and_the_machine() {
        let version: Version = "0.29.0".parse().expect("a version");
        let name = stem(&version);
        assert!(name.starts_with("Vireo-0.29.0-"));
        assert!(name.ends_with("-linux"));
        assert!(name.contains(env::consts::ARCH));
    }

    #[test]
    fn files_keep_their_modes_inside_one_folder() {
        let dir = tempfile::tempdir().expect("a folder");
        let path = dir.path().join("a.tar.gz");
        write_tar_gz(
            &path,
            "Vireo-1.0.0-x86_64-linux",
            &[
                Entry::new("vireo", vec![1, 2, 3], PROGRAM),
                Entry::new("share/a.txt", b"hello".to_vec(), FILE),
            ],
        )
        .expect("an archive");
        assert_eq!(
            unpack(&path),
            [
                (
                    "Vireo-1.0.0-x86_64-linux/vireo".to_owned(),
                    PROGRAM,
                    vec![1, 2, 3]
                ),
                (
                    "Vireo-1.0.0-x86_64-linux/share/a.txt".to_owned(),
                    FILE,
                    b"hello".to_vec()
                ),
            ]
        );
    }

    #[test]
    fn an_archive_without_files_is_an_error() {
        let dir = tempfile::tempdir().expect("a folder");
        assert!(write_tar_gz(&dir.path().join("a.tar.gz"), "Vireo", &[]).is_err());
    }

    #[test]
    fn the_release_holds_what_the_install_script_looks_for() {
        let stage = tempfile::tempdir().expect("a folder");
        fs::write(stage.path().join("vireo"), b"program").expect("a file");
        fs::write(stage.path().join("THIRD-PARTY-LICENSES.html"), b"licenses").expect("a file");
        let names: Vec<String> = entries(&root(), stage.path())
            .expect("entries")
            .into_iter()
            .map(|entry| entry.path)
            .collect();
        for expected in [
            "vireo",
            "install.sh",
            "README.txt",
            "LICENSE-MIT",
            "LICENSE-APACHE",
            "THIRD-PARTY-LICENSES.html",
            "share/applications/vireo.desktop",
            "share/icons/hicolor/scalable/apps/vireo.svg",
            "share/icons/hicolor/16x16/apps/vireo.png",
            "share/icons/hicolor/512x512/apps/vireo.png",
        ] {
            assert!(names.iter().any(|name| name == expected), "{expected}");
        }
    }

    #[test]
    fn the_desktop_entry_names_the_window_class_and_the_icon() {
        let text =
            fs::read_to_string(root().join("packaging/linux/vireo.desktop")).expect("a file");
        for line in [
            "Icon=vireo",
            "StartupWMClass=vireo",
            "Exec=vireo %f",
            "Type=Application",
        ] {
            assert!(text.lines().any(|found| found == line), "{line}");
        }
    }

    #[test]
    fn the_install_script_leaves_the_note_that_lets_vireo_update_itself() {
        let script = fs::read_to_string(root().join("packaging/linux/install.sh")).expect("a file");
        let note = format!(
            "echo {} >\"$state/{}\"",
            vireo_update::PACKAGED_BY_ARCHIVE,
            vireo_update::PACKAGED_BY
        );
        assert!(script.contains(&note), "{note}");
        // It lies where the program looks for it: lib/vireo under the prefix.
        assert!(script.contains("state=$prefix/lib/vireo"));
        // And an uninstall takes it away with the rest.
        assert!(script.contains("rm -rf \"$docs\" \"$state\""));
    }

    #[test]
    fn the_install_script_has_unix_line_endings() {
        let script = fs::read(root().join("packaging/linux/install.sh")).expect("a file");
        assert!(script.starts_with(b"#!/bin/sh\n"));
        assert!(!script.contains(&b'\r'));
    }
}
