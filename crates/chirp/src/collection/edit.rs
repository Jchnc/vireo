//! Changing the requests of a collection file in place: the block of one request is replaced,
//! renamed, copied, moved or removed, and what is around it in the file stays as it was.

use std::io;
use std::ops::Range;
use std::path::{Path, PathBuf};

use super::{already, file_name, read_or_empty};
use crate::model::Request;
use crate::parse::{Document, Entry, parse};
use crate::write::request_text;

/// Which request of a file: the one with a title, or else the one whose request line is on a
/// line.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct At<'a> {
    /// The title after the `###`, when the request has one.
    pub title: Option<&'a str>,
    /// The line of its request line, counted from 0, which names a request without a title.
    pub line: usize,
}

impl<'a> At<'a> {
    /// The request titled `title`.
    pub fn title(title: &'a str) -> Self {
        Self {
            title: Some(title),
            line: 0,
        }
    }

    /// The request of `document` this names, when the file still has it.
    pub fn find(self, document: &Document) -> Option<&Entry> {
        match self.title.map(str::trim) {
            Some(title) => document
                .entries
                .iter()
                .find(|entry| entry.title.as_deref() == Some(title)),
            None => document
                .entries
                .iter()
                .find(|entry| entry.line == self.line),
        }
    }
}

/// The request of `document` that `at` names.
fn locate<'a>(document: &'a Document, at: At<'_>) -> io::Result<&'a Entry> {
    at.find(document).ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::NotFound,
            "The request is not in the file any more",
        )
    })
}

/// `text` with its line breaks the way `original` has them.
fn like(original: &str, text: String) -> String {
    if original.contains("\r\n") {
        text.replace("\r\n", "\n").replace('\n', "\r\n")
    } else {
        text
    }
}

/// The lines of a block, without the blank ones at its end, as text that ends in a line break.
fn block_text(lines: &[&str]) -> String {
    let end = lines
        .iter()
        .rposition(|line| !line.trim().is_empty())
        .map_or(0, |last| last + 1);
    let mut out = lines[..end].join("\n");
    out.push('\n');
    out
}

/// The block `lines` with the title `title`: its `###` line says it, or gets one.
fn retitled(lines: &[&str], title: &str) -> String {
    let title = title.trim().replace(['\r', '\n'], " ");
    let rest = match lines.first() {
        Some(first) if first.starts_with("###") => &lines[1..],
        _ => lines,
    };
    let mut all = vec![format!("### {title}")];
    all.extend(rest.iter().map(|line| (*line).to_owned()));
    let view: Vec<&str> = all.iter().map(String::as_str).collect();
    block_text(&view)
}

/// `text` with the lines of `block` replaced by `replacement`, which ends in a line break or is
/// empty.
fn splice(text: &str, block: &Range<usize>, replacement: &str) -> String {
    let lines: Vec<&str> = text.lines().collect();
    let mut out = String::new();
    for line in &lines[..block.start.min(lines.len())] {
        out.push_str(line);
        out.push('\n');
    }
    out.push_str(replacement);
    // The blank line that separated the block from the next one stays with the next.
    let rest = &lines[block.end.min(lines.len())..];
    if !replacement.is_empty() && !rest.is_empty() {
        out.push('\n');
    }
    for line in rest {
        out.push_str(line);
        out.push('\n');
    }
    like(text, out)
}

/// `text` with `block` after what it holds.
fn append(text: &str, block: &str) -> String {
    let mut out = text.to_owned();
    if !out.is_empty() && !out.ends_with('\n') {
        out.push('\n');
    }
    if !out.is_empty() {
        out.push('\n');
    }
    out.push_str(block);
    like(text, out)
}

/// `text` with the request titled `title` replaced by `block`, or `block` at its end when there
/// is none of that title.
pub(super) fn replace_or_append(text: &str, title: &str, block: &str) -> String {
    let document = parse(text);
    match locate(&document, At::title(title)) {
        Ok(entry) => splice(text, &entry.block, block),
        Err(_) => append(text, block),
    }
}

/// `base`, or `base 2` and so on if the document has a request of that title already.
fn unique_title(document: &Document, base: &str) -> String {
    let taken = |title: &str| {
        document
            .entries
            .iter()
            .any(|entry| entry.title.as_deref() == Some(title))
    };
    if !taken(base) {
        return base.to_owned();
    }
    (2..=document.entries.len() + 2)
        .map(|number| format!("{base} {number}"))
        .find(|title| !taken(title))
        .unwrap_or_else(|| base.to_owned())
}

/// What a request is called: its title, or what the list shows for one without.
fn title_of(entry: &Entry) -> String {
    entry.title.clone().unwrap_or_else(|| entry.label())
}

/// Writes `request` over the request `at` names in the file at `path`, under `title` or, for
/// one that has none, with an empty `###` line, and leaves the rest of the file as it is.
///
/// # Errors
/// When the file cannot be read or written, or has no such request.
pub fn replace(path: &Path, at: At<'_>, title: Option<&str>, request: &Request) -> io::Result<()> {
    let text = std::fs::read_to_string(path)?;
    let document = parse(&text);
    let entry = locate(&document, at)?;
    let block = request_text(title, request);
    std::fs::write(path, splice(&text, &entry.block, &block))
}

/// Removes the request `at` names from the file at `path`.
///
/// # Errors
/// When the file cannot be read or written, or has no such request.
pub fn remove(path: &Path, at: At<'_>) -> io::Result<()> {
    let text = std::fs::read_to_string(path)?;
    let document = parse(&text);
    let entry = locate(&document, at)?;
    std::fs::write(path, splice(&text, &entry.block, ""))
}

/// Gives the request `at` names the title `title`; one that had none gets a `###` line.
///
/// # Errors
/// When the title is empty or another request of the file has it, when the file cannot be read
/// or written, or when it has no such request.
pub fn rename(path: &Path, at: At<'_>, title: &str) -> io::Result<()> {
    let title = title.trim();
    if title.is_empty() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "A request needs a name",
        ));
    }
    let text = std::fs::read_to_string(path)?;
    let document = parse(&text);
    let entry = locate(&document, at)?;
    let taken = document
        .entries
        .iter()
        .any(|other| other.title.as_deref() == Some(title) && other.line != entry.line);
    if taken {
        return Err(already(title));
    }
    let lines: Vec<&str> = text.lines().collect();
    let block = retitled(&lines[entry.block.clone()], title);
    std::fs::write(path, splice(&text, &entry.block, &block))
}

/// Copies the request `at` names to just after it, as `<title> copy`. Returns the title of the
/// copy.
///
/// # Errors
/// When the file cannot be read or written, or has no such request.
pub fn duplicate(path: &Path, at: At<'_>) -> io::Result<String> {
    let text = std::fs::read_to_string(path)?;
    let document = parse(&text);
    let entry = locate(&document, at)?;
    let title = unique_title(&document, &format!("{} copy", title_of(entry)));
    let lines: Vec<&str> = text.lines().collect();
    let block = &lines[entry.block.clone()];
    let both = format!("{}\n{}", block_text(block), retitled(block, &title));
    std::fs::write(path, splice(&text, &entry.block, &both))?;
    Ok(title)
}

/// Moves the request `at` names from the file at `from` to the end of the file at `to`, which
/// is made when it is not there. A request of the same title there is not replaced: the one that
/// comes takes a number. Returns the title it has now.
///
/// # Errors
/// When a file cannot be read or written, or `from` has no such request. The request is written
/// to its new place before it leaves the old one, so a failure does not lose it.
pub fn move_to(from: &Path, at: At<'_>, to: &Path) -> io::Result<String> {
    let text = std::fs::read_to_string(from)?;
    let document = parse(&text);
    let entry = locate(&document, at)?;
    let title = title_of(entry);
    if from == to {
        return Ok(title);
    }
    let target = read_or_empty(to)?;
    let title = unique_title(&parse(&target), &title);
    let lines: Vec<&str> = text.lines().collect();
    let block = retitled(&lines[entry.block.clone()], &title);
    if let Some(folder) = to.parent() {
        std::fs::create_dir_all(folder)?;
    }
    std::fs::write(to, append(&target, &block))?;
    std::fs::write(from, splice(&text, &entry.block, ""))?;
    Ok(title)
}

/// Gives the collection at `path` the name `name`, which its file is called by. Returns the
/// new place of the file.
///
/// # Errors
/// When another file has the name, or the file cannot be renamed.
pub fn rename_collection(path: &Path, name: &str) -> io::Result<PathBuf> {
    let name = file_name(name);
    let extension = path.extension().map_or_else(
        || "http".to_owned(),
        |ext| ext.to_string_lossy().into_owned(),
    );
    let target = path.with_file_name(format!("{name}.{extension}"));
    if target == path {
        return Ok(target);
    }
    // A name that differs by its case alone is the same file on the systems that ignore case.
    let same_file =
        target.to_string_lossy().to_lowercase() == path.to_string_lossy().to_lowercase();
    if !same_file && target.exists() {
        return Err(already(&name));
    }
    std::fs::rename(path, &target)?;
    Ok(target)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::collection::{FOLDER, list, save};
    use crate::model::Request;

    fn root_with(files: &[(&str, &str)]) -> tempfile::TempDir {
        let root = tempfile::tempdir().unwrap();
        let folder = root.path().join(FOLDER);
        std::fs::create_dir_all(&folder).unwrap();
        for (name, text) in files {
            std::fs::write(folder.join(name), text).unwrap();
        }
        root
    }

    fn titles(root: &tempfile::TempDir, collection: usize) -> Vec<String> {
        list(root.path())[collection]
            .requests
            .iter()
            .map(|saved| saved.label.clone())
            .collect()
    }

    const TWO: &str = "@host = http://h\n\n### one\nGET {{host}}/1\n\n### two\n# @name second\nPOST {{host}}/2\nContent-Type: text/plain\n\nbody\n";

    #[test]
    fn a_request_is_renamed_and_the_rest_of_its_block_stays() {
        let root = root_with(&[("a.http", TWO)]);
        let path = root.path().join(FOLDER).join("a.http");
        rename(&path, At::title("two"), "second one").unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        assert_eq!(
            text,
            "@host = http://h\n\n### one\nGET {{host}}/1\n\n### second one\n# @name second\nPOST {{host}}/2\nContent-Type: text/plain\n\nbody\n"
        );
        let error = rename(&path, At::title("second one"), "one").unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::AlreadyExists);
        let error = rename(&path, At::title("one"), "  ").unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::InvalidInput);
        // Keeping the name is not a clash with itself.
        rename(&path, At::title("one"), "one").unwrap();
    }

    #[test]
    fn a_request_without_a_title_is_found_by_its_line_and_given_one() {
        let root = root_with(&[("a.http", "GET http://x/a\n\n###\nGET http://x/b\n")]);
        let path = root.path().join(FOLDER).join("a.http");
        let second = list(root.path())[0].requests[1].clone();
        rename(&path, second.at(), "b").unwrap();
        assert_eq!(titles(&root, 0), ["GET http://x/a", "b"]);
        let first = list(root.path())[0].requests[0].clone();
        rename(&path, first.at(), "a").unwrap();
        assert_eq!(titles(&root, 0), ["a", "b"]);
    }

    #[test]
    fn a_request_is_written_over_in_place() {
        let root = root_with(&[(
            "a.http",
            "GET http://x/a

### two
GET http://x/b
",
        )]);
        let path = root.path().join(FOLDER).join("a.http");
        let first = list(root.path())[0].requests[0].clone();
        replace(&path, first.at(), None, &Request::get("http://x/changed")).unwrap();
        replace(
            &path,
            At::title("two"),
            Some("two"),
            &Request::get("http://x/2"),
        )
        .unwrap();
        let urls: Vec<_> = list(root.path())[0]
            .requests
            .iter()
            .map(|saved| saved.request.url.clone())
            .collect();
        assert_eq!(urls, ["http://x/changed", "http://x/2"]);
        let error = replace(&path, At::title("gone"), None, &Request::get("http://x")).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::NotFound);
    }

    #[test]
    fn a_request_is_copied_right_after_itself() {
        let root = root_with(&[("a.http", TWO)]);
        let path = root.path().join(FOLDER).join("a.http");
        assert_eq!(duplicate(&path, At::title("one")).unwrap(), "one copy");
        assert_eq!(duplicate(&path, At::title("one")).unwrap(), "one copy 2");
        assert_eq!(titles(&root, 0), ["one", "one copy 2", "one copy", "two"]);
        let copy = &list(root.path())[0].requests[2];
        assert_eq!(copy.request.url, "{{host}}/1");
    }

    #[test]
    fn a_request_moves_to_another_file_and_keeps_its_directives() {
        let root = root_with(&[("a.http", TWO), ("b.http", "### one\nGET http://x\n")]);
        let (a, b) = (
            root.path().join(FOLDER).join("a.http"),
            root.path().join(FOLDER).join("b.http"),
        );
        let title = move_to(&a, At::title("one"), &b).unwrap();
        assert_eq!(title, "one 2");
        assert_eq!(titles(&root, 0), ["two"]);
        assert_eq!(titles(&root, 1), ["one", "one 2"]);
        let moved = move_to(&a, At::title("two"), &b).unwrap();
        assert_eq!(moved, "two");
        let text = std::fs::read_to_string(&b).unwrap();
        assert!(text.contains("### two\n# @name second\nPOST"), "{text}");
        // The same file is no move.
        assert_eq!(move_to(&b, At::title("one"), &b).unwrap(), "one");
        assert!(move_to(&a, At::title("gone"), &b).is_err());
    }

    #[test]
    fn collections_are_renamed_unless_the_name_is_taken() {
        let root = root_with(&[("a.http", TWO), ("b.http", TWO)]);
        let folder = root.path().join(FOLDER);
        let error = rename_collection(&folder.join("a.http"), "b").unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::AlreadyExists);
        let moved = rename_collection(&folder.join("a.http"), "Users/v2").unwrap();
        assert_eq!(moved, folder.join("Users-v2.http"));
        assert!(moved.is_file());
        assert_eq!(rename_collection(&moved, "Users-v2").unwrap(), moved);
        let cased = rename_collection(&moved, "USERS-V2").unwrap();
        assert!(cased.is_file());
    }

    #[test]
    fn files_with_windows_line_breaks_keep_them() {
        let root = root_with(&[(
            "a.http",
            "### one\r\nGET http://x/1\r\n\r\n### two\r\nGET http://x/2\r\n",
        )]);
        let path = root.path().join(FOLDER).join("a.http");
        rename(&path, At::title("one"), "first").unwrap();
        duplicate(&path, At::title("two")).unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains("\r\n"), "{text:?}");
        assert!(!text.replace("\r\n", "").contains('\n'), "{text:?}");
        let mut request = Request::get("http://x/3");
        request.set_header("A", "b");
        save(root.path(), "a", "three", &request).unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(!text.replace("\r\n", "").contains('\n'), "{text:?}");
    }
}
