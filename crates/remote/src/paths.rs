//! Mapping between remote POSIX paths and the ordinary [`PathBuf`]s the rest
//! of the application passes around.
//!
//! Every host gets a virtual root that cannot collide with a real directory:
//! `\\vireo-ssh\<alias>` on Windows (a UNC prefix, so `join`, `parent` and
//! `starts_with` behave) and `/vireo-ssh/<alias>` elsewhere. The remote path
//! `/home/me/a.rs` of host `box` is `\\vireo-ssh\box\home\me\a.rs`.
//!
//! These paths exist only inside Vireo. Handing one to `std::fs` on Windows
//! would make the OS look for a network server called `vireo-ssh`, so code
//! that may see them must check [`is_remote_path`] first and go through `Fs`.

use std::borrow::Cow;
use std::path::{Component, Path, PathBuf};

/// The fake server or top-level directory name shared by all remote roots.
const MARKER: &str = "vireo-ssh";

/// The directory name used for `alias` inside the marker root. Characters
/// that cannot appear in a path component become `_`.
pub fn root_name(alias: &str) -> String {
    let name: String = alias
        .chars()
        .map(|c| {
            if c.is_control() || matches!(c, '\\' | '/' | ':' | '*' | '?' | '"' | '<' | '>' | '|') {
                '_'
            } else {
                c
            }
        })
        .collect();
    let name = name.trim_end_matches(['.', ' ']);
    if name.is_empty() {
        "host".to_owned()
    } else {
        name.to_owned()
    }
}

/// The virtual root directory of a host.
pub fn root_for(alias: &str) -> PathBuf {
    let name = root_name(alias);
    #[cfg(windows)]
    {
        // The trailing separator makes the root absolute, like `C:\`.
        PathBuf::from(format!(r"\\{MARKER}\{name}\"))
    }
    #[cfg(not(windows))]
    {
        PathBuf::from(format!("/{MARKER}/{name}"))
    }
}

/// Whether `path` lies under some host's virtual root.
pub fn is_remote_path(path: &Path) -> bool {
    alias_of(path).is_some()
}

/// The host directory name of a remote path (see [`root_name`]), or `None`
/// for ordinary local paths.
pub fn alias_of(path: &Path) -> Option<&str> {
    let mut components = path.components();
    #[cfg(windows)]
    {
        use std::path::Prefix;
        let Some(Component::Prefix(prefix)) = components.next() else {
            return None;
        };
        let (Prefix::UNC(server, share) | Prefix::VerbatimUNC(server, share)) = prefix.kind()
        else {
            return None;
        };
        let server = server.to_str()?;
        if !server.eq_ignore_ascii_case(MARKER) {
            return None;
        }
        share.to_str()
    }
    #[cfg(not(windows))]
    {
        if components.next()? != Component::RootDir {
            return None;
        }
        match components.next()? {
            Component::Normal(marker) if marker == MARKER => {}
            _ => return None,
        }
        match components.next()? {
            Component::Normal(name) => name.to_str(),
            _ => None,
        }
    }
}

/// Converts a path under `root` to its remote POSIX form, always joined with
/// `/`. `None` when `local` is outside `root` or contains `..`.
pub(crate) fn to_remote(root: &Path, local: &Path) -> Option<String> {
    let relative = local.strip_prefix(root).ok()?;
    let mut remote = String::new();
    for component in relative.components() {
        match component {
            Component::Normal(name) => {
                remote.push('/');
                remote.push_str(&name.to_string_lossy());
            }
            Component::CurDir => {}
            _ => return None,
        }
    }
    if remote.is_empty() {
        remote.push('/');
    }
    Some(remote)
}

/// The name `segment` of a remote path as one component of a local path.
///
/// A host may call a file anything, such as `C:\Users\me\notes.txt`. On Windows that would not be
/// one component: joined onto a path, it would replace everything before it and name a file of
/// this computer. The characters that make a name more than one component become `_`.
pub(crate) fn local_segment(segment: &str) -> Cow<'_, str> {
    if cfg!(windows) && segment.contains(['\\', ':']) {
        Cow::Owned(segment.replace(['\\', ':'], "_"))
    } else {
        Cow::Borrowed(segment)
    }
}

/// Converts a remote POSIX path to its place under `root`. `.` and `..`
/// segments are resolved lexically and cannot climb above the remote `/`.
pub(crate) fn to_local(root: &Path, remote: &str) -> PathBuf {
    let mut segments: Vec<Cow<str>> = Vec::new();
    for segment in remote.split('/') {
        match segment {
            "" | "." => {}
            ".." => {
                segments.pop();
            }
            other => segments.push(local_segment(other)),
        }
    }
    let mut local = root.to_path_buf();
    local.extend(segments.iter().map(AsRef::<str>::as_ref));
    local
}

#[cfg(test)]
mod tests {
    use super::*;

    fn root() -> PathBuf {
        root_for("myserver")
    }

    #[test]
    fn root_is_absolute_and_has_the_documented_shape() {
        assert!(root().is_absolute());
        let text = root().to_string_lossy().into_owned();
        if cfg!(windows) {
            assert_eq!(text, r"\\vireo-ssh\myserver\");
        } else {
            assert_eq!(text, "/vireo-ssh/myserver");
        }
    }

    #[test]
    fn remote_to_local_and_back() {
        let root = root();
        let local = to_local(&root, "/home/user/file.rs");
        assert_eq!(local, root.join("home").join("user").join("file.rs"));
        assert_eq!(
            to_remote(&root, &local).as_deref(),
            Some("/home/user/file.rs")
        );
        assert_eq!(to_remote(&root, &root).as_deref(), Some("/"));
        assert_eq!(to_local(&root, "/"), root);
    }

    #[test]
    fn a_name_that_is_a_local_path_stays_below_the_root() {
        let root = root();
        let local = to_local(&root, r"/home/C:\Users\me\notes.txt");
        assert!(local.starts_with(&root));
        assert_eq!(local.strip_prefix(&root).unwrap().components().count(), 2);
        assert_eq!(
            to_local(&root, "/C:/x").parent().unwrap().parent(),
            Some(root.as_path())
        );
        if cfg!(windows) {
            assert_eq!(local_segment(r"C:\a"), "C__a");
        }
        assert_eq!(local_segment("plain.rs"), "plain.rs");
    }

    #[test]
    fn spaces_and_non_ascii_survive() {
        let root = root();
        let remote = "/home/ünï cödé/my file (1).txt";
        let local = to_local(&root, remote);
        assert_eq!(local.file_name().unwrap(), "my file (1).txt");
        assert_eq!(to_remote(&root, &local).as_deref(), Some(remote));
    }

    #[test]
    fn join_and_parent_behave_like_ordinary_paths() {
        let root = root();
        let user = root.join("home").join("user");
        assert_eq!(to_remote(&root, &user).as_deref(), Some("/home/user"));
        let home = user.parent().unwrap();
        assert_eq!(home, root.join("home"));
        // A directory directly under the root has the root as parent, and
        // the root itself is still recognised as remote.
        let top = root.join("home");
        let parent = top.parent().unwrap();
        assert!(is_remote_path(parent));
        assert_eq!(to_remote(&root, parent).as_deref(), Some("/"));
        assert!(user.starts_with(&root));
        assert!(user.starts_with(home));
        assert_eq!(user.file_name().unwrap(), "user");
        assert_eq!(user.strip_prefix(&root).unwrap(), Path::new("home/user"));
    }

    #[test]
    fn paths_outside_the_root_are_rejected() {
        let root = root();
        assert_eq!(to_remote(&root, &root_for("other").join("x")), None);
        let local = if cfg!(windows) {
            PathBuf::from(r"C:\Users\me\file.txt")
        } else {
            PathBuf::from("/home/me/file.txt")
        };
        assert_eq!(to_remote(&root, &local), None);
        assert_eq!(to_remote(&root, &root.join("..").join("x")), None);
    }

    #[test]
    fn dot_segments_cannot_escape() {
        let root = root();
        assert_eq!(to_local(&root, "/a/../../b/./c"), root.join("b").join("c"));
        assert_eq!(
            to_local(&root, "relative/dir"),
            root.join("relative").join("dir")
        );
    }

    #[test]
    fn recognises_remote_paths_and_aliases() {
        let path = to_local(&root(), "/etc/hosts");
        assert!(is_remote_path(&path));
        assert_eq!(alias_of(&path), Some("myserver"));
        assert_eq!(alias_of(&root()), Some("myserver"));
        assert!(!is_remote_path(Path::new("relative/path")));
        let local = if cfg!(windows) {
            Path::new(r"C:\vireo-ssh\myserver")
        } else {
            Path::new("/tmp/vireo-ssh/myserver")
        };
        assert!(!is_remote_path(local));
        assert_eq!(alias_of(local), None);
    }

    #[test]
    fn alias_names_are_path_safe() {
        assert_eq!(root_name("bob@host:2222"), "bob@host_2222");
        assert_eq!(root_name("a/b\\c"), "a_b_c");
        assert_eq!(root_name(""), "host");
        let root = root_for("bob@host:2222");
        assert_eq!(alias_of(&root), Some("bob@host_2222"));
        assert_eq!(alias_of(&root.join("x")), Some("bob@host_2222"));
    }
}
