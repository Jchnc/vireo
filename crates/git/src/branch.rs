//! Listing branches and switching between them.

use std::ffi::OsString;

use crate::cli::{not_an_option, run, run_checked};
use crate::error::GitError;
use crate::repository::Repository;

/// Field separator of the `for-each-ref` format: it cannot occur in a ref name or a subject line.
const SEPARATOR: char = '\x1f';

/// `for-each-ref` fields, in the order [`Branch`] reads them.
const FORMAT: &str = "%(HEAD)%1f%(refname)%1f%(refname:short)%1f%(upstream:short)%1f\
                      %(upstream:track,nobracket)%1f%(objectname:short)%1f\
                      %(committerdate:relative)%1f%(contents:subject)";

/// Where a branch lives.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BranchKind {
    /// A branch of this repository, in `refs/heads`.
    Local,
    /// A branch of a remote as last fetched, in `refs/remotes`.
    Remote,
}

/// A branch and the commit it points at.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Branch {
    /// Short name: `main` for a local branch, `origin/main` for a remote one.
    pub name: String,
    /// Local or remote.
    pub kind: BranchKind,
    /// The branch `HEAD` is on.
    pub current: bool,
    /// Short name of the remote branch this one tracks, such as `origin/main`.
    pub upstream: Option<String>,
    /// Commits this branch has that its upstream lacks.
    pub ahead: usize,
    /// Commits its upstream has that this branch lacks.
    pub behind: usize,
    /// Abbreviated id of the commit at its tip.
    pub id: String,
    /// First line of the tip commit's message.
    pub subject: String,
    /// When the tip was committed, as git words it: `3 days ago`.
    pub date: String,
}

impl Branch {
    /// For a remote branch, the name its local branch would get: `feature` for `origin/feature`.
    #[must_use]
    pub fn local_name(&self) -> &str {
        match self.kind {
            BranchKind::Local => &self.name,
            BranchKind::Remote => self
                .name
                .split_once('/')
                .map_or(&self.name, |(_, rest)| rest),
        }
    }
}

impl Repository {
    /// Every local and remote-tracking branch, most recently committed first. A remote's `HEAD`
    /// alias is left out.
    ///
    /// # Errors
    /// Fails when git cannot run or cannot read the references.
    pub fn branches(&self) -> Result<Vec<Branch>, GitError> {
        let format = format!("--format={FORMAT}");
        let out = run_checked(
            self.target(),
            &[
                "for-each-ref",
                "--sort=-committerdate",
                &format,
                "refs/heads",
                "refs/remotes",
            ],
            None,
            true,
        )?;
        Ok(parse_branches(&String::from_utf8_lossy(&out.stdout)))
    }

    /// Switches to the local branch `name`.
    ///
    /// # Errors
    /// Fails when the branch does not exist or local changes would be overwritten; git's message
    /// says which.
    pub fn switch_branch(&self, name: &str) -> Result<(), GitError> {
        check_branch_name(self, name)?;
        run_checked(self.target(), &["switch", name], None, false).map(drop)
    }

    /// Creates the branch `name`, from `start` (a branch, tag or commit) or from `HEAD`, and
    /// switches to it. A remote-tracking `start` makes the new branch track it.
    ///
    /// # Errors
    /// [`GitError::InvalidBranchName`] for a name git rejects, or git's own failure: the branch
    /// exists, `start` is unknown, local changes would be overwritten.
    pub fn create_branch(&self, name: &str, start: Option<&str>) -> Result<(), GitError> {
        check_branch_name(self, name)?;
        let mut args: Vec<OsString> = ["switch", "-c", name].map(OsString::from).into();
        if let Some(start) = start {
            args.push(not_an_option(start)?.into());
        }
        run_checked(self.target(), &args, None, false).map(drop)
    }

    /// Switches to the local branch for the remote branch `remote_branch` (`origin/feature`),
    /// creating it to track the remote one when it does not exist yet.
    ///
    /// # Errors
    /// Fails when the remote branch is unknown or local changes would be overwritten.
    pub fn switch_remote_branch(&self, remote_branch: &str) -> Result<(), GitError> {
        not_an_option(remote_branch)?;
        let local = remote_branch
            .split_once('/')
            .map_or(remote_branch, |(_, rest)| rest);
        let exists = run(
            self.target(),
            &[
                "rev-parse",
                "--verify",
                "--quiet",
                &format!("refs/heads/{local}"),
            ],
            None,
            true,
        )?
        .success;
        if exists {
            self.switch_branch(local)
        } else {
            run_checked(
                self.target(),
                &["switch", "--track", remote_branch],
                None,
                false,
            )
            .map(drop)
        }
    }
}

/// Rejects names git would not take, so a leading `-` never reaches it as an option.
pub(crate) fn check_branch_name(repo: &Repository, name: &str) -> Result<(), GitError> {
    let valid = !name.trim().is_empty()
        && !name.starts_with('-')
        && run(
            repo.target(),
            &["check-ref-format", "--branch", name],
            None,
            true,
        )?
        .success;
    if valid {
        Ok(())
    } else {
        Err(GitError::InvalidBranchName(name.to_owned()))
    }
}

/// Parses the output of `for-each-ref` with [`FORMAT`], one branch per line.
fn parse_branches(text: &str) -> Vec<Branch> {
    text.lines().filter_map(parse_branch).collect()
}

fn parse_branch(line: &str) -> Option<Branch> {
    let mut fields = line.split(SEPARATOR);
    let head = fields.next()?;
    let refname = fields.next()?;
    let name = fields.next()?;
    let upstream = fields.next()?;
    let track = fields.next()?;
    let id = fields.next()?;
    let date = fields.next()?;
    let subject = fields.next()?;
    let kind = if refname.starts_with("refs/heads/") {
        BranchKind::Local
    } else if refname.starts_with("refs/remotes/") && !refname.ends_with("/HEAD") {
        BranchKind::Remote
    } else {
        return None;
    };
    let (ahead, behind) = parse_track(track);
    Some(Branch {
        name: name.to_owned(),
        kind,
        current: head == "*",
        upstream: (!upstream.is_empty()).then(|| upstream.to_owned()),
        ahead,
        behind,
        id: id.to_owned(),
        subject: subject.to_owned(),
        date: date.to_owned(),
    })
}

/// `(ahead, behind)` from git's `ahead 2, behind 1`, `ahead 2`, `behind 1`, `gone` or empty.
fn parse_track(track: &str) -> (usize, usize) {
    let count = |word: &str| {
        track
            .split(", ")
            .find_map(|part| part.strip_prefix(word)?.trim().parse().ok())
            .unwrap_or(0)
    };
    (count("ahead"), count("behind"))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What `git for-each-ref` printed for a repository with a tracked branch that diverged, a
    /// local-only branch and two remote branches, plus the remote's `HEAD` alias.
    const FIXTURE: &str = "*\u{1f}refs/heads/main\u{1f}main\u{1f}origin/main\u{1f}ahead 2, behind 1\u{1f}a1b2c3d\u{1f}2 hours ago\u{1f}Fix the parser\n \u{1f}refs/heads/wip\u{1f}wip\u{1f}\u{1f}\u{1f}9f8e7d6\u{1f}3 days ago\u{1f}Try: a | b\n \u{1f}refs/remotes/origin/HEAD\u{1f}origin\u{1f}\u{1f}\u{1f}a1b2c3d\u{1f}2 hours ago\u{1f}Fix the parser\n \u{1f}refs/remotes/origin/main\u{1f}origin/main\u{1f}\u{1f}\u{1f}a1b2c3d\u{1f}2 hours ago\u{1f}Fix the parser\n \u{1f}refs/remotes/origin/feature/x\u{1f}origin/feature/x\u{1f}\u{1f}\u{1f}0102030\u{1f}2 weeks ago\u{1f}Add x\n";

    #[test]
    fn real_output_parses_into_branches() {
        let branches = parse_branches(FIXTURE);
        let names: Vec<_> = branches.iter().map(|b| b.name.as_str()).collect();
        assert_eq!(names, ["main", "wip", "origin/main", "origin/feature/x"]);

        let main = &branches[0];
        assert!(main.current);
        assert_eq!(main.kind, BranchKind::Local);
        assert_eq!(main.upstream.as_deref(), Some("origin/main"));
        assert_eq!((main.ahead, main.behind), (2, 1));
        assert_eq!(main.id, "a1b2c3d");
        assert_eq!(main.subject, "Fix the parser");
        assert_eq!(main.date, "2 hours ago");

        let wip = &branches[1];
        assert!(!wip.current);
        assert_eq!(wip.upstream, None);
        assert_eq!(wip.subject, "Try: a | b");

        let remote = &branches[3];
        assert_eq!(remote.kind, BranchKind::Remote);
        assert_eq!(remote.local_name(), "feature/x");
        assert_eq!(branches[0].local_name(), "main");
    }

    #[test]
    fn tracking_summaries_parse() {
        assert_eq!(parse_track("ahead 2, behind 1"), (2, 1));
        assert_eq!(parse_track("ahead 3"), (3, 0));
        assert_eq!(parse_track("behind 4"), (0, 4));
        assert_eq!(parse_track("gone"), (0, 0));
        assert_eq!(parse_track(""), (0, 0));
    }

    #[test]
    fn malformed_lines_are_skipped() {
        assert!(matches!(
            parse_branches("not a ref line\n\n").as_slice(),
            []
        ));
    }
}
