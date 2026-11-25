//! What the request tabs of a window share: the cookies of the session, the history of what was
//! sent, the environment chosen, the options of the engine, the saved collections of the folder
//! and the answers of the requests that were named.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use vireo_chirp::collection::{self, Collection};
use vireo_chirp::history::{History, Item};
use vireo_chirp::{Answer, Environments, Options, Session};
use vireo_ui::gpui::{AppContext as _, Context, Task};

/// What the tabs share.
pub(crate) struct Hub {
    /// The cookies.
    pub session: Arc<Session>,
    /// What was sent, newest first.
    pub history: History,
    history_path: PathBuf,
    /// How the engine goes about a request.
    pub options: Options,
    /// The environment chosen, by name.
    pub environment: Option<String>,
    /// The environments of the folder's files.
    pub environments: Environments,
    /// The folder the window works in, when it is on this computer.
    pub root: Option<PathBuf>,
    /// The collections saved in the folder.
    pub collections: Vec<Collection>,
    /// The answers of the requests that were named, for `{{name.response.body.$.id}}`.
    pub answers: HashMap<String, Answer>,
    writing: Option<Task<()>>,
}

/// What the hub tells.
pub(crate) enum HubEvent {
    /// The history, the collections or the environments changed.
    Changed,
}

impl vireo_ui::gpui::EventEmitter<HubEvent> for Hub {}

/// Where the history of every window is kept.
pub(crate) fn history_file() -> PathBuf {
    vireo_platform::config_dir()
        .unwrap_or_else(|| std::env::temp_dir().join("vireo"))
        .join("chirp")
        .join("history.json")
}

impl Hub {
    pub(crate) fn new() -> Self {
        let history_path = history_file();
        Self {
            session: Arc::new(Session::default()),
            history: History::load(&history_path),
            history_path,
            options: Options::default(),
            environment: None,
            environments: Environments::default(),
            root: None,
            collections: Vec::new(),
            answers: HashMap::new(),
            writing: None,
        }
    }

    /// Looks at the folder the window works in: its collections and its environments.
    pub(crate) fn set_root(&mut self, root: Option<&Path>, cx: &mut Context<Self>) {
        if self.root.as_deref() == root {
            return;
        }
        self.root = root.map(Path::to_path_buf);
        self.environment = None;
        self.reload(cx);
    }

    /// Reads the collections and the environment files again.
    pub(crate) fn reload(&mut self, cx: &mut Context<Self>) {
        let Some(root) = self.root.clone() else {
            self.collections.clear();
            self.environments = Environments::default();
            cx.emit(HubEvent::Changed);
            cx.notify();
            return;
        };
        let reading = {
            let root = root.clone();
            cx.background_spawn(async move {
                let collections = collection::list(&root);
                let folder = root.join(collection::FOLDER);
                let environments = Environments::find(&folder, Some(&root));
                (collections, environments)
            })
        };
        cx.spawn(async move |this, cx| {
            let (collections, environments) = reading.await;
            let _ = this.update(cx, |this, cx| {
                if this.root.as_deref() != Some(root.as_path()) {
                    return;
                }
                this.collections = collections;
                this.environments = environments;
                if this
                    .environment
                    .as_deref()
                    .is_some_and(|name| !this.environments.names().any(|known| known == name))
                {
                    this.environment = None;
                }
                cx.emit(HubEvent::Changed);
                cx.notify();
            });
        })
        .detach();
    }

    /// Reads the environments that sit beside the `.http` file `file`, or above it up to the
    /// folder: they are the ones it is sent in.
    pub(crate) fn look_beside(&mut self, file: &Path, cx: &mut Context<Self>) {
        let Some(directory) = file.parent() else {
            return;
        };
        let found = Environments::find(directory, self.root.as_deref());
        if found.is_empty() || found == self.environments {
            return;
        }
        self.environments = found;
        if self
            .environment
            .as_deref()
            .is_some_and(|name| !self.environments.names().any(|known| known == name))
        {
            self.environment = None;
        }
        cx.emit(HubEvent::Changed);
        cx.notify();
    }

    /// Chooses the environment, or none.
    pub(crate) fn choose(&mut self, name: Option<String>, cx: &mut Context<Self>) {
        self.environment = name;
        cx.emit(HubEvent::Changed);
        cx.notify();
    }

    /// Notes a request that was sent, and keeps the history on disk.
    pub(crate) fn record(&mut self, item: Item, cx: &mut Context<Self>) {
        self.history.push(item);
        self.write_history(cx);
        cx.emit(HubEvent::Changed);
        cx.notify();
    }

    /// Forgets what was sent.
    pub(crate) fn clear_history(&mut self, cx: &mut Context<Self>) {
        self.history.clear();
        self.write_history(cx);
        cx.emit(HubEvent::Changed);
        cx.notify();
    }

    fn write_history(&mut self, cx: &mut Context<Self>) {
        let (history, path) = (self.history.clone(), self.history_path.clone());
        // Writes come in order: the next one waits for this one.
        let previous = self.writing.take();
        self.writing = Some(cx.background_spawn(async move {
            if let Some(previous) = previous {
                previous.await;
            }
            if let Err(error) = history.save(&path) {
                tracing::warn!(%error, "the request history was not saved");
            }
        }));
    }
}
