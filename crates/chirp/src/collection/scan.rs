//! Finding the `.http` files of a project, wherever they are, to list them as collections.

use std::path::{Path, PathBuf};

use super::{Collection, Source, is_http, list};

/// How many folders deep a file is looked for.
const DEPTH: usize = 8;
/// How many files are read before the search stops, so a folder of thousands is not walked
/// through.
const FILES: usize = 400;
/// The largest file that is read: a `.http` file that big is data, not requests.
const SIZE: u64 = 2 << 20;
/// Folders that hold what a build or a package manager made, not what a person wrote.
const SKIPPED: [&str; 8] = [
    "node_modules",
    "target",
    "dist",
    "build",
    "out",
    "vendor",
    "__pycache__",
    "venv",
];

/// The collections of the project at `root`: those the tool keeps in [`FOLDER`], then the other
/// `.http` and `.rest` files below `root`, by their place in the project. Folders that begin
/// with a dot and those of builds and packages are not searched; a file that cannot be read is
/// left out. It reads the disk: call it away from the thread that draws.
pub fn list_project(root: &Path) -> Vec<Collection> {
    let mut found = list(root);
    let mut files = Vec::new();
    walk(root, 0, &mut files);
    files.sort_by_key(|path| path.to_string_lossy().to_lowercase());
    for path in files {
        let Ok(text) = std::fs::read_to_string(&path) else {
            continue;
        };
        found.push(Collection::read(root, path, &text, Source::Project));
    }
    found
}

/// Collects the files of requests in `folder` and below it. The folder of the tool's own
/// collections begins with a dot, so it is not looked in again.
fn walk(folder: &Path, depth: usize, files: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(folder) else {
        return;
    };
    let mut folders = Vec::new();
    for entry in entries.flatten() {
        if files.len() >= FILES {
            return;
        }
        let path = entry.path();
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        let name = entry.file_name().to_string_lossy().into_owned();
        if kind.is_dir() {
            let hidden = name.starts_with('.');
            if !hidden && !SKIPPED.contains(&name.as_str()) && depth < DEPTH {
                folders.push(path);
            }
        } else if kind.is_file()
            && is_http(&path)
            && entry.metadata().is_ok_and(|meta| meta.len() <= SIZE)
        {
            files.push(path);
        }
    }
    for folder in folders {
        walk(&folder, depth + 1, files);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::collection::save;
    use crate::model::Request;

    fn write(root: &Path, relative: &str, text: &str) {
        let path = root.join(relative);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    #[test]
    fn the_http_files_of_a_project_are_collections_after_the_saved_ones() {
        let root = tempfile::tempdir().unwrap();
        save(root.path(), "Saved", "ping", &Request::get("http://x/ping")).unwrap();
        write(
            root.path(),
            "api/users.http",
            "### list\nGET http://x/users\n",
        );
        write(root.path(), "docs/Deep/more.REST", "GET http://x/more\n");
        write(root.path(), "root.http", "GET http://x/root\n");
        write(
            root.path(),
            "node_modules/dep/skipped.http",
            "GET http://x\n",
        );
        write(root.path(), ".git/hidden.http", "GET http://x\n");
        write(root.path(), "target/skipped.http", "GET http://x\n");
        write(root.path(), "notes.txt", "GET http://x\n");
        let found = list_project(root.path());
        let seen: Vec<_> = found
            .iter()
            .map(|collection| (collection.relative.as_str(), collection.source))
            .collect();
        assert_eq!(
            seen,
            [
                (".vireo/requests/Saved.http", Source::Saved),
                ("api/users.http", Source::Project),
                ("docs/Deep/more.REST", Source::Project),
                ("root.http", Source::Project),
            ]
        );
        assert_eq!(found[1].name, "users");
        assert_eq!(found[1].requests[0].label, "list");
    }

    #[test]
    fn a_folder_without_files_of_requests_has_no_collections() {
        let root = tempfile::tempdir().unwrap();
        write(root.path(), "a/readme.md", "# hi");
        assert_eq!(list_project(root.path()), []);
    }
}
