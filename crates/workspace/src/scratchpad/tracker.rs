//! What is known of the files that references point at: whether each is still there, so that a
//! chip can show it struck through or dimmed, and where Vireo moved the files it renamed.
//!
//! Looking at a disk is not for the frame that draws a chip, so a chip asks for what was last
//! found and the files are looked at in the background, a few seconds apart, only while a chip
//! asks.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use vireo_scratchpad::{FileRef, RenameLog, Store};
use vireo_ui::gpui::{AppContext as _, Context, EventEmitter, Task};

use super::library::global_dir;
use super::refs::{Folders, OpenRoot, Resolved, resolve};

/// How long what was found stays as it is before the file is looked at again.
const FRESH: Duration = Duration::from_secs(4);
/// How long the tracker waits for more chips to ask before it looks, so that a list of
/// references is looked at in one go.
const BATCH_DELAY: Duration = Duration::from_millis(60);
/// The most files it remembers the state of.
const MAX_KNOWN: usize = 4096;

/// What a reference leads to, as a chip shows it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum State {
    /// The file is there, or nothing says it is not.
    Fine,
    /// The file is there under another name, which Vireo gave it: this one.
    Renamed(Arc<str>),
    /// The file is gone.
    Missing,
    /// The folder of the file is not open.
    Closed,
}

/// A reference as an item holds it: with the project the item belongs to.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct Probe {
    home: Option<PathBuf>,
    reference: FileRef,
}

/// What the tracker tells.
pub(crate) enum TrackerEvent {
    /// Something a chip shows changed.
    Changed,
}

pub(crate) struct RefTracker {
    open: Vec<OpenRoot>,
    renames: RenameLog,
    known: HashMap<Probe, (State, Instant)>,
    wanted: HashSet<Probe>,
    checking: Option<Task<()>>,
}

impl EventEmitter<TrackerEvent> for RefTracker {}

/// Whether the file at `path` is there. A file on another machine is taken as there: it is not
/// looked for from here, and opening it says if it is not.
fn is_there(path: &Path) -> bool {
    vireo_remote::is_remote_path(path) || path.is_file()
}

impl RefTracker {
    pub(crate) fn new(cx: &mut Context<Self>) -> Self {
        let loading = cx.spawn(async move |this, cx| {
            let log = cx
                .background_spawn(async { Store::new(global_dir(), None).renames() })
                .await;
            let _ = this.update(cx, |this, cx| {
                if !log.is_empty() {
                    this.renames = log;
                    this.files_changed(cx);
                }
            });
        });
        loading.detach();
        Self {
            open: Vec::new(),
            renames: RenameLog::default(),
            known: HashMap::new(),
            wanted: HashSet::new(),
            checking: None,
        }
    }

    /// The folders that are open now.
    pub(crate) fn set_roots(&mut self, open: Vec<OpenRoot>, cx: &mut Context<Self>) {
        if self.open != open {
            self.open = open;
            self.files_changed(cx);
        }
    }

    /// Remembers that Vireo renamed `from` to `to`, so that references follow it.
    pub(crate) fn note_rename(&mut self, from: &Path, to: &Path, cx: &mut Context<Self>) {
        self.renames.record(from, to);
        self.files_changed(cx);
        let (from, to) = (from.to_path_buf(), to.to_path_buf());
        cx.background_spawn(async move {
            if let Err(err) = Store::new(global_dir(), None).record_rename(&from, &to) {
                tracing::warn!("a rename could not be kept for references: {err}");
            }
        })
        .detach();
    }

    /// What is known no longer holds, as when files were made or deleted: every file is looked
    /// at again and the chips redrawn.
    pub(crate) fn files_changed(&mut self, cx: &mut Context<Self>) {
        self.known.clear();
        cx.emit(TrackerEvent::Changed);
        cx.notify();
    }

    /// Where `reference`, held by an item of the project in `home`, leads, found out now. For
    /// what a click does.
    pub(crate) fn resolve(&self, reference: &FileRef, home: Option<&Path>) -> Resolved {
        let folders = Folders {
            open: &self.open,
            home,
            renames: &self.renames,
        };
        resolve(reference, &folders, is_there)
    }

    /// The state of `reference` as last found, and the file looked at again when that is old.
    /// A reference not looked at yet is taken as fine until it is.
    pub(crate) fn state(
        &mut self,
        reference: &FileRef,
        home: Option<&Path>,
        cx: &mut Context<Self>,
    ) -> State {
        let probe = Probe {
            home: home.map(Path::to_path_buf),
            reference: reference.clone(),
        };
        let known = self.known.get(&probe).cloned();
        if known.as_ref().is_none_or(|(_, at)| at.elapsed() >= FRESH) {
            self.wanted.insert(probe);
            self.look_soon(cx);
        }
        known.map_or(State::Fine, |(state, _)| state)
    }

    fn look_soon(&mut self, cx: &mut Context<Self>) {
        if self.checking.is_some() {
            return;
        }
        self.checking = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(BATCH_DELAY).await;
            let Ok((probes, open, renames)) = this.update(cx, |this, _| {
                (
                    std::mem::take(&mut this.wanted),
                    this.open.clone(),
                    this.renames.clone(),
                )
            }) else {
                return;
            };
            let found = cx
                .background_spawn(async move {
                    probes
                        .into_iter()
                        .map(|probe| {
                            let state = state_of(&probe, &open, &renames);
                            (probe, state)
                        })
                        .collect::<Vec<_>>()
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.checking = None;
                let now = Instant::now();
                let mut changed = false;
                if this.known.len() > MAX_KNOWN {
                    this.known.clear();
                }
                for (probe, state) in found {
                    let before = this.known.insert(probe, (state.clone(), now));
                    changed |= before.is_none_or(|(before, _)| before != state);
                }
                if changed {
                    cx.emit(TrackerEvent::Changed);
                    cx.notify();
                }
                if !this.wanted.is_empty() {
                    this.look_soon(cx);
                }
            });
        }));
    }
}

/// The state of a reference, from looking at the disk.
fn state_of(probe: &Probe, open: &[OpenRoot], renames: &RenameLog) -> State {
    let folders = Folders {
        open,
        home: probe.home.as_deref(),
        renames,
    };
    match resolve(&probe.reference, &folders, is_there) {
        Resolved::Found { renamed: false, .. } => State::Fine,
        Resolved::Found {
            path,
            renamed: true,
        } => State::Renamed(
            path.file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_default()
                .into(),
        ),
        Resolved::Missing { .. } | Resolved::Invalid => State::Missing,
        Resolved::Closed { .. } => State::Closed,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn probe(home: Option<&Path>, path: &str) -> Probe {
        Probe {
            home: home.map(Path::to_path_buf),
            reference: FileRef::new(None, path, Some(1), ""),
        }
    }

    #[test]
    fn a_file_that_is_there_is_fine_and_one_that_is_not_is_missing() {
        let dir = tempfile::tempdir().expect("a folder");
        std::fs::write(dir.path().join("here.rs"), "x").expect("written");
        let renames = RenameLog::default();
        let home = Some(dir.path());
        assert_eq!(
            state_of(&probe(home, "here.rs"), &[], &renames),
            State::Fine
        );
        assert_eq!(
            state_of(&probe(home, "gone.rs"), &[], &renames),
            State::Missing
        );
        // A folder is not a file.
        std::fs::create_dir(dir.path().join("folder")).expect("made");
        assert_eq!(
            state_of(&probe(home, "folder"), &[], &renames),
            State::Missing
        );
    }

    #[test]
    fn a_file_renamed_in_vireo_is_followed() {
        let dir = tempfile::tempdir().expect("a folder");
        let (old, new) = (dir.path().join("old.rs"), dir.path().join("new.rs"));
        std::fs::write(&new, "x").expect("written");
        let mut renames = RenameLog::default();
        renames.record(&old, &new);
        assert_eq!(
            state_of(&probe(Some(dir.path()), "old.rs"), &[], &renames),
            State::Renamed("new.rs".into())
        );
    }

    #[test]
    fn a_file_on_another_computer_is_not_looked_for_from_here() {
        let remote = vireo_remote::root_for("box").join("home").join("me");
        let probe = Probe {
            home: Some(remote),
            reference: FileRef::new(None, "src/main.rs", Some(1), ""),
        };
        assert_eq!(state_of(&probe, &[], &RenameLog::default()), State::Fine);
    }

    #[test]
    fn a_folder_that_is_not_open_is_closed() {
        let renames = RenameLog::default();
        let reference = FileRef::new(Some("/not/open"), "a.rs", Some(2), "");
        let probe = Probe {
            home: None,
            reference,
        };
        assert_eq!(state_of(&probe, &[], &renames), State::Closed);
    }
}
