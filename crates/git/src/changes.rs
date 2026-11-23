use std::path::{Path, PathBuf};

use crate::cli;
use crate::error::GitError;
use crate::repository::Repository;

/// What happened to a file, as the source control panel lists it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FileChange {
    /// New to the index, or intent-to-add. Copies count as additions.
    Added,
    /// Content or mode differs.
    Modified,
    /// Removed.
    Deleted,
    /// Moved; `from` is the absolute old path.
    Renamed {
        /// Where the file used to live.
        from: PathBuf,
    },
    /// Not known to Git and not ignored. Only ever in [`Changes::unstaged`].
    Untracked,
    /// File became a symlink or the other way round.
    TypeChange,
}

/// One changed file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Change {
    /// Absolute path.
    pub path: PathBuf,
    /// What changed.
    pub kind: FileChange,
}

/// The working tree split the way a commit box needs it.
///
/// A file modified both in the index and on disk appears in `staged` and in `unstaged`. Every list
/// is sorted by path.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Changes {
    /// Differences between `HEAD` and the index.
    pub staged: Vec<Change>,
    /// Differences between the index and the disk, plus untracked files.
    pub unstaged: Vec<Change>,
    /// Unmerged paths. The kind is `Deleted` when both sides deleted, `Added` when both added and
    /// `Modified` otherwise.
    pub conflicted: Vec<Change>,
}

impl Changes {
    /// `true` when nothing changed at all.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.staged.is_empty() && self.unstaged.is_empty() && self.conflicted.is_empty()
    }
}

impl Repository {
    /// Staged, unstaged and conflicted files, from `git status --porcelain=v2 -z`.
    ///
    /// # Errors
    /// Fails when `git` is missing or the status cannot be computed.
    pub fn changes(&self) -> Result<Changes, GitError> {
        let out = cli::run_checked(
            self.workdir(),
            &["status", "--porcelain=v2", "-z", "--untracked-files=all"],
            None,
            true,
        )?;
        Ok(parse_porcelain_v2(self.workdir(), &out.stdout))
    }
}

/// Parses `git status --porcelain=v2 -z --untracked-files=all`.
///
/// With `-z` entries end in NUL and paths are never quoted, so spaces, newlines and non-ASCII
/// bytes arrive verbatim. Entry shapes (fields split on single spaces, the path is the rest):
/// - `1 XY sub mH mI mW hH hI path` ordinary change;
/// - `2 XY sub mH mI mW hH hI Xscore path` followed by one more NUL-terminated entry holding the
///   original path of a rename or copy;
/// - `u XY sub m1 m2 m3 mW h1 h2 h3 path` unmerged;
/// - `? path` untracked. `! path` (ignored) and `# ...` headers are skipped.
///
/// `X` describes `HEAD` against the index, `Y` the index against the disk, `.` meaning unchanged.
pub(crate) fn parse_porcelain_v2(workdir: &Path, data: &[u8]) -> Changes {
    let mut changes = Changes::default();
    let mut entries = data.split(|b| *b == 0).filter(|e| !e.is_empty());
    while let Some(entry) = entries.next() {
        let mut fields = entry.splitn(2, |b| *b == b' ');
        let (Some(tag), Some(rest)) = (fields.next(), fields.next()) else {
            continue;
        };
        match tag {
            b"1" => {
                let f: Vec<&[u8]> = rest.splitn(8, |b| *b == b' ').collect();
                if let [xy, .., path] = f[..]
                    && f.len() == 8
                {
                    push_pair(&mut changes, workdir, xy, path, None);
                }
            }
            b"2" => {
                let f: Vec<&[u8]> = rest.splitn(9, |b| *b == b' ').collect();
                let from = entries.next();
                if let [xy, .., path] = f[..]
                    && f.len() == 9
                {
                    push_pair(&mut changes, workdir, xy, path, from);
                }
            }
            b"u" => {
                let f: Vec<&[u8]> = rest.splitn(10, |b| *b == b' ').collect();
                if let [xy, .., path] = f[..]
                    && f.len() == 10
                {
                    let kind = match xy {
                        b"DD" => FileChange::Deleted,
                        b"AA" => FileChange::Added,
                        _ => FileChange::Modified,
                    };
                    changes.conflicted.push(Change {
                        path: absolute(workdir, path),
                        kind,
                    });
                }
            }
            b"?" => changes.unstaged.push(Change {
                path: absolute(workdir, rest),
                kind: FileChange::Untracked,
            }),
            _ => {}
        }
    }
    for list in [
        &mut changes.staged,
        &mut changes.unstaged,
        &mut changes.conflicted,
    ] {
        list.sort_by(|a, b| a.path.cmp(&b.path));
    }
    changes
}

/// Files an ordinary or renamed entry under the staged and/or unstaged lists by its `XY` code.
fn push_pair(changes: &mut Changes, workdir: &Path, xy: &[u8], path: &[u8], from: Option<&[u8]>) {
    let [x, y] = *xy else { return };
    let path = absolute(workdir, path);
    let from = from.map(|f| absolute(workdir, f));
    if let Some(kind) = kind_of(x, from.as_ref()) {
        changes.staged.push(Change {
            path: path.clone(),
            kind,
        });
    }
    if let Some(kind) = kind_of(y, from.as_ref()) {
        changes.unstaged.push(Change { path, kind });
    }
}

fn kind_of(code: u8, from: Option<&PathBuf>) -> Option<FileChange> {
    Some(match code {
        b'M' => FileChange::Modified,
        b'T' => FileChange::TypeChange,
        b'A' | b'C' => FileChange::Added,
        b'D' => FileChange::Deleted,
        b'R' => match from {
            Some(from) => FileChange::Renamed { from: from.clone() },
            None => FileChange::Modified,
        },
        _ => return None,
    })
}

/// Git reports `/`-separated paths from the repository root, whatever the platform.
fn absolute(workdir: &Path, rela: &[u8]) -> PathBuf {
    let mut path = workdir.to_path_buf();
    path.extend(path_from_bytes(rela).split('/'));
    path
}

fn path_from_bytes(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

#[cfg(test)]
mod tests {
    #![allow(clippy::assert_is_empty)]

    use super::*;

    fn parse(data: &[u8]) -> Changes {
        parse_porcelain_v2(Path::new("/w"), data)
    }

    fn at(rela: &str) -> PathBuf {
        let mut p = PathBuf::from("/w");
        p.extend(rela.split('/'));
        p
    }

    #[test]
    fn splits_both_sides_and_keeps_spaces() {
        let c =
            parse(b"1 MM N... 100644 100644 100644 a b dir/x y.txt\0? new file.txt\0! ignored\0");
        assert_eq!(c.staged.len(), 1);
        assert_eq!(c.staged[0].path, at("dir/x y.txt"));
        assert_eq!(c.staged[0].kind, FileChange::Modified);
        assert_eq!(c.unstaged.len(), 2);
        assert_eq!(c.unstaged[0].path, at("dir/x y.txt"));
        assert_eq!(c.unstaged[1].kind, FileChange::Untracked);
        assert!(c.conflicted.is_empty());
    }

    #[test]
    fn rename_consumes_the_following_original_path() {
        let c = parse(b"2 R. N... 100644 100644 100644 a b R100 new name\0old name\0? z\0");
        assert_eq!(
            c.staged,
            vec![Change {
                path: at("new name"),
                kind: FileChange::Renamed {
                    from: at("old name")
                }
            }]
        );
        assert_eq!(c.unstaged.len(), 1, "the original path is not an entry");
    }

    #[test]
    fn unmerged_entries_are_conflicts() {
        let c = parse(b"u UU N... 1 2 3 4 a b c both.txt\0u DD N... 1 2 3 4 a b c gone.txt\0");
        assert_eq!(c.conflicted.len(), 2);
        assert_eq!(c.conflicted[0].kind, FileChange::Modified);
        assert_eq!(c.conflicted[1].kind, FileChange::Deleted);
        assert!(c.staged.is_empty() && c.unstaged.is_empty());
    }

    #[test]
    fn malformed_entries_are_ignored() {
        assert!(parse(b"1 M short\0garbage\0\0").is_empty());
    }
}
