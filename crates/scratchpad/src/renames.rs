//! Where files went when Vireo renamed or moved them, so that a reference to a file that was
//! renamed finds it where it is now.
//!
//! The log is kept with the user's own files, since renames are the user's doing on this
//! computer and not a project's. It is short: it forgets the oldest of its entries.

use std::path::{Component, Path, PathBuf};

use serde::{Deserialize, Serialize};

/// How many renames are remembered.
const LIMIT: usize = 1000;
/// How many renames one path is followed through, which ends a loop of them.
const STEPS: usize = 16;

/// One rename: a file, or a folder and with it everything inside, went from one path to
/// another.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct Move {
    from: String,
    to: String,
}

/// The renames Vireo did, oldest first.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RenameLog {
    moves: Vec<Move>,
}

/// `path` with `/` between its parts, whatever the system's separator.
pub fn slashed(path: &Path) -> String {
    let mut out = String::new();
    for part in path.components() {
        match part {
            Component::RootDir => out.push('/'),
            part => {
                if !out.is_empty() && !out.ends_with('/') {
                    out.push('/');
                }
                out.push_str(&part.as_os_str().to_string_lossy());
            }
        }
    }
    out
}

/// What two paths are compared by: Windows and macOS do not tell `Src` from `src`.
fn key(path: &str) -> String {
    if vireo_platform::PATHS_IGNORE_CASE {
        path.to_lowercase()
    } else {
        path.to_owned()
    }
}

/// `path` as it is after `from` went to `to`: `to` when it is `from` itself, the same place
/// under `to` when it is inside `from`, and none when the rename did not touch it.
fn rebase(path: &str, from: &str, to: &str) -> Option<String> {
    let (path_parts, from_parts): (Vec<_>, Vec<_>) = (
        path.split('/').collect(),
        from.trim_end_matches('/').split('/').collect(),
    );
    let inside = path_parts.len() >= from_parts.len()
        && from_parts
            .iter()
            .zip(&path_parts)
            .all(|(a, b)| key(a) == key(b));
    if !inside {
        return None;
    }
    // The tail keeps its own spelling: the parts may differ in case.
    let tail = &path_parts[from_parts.len()..];
    if tail.is_empty() {
        return Some(to.to_owned());
    }
    Some(format!("{}/{}", to.trim_end_matches('/'), tail.join("/")))
}

impl RenameLog {
    /// Reads the log from the text of its file; one that cannot be read is an empty log, for
    /// what it knows is only a help.
    pub fn parse(bytes: &[u8]) -> Self {
        serde_json::from_slice(bytes).unwrap_or_default()
    }

    /// The text of the file.
    pub fn to_bytes(&self) -> std::io::Result<Vec<u8>> {
        serde_json::to_vec(self).map_err(std::io::Error::from)
    }

    /// How many renames are remembered.
    pub fn len(&self) -> usize {
        self.moves.len()
    }

    /// Whether no rename is remembered.
    pub fn is_empty(&self) -> bool {
        self.moves.is_empty()
    }

    /// Remembers that `from` went to `to`. What earlier renames sent to `from`, or into it, now
    /// goes where it went, so that a file renamed twice is followed in one step, and a rename
    /// that undoes another leaves nothing.
    pub fn record(&mut self, from: &Path, to: &Path) {
        let (from, to) = (slashed(from), slashed(to));
        if key(&from) == key(&to) {
            return;
        }
        for earlier in &mut self.moves {
            if let Some(now) = rebase(&earlier.to, &from, &to) {
                earlier.to = now;
            }
        }
        self.moves
            .retain(|earlier| key(&earlier.from) != key(&earlier.to));
        self.moves.push(Move { from, to });
        let extra = self.moves.len().saturating_sub(LIMIT);
        self.moves.drain(..extra);
    }

    /// Where the file at `path` went, when it was renamed, or the folder it was in was.
    pub fn follow(&self, path: &Path) -> Option<PathBuf> {
        let mut now = slashed(path);
        let mut moved = false;
        for _ in 0..STEPS {
            // The rename of the file itself wins over that of a folder it was in, and among
            // the same, the newest: a name can be given up and taken again.
            let mut best: Option<(usize, String)> = None;
            for one in self.moves.iter().rev() {
                if let Some(next) = rebase(&now, &one.from, &one.to)
                    && best
                        .as_ref()
                        .is_none_or(|(depth, _)| one.from.len() > *depth)
                {
                    best = Some((one.from.len(), next));
                }
            }
            match best {
                Some((_, next)) if key(&next) != key(&now) => {
                    now = next;
                    moved = true;
                }
                _ => break,
            }
        }
        moved.then(|| PathBuf::from(now))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn logged(moves: &[(&str, &str)]) -> RenameLog {
        let mut log = RenameLog::default();
        for (from, to) in moves {
            log.record(Path::new(from), Path::new(to));
        }
        log
    }

    fn followed(log: &RenameLog, path: &str) -> Option<String> {
        log.follow(Path::new(path)).map(|path| slashed(&path))
    }

    #[test]
    fn a_renamed_file_is_followed_to_its_new_name() {
        let log = logged(&[("/p/src/old.rs", "/p/src/new.rs")]);
        assert_eq!(
            followed(&log, "/p/src/old.rs").as_deref(),
            Some("/p/src/new.rs")
        );
        assert_eq!(followed(&log, "/p/src/other.rs"), None);
    }

    #[test]
    fn a_renamed_folder_takes_what_was_inside_with_it() {
        let log = logged(&[("/p/src", "/p/lib")]);
        assert_eq!(
            followed(&log, "/p/src/deep/a.rs").as_deref(),
            Some("/p/lib/deep/a.rs")
        );
        assert_eq!(
            followed(&log, "/p/srcs/a.rs"),
            None,
            "a longer name is not inside"
        );
    }

    #[test]
    fn a_file_renamed_twice_is_followed_in_one_step() {
        let log = logged(&[("/p/a.rs", "/p/b.rs"), ("/p/b.rs", "/p/c.rs")]);
        assert_eq!(followed(&log, "/p/a.rs").as_deref(), Some("/p/c.rs"));
        assert_eq!(followed(&log, "/p/b.rs").as_deref(), Some("/p/c.rs"));
        assert_eq!(log.len(), 2);
    }

    #[test]
    fn a_file_moved_with_its_folder_after_being_renamed_is_found() {
        let log = logged(&[("/p/src/a.rs", "/p/src/b.rs"), ("/p/src", "/p/lib")]);
        assert_eq!(
            followed(&log, "/p/src/a.rs").as_deref(),
            Some("/p/lib/b.rs")
        );
    }

    #[test]
    fn a_rename_that_undoes_another_leaves_nothing_to_follow() {
        let log = logged(&[("/p/a.rs", "/p/b.rs"), ("/p/b.rs", "/p/a.rs")]);
        assert_eq!(followed(&log, "/p/a.rs"), None);
        assert_eq!(
            log.len(),
            1,
            "the rename that came back is all that is left"
        );
    }

    #[test]
    fn a_name_taken_again_follows_the_newest_rename() {
        let log = logged(&[("/p/a.rs", "/p/b.rs"), ("/p/a.rs", "/p/c.rs")]);
        assert_eq!(followed(&log, "/p/a.rs").as_deref(), Some("/p/c.rs"));
    }

    #[test]
    fn renaming_to_the_same_name_is_nothing() {
        let log = logged(&[("/p/a.rs", "/p/a.rs")]);
        assert!(log.is_empty());
    }

    #[test]
    fn a_loop_of_renames_ends() {
        // Hand-written, as a damaged file could be.
        let log = RenameLog {
            moves: vec![
                Move {
                    from: "/p/a".into(),
                    to: "/p/b".into(),
                },
                Move {
                    from: "/p/b".into(),
                    to: "/p/c".into(),
                },
                Move {
                    from: "/p/c".into(),
                    to: "/p/d".into(),
                },
                Move {
                    from: "/p/d".into(),
                    to: "/p/a".into(),
                },
            ],
        };
        assert!(log.follow(Path::new("/p/a")).is_some());
    }

    #[test]
    fn only_the_latest_renames_are_remembered() {
        let mut log = RenameLog::default();
        for at in 0..LIMIT + 50 {
            log.record(
                Path::new(&format!("/p/f{at}")),
                Path::new(&format!("/p/g{at}")),
            );
        }
        assert_eq!(log.len(), LIMIT);
        assert_eq!(followed(&log, "/p/f0"), None);
        assert_eq!(
            followed(&log, &format!("/p/f{}", LIMIT + 49)),
            Some(format!("/p/g{}", LIMIT + 49))
        );
    }

    #[test]
    fn the_log_round_trips_and_a_bad_file_is_an_empty_log() {
        let log = logged(&[("/p/a.rs", "/p/b.rs")]);
        let back = RenameLog::parse(&log.to_bytes().expect("serializes"));
        assert_eq!(back, log);
        assert!(RenameLog::parse(b"not json").is_empty());
        assert!(RenameLog::parse(b"").is_empty());
    }

    #[test]
    fn names_with_spaces_and_letters_of_any_alphabet_are_followed() {
        let log = logged(&[("/p/docs/notes café.md", "/p/日本語/ñandú notes.md")]);
        assert_eq!(
            followed(&log, "/p/docs/notes café.md").as_deref(),
            Some("/p/日本語/ñandú notes.md")
        );
    }

    #[cfg(windows)]
    #[test]
    fn windows_paths_are_compared_without_case() {
        let log = logged(&[(r"C:\Work\Src\A.rs", r"C:\Work\Src\B.rs")]);
        assert_eq!(
            followed(&log, r"c:\work\src\a.rs").as_deref(),
            Some("C:/Work/Src/B.rs")
        );
        let log = logged(&[(r"C:\Work\Src", r"C:\Work\Lib")]);
        assert_eq!(
            followed(&log, r"C:\WORK\SRC\Deep\X.rs").as_deref(),
            Some("C:/Work/Lib/Deep/X.rs")
        );
    }
}
