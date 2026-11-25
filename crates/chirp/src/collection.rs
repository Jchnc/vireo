//! Collections: saved requests, kept as `.http` files in the project so they are read, edited and
//! versioned like the rest of it.
//!
//! A collection is one file of `.vireo/requests`, and a request in it is a block that starts with
//! a `###` line holding its title. The same file opens in the editor, where each request has its
//! send button.

use std::io;
use std::path::{Path, PathBuf};

use crate::model::Request;
use crate::parse::parse;
use crate::write::request_text;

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

/// A file of saved requests.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Collection {
    /// Where it is.
    pub path: PathBuf,
    /// Its name: the name of its file without the extension.
    pub name: String,
    /// Its requests, in file order.
    pub requests: Vec<Saved>,
}

/// The collections of the project at `root`, by name. A file that cannot be read is left out.
pub fn list(root: &Path) -> Vec<Collection> {
    let mut found = Vec::new();
    let Ok(entries) = std::fs::read_dir(root.join(FOLDER)) else {
        return found;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let is_http = path
            .extension()
            .and_then(|extension| extension.to_str())
            .is_some_and(|extension| {
                matches!(extension.to_ascii_lowercase().as_str(), "http" | "rest")
            });
        if !is_http || !path.is_file() {
            continue;
        }
        let Ok(text) = std::fs::read_to_string(&path) else {
            continue;
        };
        let name = path
            .file_stem()
            .map_or_else(String::new, |stem| stem.to_string_lossy().into_owned());
        let document = parse(&text);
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
        found.push(Collection {
            path,
            name,
            requests,
        });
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

/// Saves `request` as `title` in the collection `collection` of the project at `root`: it
/// replaces the request of that title if there is one, and goes at the end if not. The folder
/// and the file are made when they are not there. Returns the file.
///
/// # Errors
/// When the file cannot be read or written.
pub fn save(root: &Path, collection: &str, title: &str, request: &Request) -> io::Result<PathBuf> {
    let folder = root.join(FOLDER);
    std::fs::create_dir_all(&folder)?;
    let path = folder.join(format!("{}.http", file_name(collection)));
    let existing = match std::fs::read_to_string(&path) {
        Ok(text) => text,
        Err(error) if error.kind() == io::ErrorKind::NotFound => String::new(),
        Err(error) => return Err(error),
    };
    let block = request_text(Some(title), request);
    std::fs::write(&path, replace_or_append(&existing, title, &block))?;
    Ok(path)
}

/// Removes the request titled `title` from the file at `path`.
///
/// # Errors
/// When the file cannot be read or written.
pub fn remove(path: &Path, title: &str) -> io::Result<()> {
    let text = std::fs::read_to_string(path)?;
    std::fs::write(path, replace_block(&text, title, ""))
}

fn replace_or_append(text: &str, title: &str, block: &str) -> String {
    if parse(text)
        .entries
        .iter()
        .any(|entry| entry.title.as_deref() == Some(title.trim()))
    {
        return replace_block(text, title, block);
    }
    let mut out = text.to_owned();
    if !out.is_empty() && !out.ends_with('\n') {
        out.push('\n');
    }
    if !out.is_empty() {
        out.push('\n');
    }
    out.push_str(block);
    out
}

/// `text` with the block of the request titled `title` replaced by `block`.
fn replace_block(text: &str, title: &str, block: &str) -> String {
    let document = parse(text);
    let Some(entry) = document
        .entries
        .iter()
        .find(|entry| entry.title.as_deref() == Some(title.trim()))
    else {
        return text.to_owned();
    };
    let lines: Vec<&str> = text.lines().collect();
    let mut out = String::new();
    for line in &lines[..entry.block.start] {
        out.push_str(line);
        out.push('\n');
    }
    out.push_str(block);
    // The blank line that separated the block from the next one stays with the next.
    let rest = &lines[entry.block.end.min(lines.len())..];
    if !block.is_empty() && !rest.is_empty() {
        out.push('\n');
    }
    for line in rest {
        out.push_str(line);
        out.push('\n');
    }
    out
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
        remove(&path, "one").unwrap();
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
    fn file_names_are_safe() {
        assert_eq!(file_name("My API: v2/test"), "My API- v2-test");
        assert_eq!(file_name("  ..  "), "requests");
        assert_eq!(file_name("ok"), "ok");
    }

    #[test]
    fn a_project_without_collections_has_none() {
        let root = tempfile::tempdir().unwrap();
        assert_eq!(list(root.path()), []);
    }
}
