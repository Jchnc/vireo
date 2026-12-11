//! Which files a script may reach, and through which file system: the open folders, and anywhere
//! with the `files:outside-project` permission.

use std::fs;
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;

use futures::executor::block_on;
use vireo_fs::Fs;

use super::Env;
use crate::contributions::Permission;
use crate::snapshot::Folder;

/// Which files a script may read or change: those inside the open folders, and any with the
/// `files:outside-project` permission.
pub(super) struct Access {
    folders: Vec<Folder>,
    anywhere: bool,
}

impl Access {
    pub(super) fn of(env: &Env) -> Self {
        Self {
            folders: env.context.shared.folder_list(),
            anywhere: env
                .context
                .manifest
                .has_permission(Permission::FilesOutsideProject),
        }
    }

    /// The path as an absolute one: relative ones are taken from the first folder.
    fn absolute(&self, path: &str) -> Result<PathBuf, String> {
        let given = Path::new(path);
        if given.is_absolute() {
            return Ok(given.to_owned());
        }
        Ok(self
            .folders
            .first()
            .ok_or("no folder is open; pass an absolute path")?
            .root
            .join(given))
    }

    /// The folder on another machine that holds `full`, whose files only its own file system
    /// reaches.
    fn remote_folder(&self, full: &Path) -> Option<&Folder> {
        self.folders
            .iter()
            .find(|folder| !folder.fs.is_local() && full.starts_with(&folder.root))
    }

    /// The file system that holds `path` and its absolute path there, relative ones taken from
    /// the first folder. A file of a folder on another machine is read through that folder's
    /// own file system, and only by its path under the folder: it has no disk here to look at.
    pub(super) fn resolve(&self, path: &str) -> Result<(Arc<dyn Fs>, PathBuf), String> {
        let full = self.absolute(path)?;
        if let Some(folder) = self.remote_folder(&full) {
            if has_parent_dir(&full) {
                return Err(format!("{path} leaves the folder it starts in"));
            }
            Self::keep_in_remote_folder(path, folder, &full)?;
            return Ok((Arc::clone(&folder.fs), full));
        }
        if vireo_fs::is_network_path(&full) && !self.lexically_inside_local(&full) {
            return Err(format!(
                "{path} is a network path outside the open folders; extensions cannot reach it"
            ));
        }
        let full = fs::canonicalize(&full).map_err(|error| format!("{path}: {error}"))?;
        self.admit(path, full)
    }

    /// [`Self::resolve`] for a path that may not exist yet, which a script is about to create:
    /// the closest folder that does is resolved, so a link in it cannot lead out, and the rest
    /// is added to it, with no `..` left in it.
    pub(super) fn resolve_new(&self, path: &str) -> Result<(Arc<dyn Fs>, PathBuf), String> {
        let full = normalized(&self.absolute(path)?)
            .ok_or_else(|| format!("{path} goes above the root of its drive"))?;
        if let Some(folder) = self.remote_folder(&full) {
            Self::keep_in_remote_folder(path, folder, &full)?;
            return Ok((Arc::clone(&folder.fs), full));
        }
        if vireo_fs::is_network_path(&full) && !self.lexically_inside_local(&full) {
            return Err(format!(
                "{path} is a network path outside the open folders; extensions cannot reach it"
            ));
        }
        let mut existing = full.as_path();
        let mut missing = Vec::new();
        let base = loop {
            if let Ok(base) = fs::canonicalize(existing) {
                break base;
            }
            let (Some(parent), Some(name)) = (existing.parent(), existing.file_name()) else {
                return Err(format!("{path}: no folder of it exists"));
            };
            missing.push(name.to_owned());
            existing = parent;
        };
        let resolved = missing
            .into_iter()
            .rev()
            .fold(base, |path, name| path.join(name));
        self.admit(path, resolved)
    }

    /// Refuses a path of a folder on another machine that a link in it leads out of the folder
    /// by, whatever the extension may reach on this computer, since a folder of another machine
    /// is reached only inside it. The machine resolves the links, as there is no disk here to
    /// look at: the closest part of the path that exists is resolved there and has to lie in the
    /// folder, which is resolved the same way. A file system that cannot say where a path leads
    /// gets no path past this.
    fn keep_in_remote_folder(path: &str, folder: &Folder, full: &Path) -> Result<(), String> {
        let outside = || format!("{path} leaves the folder it starts in");
        let unchecked = |error: std::io::Error| format!("{path} could not be checked: {error}");
        let root = block_on(folder.fs.canonicalize(&folder.root)).map_err(unchecked)?;
        let mut existing = full;
        loop {
            match block_on(folder.fs.canonicalize(existing)) {
                Ok(resolved) if resolved.starts_with(&root) => return Ok(()),
                Ok(_) => return Err(outside()),
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                    existing = existing.parent().ok_or_else(outside)?;
                }
                Err(error) => return Err(unchecked(error)),
            }
        }
    }

    /// Whether the open folders, or the permission, allow the local path `full`.
    fn admit(&self, path: &str, full: PathBuf) -> Result<(Arc<dyn Fs>, PathBuf), String> {
        let inside = self.folders.iter().any(|folder| {
            folder.fs.is_local()
                && fs::canonicalize(&folder.root).is_ok_and(|root| full.starts_with(root))
        });
        if inside || self.anywhere {
            Ok((vireo_fs::local(), plain(full)))
        } else {
            Err(format!(
                "{path} is outside the open folders; the extension needs the \
                 `files:outside-project` permission"
            ))
        }
    }

    /// Whether `path` is an open folder, or holds one: deleting or moving it would take a folder
    /// of the window away.
    pub(super) fn holds_a_folder(&self, path: &Path) -> bool {
        self.folders.iter().any(|folder| {
            folder.root.starts_with(path)
                || fs::canonicalize(&folder.root)
                    .ok()
                    .zip(fs::canonicalize(path).ok())
                    .is_some_and(|(root, path)| root.starts_with(path))
        })
    }

    /// Whether `path` lies under an open local folder by its spelling alone, with no `..`.
    fn lexically_inside_local(&self, path: &Path) -> bool {
        !has_parent_dir(path)
            && self
                .folders
                .iter()
                .any(|folder| folder.fs.is_local() && path.starts_with(&folder.root))
    }
}

/// `path` without the `\\?\` prefix Windows gives a path it resolved, so that it spells as the
/// paths the window holds do, which editors and the explorer are looked up by.
fn plain(path: PathBuf) -> PathBuf {
    #[cfg(windows)]
    if let Some(rest) = path.to_str().and_then(|text| text.strip_prefix(r"\\?\"))
        && !rest.starts_with(r"UNC\")
    {
        return PathBuf::from(rest);
    }
    path
}

fn has_parent_dir(path: &Path) -> bool {
    path.components()
        .any(|part| matches!(part, Component::ParentDir))
}

/// `path` with its `.` and `..` worked out by name alone; `None` when a `..` would go above the
/// root.
fn normalized(path: &Path) -> Option<PathBuf> {
    let mut out = PathBuf::new();
    for part in path.components() {
        match part {
            Component::ParentDir => {
                if !out.pop() {
                    return None;
                }
            }
            Component::CurDir => {}
            other => out.push(other.as_os_str()),
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(windows)]
    #[test]
    fn a_network_path_outside_the_folders_is_refused_unresolved() {
        let access = Access {
            folders: Vec::new(),
            anywhere: true,
        };
        for path in [
            r"\\vireo-qa-unreachable\share\secret.txt",
            r"\\.\UNC\vireo-qa-unreachable\share\secret.txt",
            r"\\?\GLOBALROOT\Device\Mup\vireo-qa-unreachable\share\secret.txt",
        ] {
            let refused = access.resolve(path);
            assert!(refused.is_err_and(|error| error.contains("network path")));
            let refused = access.resolve_new(path);
            assert!(refused.is_err_and(|error| error.contains("network path")));
        }
    }

    #[cfg(windows)]
    #[test]
    fn a_resolved_path_has_no_verbatim_prefix() {
        let root = tempfile::tempdir().expect("a folder");
        fs::write(root.path().join("a.txt"), "").expect("a file");
        let access = Access {
            folders: vec![Folder::local(root.path())],
            anywhere: false,
        };
        let (_, found) = access.resolve("a.txt").expect("inside");
        assert!(
            !found.display().to_string().starts_with(r"\\?\"),
            "{found:?}"
        );
        let (_, made) = access.resolve_new("sub/b.txt").expect("inside");
        assert!(!made.display().to_string().starts_with(r"\\?\"), "{made:?}");
    }

    #[test]
    fn dots_are_worked_out_by_name() {
        let join = |path: &str| normalized(Path::new(path));
        assert_eq!(join("/a/b/../c/./d"), Some(PathBuf::from("/a/c/d")));
        assert_eq!(join("/a/.."), Some(PathBuf::from("/")));
        assert_eq!(join("/.."), None);
    }

    #[test]
    fn a_new_file_must_be_inside_a_folder_unless_the_permission_is_held() {
        let root = tempfile::tempdir().expect("a folder");
        let outside = tempfile::tempdir().expect("another folder");
        let access = |anywhere| Access {
            folders: vec![Folder::local(root.path())],
            anywhere,
        };
        let inside = root.path().join("new").join("deep.txt");
        let found = access(false)
            .resolve_new(&inside.display().to_string())
            .expect("inside");
        assert!(found.0.is_local());
        assert!(found.1.ends_with("deep.txt"));
        let away = outside.path().join("a.txt").display().to_string();
        assert!(access(false).resolve_new(&away).is_err());
        assert!(access(true).resolve_new(&away).is_ok());
        let climbing = root.path().join("..").join("escape.txt");
        assert!(
            access(false)
                .resolve_new(&climbing.display().to_string())
                .is_err()
        );
    }

    #[test]
    fn a_folder_that_holds_an_open_folder_is_protected() {
        let root = tempfile::tempdir().expect("a folder");
        fs::create_dir(root.path().join("src")).expect("a subfolder");
        let access = Access {
            folders: vec![Folder::local(root.path().join("src"))],
            anywhere: false,
        };
        assert!(access.holds_a_folder(root.path()));
        assert!(access.holds_a_folder(&root.path().join("src")));
        assert!(!access.holds_a_folder(&root.path().join("other")));
    }
}
