//! What the views of one window know of the scratchpad's files.
//!
//! The files are read on a background thread, as one list of what there is, which the panel
//! draws and searches. A view that changes an item tells the library, so that the list is not
//! out of date while the sidebar and the tab are side by side; the files are read again when
//! the panel is shown and after what the library itself did.

use std::io;
use std::path::{Path, PathBuf};

use vireo_scratchpad::{Entry, ItemRef, Loaded, Store};
use vireo_ui::gpui::{AppContext as _, Context, EventEmitter, Task};

/// What the library tells.
pub(crate) enum LibraryEvent {
    /// The list of items changed.
    Changed,
}

pub(crate) struct Library {
    store: Store,
    loaded: Loaded,
    /// Whether the files have been read since the library was made or the project changed.
    ready: bool,
    reading: Option<Task<()>>,
    /// Set when the files changed on disk while they were being read.
    stale: bool,
}

impl EventEmitter<LibraryEvent> for Library {}

/// The folder the user's own items are kept in.
pub(crate) fn global_dir() -> PathBuf {
    vireo_platform::config_dir()
        .unwrap_or_else(|| std::env::temp_dir().join("vireo"))
        .join("scratchpad")
}

impl Library {
    pub(crate) fn new() -> Self {
        Self {
            store: Store::new(global_dir(), None),
            loaded: Loaded::default(),
            ready: false,
            reading: None,
            stale: false,
        }
    }

    /// The files of the user and, when a project is open, of the project.
    pub(crate) fn store(&self) -> &Store {
        &self.store
    }

    /// What was found when the files were last read.
    pub(crate) fn loaded(&self) -> &Loaded {
        &self.loaded
    }

    /// Whether the files have been read at least once.
    pub(crate) fn is_ready(&self) -> bool {
        self.ready
    }

    /// The entry of `item`.
    pub(crate) fn entry(&self, item: &ItemRef) -> Option<&Entry> {
        self.loaded.entries.iter().find(|entry| &entry.item == item)
    }

    /// Whether a project's items are on offer.
    pub(crate) fn has_project(&self) -> bool {
        self.store.dir(vireo_scratchpad::Scope::Project).is_some()
    }

    /// Makes the project's folder the one whose `.vireo/scratchpad` holds the project's items.
    /// Nothing happens when it already is.
    pub(crate) fn set_project(&mut self, root: Option<&Path>, cx: &mut Context<Self>) {
        let store = Store::new(global_dir(), root);
        let same = store.dir(vireo_scratchpad::Scope::Project)
            == self.store.dir(vireo_scratchpad::Scope::Project);
        if same {
            return;
        }
        self.store = store;
        self.ready = false;
        self.loaded = Loaded::default();
        cx.emit(LibraryEvent::Changed);
        self.refresh(cx);
    }

    /// Reads the files again in the background.
    pub(crate) fn refresh(&mut self, cx: &mut Context<Self>) {
        if self.reading.is_some() {
            self.stale = true;
            return;
        }
        let store = self.store.clone();
        self.reading = Some(cx.spawn(async move |this, cx| {
            let loaded = cx.background_spawn(async move { store.load() }).await;
            let _ = this.update(cx, |this, cx| {
                this.reading = None;
                this.ready = true;
                this.loaded = loaded;
                cx.emit(LibraryEvent::Changed);
                if std::mem::take(&mut this.stale) {
                    this.refresh(cx);
                }
            });
        }));
    }

    /// Does `job` on the files in the background, hands its result to `then`, and reads the
    /// files again.
    pub(crate) fn run<T: Send + 'static>(
        &mut self,
        job: impl FnOnce(Store) -> io::Result<T> + Send + 'static,
        then: impl FnOnce(&mut Self, io::Result<T>, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) {
        let store = self.store.clone();
        cx.spawn(async move |this, cx| {
            let result = cx.background_spawn(async move { job(store) }).await;
            let _ = this.update(cx, |this, cx| {
                then(this, result, cx);
                this.refresh(cx);
            });
        })
        .detach();
    }

    /// Records that a view changed the title or the progress of an item, so that the list shows
    /// it before the files are read again.
    pub(crate) fn patch(
        &mut self,
        item: &ItemRef,
        title: &str,
        progress: Option<(usize, usize)>,
        cx: &mut Context<Self>,
    ) {
        let Some(at) = self
            .loaded
            .entries
            .iter()
            .position(|entry| &entry.item == item)
        else {
            return;
        };
        let entry = &mut self.loaded.entries[at];
        let title = if title.trim().is_empty() {
            entry.item.kind.label()
        } else {
            title
        };
        if entry.title == title && entry.progress == progress {
            return;
        }
        title.clone_into(&mut entry.title);
        entry.progress = progress;
        self.loaded.docs[at].set_title(title);
        cx.emit(LibraryEvent::Changed);
    }
}
