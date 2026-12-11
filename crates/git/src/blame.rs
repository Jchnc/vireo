//! Who last changed each line of a file, from `git blame --porcelain`.

use std::collections::HashMap;
use std::path::Path;

use crate::cli::{not_an_option, run_checked};
use crate::error::GitError;
use crate::repository::Repository;

/// A commit that last touched some lines of a file.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct BlameCommit {
    /// Full object id; all zeros for changes that are not committed yet.
    pub id: String,
    /// Name of the author.
    pub author: String,
    /// Email address of the author, without the angle brackets.
    pub email: String,
    /// When it was authored, in seconds since the Unix epoch.
    pub time: i64,
    /// First line of the message.
    pub summary: String,
    /// The file's path at this commit, `/`-separated.
    pub path: String,
    /// The file's path in the commit's parent, when the commit has one that holds the file.
    pub previous_path: Option<String>,
    /// Whether the author is the user git is configured for.
    pub by_user: bool,
}

impl BlameCommit {
    /// `true` for the stand-in git uses for lines that are not committed yet.
    #[must_use]
    pub fn is_uncommitted(&self) -> bool {
        !self.id.is_empty() && self.id.bytes().all(|b| b == b'0')
    }

    /// The abbreviated object id.
    #[must_use]
    pub fn short_id(&self) -> &str {
        &self.id[..self.id.len().min(7)]
    }
}

/// The commit behind every line of a file.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Blame {
    /// The distinct commits, in order of first appearance.
    pub commits: Vec<BlameCommit>,
    /// For each line, 0-based, the index of its commit in `commits`.
    pub lines: Vec<u32>,
}

impl Blame {
    /// The commit of 0-based line `row`.
    #[must_use]
    pub fn commit_of(&self, row: usize) -> Option<&BlameCommit> {
        self.commits.get(*self.lines.get(row)? as usize)
    }
}

/// What `git show` says about a commit.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommitDetails {
    /// The whole message, trimmed.
    pub message: String,
    /// When it was authored, as `2024-05-17 14:03` in the local time zone.
    pub date: String,
}

impl Repository {
    /// Blames `path` as it is on disk, or as `contents` when given, which is how unsaved text is
    /// told apart from committed lines. `contents` must use the line endings the file has.
    ///
    /// # Errors
    /// Fails when the path lies outside the working tree, git does not know the file or git cannot
    /// run.
    pub fn blame(&self, path: &Path, contents: Option<&[u8]>) -> Result<Blame, GitError> {
        let rela = self.pathspec_of(path)?;
        // A converter the repository names would run, and the lines of the converted text are not
        // the lines of the file the editor shows.
        let mut args = vec!["blame", "--porcelain", "--no-textconv"];
        if contents.is_some() {
            args.extend(["--contents", "-"]);
        }
        args.extend(["--", &rela]);
        let out = run_checked(self.target(), &args, contents, true)?;
        let mut blame = parse_porcelain(&out.stdout);
        if let Some(email) = self.user_email() {
            for commit in &mut blame.commits {
                commit.by_user =
                    commit.is_uncommitted() || commit.email.eq_ignore_ascii_case(&email);
            }
        }
        Ok(blame)
    }

    /// The message and date of commit `id`.
    ///
    /// # Errors
    /// Fails when the commit does not exist or git cannot run.
    pub fn commit_details(&self, id: &str) -> Result<CommitDetails, GitError> {
        not_an_option(id)?;
        let out = run_checked(
            self.target(),
            &[
                "show",
                "--no-patch",
                "--no-color",
                "--date=format-local:%Y-%m-%d %H:%M",
                "--format=%ad%x00%B",
                id,
            ],
            None,
            true,
        )?;
        let text = String::from_utf8_lossy(&out.stdout);
        let (date, message) = text.split_once('\0').unwrap_or(("", &text));
        Ok(CommitDetails {
            message: message.trim().to_owned(),
            date: date.trim().to_owned(),
        })
    }

    /// The commit `HEAD` points at, `None` before the first commit.
    #[must_use]
    pub fn head_id(&self) -> Option<String> {
        let Some(inner) = self.local() else {
            return self.remote_head_id();
        };
        Some(inner.head_id().ok()?.to_string())
    }

    fn user_email(&self) -> Option<String> {
        let Some(inner) = self.local() else {
            return self.remote_user_email();
        };
        let config = inner.config_snapshot();
        Some(config.string("user.email")?.to_string())
    }
}

/// Parses `git blame --porcelain`. Each run of lines starts with `<id> <old line> <new line>`, and
/// the first run of a commit goes on to describe it in `key value` lines; the text of every line
/// follows, after a tab.
pub(crate) fn parse_porcelain(data: &[u8]) -> Blame {
    let mut blame = Blame::default();
    let mut index_of: HashMap<String, u32> = HashMap::new();
    let mut current: Option<usize> = None;
    let mut final_line = 0_usize;
    for raw in data.split(|b| *b == b'\n') {
        if raw.first() == Some(&b'\t') {
            if let Some(commit) = current
                && final_line > 0
            {
                // The index is within `u32` for any file git can blame.
                blame
                    .lines
                    .resize(final_line, u32::try_from(commit).unwrap_or(u32::MAX));
            }
            continue;
        }
        let line = String::from_utf8_lossy(raw);
        if let Some((id, line_no)) = header(&line) {
            let next = blame.commits.len();
            let slot = *index_of.entry(id.to_owned()).or_insert_with(|| {
                blame.commits.push(BlameCommit {
                    id: id.to_owned(),
                    ..BlameCommit::default()
                });
                u32::try_from(next).unwrap_or(u32::MAX)
            });
            current = Some(slot as usize);
            final_line = line_no;
        } else if let (Some(commit), Some((key, value))) = (current, line.split_once(' ')) {
            describe(&mut blame.commits[commit], key, value);
        }
    }
    blame
}

/// `(id, final line)` of a `<id> <old line> <new line> [<count>]` header.
fn header(line: &str) -> Option<(&str, usize)> {
    let mut parts = line.split(' ');
    let id = parts.next()?;
    if id.len() < 40 || !id.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let _original: usize = parts.next()?.parse().ok()?;
    let new = parts.next()?.parse().ok()?;
    Some((id, new))
}

fn describe(commit: &mut BlameCommit, key: &str, value: &str) {
    match key {
        "author" => value.clone_into(&mut commit.author),
        "author-mail" => {
            value
                .trim_start_matches('<')
                .trim_end_matches('>')
                .clone_into(&mut commit.email);
        }
        "author-time" => commit.time = value.parse().unwrap_or(0),
        "summary" => value.clone_into(&mut commit.summary),
        "filename" => value.clone_into(&mut commit.path),
        // `previous <id> <path>`: the path may hold spaces, the id never does.
        "previous" => {
            commit.previous_path = value.split_once(' ').map(|(_, path)| path.to_owned());
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const A: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
    const B: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
    const ZERO: &str = "0000000000000000000000000000000000000000";

    /// What git prints for a three-line file whose middle line came from a later commit and
    /// whose last line is not committed.
    fn fixture() -> String {
        format!(
            "{A} 1 1 1\nauthor Ada Lovelace\nauthor-mail <ada@example.com>\nauthor-time 1700000000\n\
             author-tz +0100\ncommitter Ada Lovelace\ncommitter-mail <ada@example.com>\n\
             committer-time 1700000000\ncommitter-tz +0100\nsummary Add the file\nboundary\n\
             filename dir/a b.txt\n\tfirst\n\
             {B} 2 2 1\nauthor Grace Hopper\nauthor-mail <grace@example.com>\nauthor-time 1700100000\n\
             author-tz -0500\nsummary Tweak: the middle\nprevious {A} dir/old name.txt\n\
             filename dir/a b.txt\n\tsecond\t with a tab\n\
             {ZERO} 3 3 1\nauthor Not Committed Yet\nauthor-mail <not.committed.yet>\n\
             author-time 1700200000\nsummary Version of dir/a b.txt from dir/a b.txt\n\
             filename dir/a b.txt\n\tthird\n"
        )
    }

    #[test]
    fn lines_point_at_the_commits_that_changed_them() {
        let blame = parse_porcelain(fixture().as_bytes());
        assert_eq!(blame.commits.len(), 3);
        assert_eq!(blame.lines, [0, 1, 2]);

        let first = blame.commit_of(0).expect("line 0");
        assert_eq!(first.id, A);
        assert_eq!(first.short_id(), "aaaaaaa");
        assert_eq!(first.author, "Ada Lovelace");
        assert_eq!(first.email, "ada@example.com");
        assert_eq!(first.time, 1_700_000_000);
        assert_eq!(first.summary, "Add the file");
        assert_eq!(first.path, "dir/a b.txt");
        assert_eq!(first.previous_path, None);
        assert!(!first.is_uncommitted());

        let second = blame.commit_of(1).expect("line 1");
        assert_eq!(second.summary, "Tweak: the middle");
        assert_eq!(second.previous_path.as_deref(), Some("dir/old name.txt"));

        assert!(blame.commit_of(2).expect("line 2").is_uncommitted());
        assert!(blame.commit_of(3).is_none());
    }

    #[test]
    fn later_runs_of_a_commit_reuse_its_description() {
        let text = format!(
            "{A} 1 1 2\nauthor Ada\nauthor-mail <a@x>\nauthor-time 5\nsummary S\nfilename f\n\tone\n\
             {A} 2 2\n\ttwo\n{B} 1 3 1\nauthor Bo\nauthor-mail <b@x>\nauthor-time 6\nsummary T\n\
             filename f\n\tthree\n{A} 3 4 1\n\tfour\n"
        );
        let blame = parse_porcelain(text.as_bytes());
        assert_eq!(blame.commits.len(), 2);
        assert_eq!(blame.lines, [0, 0, 1, 0]);
        assert_eq!(blame.commit_of(3).expect("line 3").summary, "S");
    }

    #[test]
    fn text_that_looks_like_a_header_is_not_one() {
        let text = format!(
            "{A} 1 1 1\nauthor Ada\nsummary S\nfilename f\n\t{B} 7 7 7\n{A} 2 2 1\n\t{A} 9 9\n"
        );
        let blame = parse_porcelain(text.as_bytes());
        assert_eq!(blame.commits.len(), 1);
        assert_eq!(blame.lines, [0, 0]);
    }

    #[test]
    fn nothing_parses_from_nothing() {
        assert_eq!(parse_porcelain(b""), Blame::default());
        assert_eq!(
            parse_porcelain(b"fatal: not a git repository\n"),
            Blame::default()
        );
    }
}
