//! What extensions do to the workspace beyond the editor, as the window side keeps it: the marks
//! on files the explorer draws, and the calls that tell the host what happened.

use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;
use std::sync::Arc;

use vireo_extensions::{FileMark, TerminalEvent, TestRequest, Tone};
use vireo_fs::PathChange;
use vireo_ui::gpui::{App, SharedString};

use super::Extensions;

/// What the explorer draws for a path.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ResolvedMark {
    /// One to three characters after the name.
    pub badge: Option<SharedString>,
    /// The color of the badge and of the name.
    pub tone: Tone,
    /// Shown while the pointer rests on the row.
    pub tooltip: Option<SharedString>,
}

/// The marks of every extension, and the one each path is drawn with.
#[derive(Default)]
pub(crate) struct FileMarks {
    /// What each extension set, by extension id.
    by_extension: BTreeMap<String, Arc<[FileMark]>>,
    /// The path to its mark; when several extensions mark a path, the last by id wins.
    index: HashMap<PathBuf, ResolvedMark>,
}

impl FileMarks {
    /// Replaces the marks of `extension`; none removes them. Whether any mark changed.
    pub(crate) fn set(&mut self, extension: &str, marks: &Arc<[FileMark]>) -> bool {
        let old = if marks.is_empty() {
            self.by_extension.remove(extension)
        } else {
            self.by_extension
                .insert(extension.to_owned(), marks.clone())
        };
        if old.as_deref().unwrap_or_default() == &**marks {
            return false;
        }
        self.index = self
            .by_extension
            .values()
            .flat_map(|marks| marks.iter())
            .map(|mark| {
                (
                    PathBuf::from(&mark.path),
                    ResolvedMark {
                        badge: mark.badge.clone().map(Into::into),
                        tone: mark.tone,
                        tooltip: mark.tooltip.clone().map(Into::into),
                    },
                )
            })
            .collect();
        true
    }

    /// The mark of `path`.
    pub(crate) fn get(&self, path: &std::path::Path) -> Option<&ResolvedMark> {
        self.index.get(path)
    }

    /// Whether any extension marks any file.
    pub(crate) fn is_empty(&self) -> bool {
        self.index.is_empty()
    }
}

/// The mark the explorer draws on `path`, if an extension set one.
pub(crate) fn file_mark(path: &std::path::Path, cx: &App) -> Option<ResolvedMark> {
    let marks = &cx.try_global::<Extensions>()?.file_marks;
    if marks.is_empty() {
        return None;
    }
    marks.get(path).cloned()
}

/// Replaces the marks of `extension`. Whether the explorer has to be drawn again.
pub(crate) fn set_file_marks(extension: &str, marks: &Arc<[FileMark]>, cx: &mut App) -> bool {
    cx.has_global::<Extensions>()
        && cx
            .global_mut::<Extensions>()
            .file_marks
            .set(extension, marks)
}

/// Tells the extensions that watch files what changed in the open folders.
pub(crate) fn files_changed(changes: &[PathChange], cx: &App) {
    let Some(extensions) = cx.try_global::<Extensions>() else {
        return;
    };
    if extensions.list.is_empty() {
        return;
    }
    extensions.host.files_changed(changes.to_vec());
}

/// Passes on what happened in a terminal an extension started.
pub(crate) fn terminal_event(extension: &str, id: u64, event: TerminalEvent, cx: &App) {
    if let Some(extensions) = cx.try_global::<Extensions>() {
        extensions.host.terminal_event(extension, id, event);
    }
}

/// Tells an extension that the person cancelled the progress notice `id`.
pub(crate) fn cancel_progress(extension: &str, id: u64, cx: &App) {
    if let Some(extensions) = cx.try_global::<Extensions>() {
        extensions.host.cancel_progress(extension, id);
    }
}

/// Asks the test provider `provider` for something, in words when it cannot be done.
pub(crate) fn test_request(provider: &str, request: TestRequest, cx: &App) -> Result<(), String> {
    let extensions = cx
        .try_global::<Extensions>()
        .ok_or_else(|| "Extensions are not loaded.".to_owned())?;
    extensions
        .host
        .test_request(provider, request)
        .map_err(|error| error.to_string())
}

/// A test provider an extension declares.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ProviderDecl {
    pub extension: String,
    pub id: String,
    pub name: String,
    pub debug: bool,
}

/// The test providers of the extensions that are switched on.
pub(crate) fn test_providers(cx: &App) -> Vec<ProviderDecl> {
    cx.try_global::<Extensions>()
        .into_iter()
        .flat_map(|extensions| &extensions.list)
        .flat_map(|extension| {
            extension
                .manifest
                .test_providers
                .iter()
                .map(|provider| ProviderDecl {
                    extension: extension.manifest.id.clone(),
                    id: provider.id.clone(),
                    name: provider.name.clone(),
                    debug: provider.debug,
                })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mark(path: &str, badge: &str, tone: Tone) -> FileMark {
        FileMark {
            path: path.to_owned(),
            badge: Some(badge.to_owned()),
            tone,
            tooltip: None,
        }
    }

    #[test]
    fn marks_replace_what_the_extension_set_before_and_the_last_one_wins_a_path() {
        let mut marks = FileMarks::default();
        assert!(marks.set("acme.a", &Arc::from([mark("/p/x", "A", Tone::Info)])));
        assert!(marks.set("acme.b", &Arc::from([mark("/p/x", "B", Tone::Error)])));
        let shown = marks.get(std::path::Path::new("/p/x")).expect("marked");
        assert_eq!(shown.badge.as_deref(), Some("B"));

        // The same marks again change nothing.
        assert!(!marks.set("acme.b", &Arc::from([mark("/p/x", "B", Tone::Error)])));
        // Clearing the last one leaves the first showing.
        assert!(marks.set("acme.b", &Arc::from([])));
        let shown = marks.get(std::path::Path::new("/p/x")).expect("marked");
        assert_eq!(shown.badge.as_deref(), Some("A"));
        assert!(marks.set("acme.a", &Arc::from([])));
        assert!(marks.is_empty());
        // Clearing what was never set is no change.
        assert!(!marks.set("acme.a", &Arc::from([])));
    }
}
