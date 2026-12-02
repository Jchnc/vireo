//! Opening a file too large to wait for: its start is shown at once and the rest is read in the
//! background while the editor keeps to what it has, so that looking and scrolling go on and
//! only edits and saves wait.
//!
//! The window says so while it waits: the tab turns its icon into a spinner, the editor shows
//! how much has been read, a key that would change the text or a save that would write it says
//! why it did not, and a rest that cannot be read is told, in the editor and in a toast, with a
//! way to try again.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use futures::future::{Either, select};
use vireo_editor_core::{Buffer, Editor, ReadProgress};
use vireo_editor_view::EditorView;
use vireo_ui::confirm::alert;
use vireo_ui::form::ButtonKind;
use vireo_ui::gpui::component::WindowExt as _;
use vireo_ui::gpui::{App, Context, Entity, Window};
use vireo_ui::toast::Toast;

use super::{Workspace, file_name};

/// What of a large file is read first, enough for a screen of it and a long way beyond.
const FIRST_SCREEN_BYTES: usize = 256 << 10;

/// How often the editor is asked to show how far the reading has got.
const PROGRESS_TICK: Duration = Duration::from_millis(100);

/// Names the toast that says a file cannot be saved yet, so that asking again replaces it.
struct StillLoading;

/// Names the toast that says the rest of a file could not be read.
struct ReadFailed;

/// Reads the start of a large file into a buffer that cannot be edited or saved, which is the
/// first screen of it; see [`Buffer::open_start`].
fn load_start(path: &Path) -> Result<Buffer, String> {
    Buffer::open_start(path, FIRST_SCREEN_BYTES).map_err(|err| err.to_string())
}

/// Reads all of a large file, telling `progress` how far it has got.
fn load_rest(path: &Path, progress: &Arc<ReadProgress>) -> Result<Buffer, String> {
    Buffer::open_observed(path, progress).map_err(|err| err.to_string())
}

/// What a save of `name` says when it has to wait, or cannot happen, for the file being only
/// partly there.
fn saving_message(name: &str, failed: bool) -> String {
    if failed {
        format!(
            "{name} cannot be saved: only the start of the file could be read, and saving it would lose the rest."
        )
    } else {
        format!(
            "{name} cannot be saved until it has loaded: only the start of the file is here, and saving now would lose the rest."
        )
    }
}

impl Workspace {
    /// Opens a large file in two steps, so that its first screen is there at once: the start
    /// of it is read and shown, and cannot be edited or saved while it is all there is, and the
    /// whole file is read in the background, once the first screen is there so that the two do
    /// not compete for the disk, and takes its place when it arrives, with what was on screen
    /// where it was. The window keeps responding meanwhile.
    pub(super) fn open_large(path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        let start = cx.background_executor().spawn({
            let path = path.clone();
            async move { load_start(&path) }
        });
        cx.spawn_in(window, async move |this, cx| {
            let start = start.await;
            let _ = this.update_in(cx, |this, window, cx| {
                // Opened twice while the first read was in flight: the first open reads it.
                if let Some(editor) = this.open_editor(&path, cx) {
                    this.activate_editor(&editor, window, cx);
                    return;
                }
                match start.map(Editor::new) {
                    Ok(editor) => {
                        this.add_item(editor, Some(path.clone()), true, window, cx);
                        this.read_the_rest(&path, window, cx);
                    }
                    Err(message) => {
                        alert(window, cx, "The file could not be opened.", &message);
                        this.file_arrived(&path, window, cx);
                    }
                }
            });
        })
        .detach();
    }

    /// Reads what of the large file at `path` its editor does not have yet, in the background,
    /// and gives it to the editor when it is all there; the editor shows how far it has got.
    fn read_the_rest(&mut self, path: &Path, window: &mut Window, cx: &mut Context<Self>) {
        let Some(editor) = self.open_editor(path, cx) else {
            return;
        };
        let Some(progress) = editor.read(cx).read_progress() else {
            return;
        };
        let mut reading = cx.background_executor().spawn({
            let (path, progress) = (path.to_path_buf(), progress);
            async move { load_rest(&path, &progress) }
        });
        let path = path.to_path_buf();
        cx.spawn_in(window, async move |this, cx| {
            let whole = loop {
                let tick = cx.background_executor().timer(PROGRESS_TICK);
                match select(reading, tick).await {
                    Either::Left((whole, _)) => break whole,
                    Either::Right(((), unfinished)) => {
                        reading = unfinished;
                        editor.update(cx, |view, cx| view.loading_changed(cx));
                    }
                }
            };
            let _ = this.update_in(cx, |this, window, cx| {
                this.large_file_read(&path, whole, window, cx);
            });
        })
        .detach();
    }

    /// Gives the editor that shows the start of a large file the whole of it. Where the rest
    /// cannot be read, which a file that is not text all through, one that was removed or one
    /// that cannot be opened again is, the editor keeps what it has, read-only, and says why.
    fn large_file_read(
        &mut self,
        path: &Path,
        whole: Result<Buffer, String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Closed meanwhile: nothing waits for it.
        let Some(editor) = self.open_editor(path, cx) else {
            return;
        };
        match whole {
            Ok(buffer) => {
                editor.update(cx, |view, cx| view.finish_loading(buffer, window, cx));
            }
            Err(message) => Self::large_file_failed(&editor, path, &message, window, cx),
        }
        self.file_arrived(path, window, cx);
    }

    /// Tells that the rest of the file of `editor` could not be read, in the editor and in a
    /// toast that offers another try; the editor stays as it is, read-only.
    fn large_file_failed(
        editor: &Entity<EditorView>,
        path: &Path,
        message: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(progress) = editor.read(cx).read_progress() {
            progress.fail(message);
        }
        editor.update(cx, |view, cx| view.loading_changed(cx));
        let workspace = cx.entity().downgrade();
        let path = path.to_path_buf();
        window.push_notification(
            Toast::error(message.to_owned())
                .title(format!(
                    "The rest of {} could not be read",
                    file_name(Some(&path))
                ))
                .action(
                    "Retry",
                    ButtonKind::Secondary,
                    move |window: &mut Window, cx: &mut App| {
                        let _ = workspace.update(cx, |this, cx| {
                            this.retry_reading(&path, window, cx);
                        });
                    },
                )
                .replacing::<ReadFailed>(),
            cx,
        );
    }

    /// Tries again to read the rest of the file of `editor`, which could not be read.
    pub(super) fn retry_reading_of(
        &mut self,
        editor: &Entity<EditorView>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(path) = editor.read(cx).path().map(Path::to_path_buf) {
            self.retry_reading(&path, window, cx);
        }
    }

    /// Tries again to read the rest of the large file at `path`, after a failure.
    fn retry_reading(&mut self, path: &Path, window: &mut Window, cx: &mut Context<Self>) {
        let Some(editor) = self.open_editor(path, cx) else {
            return;
        };
        let Some(progress) = editor.read(cx).read_progress() else {
            return;
        };
        // Two reads at once would count each other's bytes: one is enough.
        if progress.failure().is_none() {
            return;
        }
        progress.restart();
        editor.update(cx, |view, cx| view.loading_changed(cx));
        self.read_the_rest(path, window, cx);
    }

    /// Whether `editor` has only the start of its file and so cannot be saved, in which case
    /// the person who asked to save it is told why, once, in a toast. `quietly` is for saves
    /// that nobody asked for, such as auto save, which wait without a word.
    pub(super) fn refuse_to_save_partial(
        editor: &Entity<EditorView>,
        quietly: bool,
        window: &mut Window,
        cx: &mut App,
    ) -> bool {
        let view = editor.read(cx);
        let Some(progress) = view.read_progress() else {
            return false;
        };
        if !quietly {
            let message = saving_message(&file_name(view.path()), progress.failure().is_some());
            window.push_notification(
                Toast::info(message)
                    .title("Not saved yet")
                    .replacing::<StillLoading>(),
                cx,
            );
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use std::fmt::Write as _;

    use super::*;

    #[test]
    fn a_save_that_waits_says_the_file_is_loading_and_one_that_cannot_happen_says_why() {
        let waiting = saving_message("big.log", false);
        assert!(waiting.starts_with("big.log cannot be saved until it has loaded"));
        let failed = saving_message("big.log", true);
        assert!(failed.contains("could be read") && !failed.contains("until"));
    }

    #[test]
    fn the_start_of_a_file_reads_in_the_buffer_of_a_progress_of_the_files_size() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("many.txt");
        let mut text = String::new();
        for n in 0..60_000 {
            writeln!(text, "line {n}").unwrap();
        }
        std::fs::write(&path, &text).unwrap();
        let start = load_start(&path).unwrap();
        let progress = start.progress().expect("the start is in progress").clone();
        assert_eq!(progress.total(), text.len() as u64);
        let whole = load_rest(&path, &progress).unwrap();
        assert_eq!(progress.read(), text.len() as u64);
        assert_eq!(whole.line_count(), 60_001);
    }
}
