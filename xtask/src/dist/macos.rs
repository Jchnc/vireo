//! The macOS release: an application bundle in a zip.
//!
//! ```text
//! Vireo-0.29.0-macos-arm64.zip
//!   Vireo.app/Contents/Info.plist
//!   Vireo.app/Contents/MacOS/vireo
//!   Vireo.app/Contents/Resources/vireo.icns, and the licenses
//!   README.txt                    (how to open an application that is not notarized)
//! SHA256SUMS.txt
//! ```
//!
//! The bundle is not signed with a developer certificate, nor notarized, which needs an Apple
//! developer account: the first time it is opened, the system asks the person to allow it, as the
//! README says. The program itself carries the ad-hoc signature that the linker gives programs of
//! Apple silicon, which is what lets it run at all. The zip is also what a copy updates itself from,
//! so its description for the update feed (see [`crate::feed`]) is made beside it.
//!
//! `--target x86_64-apple-darwin` builds the Intel one on a Mac of Apple silicon, which names the
//! file `-macos-x64`.

use std::env;
use std::fs::{self, File};
use std::io::Write as _;
use std::path::Path;

use anyhow::{Context, Result, bail};
use vireo_update::Version;
use vireo_update::feed::AssetKind;

use super::{Options, build, licenses, write_checksums};
use crate::{feed, icon};

/// The Info.plist of the bundle, with `@VERSION@` and `@BUILD@` to fill in.
const INFO_PLIST: &str = include_str!("../../../packaging/macos/Info.plist");

/// The README of the zip.
const README: &str = include_str!("../../../packaging/macos/README.txt");

/// The pixel sizes of the icon the `.icns` file holds, from the 16 points of the smallest to the
/// 1024 of the largest, and the codes of the file for them: each size is the one of that many
/// points, and for a Retina screen the one of half as many points again.
const ICON_SIZES: [u32; 7] = [16, 32, 64, 128, 256, 512, 1024];
const ICON_CODES: [(&str, u32); 11] = [
    ("icp4", 16),
    ("icp5", 32),
    ("icp6", 64),
    ("ic07", 128),
    ("ic08", 256),
    ("ic09", 512),
    ("ic10", 1024),
    ("ic11", 32),
    ("ic12", 64),
    ("ic13", 256),
    ("ic14", 512),
];

/// The mode of a file anyone may read, and of one anyone may run.
const FILE: u32 = 0o644;
const PROGRAM: u32 = 0o755;

/// One file of the zip.
struct Entry {
    path: String,
    bytes: Vec<u8>,
    mode: u32,
}

impl Entry {
    fn new(path: impl Into<String>, bytes: Vec<u8>, mode: u32) -> Self {
        Self {
            path: path.into(),
            bytes,
            mode,
        }
    }
}

/// The architecture a build for `triple`, or for this machine without one, is for, as the names
/// of the files write it.
fn arch_of(triple: Option<&str>) -> Result<&'static str> {
    let arch = triple.map_or(env::consts::ARCH, |triple| {
        triple.split('-').next().unwrap_or_default()
    });
    match arch {
        "aarch64" => Ok("arm64"),
        "x86_64" => Ok("x64"),
        other => bail!("there is no Vireo for macOS on {other}"),
    }
}

/// The platform of a build for `triple`, or for this machine without one, as the feed writes it:
/// `macos-aarch64`, which is what a running copy reports.
fn platform_of(triple: Option<&str>) -> Result<String> {
    arch_of(triple)?;
    let arch = triple.map_or(env::consts::ARCH, |triple| {
        triple.split('-').next().unwrap_or_default()
    });
    Ok(format!("macos-{arch}"))
}

/// The name of the zip.
fn zip_name(version: &Version, arch: &str) -> String {
    format!("Vireo-{version}-macos-{arch}.zip")
}

/// What `cargo xtask dist` does on macOS.
pub(super) fn run(root: &Path, target: &Path, options: &Options) -> Result<()> {
    let version = &options.publishing.version;
    let triple = options.target.as_deref();
    let arch = arch_of(triple)?;
    let platform = platform_of(triple)?;
    // Found out before the long build, not after it.
    let keys = options.publishing.keys()?;
    let dist = target.join("dist");
    let stage = dist.join("stage");
    if stage.exists() {
        fs::remove_dir_all(&stage)?;
    }
    fs::create_dir_all(&stage)?;
    println!("== Vireo {version}");

    let built = build(root, target, version, triple)?;
    licenses(root, &stage)?;
    let program =
        fs::read(&built).with_context(|| format!("could not read {}", built.display()))?;
    let entries = entries(root, &stage, &program, version)?;

    let name = zip_name(version, arch);
    println!("-- {name}");
    let archive = dist.join(&name);
    write_zip(&archive, &entries)?;
    write_checksums(&dist, [archive.as_path()])?;
    feed::finish(
        &dist,
        &options.publishing,
        keys.as_ref(),
        &platform,
        &[(AssetKind::Bundle, archive)],
    )?;
    println!("== done: {}", dist.display());
    Ok(())
}

/// Everything the zip holds: the bundle, built from the program, the licenses in `stage` and the
/// icon, and the README beside it.
fn entries(root: &Path, stage: &Path, program: &[u8], version: &Version) -> Result<Vec<Entry>> {
    let read = |folder: &Path, name: &str| {
        fs::read(folder.join(name))
            .with_context(|| format!("could not read {}", folder.join(name).display()))
    };
    let contents = "Vireo.app/Contents";
    let mut entries = vec![
        Entry::new(
            format!("{contents}/Info.plist"),
            info_plist(version).into_bytes(),
            FILE,
        ),
        Entry::new(format!("{contents}/MacOS/vireo"), program.to_vec(), PROGRAM),
        Entry::new(
            format!("{contents}/Resources/vireo.icns"),
            icns(&icon::padded_pngs(root, &ICON_SIZES)?)?,
            FILE,
        ),
        Entry::new("README.txt", README.as_bytes().to_vec(), FILE),
    ];
    for name in ["LICENSE-MIT", "LICENSE-APACHE"] {
        entries.push(Entry::new(
            format!("{contents}/Resources/{name}"),
            read(root, name)?,
            FILE,
        ));
    }
    entries.push(Entry::new(
        format!("{contents}/Resources/THIRD-PARTY-LICENSES.html"),
        read(stage, "THIRD-PARTY-LICENSES.html")?,
        FILE,
    ));
    Ok(entries)
}

/// The Info.plist of the bundle for `version`. `CFBundleVersion` is the three numbers of the
/// version, which is all a bundle's version may be made of, and the short version is all of it.
fn info_plist(version: &Version) -> String {
    let build = format!("{}.{}.{}", version.major, version.minor, version.patch);
    INFO_PLIST
        .replace("@VERSION@", &version.to_string())
        .replace("@BUILD@", &build)
}

/// An icon file, `.icns`: the signature and the length of the file, then each image, of PNG, with
/// the code of its kind and its length. `images` hold the PNGs by their size in pixels, and an
/// image that two kinds share, as a Retina one does, is written for both.
fn icns(images: &[(u32, Vec<u8>)]) -> Result<Vec<u8>> {
    let mut body = Vec::new();
    for (code, size) in ICON_CODES {
        let Some((_, png)) = images.iter().find(|(found, _)| *found == size) else {
            bail!("the icon has no image of {size} pixels");
        };
        body.extend_from_slice(code.as_bytes());
        body.extend_from_slice(&u32::try_from(png.len() + 8)?.to_be_bytes());
        body.extend_from_slice(png);
    }
    let mut file = b"icns".to_vec();
    file.extend_from_slice(&u32::try_from(body.len() + 8)?.to_be_bytes());
    file.extend(body);
    Ok(file)
}

/// Writes `entries` to a zip at `path`, each with its mode, so that the program stays one a
/// person can run.
fn write_zip(path: &Path, entries: &[Entry]) -> Result<()> {
    if entries.is_empty() {
        bail!("the zip has no files");
    }
    let mut zip = zip::ZipWriter::new(
        File::create(path).with_context(|| format!("could not create {}", path.display()))?,
    );
    for entry in entries {
        let options = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Deflated)
            .compression_level(Some(9))
            .unix_permissions(entry.mode);
        zip.start_file(&entry.path, options)?;
        zip.write_all(&entry.bytes)?;
    }
    zip.finish()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::io::Read as _;

    use super::*;

    fn root() -> std::path::PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .expect("the workspace")
            .to_path_buf()
    }

    fn version() -> Version {
        "0.29.0".parse().expect("a version")
    }

    fn word(bytes: &[u8]) -> u32 {
        u32::from_be_bytes(bytes.try_into().expect("four bytes"))
    }

    #[test]
    fn the_zip_is_named_for_the_version_and_the_architecture() {
        assert_eq!(
            zip_name(&version(), "arm64"),
            "Vireo-0.29.0-macos-arm64.zip"
        );
        assert_eq!(arch_of(Some("x86_64-apple-darwin")).expect("arch"), "x64");
        assert_eq!(
            arch_of(Some("aarch64-apple-darwin")).expect("arch"),
            "arm64"
        );
        assert!(arch_of(Some("riscv64-apple-darwin")).is_err());
    }

    #[test]
    fn the_feed_names_the_platform_as_a_running_copy_does() {
        assert_eq!(
            platform_of(Some("x86_64-apple-darwin")).expect("a platform"),
            "macos-x86_64"
        );
        assert_eq!(
            platform_of(Some("aarch64-apple-darwin")).expect("a platform"),
            "macos-aarch64"
        );
        assert!(platform_of(Some("riscv64-apple-darwin")).is_err());
    }

    #[test]
    fn the_plist_names_the_version_and_the_program() {
        let preview: Version = "0.30.0-preview.2".parse().expect("a version");
        let text = info_plist(&preview);
        assert!(!text.contains('@'), "{text}");
        assert!(text.contains("<string>0.30.0-preview.2</string>"));
        assert!(text.contains("<key>CFBundleVersion</key>\n\t<string>0.30.0</string>"));
        for line in [
            "<key>CFBundleExecutable</key>\n\t<string>vireo</string>",
            "<key>CFBundleIconFile</key>\n\t<string>vireo</string>",
            "<key>NSHighResolutionCapable</key>\n\t<true/>",
        ] {
            assert!(text.contains(line), "{line}");
        }
    }

    #[test]
    fn the_icon_file_lists_every_image_with_its_length() {
        let images: Vec<(u32, Vec<u8>)> = ICON_SIZES
            .iter()
            .map(|size| (*size, vec![0; usize::try_from(*size).expect("small")]))
            .collect();
        let file = icns(&images).expect("an icon");
        assert_eq!(&file[..4], b"icns");
        assert_eq!(
            usize::try_from(word(&file[4..8])).expect("length"),
            file.len()
        );
        // The first image is the 16 pixel one: its code, then its length with the eight bytes
        // of the header, then its bytes.
        assert_eq!(&file[8..12], b"icp4");
        assert_eq!(word(&file[12..16]), 16 + 8);
        let mut at = 8;
        let mut codes = Vec::new();
        while at < file.len() {
            codes.push(String::from_utf8_lossy(&file[at..at + 4]).into_owned());
            at += usize::try_from(word(&file[at + 4..at + 8])).expect("length");
        }
        assert_eq!(at, file.len());
        assert_eq!(codes.len(), ICON_CODES.len());
    }

    #[test]
    fn an_icon_without_one_of_the_sizes_is_an_error() {
        assert!(icns(&[(16, vec![1])]).is_err());
    }

    #[test]
    fn the_bundle_holds_what_the_system_looks_for() {
        let stage = tempfile::tempdir().expect("a folder");
        fs::write(stage.path().join("THIRD-PARTY-LICENSES.html"), b"licenses").expect("a file");
        let entries = entries(&root(), stage.path(), b"program", &version()).expect("entries");
        let names: Vec<&str> = entries.iter().map(|entry| entry.path.as_str()).collect();
        for expected in [
            "Vireo.app/Contents/Info.plist",
            "Vireo.app/Contents/MacOS/vireo",
            "Vireo.app/Contents/Resources/vireo.icns",
            "Vireo.app/Contents/Resources/LICENSE-MIT",
            "Vireo.app/Contents/Resources/THIRD-PARTY-LICENSES.html",
            "README.txt",
        ] {
            assert!(names.contains(&expected), "{expected}");
        }
        let program = entries
            .iter()
            .find(|entry| entry.path.ends_with("MacOS/vireo"))
            .expect("the program");
        assert_eq!(program.mode, PROGRAM);
    }

    #[test]
    fn the_program_stays_runnable_in_the_zip() {
        let dir = tempfile::tempdir().expect("a folder");
        let path = dir.path().join("a.zip");
        write_zip(
            &path,
            &[
                Entry::new("Vireo.app/Contents/MacOS/vireo", vec![1, 2, 3], PROGRAM),
                Entry::new("README.txt", b"hello".to_vec(), FILE),
            ],
        )
        .expect("a zip");
        let mut zip = zip::ZipArchive::new(File::open(&path).expect("a file")).expect("a zip");
        let mut program = zip
            .by_name("Vireo.app/Contents/MacOS/vireo")
            .expect("a file");
        // The mode is read back the way the system that made the zip wrote it.
        if cfg!(unix) {
            assert_eq!(program.unix_mode().map(|mode| mode & 0o777), Some(PROGRAM));
        }
        let mut bytes = Vec::new();
        program.read_to_end(&mut bytes).expect("bytes");
        assert_eq!(bytes, [1, 2, 3]);
    }

    #[test]
    fn a_zip_without_files_is_an_error() {
        let dir = tempfile::tempdir().expect("a folder");
        assert!(write_zip(&dir.path().join("a.zip"), &[]).is_err());
    }

    #[test]
    fn the_readme_says_how_to_open_what_is_not_notarized() {
        assert!(README.contains("Open Anyway"));
        assert!(README.contains("xattr"));
    }
}
