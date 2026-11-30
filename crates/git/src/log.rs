//! The newest commits of the checked out branch, and the tags: what a release script reads.

use crate::cli::run_checked;
use crate::error::GitError;
use crate::repository::Repository;

const SEPARATOR: char = '\x1f';
const FORMAT: &str = "--format=%H%x1f%h%x1f%an%x1f%at%x1f%s";

/// One commit of [`Repository::log`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LogCommit {
    /// Full object id.
    pub id: String,
    /// Abbreviated object id.
    pub short_id: String,
    /// Name of the author.
    pub author: String,
    /// When it was authored, in seconds since the Unix epoch.
    pub time: i64,
    /// First line of the message.
    pub subject: String,
}

impl Repository {
    /// The newest `limit` commits that `HEAD` reaches, newest first; with `since`, only those
    /// that `since` (a tag, branch or commit) does not reach, as `git log since..HEAD`. Empty
    /// for a repository without commits.
    ///
    /// # Errors
    /// Fails when git cannot run, or does not know `since`.
    pub fn log(&self, limit: usize, since: Option<&str>) -> Result<Vec<LogCommit>, GitError> {
        if !self.has_head() {
            return Ok(Vec::new());
        }
        let count = format!("--max-count={limit}");
        let mut args = vec!["log", "--no-color", FORMAT, &count];
        let range;
        if let Some(since) = since {
            // A name that starts with a dash would be read as an option.
            if since.starts_with('-') || since.is_empty() {
                return Err(GitError::Command {
                    args: "log".to_owned(),
                    message: format!("`{since}` is not a tag, branch or commit"),
                });
            }
            range = format!("{since}..HEAD");
            args.push(&range);
        }
        let out = run_checked(self.target(), &args, None, true)?;
        Ok(parse_log(&String::from_utf8_lossy(&out.stdout)))
    }

    /// The names of the newest `limit` tags, newest first.
    ///
    /// # Errors
    /// Fails when git cannot run.
    pub fn tags(&self, limit: usize) -> Result<Vec<String>, GitError> {
        let out = run_checked(
            self.target(),
            // The last key sorts first; tags made in one second are told apart by their names.
            &[
                "tag",
                "--sort=-version:refname",
                "--sort=-creatordate",
                "--list",
            ],
            None,
            true,
        )?;
        Ok(String::from_utf8_lossy(&out.stdout)
            .lines()
            .map(str::trim)
            .filter(|tag| !tag.is_empty())
            .take(limit)
            .map(str::to_owned)
            .collect())
    }
}

fn parse_log(text: &str) -> Vec<LogCommit> {
    text.lines()
        .filter_map(|line| {
            let mut fields = line.split(SEPARATOR);
            Some(LogCommit {
                id: fields.next()?.to_owned(),
                short_id: fields.next()?.to_owned(),
                author: fields.next()?.to_owned(),
                time: fields.next()?.parse().ok()?,
                subject: fields.next()?.to_owned(),
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use crate::sandbox::Sandbox;

    fn tagged() -> Option<Sandbox> {
        let sb = Sandbox::new(true)?;
        sb.commit_as(&[("a.txt", "1\n")], "First");
        sb.git(&["tag", "v0.1.0"]);
        sb.commit_as(&[("a.txt", "2\n")], "Second: edit");
        sb.git(&["tag", "-a", "v0.2.0", "-m", "Release"]);
        sb.commit_as(&[("a.txt", "3\n")], "Third");
        Some(sb)
    }

    #[test]
    fn the_log_lists_the_newest_commits_first() {
        let Some(sb) = tagged() else { return };
        let log = sb.repo().log(2, None).expect("log");
        let subjects: Vec<_> = log.iter().map(|commit| commit.subject.as_str()).collect();
        assert_eq!(subjects, ["Third", "Second: edit"]);
        assert_eq!(log[0].author, "Test");
        assert_eq!(log[0].id, sb.git(&["rev-parse", "HEAD"]));
        assert!(log[0].id.starts_with(&log[0].short_id));
        assert!(log[0].time > 1_600_000_000);
    }

    #[test]
    fn since_a_tag_lists_only_what_came_after_it() {
        let Some(sb) = tagged() else { return };
        let repo = sb.repo();
        let after = repo.log(50, Some("v0.2.0")).expect("log");
        assert_eq!(after.len(), 1);
        assert_eq!(after[0].subject, "Third");
        assert!(repo.log(50, Some("no-such-tag")).is_err());
        assert!(repo.log(50, Some("--all")).is_err());
    }

    #[test]
    fn tags_come_newest_first() {
        let Some(sb) = tagged() else { return };
        assert_eq!(sb.repo().tags(10).expect("tags"), ["v0.2.0", "v0.1.0"]);
        assert_eq!(sb.repo().tags(1).expect("tags"), ["v0.2.0"]);
    }

    #[test]
    fn a_repository_without_commits_has_an_empty_log() {
        let Some(sb) = Sandbox::new(true) else { return };
        assert_eq!(sb.repo().log(10, None).expect("log"), []);
        assert_eq!(sb.repo().tags(10).expect("tags"), Vec::<String>::new());
    }
}
