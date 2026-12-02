//! The system's own tools, for what Vireo cannot put in place itself.
//!
//! The `.deb`'s files belong to the system: an update is installed by its
//! package tools, run with the right to write there. Vireo never asks for a
//! password nor tries to become another user; it runs `pkexec`, which shows
//! the desktop's own authentication dialog (or asks in the terminal when there
//! is no desktop), or `sudo` where a terminal can answer it. Where neither
//! exists, the person is shown the command to run themselves.

use std::path::{Path, PathBuf};

use crate::feed::AssetKind;
use crate::swap::Program;

/// The variable that names how to get the right to install a package, over
/// what Vireo would pick: `pkexec`, `sudo`, or `none`. Tests of the update on a
/// machine without a desktop set it to `sudo`.
pub const PRIVILEGE_VAR: &str = "VIREO_UPDATE_PRIVILEGE";

/// What the system's package tools are run with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Privilege {
    /// Vireo already runs as root.
    Root,
    /// The authentication dialog of the desktop, polkit's `pkexec`.
    Pkexec(PathBuf),
    /// `sudo`, which asks in the terminal, or does not ask at all when it is
    /// told so (see [`Self::Sudo`]'s `interactive`).
    Sudo {
        /// Where `sudo` is.
        path: PathBuf,
        /// Whether a terminal is there to ask the password in; without one
        /// `sudo` only goes ahead when it needs none.
        interactive: bool,
    },
}

/// How a package can be installed on this machine, if it can.
pub fn privilege() -> Option<Privilege> {
    #[cfg(unix)]
    {
        use std::io::IsTerminal as _;
        choose(
            std::env::var(PRIVILEGE_VAR).ok().as_deref(),
            rustix::process::geteuid().is_root(),
            which,
            std::io::stdin().is_terminal(),
        )
    }
    #[cfg(not(unix))]
    {
        None
    }
}

/// [`privilege`] for what `over` says, whether the program runs as root, the
/// tools that `find` locates and whether a terminal is attached.
#[cfg(any(unix, test))]
pub(crate) fn choose(
    over: Option<&str>,
    root: bool,
    find: impl Fn(&str) -> Option<PathBuf>,
    terminal: bool,
) -> Option<Privilege> {
    let sudo = |find: &dyn Fn(&str) -> Option<PathBuf>| {
        find("sudo").map(|path| Privilege::Sudo {
            path,
            interactive: terminal,
        })
    };
    match over.map(str::trim) {
        Some("none") => None,
        Some("pkexec") => find("pkexec").map(Privilege::Pkexec),
        Some("sudo") => sudo(&find),
        _ if root => Some(Privilege::Root),
        // A desktop has an agent for pkexec; in a terminal sudo is what the
        // person knows.
        _ => find("pkexec")
            .map(Privilege::Pkexec)
            .or_else(|| terminal.then(|| sudo(&find)).flatten()),
    }
}

/// The first program called `name` in the folders of the `PATH`.
#[cfg(unix)]
fn which(name: &str) -> Option<PathBuf> {
    use std::os::unix::fs::PermissionsExt as _;
    std::env::split_paths(&std::env::var_os("PATH")?)
        .map(|dir| dir.join(name))
        .find(|path| {
            path.metadata()
                .is_ok_and(|meta| meta.is_file() && meta.permissions().mode() & 0o111 != 0)
        })
}

/// What installs the package at `file`, run with `privilege`. The package tools
/// run without questions of their own, and keep the settings of the files the
/// person changed.
pub fn package_install(privilege: &Privilege, file: &Path) -> Program {
    let apt = [
        "env".to_owned(),
        "DEBIAN_FRONTEND=noninteractive".to_owned(),
        "apt-get".to_owned(),
        "install".to_owned(),
        "--yes".to_owned(),
        "-o".to_owned(),
        "Dpkg::Options::=--force-confold".to_owned(),
        file.to_string_lossy().into_owned(),
    ];
    match privilege {
        Privilege::Root => Program {
            path: PathBuf::from("env"),
            args: apt[1..].to_vec(),
        },
        Privilege::Pkexec(path) => Program {
            path: path.clone(),
            args: apt.to_vec(),
        },
        Privilege::Sudo { path, interactive } => Program {
            path: path.clone(),
            args: if *interactive {
                apt.to_vec()
            } else {
                // Never wait for a password nobody can type.
                std::iter::once("-n".to_owned()).chain(apt).collect()
            },
        },
    }
}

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

    fn tools(names: &'static [&'static str]) -> impl Fn(&str) -> Option<PathBuf> {
        move |name| {
            names
                .contains(&name)
                .then(|| PathBuf::from(format!("/usr/bin/{name}")))
        }
    }

    #[test]
    fn a_desktop_asks_with_pkexec_and_a_terminal_with_sudo() {
        let both = tools(&["pkexec", "sudo"]);
        assert_eq!(
            choose(None, false, &both, false),
            Some(Privilege::Pkexec(PathBuf::from("/usr/bin/pkexec")))
        );
        assert_eq!(
            choose(None, false, tools(&["sudo"]), true),
            Some(Privilege::Sudo {
                path: PathBuf::from("/usr/bin/sudo"),
                interactive: true
            })
        );
        // Without a desktop agent or a terminal nobody can answer.
        assert_eq!(choose(None, false, tools(&["sudo"]), false), None);
        assert_eq!(choose(None, false, tools(&[]), true), None);
    }

    #[test]
    fn root_needs_nothing_and_the_variable_decides_over_the_rest() {
        assert_eq!(
            choose(None, true, tools(&["pkexec"]), false),
            Some(Privilege::Root)
        );
        assert_eq!(
            choose(Some("sudo"), false, tools(&["pkexec", "sudo"]), false),
            Some(Privilege::Sudo {
                path: PathBuf::from("/usr/bin/sudo"),
                interactive: false
            })
        );
        assert_eq!(choose(Some("none"), true, tools(&["sudo"]), true), None);
        assert_eq!(choose(Some("pkexec"), false, tools(&["sudo"]), true), None);
    }

    #[test]
    fn the_package_tools_run_without_questions() {
        let file = Path::new("/tmp/vireo-update/0.30.0/Vireo-0.30.0-amd64.deb");
        let pkexec = package_install(&Privilege::Pkexec(PathBuf::from("/usr/bin/pkexec")), file);
        assert_eq!(pkexec.path, Path::new("/usr/bin/pkexec"));
        assert_eq!(
            pkexec.args[..4],
            [
                "env",
                "DEBIAN_FRONTEND=noninteractive",
                "apt-get",
                "install"
            ]
        );
        assert_eq!(
            pkexec.args.last().map(String::as_str),
            Some("/tmp/vireo-update/0.30.0/Vireo-0.30.0-amd64.deb")
        );
        let root = package_install(&Privilege::Root, file);
        assert_eq!(root.path, Path::new("env"));
        assert_eq!(root.args[1], "apt-get");
        let batch = package_install(
            &Privilege::Sudo {
                path: PathBuf::from("/usr/bin/sudo"),
                interactive: false,
            },
            file,
        );
        assert_eq!(batch.args[0], "-n");
        let typed = package_install(
            &Privilege::Sudo {
                path: PathBuf::from("/usr/bin/sudo"),
                interactive: true,
            },
            file,
        );
        assert_eq!(typed.args[0], "env");
    }
}
