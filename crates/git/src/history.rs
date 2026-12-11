//! The commits that touched a file, and the file's text at any of them.

use std::path::Path;

use crate::cli::{is_object_id, not_an_option, run_checked};
use crate::error::GitError;
use crate::repository::Repository;

/// Starts each commit in the log output. A NUL is the one byte that git never prints from a
/// message, where the other separators can be written into a subject to make a commit of its own.
const RECORD: char = '\0';
const SEPARATOR: char = '\x1f';
const FORMAT: &str = "--format=%x00%H%x1f%h%x1f%an%x1f%ar%x1f%s";

/// A commit that changed a file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileCommit {
    /// Full object id.
    pub id: String,
    /// Abbreviated object id.
    pub short_id: String,
    /// Name of the author.
    pub author: String,
    /// When it was authored, as git words it: `3 days ago`.
    pub date: String,
    /// First line of the message.
    pub subject: String,
    /// The file's path at this commit, relative to the working tree and `/`-separated. Differs
    /// from the file's current path before a rename.
    pub path: String,
    /// The file's path in the commit's first parent: the old name when this commit renamed it.
    pub previous_path: String,
}

impl Repository {
    /// The commits that changed `path`, newest first, following it through renames. At most
    /// `limit` are returned. Empty for a file git does not know.
    ///
    /// # Errors
    /// Fails when the path lies outside the working tree or git cannot run.
    pub fn file_history(&self, path: &Path, limit: usize) -> Result<Vec<FileCommit>, GitError> {
        let rela = self.pathspec_of(path)?;
        let limit = format!("--max-count={limit}");
        let out = run_checked(
            self.target(),
            &[
                // Paths with non-ASCII characters come out as they are, not as octal escapes.
                "-c",
                "core.quotepath=off",
                "log",
                "--follow",
                "--name-status",
                "--no-color",
                FORMAT,
                &limit,
                "--",
                &rela,
            ],
            None,
            true,
        )?;
        Ok(parse_history(&String::from_utf8_lossy(&out.stdout), &rela))
    }

    /// Text of `path` (relative, `/`-separated) at the revision `rev`, such as a commit id or
    /// `<id>^` for its first parent, with CRLF turned into `\n`. `None` when the file did not
    /// exist there, or is binary or not valid UTF-8.
    ///
    /// # Errors
    /// Fails when git cannot run.
    pub fn revision_text(&self, rev: &str, path: &str) -> Result<Option<String>, GitError> {
        not_an_option(rev)?;
        self.object_text(format!("{rev}:{path}").into())
    }
}

/// Parses `git log --follow --name-status` output made with [`FORMAT`]. `requested` is the path
/// asked for, the file's path at the newest commit; each rename moves it back to the old name.
fn parse_history(text: &str, requested: &str) -> Vec<FileCommit> {
    let mut commits = Vec::new();
    let mut current = requested.to_owned();
    for record in text
        .split(RECORD)
        .filter(|record| !record.trim().is_empty())
    {
        let mut lines = record.lines();
        let mut fields = lines.next().unwrap_or_default().split(SEPARATOR);
        let (Some(id), Some(short_id), Some(author), Some(date), Some(subject)) = (
            fields.next(),
            fields.next(),
            fields.next(),
            fields.next(),
            fields.next(),
        ) else {
            continue;
        };
        // Given to git again as part of a revision, from text a subject can imitate.
        if !is_object_id(id) {
            continue;
        }
        // A merge lists no files: the path is the one the commits above it left us with.
        let (path, previous_path) = lines
            .find_map(parse_status)
            .unwrap_or_else(|| (current.clone(), current.clone()));
        current.clone_from(&previous_path);
        commits.push(FileCommit {
            id: id.to_owned(),
            short_id: short_id.to_owned(),
            author: author.to_owned(),
            date: date.to_owned(),
            subject: subject.to_owned(),
            path,
            previous_path,
        });
    }
    commits
}

/// `(path, previous path)` from a `--name-status` line: `M\tpath` or `R100\told\tnew`.
fn parse_status(line: &str) -> Option<(String, String)> {
    let mut parts = line.split('\t');
    let status = parts.next()?;
    let first = parts.next()?;
    match (status.chars().next()?, parts.next()) {
        ('R' | 'C', Some(new)) => Some((new.to_owned(), first.to_owned())),
        ('A' | 'M' | 'D' | 'T', None) => Some((first.to_owned(), first.to_owned())),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Real `git log --follow --name-status` output: an edit, a rename, and the creation under
    /// the old name.
    const FIXTURE: &str = "\u{0}3e1f6a0c9d8b7a6958473625140f3e2d1c0b9a87\u{1f}3e1f6a0\u{1f}Ada Lovelace\u{1f}2 hours ago\u{1f}Tidy the greeting\n\nM\tdocs/new name.txt\n\u{0}9d8c7b6a5f4e3d2c1b0a99887766554433221100\u{1f}9d8c7b6\u{1f}Grace Hopper\u{1f}3 days ago\u{1f}Rename: docs | notes\n\nR096\tnotes/old.txt\tdocs/new name.txt\n\u{0}0011223344556677889900aabbccddeeff001122\u{1f}0011223\u{1f}Ada Lovelace\u{1f}2 weeks ago\u{1f}Add the notes\n\nA\tnotes/old.txt\n";

    #[test]
    fn renames_move_the_path_back_through_history() {
        let commits = parse_history(FIXTURE, "docs/new name.txt");
        assert_eq!(commits.len(), 3);

        let edit = &commits[0];
        assert_eq!(edit.short_id, "3e1f6a0");
        assert_eq!(edit.author, "Ada Lovelace");
        assert_eq!(edit.date, "2 hours ago");
        assert_eq!(edit.subject, "Tidy the greeting");
        assert_eq!(edit.path, "docs/new name.txt");
        assert_eq!(edit.previous_path, "docs/new name.txt");

        let rename = &commits[1];
        assert_eq!(rename.subject, "Rename: docs | notes");
        assert_eq!(rename.path, "docs/new name.txt");
        assert_eq!(rename.previous_path, "notes/old.txt");

        let creation = &commits[2];
        assert_eq!(creation.path, "notes/old.txt");
        assert_eq!(creation.previous_path, "notes/old.txt");
    }

    #[test]
    fn a_merge_without_files_keeps_the_current_path() {
        let text = "\u{0}aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa\u{1f}a\u{1f}X\u{1f}now\u{1f}Merge branch 'x'\n\n\u{0}bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb\u{1f}b\u{1f}X\u{1f}now\u{1f}Edit\n\nM\tf.txt\n";
        let commits = parse_history(text, "f.txt");
        assert_eq!(commits.len(), 2);
        assert_eq!(commits[0].path, "f.txt");
        assert_eq!(commits[1].path, "f.txt");
    }

    #[test]
    fn a_record_whose_id_is_not_an_object_id_is_not_a_commit() {
        let text = "\u{0}--output=/tmp/x\u{1f}x\u{1f}Eve\u{1f}now\u{1f}Edit\n\nM\tf.txt\n";
        assert_eq!(parse_history(text, "f.txt"), []);
    }

    #[test]
    fn nothing_parses_from_nothing() {
        assert_eq!(parse_history("", "a"), []);
    }
}
