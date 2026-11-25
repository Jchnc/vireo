//! The breakpoints of a folder: where they are, what they do and what the adapter made of
//! them. Pure data, so it is kept in the interface, saved, and sent to an adapter as it is.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::protocol::{self, SourceBreakpoint};

fn yes() -> bool {
    true
}

#[expect(
    clippy::trivially_copy_pass_by_ref,
    reason = "serde passes a reference"
)]
fn is_yes(value: &bool) -> bool {
    *value
}

/// A breakpoint: a line the program stops on, or logs at.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Breakpoint {
    /// The line, from one.
    pub line: usize,
    /// Whether it is in effect.
    #[serde(default = "yes", skip_serializing_if = "is_yes")]
    pub enabled: bool,
    /// An expression that has to be true to stop.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub condition: Option<String>,
    /// How many hits it takes to stop, as the adapter reads it: `3`, `>5`, `%2`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hit_condition: Option<String>,
    /// A message to print, in which `{expression}` stands for its value, instead of stopping.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub log_message: Option<String>,
}

impl Breakpoint {
    /// A plain breakpoint on `line`.
    pub fn new(line: usize) -> Self {
        Self {
            line,
            enabled: true,
            condition: None,
            hit_condition: None,
            log_message: None,
        }
    }

    /// What the breakpoint does when the program gets there.
    pub fn kind(&self) -> Kind {
        if self.log_message.is_some() {
            Kind::Log
        } else if self.condition.is_some() || self.hit_condition.is_some() {
            Kind::Conditional
        } else {
            Kind::Stop
        }
    }

    fn as_request(&self) -> SourceBreakpoint {
        SourceBreakpoint {
            line: self.line,
            condition: self.condition.clone(),
            hit_condition: self.hit_condition.clone(),
            log_message: self.log_message.clone(),
        }
    }
}

/// What a breakpoint does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// It stops every time.
    Stop,
    /// It stops when its condition or hit count says so.
    Conditional,
    /// It prints a message and goes on.
    Log,
}

/// What the adapter said of a breakpoint.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum Verification {
    /// The adapter was not asked: there is no session.
    #[default]
    Unknown,
    /// The adapter placed it.
    Verified,
    /// The adapter could not place it, yet; it may say why.
    Unverified(Option<String>),
}

/// A breakpoint with what the adapter said of it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    /// The breakpoint.
    pub breakpoint: Breakpoint,
    /// What became of it in the session.
    pub verification: Verification,
    /// Names it in the adapter's events.
    id: Option<i64>,
}

impl Entry {
    fn new(breakpoint: Breakpoint) -> Self {
        Self {
            breakpoint,
            verification: Verification::Unknown,
            id: None,
        }
    }
}

/// All the breakpoints of a folder, by file, each file's by line.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Breakpoints {
    files: BTreeMap<PathBuf, Vec<Entry>>,
}

impl Breakpoints {
    /// Whether there are none.
    pub fn is_empty(&self) -> bool {
        self.files.is_empty()
    }

    /// The breakpoints of `path`, by line.
    pub fn of(&self, path: &Path) -> &[Entry] {
        self.files.get(path).map_or(&[], Vec::as_slice)
    }

    /// The breakpoint of `path` on `line`.
    pub fn at(&self, path: &Path, line: usize) -> Option<&Entry> {
        self.of(path)
            .iter()
            .find(|entry| entry.breakpoint.line == line)
    }

    /// Every breakpoint with its file, by path and line.
    pub fn all(&self) -> impl Iterator<Item = (&Path, &Entry)> {
        self.files
            .iter()
            .flat_map(|(path, entries)| entries.iter().map(move |entry| (path.as_path(), entry)))
    }

    /// The files that have breakpoints.
    pub fn files(&self) -> impl Iterator<Item = &Path> {
        self.files.keys().map(PathBuf::as_path)
    }

    /// Puts a breakpoint on `line` of `path`, or takes the one there away; whether one is
    /// there now.
    pub fn toggle(&mut self, path: &Path, line: usize) -> bool {
        if self.remove(path, line) {
            return false;
        }
        self.set(path, Breakpoint::new(line));
        true
    }

    /// Takes the breakpoint on `line` of `path` away; whether there was one.
    pub fn remove(&mut self, path: &Path, line: usize) -> bool {
        let Some(entries) = self.files.get_mut(path) else {
            return false;
        };
        let before = entries.len();
        entries.retain(|entry| entry.breakpoint.line != line);
        let removed = entries.len() != before;
        if entries.is_empty() {
            self.files.remove(path);
        }
        removed
    }

    /// Sets the breakpoint on `breakpoint.line` of `path`, replacing the one there.
    pub fn set(&mut self, path: &Path, breakpoint: Breakpoint) {
        let entries = self.files.entry(path.to_path_buf()).or_default();
        let entry = Entry::new(breakpoint);
        match entries.binary_search_by_key(&entry.breakpoint.line, |known| known.breakpoint.line) {
            Ok(at) => entries[at] = entry,
            Err(at) => entries.insert(at, entry),
        }
    }

    /// Turns the breakpoint on `line` of `path` on or off.
    pub fn set_enabled(&mut self, path: &Path, line: usize, enabled: bool) {
        if let Some(entry) = self
            .files
            .get_mut(path)
            .and_then(|entries| entries.iter_mut().find(|e| e.breakpoint.line == line))
        {
            entry.breakpoint.enabled = enabled;
        }
    }

    /// Turns every breakpoint on or off.
    pub fn set_all_enabled(&mut self, enabled: bool) {
        for entry in self.files.values_mut().flatten() {
            entry.breakpoint.enabled = enabled;
        }
    }

    /// Takes every breakpoint away.
    pub fn clear(&mut self) {
        self.files.clear();
    }

    /// The breakpoints of the files under `root`, as they are.
    #[must_use]
    pub fn within(&self, root: &Path) -> Self {
        Self {
            files: self
                .files
                .iter()
                .filter(|(file, _)| file.starts_with(root))
                .map(|(file, entries)| (file.clone(), entries.clone()))
                .collect(),
        }
    }

    /// Keeps only the breakpoints of the files `keep` says yes to.
    pub fn retain_files(&mut self, mut keep: impl FnMut(&Path) -> bool) {
        self.files.retain(|file, _| keep(file));
    }

    /// Takes in the breakpoints of `other`, which replace those of the files they are in.
    pub fn absorb(&mut self, other: Self) {
        self.files.extend(other.files);
    }

    /// Replaces the breakpoints of `path` with `breakpoints`, as read from where they were
    /// kept.
    pub fn replace_file(&mut self, path: &Path, breakpoints: Vec<Breakpoint>) {
        self.files.remove(path);
        for breakpoint in breakpoints {
            self.set(path, breakpoint);
        }
    }

    /// The breakpoints of `path`, as they are kept.
    pub fn saved(&self, path: &Path) -> Vec<Breakpoint> {
        self.of(path)
            .iter()
            .map(|entry| entry.breakpoint.clone())
            .collect()
    }

    /// Moves the breakpoints of `path` to where `to` says their lines went, and drops those it
    /// gives `None` for. Two breakpoints that end on one line become one. Returns whether
    /// anything changed.
    pub fn retarget(&mut self, path: &Path, mut to: impl FnMut(usize) -> Option<usize>) -> bool {
        let Some(entries) = self.files.get_mut(path) else {
            return false;
        };
        let before = entries.clone();
        let mut moved = Vec::with_capacity(entries.len());
        for mut entry in std::mem::take(entries) {
            let Some(line) = to(entry.breakpoint.line) else {
                continue;
            };
            entry.breakpoint.line = line;
            if moved
                .last()
                .is_none_or(|last: &Entry| last.breakpoint.line < line)
            {
                moved.push(entry);
            }
        }
        let changed = moved != before;
        if moved.is_empty() {
            self.files.remove(path);
        } else {
            *entries = moved;
        }
        changed
    }

    /// What to send for `path`: the breakpoints in effect, by line.
    pub fn requests(&self, path: &Path) -> Vec<SourceBreakpoint> {
        self.of(path)
            .iter()
            .filter(|entry| entry.breakpoint.enabled)
            .map(|entry| entry.breakpoint.as_request())
            .collect()
    }

    /// Takes the adapter's answer to [`Breakpoints::requests`] for `path`: what it did with
    /// each breakpoint, in the order they were sent. A breakpoint the adapter placed on
    /// another line moves there.
    pub fn verify(&mut self, path: &Path, answers: &[protocol::Breakpoint]) {
        let Some(entries) = self.files.get_mut(path) else {
            return;
        };
        let mut answers = answers.iter();
        for entry in entries.iter_mut() {
            if !entry.breakpoint.enabled {
                entry.verification = Verification::Unknown;
                entry.id = None;
                continue;
            }
            let Some(answer) = answers.next() else {
                continue;
            };
            entry.id = answer.id;
            entry.verification = if answer.verified {
                Verification::Verified
            } else {
                Verification::Unverified(answer.message.clone())
            };
            if let Some(line) = answer.line.filter(|line| answer.verified && *line > 0) {
                entry.breakpoint.line = line;
            }
        }
        entries.sort_by_key(|entry| entry.breakpoint.line);
        entries.dedup_by_key(|entry| entry.breakpoint.line);
    }

    /// Takes what a `breakpoint` event says of the breakpoint it names.
    pub fn changed(&mut self, answer: &protocol::Breakpoint) {
        let Some(id) = answer.id else {
            return;
        };
        let Some(entry) = self
            .files
            .values_mut()
            .flatten()
            .find(|entry| entry.id == Some(id))
        else {
            return;
        };
        entry.verification = if answer.verified {
            Verification::Verified
        } else {
            Verification::Unverified(answer.message.clone())
        };
    }

    /// The session ended: nothing is known of how the adapter placed the breakpoints.
    pub fn forget_session(&mut self) {
        for entry in self.files.values_mut().flatten() {
            entry.verification = Verification::Unknown;
            entry.id = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn path(name: &str) -> PathBuf {
        PathBuf::from(format!("/work/{name}"))
    }

    fn lines(breakpoints: &Breakpoints, name: &str) -> Vec<usize> {
        breakpoints
            .of(&path(name))
            .iter()
            .map(|entry| entry.breakpoint.line)
            .collect()
    }

    #[test]
    fn toggling_adds_and_removes_in_line_order() {
        let mut breakpoints = Breakpoints::default();
        let file = path("a.rs");

        assert!(breakpoints.toggle(&file, 9));
        assert!(breakpoints.toggle(&file, 3));
        assert!(breakpoints.toggle(&file, 6));
        assert_eq!(lines(&breakpoints, "a.rs"), [3, 6, 9]);

        assert!(!breakpoints.toggle(&file, 6));
        assert_eq!(lines(&breakpoints, "a.rs"), [3, 9]);
        breakpoints.toggle(&file, 3);
        breakpoints.toggle(&file, 9);
        assert!(breakpoints.is_empty());
    }

    #[test]
    fn the_breakpoints_of_a_folder_are_those_of_the_files_under_it() {
        let mut breakpoints = Breakpoints::default();
        breakpoints.set(Path::new("/api/src/a.rs"), Breakpoint::new(1));
        breakpoints.set(Path::new("/web/b.js"), Breakpoint::new(2));
        breakpoints.set(Path::new("/api-old/c.rs"), Breakpoint::new(3));

        let api = breakpoints.within(Path::new("/api"));

        assert_eq!(
            api.files().collect::<Vec<_>>(),
            [Path::new("/api/src/a.rs")]
        );
    }

    #[test]
    fn folders_come_and_go_without_the_others_losing_theirs() {
        let mut breakpoints = Breakpoints::default();
        breakpoints.set(Path::new("/api/a.rs"), Breakpoint::new(1));
        breakpoints.set(Path::new("/web/b.js"), Breakpoint::new(2));

        breakpoints.retain_files(|file| file.starts_with("/api"));
        let mut added = Breakpoints::default();
        added.set(Path::new("/docs/c.md"), Breakpoint::new(3));
        breakpoints.absorb(added);

        assert_eq!(
            breakpoints.files().collect::<Vec<_>>(),
            [Path::new("/api/a.rs"), Path::new("/docs/c.md")]
        );
    }

    #[test]
    fn what_a_breakpoint_does_follows_from_its_fields() {
        let mut breakpoint = Breakpoint::new(1);
        assert_eq!(breakpoint.kind(), Kind::Stop);
        breakpoint.hit_condition = Some(">3".to_owned());
        assert_eq!(breakpoint.kind(), Kind::Conditional);
        breakpoint.log_message = Some("x = {x}".to_owned());
        assert_eq!(breakpoint.kind(), Kind::Log);
    }

    #[test]
    fn only_breakpoints_in_effect_are_sent() {
        let mut breakpoints = Breakpoints::default();
        let file = path("a.rs");
        breakpoints.set(&file, Breakpoint::new(2));
        breakpoints.set(
            &file,
            Breakpoint {
                condition: Some("i > 1".to_owned()),
                ..Breakpoint::new(5)
            },
        );
        breakpoints.set_enabled(&file, 2, false);

        let requests = breakpoints.requests(&file);

        assert_eq!(requests.len(), 1);
        assert_eq!(requests[0].line, 5);
        assert_eq!(requests[0].condition.as_deref(), Some("i > 1"));
    }

    #[test]
    fn the_answer_verifies_breakpoints_and_moves_those_it_placed_elsewhere() {
        let mut breakpoints = Breakpoints::default();
        let file = path("a.rs");
        for line in [2, 4, 8] {
            breakpoints.set(&file, Breakpoint::new(line));
        }
        breakpoints.set_enabled(&file, 4, false);

        breakpoints.verify(
            &file,
            &[
                protocol::Breakpoint {
                    id: Some(1),
                    verified: true,
                    line: Some(3),
                    ..protocol::Breakpoint::default()
                },
                protocol::Breakpoint {
                    id: Some(2),
                    verified: false,
                    message: Some("no code here".to_owned()),
                    ..protocol::Breakpoint::default()
                },
            ],
        );

        let entries = breakpoints.of(&file);
        assert_eq!(entries[0].breakpoint.line, 3);
        assert_eq!(entries[0].verification, Verification::Verified);
        assert_eq!(entries[1].verification, Verification::Unknown);
        assert_eq!(
            entries[2].verification,
            Verification::Unverified(Some("no code here".to_owned()))
        );

        breakpoints.changed(&protocol::Breakpoint {
            id: Some(2),
            verified: true,
            ..protocol::Breakpoint::default()
        });
        assert_eq!(
            breakpoints.of(&file)[2].verification,
            Verification::Verified
        );
        breakpoints.forget_session();
        assert_eq!(breakpoints.of(&file)[0].verification, Verification::Unknown);
    }

    #[test]
    fn breakpoints_follow_edits_and_merge_when_lines_meet() {
        let mut breakpoints = Breakpoints::default();
        let file = path("a.rs");
        for line in [2, 5, 6, 9] {
            breakpoints.set(&file, Breakpoint::new(line));
        }

        // Line 2 is deleted, 5 and 6 both end up on 4, the rest moves up two.
        let changed = breakpoints.retarget(&file, |line| match line {
            2 => None,
            5 | 6 => Some(4),
            other => Some(other - 2),
        });

        assert!(changed);
        assert_eq!(lines(&breakpoints, "a.rs"), [4, 7]);
        assert!(!breakpoints.retarget(&file, Some));
    }

    #[test]
    fn saved_breakpoints_leave_out_what_is_default() {
        let breakpoint = Breakpoint {
            condition: Some("n == 3".to_owned()),
            ..Breakpoint::new(7)
        };
        let json = serde_json::to_string(&breakpoint).unwrap_or_default();

        assert_eq!(json, r#"{"line":7,"condition":"n == 3"}"#);
        assert_eq!(
            serde_json::from_str::<Breakpoint>(r#"{"line":7}"#).ok(),
            Some(Breakpoint::new(7))
        );
    }
}
