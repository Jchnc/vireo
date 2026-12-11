//! One commit in full: who made it and when, what it says, and the files it changed.

use crate::changes::Change;
use crate::cli::{not_an_option, run_checked};
use crate::error::GitError;
use crate::repository::Repository;
use crate::stash::parse_name_status;

const SEPARATOR: char = '\x1f';
/// Fields of the commit, with the message last since it may take lines.
const FORMAT: &str =
    "--format=%H%x1f%P%x1f%an%x1f%ae%x1f%at%x1f%ad%x1f%cn%x1f%ce%x1f%ct%x1f%cd%x1f%B";

/// Someone who acted on a commit, and when.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Person {
    /// Their name.
    pub name: String,
    /// Their email address, without the angle brackets.
    pub email: String,
    /// When it happened, in seconds since the Unix epoch.
    pub time: i64,
    /// The same moment as `2024-05-17 14:03` in the local time zone.
    pub date: String,
}

/// A commit with its whole message and its changes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommitInfo {
    /// Full object id.
    pub id: String,
    /// Full ids of the parents, the first being the one merged into.
    pub parents: Vec<String>,
    /// Who wrote the change.
    pub author: Person,
    /// Who recorded it, which differs after a rebase or a cherry-pick.
    pub committer: Person,
    /// The whole message, trimmed.
    pub message: String,
    /// The files it changed against its first parent, sorted by path; for a root commit, every
    /// file it has.
    pub files: Vec<Change>,
}

impl CommitInfo {
    /// Whether it has more than one parent.
    #[must_use]
    pub fn is_merge(&self) -> bool {
        self.parents.len() > 1
    }
}

impl Repository {
    /// The commit `id` with the files it changed.
    ///
    /// # Errors
    /// Fails when the commit does not exist or git cannot run.
    pub fn commit_info(&self, id: &str) -> Result<CommitInfo, GitError> {
        not_an_option(id)?;
        let shown = run_checked(
            self.target(),
            &[
                "show",
                "--no-patch",
                "--no-color",
                "--date=format-local:%Y-%m-%d %H:%M",
                FORMAT,
                &format!("{id}^{{commit}}"),
            ],
            None,
            true,
        )?;
        let mut info = parse_info(&String::from_utf8_lossy(&shown.stdout))
            .ok_or_else(|| GitError::Backend(format!("git did not describe the commit {id}")))?;
        let mut args = vec![
            "diff-tree",
            "-r",
            "-M",
            "--name-status",
            "-z",
            "--no-commit-id",
        ];
        let commit = info.id.clone();
        match info.parents.first() {
            Some(parent) => args.push(parent),
            None => args.push("--root"),
        }
        args.push(&commit);
        let out = run_checked(self.target(), &args, None, true)?;
        info.files = parse_name_status(self.workdir(), &out.stdout);
        info.files.sort_by(|a, b| a.path.cmp(&b.path));
        Ok(info)
    }

    /// The files that differ between the commit `id` and the working tree, as the working tree
    /// stands against the commit: `Added` for a file the commit does not have. Files git does
    /// not know are left out.
    ///
    /// # Errors
    /// Fails when the commit does not exist or git cannot run.
    pub fn changes_since(&self, id: &str) -> Result<Vec<Change>, GitError> {
        not_an_option(id)?;
        let out = run_checked(
            self.target(),
            &[
                "diff",
                "--name-status",
                "-z",
                "-M",
                "--no-color",
                "--no-ext-diff",
                &format!("{id}^{{commit}}"),
            ],
            None,
            true,
        )?;
        let mut files = parse_name_status(self.workdir(), &out.stdout);
        files.sort_by(|a, b| a.path.cmp(&b.path));
        Ok(files)
    }
}

/// Parses `git show --no-patch` output made with [`FORMAT`]; the files are left for the caller.
fn parse_info(text: &str) -> Option<CommitInfo> {
    let mut fields = text.splitn(11, SEPARATOR);
    let id = fields.next()?.trim();
    let parents = fields.next()?;
    let mut person = || -> Option<Person> {
        let (name, email, time, date) = (
            fields.next()?,
            fields.next()?,
            fields.next()?,
            fields.next()?,
        );
        Some(Person {
            name: name.to_owned(),
            email: email.to_owned(),
            time: time.trim().parse().unwrap_or(0),
            date: date.to_owned(),
        })
    };
    let (author, committer) = (person()?, person()?);
    let message = fields.next()?;
    Some(CommitInfo {
        id: id.to_owned(),
        parents: parents.split_whitespace().map(str::to_owned).collect(),
        author,
        committer,
        message: message.trim().to_owned(),
        files: Vec::new(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_commit_parses_with_its_message_in_lines() {
        let text = "aaaa\u{1f}bbbb cccc\u{1f}Ada Lovelace\u{1f}ada@example.com\u{1f}1700000000\u{1f}2023-11-14 22:13\u{1f}Grace Hopper\u{1f}grace@example.com\u{1f}1700000500\u{1f}2023-11-14 22:21\u{1f}Merge: x | y\n\nThe body\nof the message.\n\n";
        let info = parse_info(text).expect("a commit");
        assert_eq!(info.id, "aaaa");
        assert_eq!(info.parents, ["bbbb", "cccc"]);
        assert!(info.is_merge());
        assert_eq!(info.author.name, "Ada Lovelace");
        assert_eq!(info.author.email, "ada@example.com");
        assert_eq!(info.author.time, 1_700_000_000);
        assert_eq!(info.author.date, "2023-11-14 22:13");
        assert_eq!(info.committer.date, "2023-11-14 22:21");
        assert_eq!(info.committer.name, "Grace Hopper");
        assert_eq!(info.committer.time, 1_700_000_500);
        assert_eq!(info.message, "Merge: x | y\n\nThe body\nof the message.");
    }

    #[test]
    fn nothing_parses_from_nothing() {
        assert_eq!(parse_info(""), None);
        assert_eq!(parse_info("fatal: bad object"), None);
    }
}
