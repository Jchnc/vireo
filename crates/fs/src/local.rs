use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use futures::FutureExt;
use futures::future::BoxFuture;

use crate::{DirEntry, FileKind, Fs, Metadata};

/// Distinguishes temporary files of concurrent writes to the same target.
static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

/// The local disk.
///
/// The work happens when a returned future is polled, with blocking `std::fs`
/// calls, so poll these futures on a background executor.
#[derive(Debug, Clone, Copy, Default)]
pub struct LocalFs;

impl Fs for LocalFs {
    fn read(&self, path: &Path) -> BoxFuture<'static, io::Result<Vec<u8>>> {
        let path = path.to_path_buf();
        async move { fs::read(path) }.boxed()
    }

    fn write(&self, path: &Path, contents: Vec<u8>) -> BoxFuture<'static, io::Result<()>> {
        let path = path.to_path_buf();
        async move { write_atomic(&path, &contents) }.boxed()
    }

    fn read_dir(&self, path: &Path) -> BoxFuture<'static, io::Result<Vec<DirEntry>>> {
        let path = path.to_path_buf();
        async move { list(&path) }.boxed()
    }

    fn metadata(&self, path: &Path) -> BoxFuture<'static, io::Result<Metadata>> {
        let path = path.to_path_buf();
        async move {
            let metadata = fs::metadata(path)?;
            Ok(Metadata {
                kind: kind_of(metadata.file_type()),
                len: metadata.len(),
                modified: metadata.modified().ok(),
                readonly: metadata.permissions().readonly(),
            })
        }
        .boxed()
    }

    fn create_dir(&self, path: &Path) -> BoxFuture<'static, io::Result<()>> {
        let path = path.to_path_buf();
        async move { fs::create_dir_all(path) }.boxed()
    }

    fn remove(&self, path: &Path) -> BoxFuture<'static, io::Result<()>> {
        let path = path.to_path_buf();
        async move { remove_any(&path) }.boxed()
    }

    fn rename(&self, from: &Path, to: &Path) -> BoxFuture<'static, io::Result<()>> {
        let (from, to) = (from.to_path_buf(), to.to_path_buf());
        async move { fs::rename(from, to) }.boxed()
    }

    fn canonicalize(&self, path: &Path) -> BoxFuture<'static, io::Result<PathBuf>> {
        let path = path.to_path_buf();
        async move { fs::canonicalize(path) }.boxed()
    }

    fn is_local(&self) -> bool {
        true
    }
}

fn kind_of(file_type: fs::FileType) -> FileKind {
    if file_type.is_symlink() {
        FileKind::Symlink
    } else if file_type.is_dir() {
        FileKind::Dir
    } else if file_type.is_file() {
        FileKind::File
    } else {
        FileKind::Other
    }
}

fn list(dir: &Path) -> io::Result<Vec<DirEntry>> {
    let mut entries = Vec::new();
    for item in fs::read_dir(dir)? {
        // An entry that vanished or cannot be inspected mid-listing is skipped
        // rather than failing the whole directory.
        let Ok(item) = item else { continue };
        let Ok(file_type) = item.file_type() else {
            continue;
        };
        entries.push(DirEntry {
            name: item.file_name().to_string_lossy().into_owned(),
            path: item.path(),
            kind: kind_of(file_type),
        });
    }
    Ok(entries)
}

fn remove_any(path: &Path) -> io::Result<()> {
    let file_type = fs::symlink_metadata(path)?.file_type();
    if file_type.is_symlink() {
        // Windows removes a link to a directory as a directory.
        fs::remove_file(path).or_else(|_| fs::remove_dir(path))
    } else if file_type.is_dir() {
        fs::remove_dir_all(path)
    } else {
        fs::remove_file(path)
    }
}

/// Replaces `path` through a temporary file in the same directory, so a
/// failure never leaves a truncated target.
pub fn write_atomic(path: &Path, contents: &[u8]) -> io::Result<()> {
    write_atomic_as(path, contents, NEW_FILE_MODE)
}

/// [`write_atomic`] for what only the person who runs this may read: a file
/// that is new is readable and writable by its owner alone on Unix, and one
/// that exists keeps its permissions as it does for [`write_atomic`].
pub fn write_atomic_private(path: &Path, contents: &[u8]) -> io::Result<()> {
    write_atomic_as(path, contents, 0o600)
}

/// What a new file gets before the umask takes its share.
const NEW_FILE_MODE: u32 = 0o666;

fn write_atomic_as(path: &Path, contents: &[u8], new_mode: u32) -> io::Result<()> {
    // Writing through a link must update its target, not replace the link.
    let target = if fs::symlink_metadata(path).is_ok_and(|m| m.file_type().is_symlink()) {
        fs::canonicalize(path)?
    } else {
        path.to_path_buf()
    };
    let permissions = match fs::metadata(&target) {
        Ok(metadata) => Some(metadata.permissions()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => None,
        Err(error) => return Err(error),
    };
    // Unix would let the rename succeed and Windows would not; refuse on both.
    if permissions.as_ref().is_some_and(fs::Permissions::readonly) {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "file is read-only",
        ));
    }
    let temp = temp_path(&target)?;
    let result = write_temp(&temp, contents, permissions, new_mode)
        .and_then(|()| fs::rename(&temp, &target));
    if result.is_err() {
        // Best effort: the original error is the one worth reporting.
        let _ = fs::remove_file(&temp);
    }
    result
}

fn temp_path(target: &Path) -> io::Result<PathBuf> {
    let name = target
        .file_name()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "path has no file name"))?;
    let mut temp_name = std::ffi::OsString::from(".");
    temp_name.push(name);
    temp_name.push(format!(
        ".vireo-tmp-{}-{}",
        std::process::id(),
        TEMP_COUNTER.fetch_add(1, Ordering::Relaxed)
    ));
    Ok(target.with_file_name(temp_name))
}

fn write_temp(
    temp: &Path,
    contents: &[u8],
    permissions: Option<fs::Permissions>,
    new_mode: u32,
) -> io::Result<()> {
    use std::io::Write;

    let mut file = create_temp(temp, permissions.as_ref(), new_mode)?;
    file.write_all(contents)?;
    if let Some(permissions) = permissions {
        file.set_permissions(permissions)?;
    }
    file.sync_all()
}

/// Makes the temporary file with the access the original had, never wider,
/// so that what is written into it cannot be read by someone the original
/// kept out before the permissions are set. A file with no original gets
/// `new_mode`.
fn create_temp(
    temp: &Path,
    permissions: Option<&fs::Permissions>,
    new_mode: u32,
) -> io::Result<fs::File> {
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::{OpenOptionsExt as _, PermissionsExt as _};
        options.mode(permissions.map_or(new_mode, |p| p.mode() & 0o777));
    }
    #[cfg(not(unix))]
    let _ = (permissions, new_mode);
    options.open(temp)
}

#[cfg(test)]
mod tests {
    use futures::executor::block_on;
    use tempfile::TempDir;

    use super::*;

    fn leftovers(dir: &Path) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(dir)
            .unwrap()
            .map(|item| item.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    }

    #[test]
    fn canonicalize_names_a_path_without_dots_and_reports_missing_ones() {
        let dir = TempDir::new().unwrap();
        fs::create_dir(dir.path().join("sub")).unwrap();
        let indirect = dir.path().join("sub").join("..").join("sub");
        let direct = block_on(LocalFs.canonicalize(&dir.path().join("sub"))).unwrap();
        assert_eq!(block_on(LocalFs.canonicalize(&indirect)).unwrap(), direct);
        let error = block_on(LocalFs.canonicalize(&dir.path().join("nope"))).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::NotFound);
    }

    #[test]
    fn read_returns_the_content_and_reports_missing_files() {
        let dir = TempDir::new().unwrap();
        let path = dir.path().join("a.txt");
        fs::write(&path, b"hello").unwrap();

        assert_eq!(block_on(LocalFs.read(&path)).unwrap(), b"hello");
        let error = block_on(LocalFs.read(&dir.path().join("nope"))).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::NotFound);
    }

    #[test]
    fn write_creates_and_replaces_without_leaving_temp_files() {
        let dir = TempDir::new().unwrap();
        let path = dir.path().join("a.txt");

        block_on(LocalFs.write(&path, b"first version".to_vec())).unwrap();
        assert_eq!(fs::read(&path).unwrap(), b"first version");
        block_on(LocalFs.write(&path, b"2".to_vec())).unwrap();
        assert_eq!(fs::read(&path).unwrap(), b"2");
        assert_eq!(leftovers(dir.path()), ["a.txt"]);
    }

    #[test]
    fn write_into_a_missing_directory_fails_cleanly() {
        let dir = TempDir::new().unwrap();
        let path = dir.path().join("missing").join("a.txt");

        assert!(block_on(LocalFs.write(&path, b"x".to_vec())).is_err());
        assert_eq!(leftovers(dir.path()), Vec::<String>::new());
    }

    #[test]
    fn failed_write_keeps_the_original_and_removes_the_temp_file() {
        let dir = TempDir::new().unwrap();
        let path = dir.path().join("a.txt");
        fs::write(&path, b"keep").unwrap();
        let mut permissions = fs::metadata(&path).unwrap().permissions();
        permissions.set_readonly(true);
        fs::set_permissions(&path, permissions.clone()).unwrap();

        let error = block_on(LocalFs.write(&path, b"new".to_vec())).unwrap_err();

        assert_eq!(error.kind(), io::ErrorKind::PermissionDenied);
        assert_eq!(fs::read(&path).unwrap(), b"keep");
        assert_eq!(leftovers(dir.path()), ["a.txt"]);
        // Writable again so the temp dir can be cleaned up on every platform.
        #[allow(clippy::permissions_set_readonly_false)]
        permissions.set_readonly(false);
        fs::set_permissions(&path, permissions).unwrap();
    }

    #[test]
    fn failed_rename_removes_the_temp_file() {
        let dir = TempDir::new().unwrap();
        let path = dir.path().join("target");
        // A non-empty directory cannot be replaced by a file.
        fs::create_dir_all(path.join("inner")).unwrap();

        assert!(block_on(LocalFs.write(&path, b"x".to_vec())).is_err());
        assert_eq!(leftovers(dir.path()), ["target"]);
        assert!(path.join("inner").is_dir());
    }

    #[cfg(unix)]
    #[test]
    fn write_keeps_the_permissions_of_the_original() {
        use std::os::unix::fs::PermissionsExt;

        let dir = TempDir::new().unwrap();
        let path = dir.path().join("script.sh");
        fs::write(&path, b"old").unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o750)).unwrap();

        block_on(LocalFs.write(&path, b"new".to_vec())).unwrap();

        let mode = fs::metadata(&path).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o750);
        assert_eq!(fs::read(&path).unwrap(), b"new");
    }

    #[cfg(unix)]
    #[test]
    fn a_private_file_is_made_for_its_owner_alone_and_an_existing_one_keeps_its_mode() {
        use std::os::unix::fs::PermissionsExt;

        let dir = TempDir::new().unwrap();
        let fresh = dir.path().join("fresh");
        write_atomic_private(&fresh, b"secret").unwrap();
        assert_eq!(
            fs::metadata(&fresh).unwrap().permissions().mode() & 0o777,
            0o600
        );

        let older = dir.path().join("older");
        fs::write(&older, b"old").unwrap();
        fs::set_permissions(&older, fs::Permissions::from_mode(0o640)).unwrap();
        write_atomic_private(&older, b"new").unwrap();
        assert_eq!(
            fs::metadata(&older).unwrap().permissions().mode() & 0o777,
            0o640
        );
    }

    #[cfg(unix)]
    #[test]
    fn the_temporary_file_has_no_more_access_than_the_original() {
        use std::os::unix::fs::PermissionsExt;

        let dir = TempDir::new().unwrap();
        let temp = dir.path().join("temp");
        // Before anything is written or the permissions are set.
        create_temp(
            &temp,
            Some(&fs::Permissions::from_mode(0o600)),
            NEW_FILE_MODE,
        )
        .unwrap();
        assert_eq!(
            fs::metadata(&temp).unwrap().permissions().mode() & 0o777,
            0o600
        );
    }

    #[cfg(unix)]
    #[test]
    fn write_through_a_symlink_updates_the_target() {
        let dir = TempDir::new().unwrap();
        let real = dir.path().join("real.txt");
        let link = dir.path().join("link.txt");
        fs::write(&real, b"old").unwrap();
        std::os::unix::fs::symlink(&real, &link).unwrap();

        block_on(LocalFs.write(&link, b"new".to_vec())).unwrap();

        assert!(
            fs::symlink_metadata(&link)
                .unwrap()
                .file_type()
                .is_symlink()
        );
        assert_eq!(fs::read(&real).unwrap(), b"new");
    }

    #[test]
    fn read_dir_lists_names_paths_and_kinds() {
        let dir = TempDir::new().unwrap();
        fs::write(dir.path().join("a.txt"), b"").unwrap();
        fs::create_dir(dir.path().join("sub")).unwrap();

        let mut entries = block_on(LocalFs.read_dir(dir.path())).unwrap();
        entries.sort_by(|a, b| a.name.cmp(&b.name));

        assert_eq!(
            entries,
            [
                DirEntry {
                    name: "a.txt".into(),
                    path: dir.path().join("a.txt"),
                    kind: FileKind::File,
                },
                DirEntry {
                    name: "sub".into(),
                    path: dir.path().join("sub"),
                    kind: FileKind::Dir,
                },
            ]
        );
        assert!(block_on(LocalFs.read_dir(&dir.path().join("nope"))).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn read_dir_reports_links_as_symlinks_and_metadata_follows_them() {
        let dir = TempDir::new().unwrap();
        fs::create_dir(dir.path().join("real")).unwrap();
        std::os::unix::fs::symlink(dir.path().join("real"), dir.path().join("link")).unwrap();

        let entries = block_on(LocalFs.read_dir(dir.path())).unwrap();
        let link = entries.iter().find(|entry| entry.name == "link").unwrap();
        assert_eq!(link.kind, FileKind::Symlink);
        let real = entries.iter().find(|entry| entry.name == "real").unwrap();
        assert_eq!(real.kind, FileKind::Dir);

        let metadata = block_on(LocalFs.metadata(&link.path)).unwrap();
        assert_eq!(metadata.kind, FileKind::Dir);
    }

    #[test]
    fn metadata_describes_files_and_directories() {
        let dir = TempDir::new().unwrap();
        let path = dir.path().join("a.txt");
        fs::write(&path, b"12345").unwrap();

        let file = block_on(LocalFs.metadata(&path)).unwrap();
        assert_eq!(file.kind, FileKind::File);
        assert_eq!(file.len, 5);
        assert!(file.modified.is_some());
        assert!(!file.readonly);
        assert_eq!(
            block_on(LocalFs.metadata(dir.path())).unwrap().kind,
            FileKind::Dir
        );
        let error = block_on(LocalFs.metadata(&dir.path().join("nope"))).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::NotFound);
    }

    #[test]
    fn metadata_reports_the_readonly_bit() {
        let dir = TempDir::new().unwrap();
        let path = dir.path().join("a.txt");
        fs::write(&path, b"").unwrap();
        let mut permissions = fs::metadata(&path).unwrap().permissions();
        permissions.set_readonly(true);
        fs::set_permissions(&path, permissions.clone()).unwrap();

        assert!(block_on(LocalFs.metadata(&path)).unwrap().readonly);

        #[allow(clippy::permissions_set_readonly_false)]
        permissions.set_readonly(false);
        fs::set_permissions(&path, permissions).unwrap();
    }

    #[test]
    fn create_dir_makes_missing_parents_and_is_idempotent() {
        let dir = TempDir::new().unwrap();
        let path = dir.path().join("a").join("b").join("c");

        block_on(LocalFs.create_dir(&path)).unwrap();
        block_on(LocalFs.create_dir(&path)).unwrap();

        assert!(path.is_dir());
    }

    #[test]
    fn remove_deletes_files_and_whole_directories() {
        let dir = TempDir::new().unwrap();
        let file = dir.path().join("a.txt");
        fs::write(&file, b"").unwrap();
        let tree = dir.path().join("tree");
        fs::create_dir_all(tree.join("deep")).unwrap();
        fs::write(tree.join("deep").join("f"), b"").unwrap();

        block_on(LocalFs.remove(&file)).unwrap();
        block_on(LocalFs.remove(&tree)).unwrap();

        assert_eq!(leftovers(dir.path()), Vec::<String>::new());
        let error = block_on(LocalFs.remove(&file)).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::NotFound);
    }

    #[cfg(unix)]
    #[test]
    fn remove_of_a_link_leaves_its_target() {
        let dir = TempDir::new().unwrap();
        fs::create_dir(dir.path().join("real")).unwrap();
        fs::write(dir.path().join("real").join("f"), b"").unwrap();
        std::os::unix::fs::symlink(dir.path().join("real"), dir.path().join("link")).unwrap();

        block_on(LocalFs.remove(&dir.path().join("link"))).unwrap();

        assert!(dir.path().join("real").join("f").exists());
        assert!(!dir.path().join("link").exists());
    }

    #[test]
    fn rename_moves_files_and_directories() {
        let dir = TempDir::new().unwrap();
        let from = dir.path().join("a.txt");
        let to = dir.path().join("b.txt");
        fs::write(&from, b"x").unwrap();
        block_on(LocalFs.rename(&from, &to)).unwrap();
        assert_eq!(fs::read(&to).unwrap(), b"x");
        assert!(!from.exists());

        let old_dir = dir.path().join("old");
        fs::create_dir(&old_dir).unwrap();
        block_on(LocalFs.rename(&old_dir, &dir.path().join("new"))).unwrap();
        assert!(dir.path().join("new").is_dir());
    }

    #[test]
    fn local_is_local() {
        assert!(LocalFs.is_local());
        assert!(crate::local().is_local());
    }
}
