//! The macOS release: an application bundle in a zip and in a disk image.
//!
//! ```text
//! Vireo-0.29.0-macos-arm64.zip
//!   Vireo.app/Contents/Info.plist
//!   Vireo.app/Contents/MacOS/vireo
//!   Vireo.app/Contents/Resources/vireo.icns, and the licenses
//!   README.txt                    (how to open an application that is not notarized)
//! Vireo-0.29.0-macos-arm64.dmg    (the same, and Applications to drag Vireo.app onto)
//! SHA256SUMS.txt
//! ```
//!
//! The disk image is what a person downloads; the zip is what an update unpacks.
//!
//! The bundle is not signed with a developer certificate, nor notarized, which needs an Apple
//! developer account: the first time it is opened, the system asks the person to allow it, as the
//! README says. It carries an ad-hoc signature that seals its files, which is what lets a program of
//! Apple silicon run at all and lets the system tell a bundle that is whole from one that was
//! damaged. The zip is also what a copy updates itself from, so its description for the update feed
//! (see [`crate::feed`]) is made beside it. The window the disk image opens in is made by [`dmg`].
//!
//! `--target x86_64-apple-darwin` builds the Intel one on a Mac of Apple silicon, which names the
//! file `-macos-x64`.

use std::env;
use std::ffi::OsString;
use std::fs::{self, File};
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{Context, Result, bail};
use vireo_update::Version;
use vireo_update::feed::AssetKind;

use super::dmg::{self, VOLUME_NAME};
use super::{Options, build, licenses, write_checksums};
use crate::{feed, icon, tools};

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

/// The name of the disk image, which is the zip's with another extension.
fn dmg_name(version: &Version, arch: &str) -> String {
    zip_name(version, arch).replace(".zip", ".dmg")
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
    // The bundle is made on disk to be signed, and what is signed is what both files hold.
    let folder = dist.join("image");
    reset(&folder)?;
    unpack(&folder, &entries)?;
    seal(&folder.join("Vireo.app"))?;
    let entries = collect(&folder)?;

    let name = zip_name(version, arch);
    println!("-- {name}");
    let archive = dist.join(&name);
    write_zip(&archive, &entries)?;
    let name = dmg_name(version, arch);
    println!("-- {name}");
    let image = dist.join(&name);
    disk_image(&image, &folder)?;
    write_checksums(&dist, [archive.as_path(), image.as_path()])?;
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

/// Makes `folder` an empty folder, whatever an earlier run left there.
fn reset(folder: &Path) -> Result<()> {
    if folder.exists() {
        fs::remove_dir_all(folder)?;
    }
    fs::create_dir_all(folder)?;
    Ok(())
}

/// Signs the bundle `app` ad hoc, which seals the files of the bundle: the system can tell that
/// they are the ones that were signed, and a bundle that was changed or damaged from one that is
/// only not notarized.
fn seal(app: &Path) -> Result<()> {
    let status = Command::new("codesign")
        .args(["--force", "--sign", "-", "--timestamp=none"])
        .arg(app)
        .status()
        .context("failed to run codesign")?;
    if !status.success() {
        bail!("codesign exited with {status}");
    }
    Ok(())
}

/// Every file under `folder` as an entry, named by its path from `folder` and in the order of the
/// names, with the mode it has.
fn collect(folder: &Path) -> Result<Vec<Entry>> {
    fn walk(root: &Path, dir: &Path, entries: &mut Vec<Entry>) -> Result<()> {
        for item in
            fs::read_dir(dir).with_context(|| format!("could not read {}", dir.display()))?
        {
            let path = item?.path();
            if path.is_dir() {
                walk(root, &path, entries)?;
                continue;
            }
            let name = path
                .strip_prefix(root)?
                .components()
                .map(|part| part.as_os_str().to_string_lossy())
                .collect::<Vec<_>>()
                .join("/");
            let bytes =
                fs::read(&path).with_context(|| format!("could not read {}", path.display()))?;
            entries.push(Entry::new(name, bytes, mode_of(&fs::metadata(&path)?)));
        }
        Ok(())
    }
    let mut entries = Vec::new();
    walk(folder, folder, &mut entries)?;
    entries.sort_by(|a, b| a.path.cmp(&b.path));
    Ok(entries)
}

/// The mode of a file with the `metadata`: what the permissions say where there are any, a file
/// anyone may read elsewhere.
fn mode_of(metadata: &fs::Metadata) -> u32 {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        metadata.permissions().mode() & 0o777
    }
    #[cfg(not(unix))]
    {
        let _ = metadata;
        FILE
    }
}

/// Makes the disk image at `image` from `folder`, which holds the application and the README and
/// is removed. With dmgbuild it opens in the window that [`dmg`] describes; without, in the
/// Finder's own view, the link to Applications beside the application.
fn disk_image(image: &Path, folder: &Path) -> Result<()> {
    // A copy of an earlier run is replaced, not an error.
    drop(fs::remove_file(image));
    if let Some(tool) = tools::dmgbuild() {
        dmg::laid_out(&tool, image, folder)?;
    } else {
        println!(
            "-- the disk image has no window layout: dmgbuild is not installed (pip install dmgbuild)"
        );
        link_applications(folder)?;
        let status = Command::new("hdiutil")
            .args(hdiutil_args(image, folder))
            .status()
            .context("failed to run hdiutil")?;
        if !status.success() {
            bail!("hdiutil exited with {status}");
        }
    }
    fs::remove_dir_all(folder)?;
    Ok(())
}

/// The arguments that make `hdiutil` pack `folder` into a compressed image, `image`, named
/// [`VOLUME_NAME`]. The older file system, which every version of macOS Vireo runs on opens, and
/// the best compression, as the image is downloaded.
fn hdiutil_args(image: &Path, folder: &Path) -> Vec<OsString> {
    let mut args: Vec<OsString> = ["create", "-quiet", "-volname", VOLUME_NAME, "-srcfolder"]
        .map(OsString::from)
        .into();
    args.push(folder.into());
    args.extend(
        [
            "-fs",
            "HFS+",
            "-format",
            "UDZO",
            "-imagekey",
            "zlib-level=9",
        ]
        .map(OsString::from),
    );
    args.push(image.into());
    args
}

/// Writes `entries` in `folder`, each with its mode.
fn unpack(folder: &Path, entries: &[Entry]) -> Result<()> {
    for entry in entries {
        let path: PathBuf = folder.join(&entry.path);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::write(&path, &entry.bytes)
            .with_context(|| format!("could not write {}", path.display()))?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            fs::set_permissions(&path, fs::Permissions::from_mode(entry.mode))?;
        }
    }
    Ok(())
}

/// Adds `Applications` to `folder`, a link to the folder that applications are kept in.
#[cfg(unix)]
fn link_applications(folder: &Path) -> Result<()> {
    std::os::unix::fs::symlink("/Applications", folder.join("Applications"))?;
    Ok(())
}

#[cfg(not(unix))]
fn link_applications(_: &Path) -> Result<()> {
    bail!("a disk image is made on macOS")
}

#[cfg(test)]
mod tests {
    use std::io::Read as _;

    use super::*;

    fn root() -> PathBuf {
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
    fn the_image_is_named_like_the_zip() {
        assert_eq!(
            dmg_name(&version(), "arm64"),
            "Vireo-0.29.0-macos-arm64.dmg"
        );
        assert_eq!(dmg_name(&version(), "x64"), "Vireo-0.29.0-macos-x64.dmg");
    }

    #[test]
    fn hdiutil_packs_the_folder_into_a_compressed_image() {
        let args: Vec<String> = hdiutil_args(Path::new("out.dmg"), Path::new("image"))
            .into_iter()
            .map(|arg| arg.to_string_lossy().into_owned())
            .collect();
        assert_eq!(args[0], "create");
        let value = |flag: &str| {
            let at = args.iter().position(|arg| arg == flag).expect(flag);
            args[at + 1].as_str()
        };
        assert_eq!(value("-volname"), "Vireo");
        assert_eq!(value("-srcfolder"), "image");
        assert_eq!(value("-format"), "UDZO");
        // The image to make is the last argument.
        assert_eq!(args.last().map(String::as_str), Some("out.dmg"));
    }

    #[test]
    fn the_files_of_the_image_keep_their_places_and_modes() {
        let dir = tempfile::tempdir().expect("a folder");
        unpack(
            dir.path(),
            &[
                Entry::new("Vireo.app/Contents/MacOS/vireo", vec![1, 2, 3], PROGRAM),
                Entry::new("README.txt", b"hello".to_vec(), FILE),
            ],
        )
        .expect("files");
        let program = dir.path().join("Vireo.app/Contents/MacOS/vireo");
        assert_eq!(fs::read(&program).expect("a file"), [1, 2, 3]);
        assert_eq!(
            fs::read(dir.path().join("README.txt")).expect("a file"),
            b"hello"
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            let mode = fs::metadata(&program).expect("a file").permissions().mode();
            assert_eq!(mode & 0o777, PROGRAM);
            link_applications(dir.path()).expect("a link");
            assert_eq!(
                fs::read_link(dir.path().join("Applications")).expect("a link"),
                Path::new("/Applications")
            );
        }
    }

    #[test]
    fn what_is_collected_from_a_folder_is_what_was_put_in_it() {
        let dir = tempfile::tempdir().expect("a folder");
        let put = [
            Entry::new("Vireo.app/Contents/MacOS/vireo", vec![1, 2, 3], PROGRAM),
            Entry::new("Vireo.app/Contents/Info.plist", b"plist".to_vec(), FILE),
            Entry::new("README.txt", b"hello".to_vec(), FILE),
        ];
        unpack(dir.path(), &put).expect("files");
        let found = collect(dir.path()).expect("entries");
        let names: Vec<&str> = found.iter().map(|entry| entry.path.as_str()).collect();
        assert_eq!(
            names,
            [
                "README.txt",
                "Vireo.app/Contents/Info.plist",
                "Vireo.app/Contents/MacOS/vireo"
            ]
        );
        let program = &found[2];
        assert_eq!(program.bytes, [1, 2, 3]);
        if cfg!(unix) {
            assert_eq!(program.mode, PROGRAM);
            assert_eq!(found[0].mode, FILE);
        }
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
