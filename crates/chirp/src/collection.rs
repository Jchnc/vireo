//! Collections: saved requests, kept as `.http` files in the project so they are read, edited and
//! versioned like the rest of it.
//!
//! A collection is one file of `.vireo/requests`, and a request in it is a block that starts with
//! a `###` line holding its title. The same file opens in the editor, where each request has its
//! send button. The `.http` files the project holds elsewhere are collections too, which
//! [`list_project`] finds, and which can be read and changed in the same ways.

use std::io;
use std::path::{Path, PathBuf};

use crate::model::Request;
use crate::parse::parse;
use crate::write::request_text;

mod edit;
mod scan;

pub use edit::{At, duplicate, move_to, remove, rename, rename_collection, replace};
pub use scan::list_project;

/// Where a project keeps its collections, below its folder.
pub const FOLDER: &str = ".vireo/requests";

/// A saved request, as the list of a collection shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Saved {
    /// What names it: its title, or its method and address.
    pub label: String,
    /// The title that saves it again in place, when it has one.
    pub title: Option<String>,
    /// The line its request line is on, counted from 0.
    pub line: usize,
    /// What names it for the button of its line in the editor, see [`crate::Entry::key`].
    pub key: String,
    /// The name `# @name` gives it.
    pub name: Option<String>,
    /// The variables its file declares above it.
    pub variables: Vec<(String, String)>,
    /// The request.
    pub request: Request,
}

impl Saved {
    /// Where the request is in its file, for the functions that change it.
    pub fn at(&self) -> At<'_> {
        At {
            title: self.title.as_deref(),
            line: self.line,
        }
    }
}

/// Where a collection is kept.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    /// In the folder the tool keeps its own collections in, see [`FOLDER`].
    Saved,
    /// A `.http` file of the project that the tool did not make.
    Project,
}

/// A file of saved requests.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Collection {
    /// Where it is.
    pub path: PathBuf,
    /// Its name: the name of its file without the extension.
    pub name: String,
    /// Where it is kept.
    pub source: Source,
    /// Its place in the project, with `/` between the folders, to tell files of one name apart.
    pub relative: String,
    /// Its requests, in file order.
    pub requests: Vec<Saved>,
}

impl Collection {
    /// The collection kept in the file at `path`, read from `text`.
    fn read(root: &Path, path: PathBuf, text: &str, source: Source) -> Self {
        let name = path
            .file_stem()
            .map_or_else(String::new, |stem| stem.to_string_lossy().into_owned());
        let relative = path
            .strip_prefix(root)
            .unwrap_or(&path)
            .to_string_lossy()
            .replace('\\', "/");
        let document = parse(text);
        let requests = document
            .entries
            .iter()
            .map(|entry| Saved {
                label: entry.label(),
                title: entry.title.clone(),
                line: entry.line,
                key: entry.key(),
                name: entry.name.clone(),
                variables: document
                    .variables_above(entry.line)
                    .map(|variable| (variable.name.clone(), variable.value.clone()))
                    .collect(),
                request: entry.request.clone(),
            })
            .collect();
        Self {
            path,
            name,
            source,
            relative,
            requests,
        }
    }
}

/// Whether `path` names a file of requests.
fn is_http(path: &Path) -> bool {
    path.extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| matches!(extension.to_ascii_lowercase().as_str(), "http" | "rest"))
}

/// The collections of the project at `root`, by name. A file that cannot be read is left out.
pub fn list(root: &Path) -> Vec<Collection> {
    let mut found = Vec::new();
    let Ok(entries) = std::fs::read_dir(root.join(FOLDER)) else {
        return found;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if !is_http(&path) || !path.is_file() {
            continue;
        }
        let Ok(text) = read_text(&path) else {
            continue;
        };
        found.push(Collection::read(root, path, &text, Source::Saved));
    }
    found.sort_by_key(|collection| collection.name.to_lowercase());
    found
}

/// A file name made of `name`: what a file name cannot hold is a hyphen.
pub fn file_name(name: &str) -> String {
    let cleaned: String = name
        .trim()
        .chars()
        .map(|ch| {
            if ch.is_control() || "\\/:*?\"<>|".contains(ch) {
                '-'
            } else {
                ch
            }
        })
        .collect();
    let cleaned = cleaned.trim_matches(['.', ' ', '-']);
    if cleaned.is_empty() {
        "requests".to_owned()
    } else {
        cleaned.to_owned()
    }
}

/// The file of the collection `collection` of the project at `root`.
pub fn path_of(root: &Path, collection: &str) -> PathBuf {
    root.join(FOLDER)
        .join(format!("{}.http", file_name(collection)))
}

/// Makes an empty collection called `name` in the project at `root`. Returns its file.
///
/// # Errors
/// When there is one of that name already, or the file cannot be written.
pub fn create(root: &Path, name: &str) -> io::Result<PathBuf> {
    let path = path_of(root, name);
    check_place(&path)?;
    std::fs::create_dir_all(root.join(FOLDER))?;
    std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&path)
        .map_err(|error| match error.kind() {
            io::ErrorKind::AlreadyExists => already(name),
            _ => error,
        })?;
    Ok(path)
}

/// The error of a name that is taken.
fn already(name: &str) -> io::Error {
    io::Error::new(
        io::ErrorKind::AlreadyExists,
        format!("There is already one called {name}"),
    )
}

/// Saves `request` as `title` in the collection `collection` of the project at `root`: it
/// replaces the request of that title if there is one, and goes at the end if not. The folder
/// and the file are made when they are not there. Returns the file.
///
/// # Errors
/// When the file cannot be read or written.
pub fn save(root: &Path, collection: &str, title: &str, request: &Request) -> io::Result<PathBuf> {
    let path = path_of(root, collection);
    save_in(&path, title, request)?;
    Ok(path)
}

/// Saves `request` as `title` in the file at `path`, as [`save`] does: in place when the file
/// has a request of that title, at its end when not. The file is made when it is not there.
///
/// # Errors
/// When the file cannot be read or written.
pub fn save_in(path: &Path, title: &str, request: &Request) -> io::Result<()> {
    if let Some(folder) = path.parent() {
        check_place(path)?;
        std::fs::create_dir_all(folder)?;
    }
    let existing = read_or_empty(path)?;
    let block = request_text(Some(title), request);
    write_text(path, edit::replace_or_append(&existing, title, &block))
}

/// The most a file of requests that is read or written may hold.
const FILE_LIMIT: u64 = 8 << 20;

fn refused(what: &str) -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidInput,
        format!("The file {what}, so it is not read or changed"),
    )
}

/// Fails when `path` is in the folder of the tool's own collections and that folder, or the one
/// it is in, is a link to another place: a project can commit it so, and what is written there
/// would leave the project.
fn check_place(path: &Path) -> io::Result<()> {
    let Some(folder) = path.parent().filter(|folder| folder.ends_with(FOLDER)) else {
        return Ok(());
    };
    let is_odd = |folder: Option<&Path>| {
        folder.is_some_and(|folder| {
            std::fs::symlink_metadata(folder).is_ok() && !vireo_fs::is_plain_dir(folder)
        })
    };
    if is_odd(Some(folder)) || is_odd(folder.parent()) {
        return Err(refused("is in a folder that is a link"));
    }
    Ok(())
}

/// The text of the file of requests at `path`. A link is not followed to the file it names, which
/// may be outside the project.
fn read_text(path: &Path) -> io::Result<String> {
    check_place(path)?;
    // A file that is not there is told as such, which is not the same as one that is no file.
    std::fs::symlink_metadata(path)?;
    vireo_fs::read_plain_string(path, FILE_LIMIT).map_err(|error| match error.kind() {
        io::ErrorKind::InvalidInput => refused("is a link or not a regular file"),
        _ => error,
    })
}

/// Writes `text` to the file of requests at `path`, which is made when it is not there. It is
/// not written when it is a link: that would change the file it names, which may be outside the
/// project.
fn write_text(path: &Path, text: impl AsRef<[u8]>) -> io::Result<()> {
    check_place(path)?;
    match std::fs::symlink_metadata(path) {
        Ok(meta) if !meta.is_file() => return Err(refused("is a link or not a regular file")),
        Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error),
        _ => {}
    }
    std::fs::write(path, text)
}

/// The text of the file at `path`; none when it is not there.
fn read_or_empty(path: &Path) -> io::Result<String> {
    match read_text(path) {
        Ok(text) => Ok(text),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(String::new()),
        Err(error) => Err(error),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request(url: &str) -> Request {
        let mut request = Request::get(url);
        request.set_header("Accept", "application/json");
        request
    }

    fn urls(root: &Path) -> Vec<String> {
        list(root)[0]
            .requests
            .iter()
            .map(|saved| saved.request.url.clone())
            .collect()
    }

    #[test]
    fn requests_are_saved_into_a_collection_file_and_listed() {
        let root = tempfile::tempdir().unwrap();
        let path = save(root.path(), "Users", "List", &request("http://x/users")).unwrap();
        save(
            root.path(),
            "Users",
            "Get one",
            &request("http://x/users/1"),
        )
        .unwrap();
        save(root.path(), "Orders", "List", &request("http://x/orders")).unwrap();
        assert_eq!(path, root.path().join(FOLDER).join("Users.http"));
        let collections = list(root.path());
        let names: Vec<_> = collections.iter().map(|c| c.name.as_str()).collect();
        assert_eq!(names, ["Orders", "Users"]);
        let users = &collections[1];
        assert_eq!(users.source, Source::Saved);
        assert_eq!(users.relative, ".vireo/requests/Users.http");
        let labels: Vec<_> = users.requests.iter().map(|r| r.label.as_str()).collect();
        assert_eq!(labels, ["List", "Get one"]);
        assert_eq!(users.requests[1].request.url, "http://x/users/1");
        assert_eq!(users.requests[1].line, 5);
    }

    #[test]
    fn saving_under_a_title_again_replaces_that_request_only() {
        let root = tempfile::tempdir().unwrap();
        save(root.path(), "A", "one", &request("http://x/1")).unwrap();
        save(root.path(), "A", "two", &request("http://x/2")).unwrap();
        save(root.path(), "A", "three", &request("http://x/3")).unwrap();
        let path = save(root.path(), "A", "two", &request("http://x/changed")).unwrap();
        assert_eq!(
            urls(root.path()),
            ["http://x/1", "http://x/changed", "http://x/3"]
        );
        remove(&path, At::title("one")).unwrap();
        assert_eq!(urls(root.path()), ["http://x/changed", "http://x/3"]);
    }

    #[test]
    fn a_file_is_edited_without_losing_what_is_around_a_request() {
        let root = tempfile::tempdir().unwrap();
        let folder = root.path().join(FOLDER);
        std::fs::create_dir_all(&folder).unwrap();
        let path = folder.join("mine.http");
        std::fs::write(
            &path,
            "@host = http://h\n\n### a\nGET {{host}}/a\n\n### b\nGET {{host}}/b\n",
        )
        .unwrap();
        save(root.path(), "mine", "a", &request("{{host}}/changed")).unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(
            text.starts_with("@host = http://h\n\n### a\nGET {{host}}/changed\n"),
            "{text}"
        );
        assert!(text.contains("\n### b\nGET {{host}}/b\n"), "{text}");
    }

    #[test]
    fn a_request_is_saved_to_a_file_the_user_picked() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("deep").join("api.http");
        save_in(&path, "ping", &request("http://x/ping")).unwrap();
        save_in(&path, "pong", &request("http://x/pong")).unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        assert_eq!(parse(&text).entries.len(), 2);
    }

    #[test]
    fn collections_are_made_once() {
        let root = tempfile::tempdir().unwrap();
        let path = create(root.path(), "Fresh").unwrap();
        assert!(path.is_file());
        assert_eq!(list(root.path())[0].requests, []);
        let error = create(root.path(), "Fresh").unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::AlreadyExists);
    }

    #[test]
    fn file_names_are_safe() {
        assert_eq!(file_name("My API: v2/test"), "My API- v2-test");
        assert_eq!(file_name("  ..  "), "requests");
        assert_eq!(file_name("ok"), "ok");
    }

    #[cfg(unix)]
    #[test]
    fn a_collection_that_is_a_link_is_not_listed_read_or_written_through() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("project");
        let folder = root.join(FOLDER);
        std::fs::create_dir_all(&folder).unwrap();
        let outside = dir.path().join("profile");
        std::fs::write(&outside, "export A=1\n").unwrap();
        let link = folder.join("Mine.http");
        std::os::unix::fs::symlink(&outside, &link).unwrap();

        assert_eq!(list(&root), []);
        assert!(save(&root, "Mine", "ping", &request("http://x/ping")).is_err());
        assert!(save_in(&link, "ping", &request("http://x/ping")).is_err());
        let one = At::title("ping");
        assert!(remove(&link, one).is_err());
        assert!(rename(&link, one, "pong").is_err());
        assert!(duplicate(&link, one).is_err());
        assert!(replace(&link, one, None, &request("http://x")).is_err());
        assert_eq!(std::fs::read_to_string(&outside).unwrap(), "export A=1\n");

        // Nor is a request moved into it.
        let plain = save(&root, "Plain", "ping", &request("http://x/ping")).unwrap();
        assert!(move_to(&plain, one, &link).is_err());
        assert_eq!(std::fs::read_to_string(&outside).unwrap(), "export A=1\n");
        assert_eq!(urls_of(&plain), ["http://x/ping"]);
    }

    #[cfg(unix)]
    #[test]
    fn the_folder_of_the_collections_that_is_a_link_is_not_written_into() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("project");
        let elsewhere = dir.path().join("elsewhere");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::create_dir_all(&elsewhere).unwrap();
        std::os::unix::fs::symlink(&elsewhere, root.join(".vireo")).unwrap();

        assert!(save(&root, "A", "ping", &request("http://x/ping")).is_err());
        assert!(create(&root, "A").is_err());
        assert_eq!(std::fs::read_dir(&elsewhere).unwrap().count(), 0);

        // A folder that holds the requests and is a link itself is no better.
        std::fs::remove_file(root.join(".vireo")).unwrap();
        std::fs::create_dir_all(root.join(".vireo")).unwrap();
        std::os::unix::fs::symlink(&elsewhere, root.join(FOLDER)).unwrap();
        assert!(save(&root, "A", "ping", &request("http://x/ping")).is_err());
        assert_eq!(std::fs::read_dir(&elsewhere).unwrap().count(), 0);
    }

    #[cfg(unix)]
    fn urls_of(path: &Path) -> Vec<String> {
        parse(&std::fs::read_to_string(path).unwrap())
            .entries
            .iter()
            .map(|entry| entry.request.url.clone())
            .collect()
    }

    #[test]
    fn a_project_without_collections_has_none() {
        let root = tempfile::tempdir().unwrap();
        assert_eq!(list(root.path()), []);
    }
}
