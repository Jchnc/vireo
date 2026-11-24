//! The trigram index of the open folder, which lets a project search skip
//! the files that cannot match.
//!
//! It is built in the background once the file scan is done, kept current
//! from the file watcher and built again when its settings change. Remote
//! folders have none; their searches are not run here at all.

use std::path::{Path, PathBuf};

use vireo_project::PathChange;
use vireo_search::{IndexHandle, IndexLimits, IndexStatus};
use vireo_ui::gpui::{App, AppContext as _, Context};

use super::Workspace;
use super::project::ProjectSource;
use crate::settings::{self, Settings};

/// What the open folder keeps for searching.
#[derive(Default)]
pub(super) struct SearchIndex {
    handle: IndexHandle,
    /// What the index was last asked to hold; `None` while it is off.
    limits: Option<IndexLimits>,
}

impl SearchIndex {
    /// The index the search panel and the status displays look at.
    pub(super) fn handle(&self) -> IndexHandle {
        self.handle.clone()
    }

    /// How the index stands.
    pub(super) fn status(&self) -> IndexStatus {
        self.handle.status()
    }

    /// Takes in what changed on disk, off the UI thread.
    fn refresh(&self, changes: &[PathChange], cx: &App) {
        if self.limits.is_none() {
            return;
        }
        let handle = self.handle.clone();
        let paths: Vec<PathBuf> = changes.iter().map(|change| change.path.clone()).collect();
        cx.background_spawn(async move { handle.refresh(&paths) })
            .detach();
    }

    fn rebuild(&mut self, root: &Path, limits: Option<IndexLimits>, cx: &App) {
        self.limits = limits;
        // Ends a build that is still running, and drops the old index.
        self.handle.clear();
        if let Some(limits) = limits {
            let (handle, root) = (self.handle.clone(), root.to_path_buf());
            cx.background_spawn(async move { handle.build(&root, limits) })
                .detach();
        }
    }
}

impl Drop for SearchIndex {
    fn drop(&mut self) {
        self.handle.clear();
    }
}

impl Workspace {
    /// Starts, restarts or drops the index to match the settings. It waits for
    /// the file scan, so that nothing else competes with the first listing of
    /// the folder, and does nothing for remote folders.
    pub(super) fn sync_search_index(&mut self, cx: &mut Context<Self>) {
        let wanted = settings::search_settings(cx).index_limits();
        let Some(project) = self.project.as_mut() else {
            return;
        };
        if !matches!(project.source, ProjectSource::Local)
            || project.index.is_none()
            || project.search_index.limits == wanted
        {
            return;
        }
        let root = project.root.clone();
        project.search_index.rebuild(&root, wanted, cx);
        cx.notify();
    }

    /// Keeps the index in step with files changed on disk.
    pub(super) fn refresh_search_index(&self, changes: &[PathChange], cx: &App) {
        if let Some(project) = &self.project {
            project.search_index.refresh(changes, cx);
        }
    }

    /// Follows the settings from now on.
    pub(super) fn watch_search_settings(cx: &mut Context<Self>) {
        cx.observe_global::<Settings>(Self::sync_search_index)
            .detach();
    }
}
