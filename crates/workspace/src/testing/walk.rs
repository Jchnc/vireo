//! Walking a project's folders to find where its tools have tests, and the
//! files they have them in.

use std::path::{Path, PathBuf};

use ignore::WalkBuilder;

/// Folders that hold what other tools made or fetched, never tests.
const SKIPPED: &[&str] = &[
    "node_modules",
    "target",
    "dist",
    "build",
    "out",
    "vendor",
    "bin",
    "obj",
    "__pycache__",
    "venv",
    "env",
    "coverage",
    "Pods",
    "deps",
    "_build",
];

/// The most folders and files looked at, so that a huge tree is not walked
/// to its end.
const LIMIT: usize = 20_000;

/// The walker over `root`, which skips hidden folders, what version control
/// ignores and the folders of [`SKIPPED`].
fn walker(root: &Path, depth: Option<usize>) -> WalkBuilder {
    let mut builder = WalkBuilder::new(root);
    builder
        .max_depth(depth)
        .sort_by_file_name(Ord::cmp)
        .filter_entry(|entry| {
            entry.depth() == 0
                || !entry.file_type().is_some_and(|kind| kind.is_dir())
                || entry
                    .file_name()
                    .to_str()
                    .is_none_or(|name| !SKIPPED.contains(&name))
        });
    builder
}

/// `root` and the folders below it down to `depth` levels, each folder
/// before those inside it.
pub(crate) fn folders(root: &Path, depth: usize) -> Vec<PathBuf> {
    walker(root, Some(depth))
        .build()
        .filter_map(Result::ok)
        .filter(|entry| entry.file_type().is_some_and(|kind| kind.is_dir()))
        .take(LIMIT)
        .map(ignore::DirEntry::into_path)
        .collect()
}

/// The files below `dir` that `accept` takes, in the order of their names.
pub(crate) fn files(dir: &Path, accept: impl Fn(&Path) -> bool) -> Vec<PathBuf> {
    walker(dir, None)
        .build()
        .filter_map(Result::ok)
        .take(LIMIT)
        .filter(|entry| entry.file_type().is_some_and(|kind| kind.is_file()))
        .map(ignore::DirEntry::into_path)
        .filter(|path| accept(path))
        .collect()
}

/// `path` relative to `base`, written with `/`; empty for `base` itself. A
/// path that spells the folder otherwise, as a short name does, is still
/// found below it.
pub(crate) fn relative(base: &Path, path: &Path) -> String {
    let inside = path.strip_prefix(base).map(Path::to_path_buf).or_else(|_| {
        let (base, path) = (base.canonicalize()?, path.canonicalize()?);
        path.strip_prefix(&base)
            .map(Path::to_path_buf)
            .map_err(std::io::Error::other)
    });
    let text = inside
        .as_deref()
        .unwrap_or(path)
        .to_string_lossy()
        .replace('\\', "/");
    // Tools write a file of the project as `./a.ts`.
    match text.strip_prefix("./") {
        Some(rest) => rest.to_owned(),
        None => text,
    }
}

/// The extension of `path` in lowercase.
pub(crate) fn extension(path: &Path) -> String {
    path.extension()
        .map(|ext| ext.to_string_lossy().to_lowercase())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn touch(root: &Path, path: &str) {
        let file = root.join(path);
        std::fs::create_dir_all(file.parent().expect("a parent")).expect("a folder");
        std::fs::write(file, "").expect("written");
    }

    #[test]
    fn a_file_written_with_a_dot_is_the_same_as_without() {
        let base = Path::new("/p");

        assert_eq!(relative(base, Path::new("./src/a.ts")), "src/a.ts");
        assert_eq!(relative(base, Path::new("/p/src/a.ts")), "src/a.ts");
    }

    #[test]
    fn folders_come_parents_first_without_what_tools_made() {
        let dir = tempfile::tempdir().expect("a folder");
        touch(dir.path(), "packages/a/x.txt");
        touch(dir.path(), "packages/b/x.txt");
        touch(dir.path(), "node_modules/m/x.txt");
        touch(dir.path(), "packages/a/target/x.txt");
        touch(dir.path(), ".hidden/x.txt");
        touch(dir.path(), "a/b/c/d/x.txt");

        let found: Vec<String> = folders(dir.path(), 3)
            .iter()
            .map(|folder| relative(dir.path(), folder))
            .collect();

        assert_eq!(
            found,
            [
                "",
                "a",
                "a/b",
                "a/b/c",
                "packages",
                "packages/a",
                "packages/b"
            ]
        );
    }

    #[test]
    fn files_are_found_at_any_depth_and_filtered() {
        let dir = tempfile::tempdir().expect("a folder");
        touch(dir.path(), "src/a.test.ts");
        touch(dir.path(), "src/deep/b.test.ts");
        touch(dir.path(), "src/c.ts");
        touch(dir.path(), "node_modules/x/d.test.ts");

        let found: Vec<String> = files(dir.path(), |path| {
            path.to_string_lossy().ends_with(".test.ts")
        })
        .iter()
        .map(|file| relative(dir.path(), file))
        .collect();

        assert_eq!(found, ["src/a.test.ts", "src/deep/b.test.ts"]);
    }

    #[test]
    fn paths_are_relative_with_slashes() {
        assert_eq!(relative(Path::new("/p"), Path::new("/p/a/b.ts")), "a/b.ts");
        assert_eq!(relative(Path::new("/p"), Path::new("/p")), "");
        assert_eq!(extension(Path::new("A.TS")), "ts");
    }
}
