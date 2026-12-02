//! Handing an update to the person, for the copies that may not replace
//! themselves: what to run to install the file that was downloaded, and how
//! to show it to the system.
//!
//! Vireo does not ask for a password, nor try to become another user: a
//! package is opened with the system's own installer, which asks for what it
//! needs, and a command is only shown.

use std::ffi::OsString;
use std::path::Path;
use std::process::{Command, Stdio};

use crate::error::{Context as _, Result};
use crate::feed::AssetKind;
use crate::swap;

/// What opens a file with the program the desktop of Linux has for it.
const LINUX_OPEN: &str = "xdg-open";

/// What opens a file, or shows it in Finder, on macOS.
const MACOS_OPEN: &str = "/usr/bin/open";

/// The command line that installs the downloaded `file` of `kind`, for a
/// person to run in a terminal; `None` for what is not installed with one.
pub fn install_command(kind: AssetKind, file: &Path) -> Option<String> {
    let path = quote(&file.to_string_lossy());
    match kind {
        AssetKind::Package => Some(format!("sudo apt install {path}")),
        AssetKind::Archive => {
            // The archive unpacks to a folder of its own name, which holds
            // the script that installs it.
            let folder = file.parent()?.to_string_lossy();
            let name = file.file_name()?.to_string_lossy();
            let stem = name.strip_suffix(".tar.gz")?;
            let script = quote(&format!("{folder}/{stem}/install.sh"));
            Some(format!(
                "tar -xzf {path} -C {} && sudo {script}",
                quote(&folder)
            ))
        }
        AssetKind::Installer | AssetKind::Portable | AssetKind::Bundle => None,
    }
}

/// The program and arguments that show `file` of `kind` to the system: a
/// package opens in the software installer, and an application's zip is
/// shown in Finder, where it unpacks with a double click.
pub(crate) fn opener(kind: AssetKind, file: &Path) -> (&'static str, Vec<OsString>) {
    let file = file.as_os_str().to_owned();
    match kind {
        AssetKind::Bundle => (MACOS_OPEN, vec![OsString::from("-R"), file]),
        _ => (LINUX_OPEN, vec![file]),
    }
}

/// Opens the downloaded `file` of `kind` for the system to show.
pub(crate) fn open(kind: AssetKind, file: &Path) -> Result<()> {
    let (program, args) = opener(kind, file);
    let mut command = Command::new(program);
    command
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    swap::detach(&mut command);
    command
        .spawn()
        .map(drop)
        .context(|| format!("could not run {program}"))
}

/// `text` as one word of a shell: as it is when it holds nothing but what
/// is safe, else in single quotes.
fn quote(text: &str) -> String {
    let plain = !text.is_empty()
        && text
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "/._-+=:@,%".contains(c));
    if plain {
        text.to_owned()
    } else {
        format!("'{}'", text.replace('\'', r"'\''"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_package_is_installed_with_apt() {
        assert_eq!(
            install_command(
                AssetKind::Package,
                Path::new("/tmp/vireo-update/0.30.0/vireo_0.30.0_amd64.deb")
            ),
            Some("sudo apt install /tmp/vireo-update/0.30.0/vireo_0.30.0_amd64.deb".to_owned())
        );
    }

    #[test]
    fn an_archive_is_unpacked_and_installed_by_its_script() {
        assert_eq!(
            install_command(
                AssetKind::Archive,
                Path::new("/tmp/vireo-update/0.30.0/Vireo-0.30.0-x86_64-linux.tar.gz")
            ),
            Some(
                "tar -xzf /tmp/vireo-update/0.30.0/Vireo-0.30.0-x86_64-linux.tar.gz \
                 -C /tmp/vireo-update/0.30.0 && sudo \
                 /tmp/vireo-update/0.30.0/Vireo-0.30.0-x86_64-linux/install.sh"
                    .to_owned()
            )
        );
        assert_eq!(
            install_command(AssetKind::Archive, Path::new("/tmp/odd-name")),
            None
        );
    }

    #[test]
    fn what_is_not_installed_from_a_terminal_has_no_command() {
        for kind in [AssetKind::Installer, AssetKind::Portable, AssetKind::Bundle] {
            assert_eq!(install_command(kind, Path::new("/tmp/x")), None);
        }
    }

    #[test]
    fn a_path_with_spaces_or_quotes_is_one_word() {
        assert_eq!(quote("/tmp/a b/c.deb"), "'/tmp/a b/c.deb'");
        assert_eq!(quote("/tmp/it's.deb"), r"'/tmp/it'\''s.deb'");
        assert_eq!(quote("/tmp/$(rm -rf ~).deb"), "'/tmp/$(rm -rf ~).deb'");
        assert_eq!(quote("/tmp/ok-1.2_x/y.deb"), "/tmp/ok-1.2_x/y.deb");
        assert_eq!(quote(""), "''");
        assert_eq!(
            install_command(AssetKind::Package, Path::new("/tmp/a b/c.deb")),
            Some("sudo apt install '/tmp/a b/c.deb'".to_owned())
        );
    }

    #[test]
    fn a_package_opens_in_the_installer_and_a_zip_shows_in_finder() {
        let (program, args) = opener(AssetKind::Package, Path::new("/tmp/v.deb"));
        assert_eq!(program, "xdg-open");
        assert_eq!(args, [OsString::from("/tmp/v.deb")]);
        let (program, args) = opener(AssetKind::Bundle, Path::new("/tmp/v.zip"));
        assert_eq!(program, "/usr/bin/open");
        assert_eq!(args, [OsString::from("-R"), OsString::from("/tmp/v.zip")]);
    }
}
