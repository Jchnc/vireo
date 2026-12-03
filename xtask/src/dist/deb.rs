//! The Debian package of the Linux release: `apt install ./Vireo-0.29.0-amd64.deb`.
//!
//! A `.deb` is an `ar` archive of three members, which this module writes itself so that the
//! package can be made where `dpkg-deb` is not installed:
//!
//! ```text
//! debian-binary     "2.0"
//! control.tar.gz    control, md5sums, postinst, postrm
//! data.tar.gz       usr/bin/vireo, usr/share/applications, usr/share/icons, usr/share/doc/vireo
//!                   (licenses, copyright, changelog.gz), usr/share/man, usr/share/lintian,
//!                   usr/lib/vireo/packaged-by
//! ```
//!
//! The program goes to `/usr/bin`, so `vireo .` works from a terminal as soon as it is installed.
//! The files are the ones of the archive, see [`super::linux`], moved under `/usr`.

use std::collections::BTreeSet;
use std::env;
use std::fmt::Write as _;
use std::fs;
use std::io::Write as _;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, anyhow, bail};
use flate2::Compression;
use flate2::write::GzEncoder;
use vireo_update::Version;
use vireo_update::install::{PACKAGED_BY, PACKAGED_BY_DEB};

use super::linux::{Entry, FILE, PROGRAM, made_at, tar_header};

/// The maintainer scripts and the copyright file, as they are in `packaging/linux/deb`.
const POSTINST: &str = include_str!("../../../packaging/linux/deb/postinst");
const POSTRM: &str = include_str!("../../../packaging/linux/deb/postrm");
const COPYRIGHT: &str = include_str!("../../../packaging/linux/deb/copyright");
const LINTIAN_OVERRIDES: &str = include_str!("../../../packaging/linux/deb/lintian-overrides");

/// The packages the program cannot start without.
///
/// What the program is linked to: the C library of the system that builds it (Ubuntu 22.04, hence
/// 2.35, which Debian 12 and Ubuntu 22.04 have), the compiler's C and C++ runtimes, and the X
/// libraries and keyboard maps. The Wayland libraries are opened when the program runs, but either
/// display server may be the one in use, so both are here, as is fontconfig. The release workflow
/// checks the list against `dpkg-shlibdeps`.
const DEPENDS: [&str; 9] = [
    "libc6 (>= 2.35)",
    "libgcc-s1",
    "libstdc++6 (>= 11)",
    "libxcb1",
    "libxkbcommon0",
    "libxkbcommon-x11-0",
    "libwayland-client0",
    "libwayland-cursor0",
    "libfontconfig1",
];

/// What makes it run well: a graphics driver and a font, the desktop portal that the open and
/// save dialogs go through, Git, and `WebKitGTK` 4.1, which shows the browser tab and the web pages
/// of extensions. Vireo starts without it (its libraries are opened when the first page is), so
/// it is recommended, not required, and installs by default.
const RECOMMENDS: [&str; 6] = [
    "libvulkan1",
    "mesa-vulkan-drivers | libgl1-mesa-dri",
    "fonts-dejavu-core | fonts-noto-core",
    "xdg-desktop-portal",
    "libwebkit2gtk-4.1-0",
    "git",
];

/// What remote connections need to keep their passwords: a Secret Service provider.
const SUGGESTS: [&str; 1] = ["gnome-keyring | kwalletmanager | keepassxc"];

const PACKAGE: &str = "vireo";
const MAINTAINER: &str = "Jchnc <jchrisnc@gmail.com>";
const HOMEPAGE: &str = "https://github.com/Jchnc/vireo";
const SUMMARY: &str = "Fast code editor with a debugger, terminal and remote development";
/// The lines are broken by hand: the fields of a package are read by people on terminals of 80
/// columns.
const DESCRIPTION: &str = "Vireo is a native code editor drawn by the GPU, with nothing heavy\n\
running before its first frame. It has syntax highlighting and language\n\
servers, a debugger for several languages, a terminal, git, tasks and tests,\n\
remote folders over SSH, and extensions written in Luau.\n\
.\n\
Start it from a terminal with: vireo . or vireo file.rs";

/// The architecture the packages of this machine are for, in Debian's words.
fn architecture() -> Option<&'static str> {
    match env::consts::ARCH {
        "x86_64" => Some("amd64"),
        "aarch64" => Some("arm64"),
        _ => None,
    }
}

/// The name of the package file.
fn file_name(version: &Version, architecture: &str) -> String {
    format!("Vireo-{version}-{architecture}.deb")
}

/// `version` as Debian orders versions: a pre-release comes before the release it leads to, which
/// a tilde says and a hyphen does not, since a hyphen starts the revision of the package.
fn debian_version(version: &Version) -> String {
    version.to_string().replace('-', "~")
}

/// Makes the package in `dist` from the files of the Linux archive and gives its path; `None`
/// when there is no package for this machine.
pub(super) fn write(
    dist: &Path,
    version: &Version,
    entries: Vec<Entry>,
) -> Result<Option<PathBuf>> {
    let Some(architecture) = architecture() else {
        println!(
            "-- no Debian package: there is none for {} (it makes amd64 and arm64)",
            env::consts::ARCH
        );
        return Ok(None);
    };
    let name = file_name(version, architecture);
    println!("-- {name}");
    let time = made_at();
    let data = data_entries(entries, version, time)?;
    let deb = package(version, architecture, &data, time)?;
    let path = dist.join(name);
    fs::write(&path, deb).with_context(|| format!("could not write {}", path.display()))?;
    Ok(Some(path))
}

/// The files of the archive where the package puts them: under `/usr`, the program in `bin`, the
/// licenses with the documentation, the copyright file the policy asks for beside them.
/// What only the archive needs, its installer and its README, is left out. `time` dates the
/// changelog.
fn data_entries(entries: Vec<Entry>, version: &Version, time: u64) -> Result<Vec<Entry>> {
    let docs = format!("usr/share/doc/{PACKAGE}");
    let mut data = Vec::new();
    for entry in entries {
        let path = match entry.path.as_str() {
            "install.sh" | "README.txt" => continue,
            "vireo" => format!("usr/bin/{PACKAGE}"),
            "LICENSE-MIT" | "LICENSE-APACHE" | "THIRD-PARTY-LICENSES.html" => {
                format!("{docs}/{}", entry.path)
            }
            // Manual pages are kept compressed.
            page if page.starts_with("share/man/") => {
                data.push(Entry::new(
                    format!("usr/{page}.gz"),
                    gzip(&entry.bytes)?,
                    entry.mode,
                ));
                continue;
            }
            share if share.starts_with("share/") => format!("usr/{share}"),
            other => bail!("the archive has {other}, which the package has no place for"),
        };
        data.push(Entry::new(path, entry.bytes, entry.mode));
    }
    data.push(Entry::new(
        format!("{docs}/copyright"),
        COPYRIGHT.as_bytes().to_vec(),
        FILE,
    ));
    data.push(Entry::new(
        format!("usr/share/lintian/overrides/{PACKAGE}"),
        LINTIAN_OVERRIDES.as_bytes().to_vec(),
        FILE,
    ));
    data.push(Entry::new(
        format!("{docs}/changelog.gz"),
        gzip(changelog(version, time).as_bytes())?,
        FILE,
    ));
    // How the program tells that the package put it there, and hands its updates to the
    // system's installer instead of replacing itself.
    data.push(Entry::new(
        format!("usr/lib/{PACKAGE}/{PACKAGED_BY}"),
        format!("{PACKAGED_BY_DEB}\n").into_bytes(),
        FILE,
    ));
    Ok(data)
}

/// The changelog of the package in the form Debian reads: one entry for this version, which says
/// where the notes of every version are, since those are written for people who use Vireo and not
/// as a list of what changed in the package.
fn changelog(version: &Version, time: u64) -> String {
    format!(
        "{PACKAGE} ({}) unstable; urgency=medium\n\n  * Vireo {version}. The notes of this and of every earlier version are at\n    {HOMEPAGE}/releases/tag/v{version}\n    and in CHANGELOG.md of the source.\n\n -- {MAINTAINER}  {}\n",
        debian_version(version),
        rfc_2822(time)
    )
}

/// `seconds` since 1970 as the date of a changelog entry, in UTC: `Tue, 14 Nov 2023 22:13:20 +0000`.
fn rfc_2822(seconds: u64) -> String {
    const DAYS: [&str; 7] = ["Thu", "Fri", "Sat", "Sun", "Mon", "Tue", "Wed"];
    const MONTHS: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    let days = seconds / 86_400;
    let rest = seconds % 86_400;
    // The civil date of a day count in the Gregorian calendar, counted from March so that a leap
    // day is the last day of a year.
    let shifted = days + 719_468;
    let era = shifted / 146_097;
    let day_of_era = shifted % 146_097;
    let year_of_era =
        (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_from_march = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * month_from_march + 2) / 5 + 1;
    let (month, year) = if month_from_march < 10 {
        (month_from_march + 3, year_of_era + era * 400)
    } else {
        (month_from_march - 9, year_of_era + era * 400 + 1)
    };
    format!(
        "{}, {day:02} {} {year} {:02}:{:02}:{:02} +0000",
        DAYS[usize::try_from(days % 7).unwrap_or(0)],
        MONTHS[usize::try_from(month - 1).unwrap_or(0)],
        rest / 3600,
        rest % 3600 / 60,
        rest % 60
    )
}

/// `bytes` compressed the way `gzip -9n` does, without a name or a date, as Debian wants the
/// files of its documentation.
fn gzip(bytes: &[u8]) -> Result<Vec<u8>> {
    let mut encoder = GzEncoder::new(Vec::new(), Compression::best());
    encoder.write_all(bytes)?;
    Ok(encoder.finish()?)
}

/// The package: the three members of an `ar` archive.
fn package(version: &Version, architecture: &str, data: &[Entry], time: u64) -> Result<Vec<u8>> {
    let control = control_entries(version, architecture, data);
    ar(
        &[
            ("debian-binary", b"2.0\n"),
            ("control.tar.gz", &tar_gz(&control, time)?),
            ("data.tar.gz", &tar_gz(data, time)?),
        ],
        time,
    )
}

/// The files of the control archive: the fields of the package, the checksums of what it
/// installs and the scripts that run around the installation.
fn control_entries(version: &Version, architecture: &str, data: &[Entry]) -> Vec<Entry> {
    let size: usize = data.iter().map(|entry| entry.bytes.len()).sum();
    vec![
        Entry::new(
            "control",
            control(version, architecture, size.div_ceil(1024)).into_bytes(),
            FILE,
        ),
        Entry::new("md5sums", md5sums(data).into_bytes(), FILE),
        Entry::new("postinst", POSTINST.as_bytes().to_vec(), PROGRAM),
        Entry::new("postrm", POSTRM.as_bytes().to_vec(), PROGRAM),
    ]
}

/// The `control` file. `installed_kib` is the size of the files when installed, in KiB.
fn control(version: &Version, architecture: &str, installed_kib: usize) -> String {
    let mut text = String::new();
    let mut field = |name: &str, value: &str| {
        // Writing to a string cannot fail.
        let _ = writeln!(text, "{name}: {value}");
    };
    field("Package", PACKAGE);
    field("Version", &debian_version(version));
    field("Architecture", architecture);
    field("Maintainer", MAINTAINER);
    field("Installed-Size", &installed_kib.to_string());
    field("Depends", &DEPENDS.join(", "));
    field("Recommends", &RECOMMENDS.join(", "));
    field("Suggests", &SUGGESTS.join(", "));
    field("Section", "editors");
    field("Priority", "optional");
    field("Homepage", HOMEPAGE);
    let long: String = DESCRIPTION
        .lines()
        .map(|line| {
            if line == "." {
                " .".to_owned()
            } else {
                format!(" {line}")
            }
        })
        .collect::<Vec<_>>()
        .join("\n");
    format!("{text}Description: {SUMMARY}\n{long}\n")
}

/// The `md5sums` file: the checksum of each regular file, and its path without a leading slash.
fn md5sums(data: &[Entry]) -> String {
    data.iter().fold(String::new(), |mut text, entry| {
        let _ = writeln!(text, "{:x}  {}", md5::compute(&entry.bytes), entry.path);
        text
    })
}

/// A gzip-compressed tar of `entries`, with the folders they are in listed first, as `dpkg-deb`
/// writes it: every name starts with `./`, and everything belongs to root.
fn tar_gz(entries: &[Entry], time: u64) -> Result<Vec<u8>> {
    let mut tar = tar::Builder::new(GzEncoder::new(Vec::new(), Compression::best()));
    // A folder sorts after the one it is in, so the sorted list has each before what it holds.
    let mut folders = BTreeSet::from([String::new()]);
    for entry in entries {
        folders.extend(
            Path::new(&entry.path)
                .ancestors()
                .skip(1)
                .map(|folder| folder.to_string_lossy().into_owned()),
        );
    }
    for folder in &folders {
        let name = if folder.is_empty() {
            "./".to_owned()
        } else {
            format!("./{folder}/")
        };
        append(&mut tar, &name, 0o755, tar::EntryType::Directory, &[], time)?;
    }
    for entry in entries {
        let name = format!("./{}", entry.path);
        append(
            &mut tar,
            &name,
            entry.mode,
            tar::EntryType::Regular,
            &entry.bytes,
            time,
        )?;
    }
    tar.into_inner()?
        .finish()
        .map_err(|err| anyhow!("could not finish the archive: {err}"))
}

/// Adds one entry to `tar`, named exactly `name`: the library would drop the `./` from a path.
fn append(
    tar: &mut tar::Builder<GzEncoder<Vec<u8>>>,
    name: &str,
    mode: u32,
    kind: tar::EntryType,
    bytes: &[u8],
    time: u64,
) -> Result<()> {
    let mut header = tar_header(bytes.len(), mode, kind, time)?;
    // The name field holds 100 bytes, and is zero-filled after the name.
    if name.len() >= 100 {
        bail!("{name} is too long a name for the package");
    }
    header.as_old_mut().name[..name.len()].copy_from_slice(name.as_bytes());
    header.set_cksum();
    tar.append(&header, bytes)
        .with_context(|| format!("could not add {name}"))
}

/// An `ar` archive of `members`: the signature, then for each a header of 60 characters and the
/// bytes, padded to an even length.
fn ar(members: &[(&str, &[u8])], time: u64) -> Result<Vec<u8>> {
    let mut archive = b"!<arch>\n".to_vec();
    for (name, bytes) in members {
        if name.len() > 16 {
            bail!("{name} is too long a name for an ar archive");
        }
        // Name, time, owner and group, mode in octal and size, in columns of fixed width.
        write!(
            archive,
            "{name:<16}{time:<12}{:<6}{:<6}{:<8o}{:<10}`",
            0,
            0,
            0o100_644,
            bytes.len()
        )?;
        archive.push(b'\n');
        archive.extend_from_slice(bytes);
        if bytes.len() % 2 == 1 {
            archive.push(b'\n');
        }
    }
    Ok(archive)
}

#[cfg(test)]
mod tests {
    use std::io::Read as _;

    use flate2::read::GzDecoder;

    use super::*;

    fn version() -> Version {
        "0.29.0".parse().expect("a version")
    }

    /// What the Linux archive holds, as the package is made from it.
    fn linux_entries() -> Vec<Entry> {
        [
            ("vireo", PROGRAM),
            ("install.sh", PROGRAM),
            ("README.txt", FILE),
            ("LICENSE-MIT", FILE),
            ("LICENSE-APACHE", FILE),
            ("THIRD-PARTY-LICENSES.html", FILE),
            ("share/applications/vireo.desktop", FILE),
            ("share/icons/hicolor/scalable/apps/vireo.svg", FILE),
            ("share/icons/hicolor/256x256/apps/vireo.png", FILE),
            ("share/man/man1/vireo.1", FILE),
        ]
        .into_iter()
        .map(|(path, mode)| Entry::new(path, path.as_bytes().to_vec(), mode))
        .collect()
    }

    /// The members of an `ar` archive by name, read back as `dpkg` reads them.
    fn unar(bytes: &[u8]) -> Vec<(String, Vec<u8>)> {
        assert_eq!(&bytes[..8], b"!<arch>\n");
        let mut at = 8;
        let mut members = Vec::new();
        while at < bytes.len() {
            let header = &bytes[at..at + 60];
            assert_eq!(&header[58..], b"`\n", "the end of the header");
            let field = |from: usize, to: usize| {
                String::from_utf8_lossy(&header[from..to])
                    .trim_end()
                    .to_owned()
            };
            let size: usize = field(48, 58).parse().expect("a size");
            let start = at + 60;
            members.push((field(0, 16), bytes[start..start + size].to_vec()));
            at = start + size + size % 2;
        }
        assert_eq!(at, bytes.len());
        members
    }

    /// The names, modes and bytes of a `.tar.gz`.
    fn untar(bytes: &[u8]) -> Vec<(String, u32, Vec<u8>)> {
        let mut archive = tar::Archive::new(GzDecoder::new(bytes));
        archive
            .entries()
            .expect("entries")
            .map(|entry| {
                let mut entry = entry.expect("an entry");
                let name = String::from_utf8_lossy(&entry.path_bytes()).into_owned();
                let mode = entry.header().mode().expect("a mode");
                assert_eq!(entry.header().uid().expect("an owner"), 0);
                assert_eq!(entry.header().username().expect("a name"), Some("root"));
                let mut bytes = Vec::new();
                entry.read_to_end(&mut bytes).expect("bytes");
                (name, mode, bytes)
            })
            .collect()
    }

    fn built() -> Vec<(String, Vec<u8>)> {
        let data =
            data_entries(linux_entries(), &version(), 1_700_000_000).expect("the package's files");
        unar(&package(&version(), "amd64", &data, 1_700_000_000).expect("a package"))
    }

    fn member<'a>(members: &'a [(String, Vec<u8>)], name: &str) -> &'a [u8] {
        &members
            .iter()
            .find(|(found, _)| found == name)
            .unwrap_or_else(|| panic!("{name} is a member"))
            .1
    }

    #[test]
    fn the_package_is_an_ar_archive_of_three_members_in_the_order_dpkg_reads_them() {
        let members = built();
        let names: Vec<&str> = members.iter().map(|(name, _)| name.as_str()).collect();
        assert_eq!(names, ["debian-binary", "control.tar.gz", "data.tar.gz"]);
        assert_eq!(member(&members, "debian-binary"), b"2.0\n");
    }

    #[test]
    fn an_ar_member_of_an_odd_length_is_padded() {
        let archive = ar(&[("a", b"abc"), ("b", b"xy")], 5).expect("an archive");
        assert_eq!(archive.len(), 8 + 60 + 4 + 60 + 2);
        assert_eq!(
            unar(&archive),
            [
                ("a".to_owned(), b"abc".to_vec()),
                ("b".to_owned(), b"xy".to_vec())
            ]
        );
        assert!(ar(&[("a-name-that-is-too-long", b"")], 0).is_err());
    }

    #[test]
    fn the_control_file_says_what_the_package_is_and_needs() {
        let members = built();
        let control = untar(member(&members, "control.tar.gz"));
        let (_, mode, bytes) = control
            .iter()
            .find(|(name, ..)| name == "./control")
            .expect("a control file");
        assert_eq!(*mode, FILE);
        let text = String::from_utf8(bytes.clone()).expect("text");
        for line in [
            "Package: vireo",
            "Version: 0.29.0",
            "Architecture: amd64",
            "Maintainer: Jchnc <jchrisnc@gmail.com>",
            "Homepage: https://github.com/Jchnc/vireo",
            "Section: editors",
        ] {
            assert!(text.lines().any(|found| found == line), "{line}\n{text}");
        }
        let depends = text
            .lines()
            .find_map(|line| line.strip_prefix("Depends: "))
            .expect("dependencies");
        for needed in [
            "libc6 (>= 2.35)",
            "libstdc++6 (>= 11)",
            "libxcb1",
            "libxkbcommon0",
            "libfontconfig1",
        ] {
            assert!(depends.split(", ").any(|found| found == needed), "{needed}");
        }
        // The long description is indented, and its paragraphs are told apart by a dot.
        let description = text.split("Description: ").nth(1).expect("a description");
        assert!(
            description
                .lines()
                .skip(1)
                .all(|line| line.starts_with(' '))
        );
        assert!(description.contains("\n .\n"));
        assert!(text.ends_with('\n'));
    }

    #[test]
    fn the_installed_size_is_the_size_of_the_files_in_kib() {
        let data = vec![
            Entry::new("a", vec![0; 1024], FILE),
            Entry::new("b", vec![0; 1], FILE),
        ];
        assert!(control(&version(), "amd64", 2).contains("Installed-Size: 2\n"));
        let control = control_entries(&version(), "amd64", &data);
        let text = String::from_utf8(control[0].bytes.clone()).expect("text");
        assert!(text.contains("Installed-Size: 2\n"), "{text}");
    }

    #[test]
    fn a_pre_release_sorts_before_its_release() {
        let preview: Version = "0.30.0-preview.2".parse().expect("a version");
        assert_eq!(debian_version(&preview), "0.30.0~preview.2");
        assert_eq!(debian_version(&version()), "0.29.0");
        // The file keeps the version as the other files of the release write it.
        assert_eq!(
            file_name(&preview, "amd64"),
            "Vireo-0.30.0-preview.2-amd64.deb"
        );
    }

    #[test]
    fn the_files_are_installed_under_usr_with_their_modes() {
        let members = built();
        let files = untar(member(&members, "data.tar.gz"));
        let find = |name: &str| {
            files
                .iter()
                .find(|(found, ..)| found == name)
                .unwrap_or_else(|| panic!("{name} is installed"))
        };
        assert_eq!(find("./usr/bin/vireo").1, PROGRAM);
        assert_eq!(find("./usr/bin/vireo").2, b"vireo");
        for file in [
            "./usr/share/applications/vireo.desktop",
            "./usr/share/icons/hicolor/scalable/apps/vireo.svg",
            "./usr/share/icons/hicolor/256x256/apps/vireo.png",
            "./usr/share/doc/vireo/LICENSE-MIT",
            "./usr/share/doc/vireo/LICENSE-APACHE",
            "./usr/share/doc/vireo/THIRD-PARTY-LICENSES.html",
            "./usr/share/doc/vireo/copyright",
            "./usr/share/doc/vireo/changelog.gz",
            "./usr/share/man/man1/vireo.1.gz",
            "./usr/share/lintian/overrides/vireo",
            "./usr/lib/vireo/packaged-by",
        ] {
            assert_eq!(find(file).1, FILE, "{file}");
        }
        assert_eq!(find("./usr/lib/vireo/packaged-by").2, b"deb\n");
        // What only the archive needs is not installed.
        assert!(files.iter().all(|(name, ..)| !name.contains("install.sh")));
        assert!(files.iter().all(|(name, ..)| !name.contains("README.txt")));
    }

    #[test]
    fn each_folder_comes_before_what_it_holds() {
        let members = built();
        let files = untar(member(&members, "data.tar.gz"));
        let names: Vec<&str> = files.iter().map(|(name, ..)| name.as_str()).collect();
        assert_eq!(names[0], "./");
        let position = |name: &str| {
            names
                .iter()
                .position(|found| *found == name)
                .unwrap_or_else(|| panic!("{name} is listed"))
        };
        assert!(position("./usr/") < position("./usr/bin/"));
        assert!(position("./usr/bin/") < position("./usr/bin/vireo"));
        assert!(position("./usr/share/icons/") < position("./usr/share/icons/hicolor/"));
        // Folders are listed once, and may be entered by everyone.
        let mut seen = names.clone();
        seen.sort_unstable();
        seen.dedup();
        assert_eq!(seen.len(), names.len());
        for (name, mode, _) in &files {
            if name.ends_with('/') {
                assert_eq!(*mode, 0o755, "{name}");
            }
        }
    }

    #[test]
    fn the_checksums_match_the_files() {
        let members = built();
        let sums = untar(member(&members, "control.tar.gz"))
            .into_iter()
            .find(|(name, ..)| name == "./md5sums")
            .map(|(_, _, bytes)| String::from_utf8(bytes).expect("text"))
            .expect("checksums");
        let files = untar(member(&members, "data.tar.gz"));
        let regular: Vec<_> = files
            .iter()
            .filter(|(name, ..)| !name.ends_with('/'))
            .collect();
        assert_eq!(sums.lines().count(), regular.len());
        for (name, _, bytes) in regular {
            let line = format!(
                "{:x}  {}",
                md5::compute(bytes),
                name.trim_start_matches("./")
            );
            assert!(sums.lines().any(|found| found == line), "{line}\n{sums}");
        }
    }

    #[test]
    fn the_scripts_refresh_the_desktop_and_may_be_run() {
        let members = built();
        let control = untar(member(&members, "control.tar.gz"));
        for script in ["./postinst", "./postrm"] {
            let (_, mode, bytes) = control
                .iter()
                .find(|(name, ..)| name == script)
                .unwrap_or_else(|| panic!("{script} is in the package"));
            assert_eq!(*mode, PROGRAM);
            assert!(bytes.starts_with(b"#!/bin/sh\n"), "{script}");
            assert!(!bytes.contains(&b'\r'), "{script}");
            let text = String::from_utf8_lossy(bytes);
            assert!(text.contains("update-desktop-database"), "{script}");
            assert!(text.contains("gtk-update-icon-cache"), "{script}");
            assert!(text.contains("exit 0"), "{script}");
        }
    }

    #[test]
    fn every_file_of_the_archive_has_a_place_in_the_package() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .expect("the workspace");
        let stage = tempfile::tempdir().expect("a folder");
        fs::write(stage.path().join("vireo"), b"program").expect("a file");
        fs::write(stage.path().join("THIRD-PARTY-LICENSES.html"), b"licenses").expect("a file");
        let entries = super::super::linux::entries(root, stage.path()).expect("entries");
        let data = data_entries(entries, &version(), 0).expect("a place for each file");
        let names: Vec<&str> = data.iter().map(|entry| entry.path.as_str()).collect();
        for expected in [
            "usr/bin/vireo",
            "usr/share/applications/vireo.desktop",
            "usr/share/icons/hicolor/16x16/apps/vireo.png",
            "usr/share/icons/hicolor/512x512/apps/vireo.png",
            "usr/share/doc/vireo/copyright",
        ] {
            assert!(names.contains(&expected), "{expected}");
        }
    }

    #[test]
    fn a_file_the_package_has_no_place_for_is_refused() {
        let entries = vec![Entry::new("surprise.bin", vec![1], FILE)];
        assert!(data_entries(entries, &version(), 0).is_err());
    }

    #[test]
    fn a_name_that_does_not_fit_a_tar_header_is_refused() {
        let entries = vec![Entry::new("a/".repeat(60) + "file", vec![1], FILE)];
        assert!(tar_gz(&entries, 0).is_err());
    }

    #[test]
    fn the_changelog_is_one_entry_that_debian_can_read() {
        let text = changelog(&version(), 1_700_000_000);
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines[0], "vireo (0.29.0) unstable; urgency=medium");
        assert_eq!(lines[1], "");
        assert!(lines[2].starts_with("  * "), "{text}");
        assert!(text.contains("/releases/tag/v0.29.0"));
        assert_eq!(
            lines.last().copied(),
            Some(" -- Jchnc <jchrisnc@gmail.com>  Tue, 14 Nov 2023 22:13:20 +0000")
        );
        // A pre-release is written the way the package's version is.
        let preview: Version = "0.30.0-preview.2".parse().expect("a version");
        assert!(changelog(&preview, 0).starts_with("vireo (0.30.0~preview.2) "));
        assert!(changelog(&preview, 0).contains("/releases/tag/v0.30.0-preview.2"));
    }

    #[test]
    fn dates_are_written_as_a_changelog_wants_them() {
        assert_eq!(rfc_2822(0), "Thu, 01 Jan 1970 00:00:00 +0000");
        // A leap day, and the turn of a year.
        assert_eq!(rfc_2822(1_709_164_800), "Thu, 29 Feb 2024 00:00:00 +0000");
        assert_eq!(rfc_2822(1_767_225_599), "Wed, 31 Dec 2025 23:59:59 +0000");
        assert_eq!(rfc_2822(1_767_225_600), "Thu, 01 Jan 2026 00:00:00 +0000");
    }

    #[test]
    fn the_changelog_in_the_package_is_gzip_of_the_text() {
        let members = built();
        let files = untar(member(&members, "data.tar.gz"));
        let (_, _, bytes) = files
            .iter()
            .find(|(name, ..)| name == "./usr/share/doc/vireo/changelog.gz")
            .expect("a changelog");
        let mut text = String::new();
        GzDecoder::new(bytes.as_slice())
            .read_to_string(&mut text)
            .expect("gzip");
        assert_eq!(text, changelog(&version(), 1_700_000_000));
        // No date is in the header, so the file is the same each time.
        assert_eq!(&bytes[4..8], [0, 0, 0, 0]);
    }

    #[test]
    fn the_fields_of_the_package_fit_a_terminal() {
        let text = control(&version(), "amd64", 1);
        let description = text.split("Description: ").nth(1).expect("a description");
        assert!(
            description.lines().all(|line| line.len() <= 80),
            "{description}"
        );
        // The first line says what the program is, without an article.
        assert!(!description.starts_with("A "), "{description}");
    }

    #[test]
    fn the_manual_is_compressed_and_the_overrides_say_why() {
        let members = built();
        let files = untar(member(&members, "data.tar.gz"));
        let (_, _, page) = files
            .iter()
            .find(|(name, ..)| name == "./usr/share/man/man1/vireo.1.gz")
            .expect("a manual page");
        let mut text = String::new();
        GzDecoder::new(page.as_slice())
            .read_to_string(&mut text)
            .expect("gzip");
        assert_eq!(text, "share/man/man1/vireo.1");
        assert!(
            files
                .iter()
                .all(|(name, ..)| name != "./usr/share/man/man1/vireo.1")
        );
        // Each override is a comment and the tag it is for.
        for line in LINTIAN_OVERRIDES.lines().filter(|line| !line.is_empty()) {
            assert!(
                line.starts_with('#') || line.starts_with("vireo: "),
                "{line}"
            );
        }
    }

    #[test]
    fn webkit_is_recommended_and_not_required() {
        assert!(RECOMMENDS.contains(&"libwebkit2gtk-4.1-0"));
        assert!(!DEPENDS.iter().any(|package| package.contains("webkit")));
    }

    #[test]
    fn the_copyright_names_the_licenses() {
        assert!(COPYRIGHT.starts_with("Format: "));
        assert!(COPYRIGHT.contains("MIT or Apache-2.0"));
    }
}
