//! The files that pages edit.
//!
//! A tab of a page that edits a file keeps the text the page last set and the text the file held
//! when it was read or written last, which tell whether it has unsaved changes. It keeps what
//! the text was before each change too, so that Ctrl+Z and Ctrl+Y step through them, and it
//! follows the file when another program changes it: silently when the page has no unsaved
//! changes, and by asking, in a toast, when it has.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use vireo_extensions::{DocumentChange, DocumentSnapshot};
use vireo_fs::Fs;
use vireo_project::{ChangeKind, PathChange};
use vireo_ui::confirm::{Kind, Prompt, confirm};
use vireo_ui::form::ButtonKind;
use vireo_ui::gpui::component::WindowExt as _;
use vireo_ui::gpui::{App, AppContext as _, Context, EntityId, Window};
use vireo_ui::toast::Toast;

use super::pages::{Contents, SurfaceTab, surface_key};
use super::{Then, Workspace};
use crate::actions::{RedoDocument, UndoDocument};
use crate::extensions::{self, EditorDecl};
use crate::view_state::same_path;

/// The biggest file an extension's editor is given, in bytes.
const MAX_DOCUMENT: u64 = 8 * 1024 * 1024;

/// How many steps back Ctrl+Z goes.
const HISTORY_STEPS: usize = 200;

/// How much text the steps back may hold together, in bytes.
const HISTORY_BYTES: usize = 32 * 1024 * 1024;

/// Changes that follow each other this closely are one step, as typing is.
const TYPING_PAUSE: Duration = Duration::from_millis(500);

/// The texts a document had before its changes, and those that were stepped back over.
#[derive(Default)]
struct History {
    past: Vec<Arc<str>>,
    future: Vec<Arc<str>>,
    last_change: Option<Instant>,
}

impl History {
    /// Notes that the text was `before` when a change came at `now`.
    fn record(&mut self, before: &Arc<str>, now: Instant) {
        self.future.clear();
        let continues = self
            .last_change
            .is_some_and(|last| now.duration_since(last) < TYPING_PAUSE);
        self.last_change = Some(now);
        if continues && !self.past.is_empty() {
            return;
        }
        self.past.push(Arc::clone(before));
        while self.past.len() > HISTORY_STEPS
            || self.past.iter().map(|text| text.len()).sum::<usize>() > HISTORY_BYTES
        {
            self.past.remove(0);
        }
    }

    /// The text one step back, when `current` is the text now.
    fn undo(&mut self, current: &Arc<str>) -> Option<Arc<str>> {
        let before = self.past.pop()?;
        self.future.push(Arc::clone(current));
        self.last_change = None;
        Some(before)
    }

    /// The text one step forward again, when `current` is the text now.
    fn redo(&mut self, current: &Arc<str>) -> Option<Arc<str>> {
        let after = self.future.pop()?;
        self.past.push(Arc::clone(current));
        self.last_change = None;
        Some(after)
    }

    fn clear(&mut self) {
        *self = Self::default();
    }
}

/// What a document does with the text another program wrote to its file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Meeting {
    /// Nothing is new: the file is what the document last read or wrote, or what it asked about.
    Ignore,
    /// The page has no changes to lose: it follows the file.
    Reload,
    /// The page has changes, and the file differs from them: the person says which to keep.
    Ask,
}

/// What a tab holds of the file it edits.
pub(in crate::workspace) struct SurfaceDocument {
    pub(in crate::workspace) path: PathBuf,
    /// What the page last set, which is what the file holds after a save.
    pub(in crate::workspace) text: Arc<str>,
    /// What the file held when it was read or written last.
    pub(in crate::workspace) saved: Arc<str>,
    history: History,
    /// What the file held when the person was last asked what to do about it.
    asked: Option<Arc<str>>,
}

impl SurfaceDocument {
    /// A document of the file `path`, which holds `text`.
    pub(in crate::workspace) fn new(path: PathBuf, text: String) -> Self {
        let text: Arc<str> = text.into();
        Self {
            path,
            saved: Arc::clone(&text),
            text,
            history: History::default(),
            asked: None,
        }
    }

    pub(super) fn snapshot(&self) -> DocumentSnapshot {
        DocumentSnapshot {
            path: self.path.display().to_string(),
            text: Arc::clone(&self.text),
            saved: Arc::clone(&self.saved),
        }
    }

    pub(super) fn is_dirty(&self) -> bool {
        self.text != self.saved
    }

    /// Takes the text a page set, remembering the one it replaces. Whether it was new.
    fn set(&mut self, text: Arc<str>, now: Instant) -> bool {
        if text == self.text {
            return false;
        }
        self.history.record(&self.text, now);
        self.text = text;
        true
    }

    /// Steps back, or forward when `forward`. Whether there was a step to take.
    fn step(&mut self, forward: bool) -> bool {
        let text = if forward {
            self.history.redo(&self.text)
        } else {
            self.history.undo(&self.text)
        };
        text.is_some_and(|text| {
            self.text = text;
            true
        })
    }

    /// Takes the text of the file as what there is, with no changes and nothing to step back to.
    fn reload(&mut self, text: Arc<str>) {
        self.text = Arc::clone(&text);
        self.saved = text;
        self.history.clear();
        self.asked = None;
    }

    /// Decides what to do with `disk`, the text the file holds now.
    fn meet(&mut self, disk: &Arc<str>) -> Meeting {
        if *disk == self.saved {
            Meeting::Ignore
        } else if *disk == self.text {
            // The file holds what the page has: it was written from here, or by someone who
            // agrees.
            self.saved = Arc::clone(disk);
            self.asked = None;
            Meeting::Ignore
        } else if !self.is_dirty() {
            Meeting::Reload
        } else if self.asked.as_ref() == Some(disk) {
            Meeting::Ignore
        } else {
            self.asked = Some(Arc::clone(disk));
            Meeting::Ask
        }
    }
}

/// Whether two paths name the same file.
fn same_file(a: &Path, b: &Path) -> bool {
    let spelled = |path: &Path| path.to_string_lossy().replace('\\', "/");
    same_path(&spelled(a), &spelled(b))
}

/// The text of the file `path` on `fs`, or what to tell the person when it cannot be given to a
/// page.
pub(super) async fn read_document(fs: Arc<dyn Fs>, path: PathBuf) -> Result<String, String> {
    let failed = |error: &dyn std::fmt::Display| format!("{}: {error}", path.display());
    let size = fs.metadata(&path).await.map_err(|e| failed(&e))?.len;
    if size > MAX_DOCUMENT {
        return Err(format!(
            "{} is too large to open in an extension's editor.",
            path.display()
        ));
    }
    let bytes = fs.read(&path).await.map_err(|e| failed(&e))?;
    String::from_utf8(bytes).map_err(|_| failed(&"the file is not UTF-8 text"))
}

impl Workspace {
    /// The file system that holds `path`: the host's for a file of a remote folder, which no
    /// disk of this computer has.
    pub(super) fn document_fs(&self, path: &Path) -> Arc<dyn Fs> {
        self.remote_fs(path).unwrap_or_else(vireo_fs::local)
    }

    /// Does what a page asked of the document it edits.
    pub(super) fn change_document(
        &mut self,
        key: &str,
        change: DocumentChange,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(at) = self.surface_at(key) else {
            return;
        };
        match change {
            DocumentChange::Set(text) => {
                if let Some(document) = &mut self.extensions_ui.surfaces[at].document {
                    document.set(text.into(), Instant::now());
                    extensions::set_document(key, Some(document.snapshot()), cx);
                }
                cx.notify();
            }
            DocumentChange::Save => {
                let id = self.extensions_ui.surfaces[at].body.entity_id();
                self.save_surface_then(id, window, cx, Box::new(|_, _, _| {}));
            }
            DocumentChange::Revert => self.revert_surface(at, window, cx),
        }
    }

    /// Steps the document of the page showing back, from Ctrl+Z.
    pub(super) fn undo_document(
        &mut self,
        _: &UndoDocument,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.step_document(false, cx);
    }

    /// Steps the document of the page showing forward again, from Ctrl+Y.
    pub(super) fn redo_document(
        &mut self,
        _: &RedoDocument,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.step_document(true, cx);
    }

    /// Steps the document of the page showing. Without one, the keys are not for it.
    fn step_document(&mut self, forward: bool, cx: &mut Context<Self>) {
        let Some(id) = self.active_surface_id() else {
            cx.propagate();
            return;
        };
        let Some(tab) = self.surface_of_mut(id) else {
            return;
        };
        let key = tab.key.clone();
        let Some(document) = tab.document.as_mut() else {
            cx.propagate();
            return;
        };
        if document.step(forward) {
            extensions::set_document(&key, Some(document.snapshot()), cx);
            extensions::document_changed(&key, cx);
            cx.notify();
        }
    }

    /// Throws the changes of a page's document away and reads the file again.
    fn revert_surface(&mut self, at: usize, window: &mut Window, cx: &mut Context<Self>) {
        let tab = &self.extensions_ui.surfaces[at];
        let id = tab.body.entity_id();
        let Some(path) = tab.document.as_ref().map(|document| document.path.clone()) else {
            return;
        };
        let fs = self.document_fs(&path);
        Self::read_into_surface(id, fs, path, true, window, cx);
    }

    /// Reads the file `path` of `fs` off the interface's thread and gives the text to the
    /// document of the tab `id`: as what the page has when `replacing`, otherwise as what the
    /// file holds.
    fn read_into_surface(
        id: EntityId,
        fs: Arc<dyn Fs>,
        path: PathBuf,
        replacing: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        cx.spawn_in(window, async move |this, cx| {
            let read = cx.background_spawn(read_document(fs, path)).await;
            let _ = this.update_in(cx, |this, window, cx| match read {
                Ok(text) if replacing => this.reload_surface(id, text.into(), cx),
                Ok(text) => this.disk_changed(id, &text.into(), window, cx),
                Err(message) => window.push_notification(Toast::error(message), cx),
            });
        })
        .detach();
    }

    /// Gives the document of the tab `id` the text of its file, as what it has now.
    fn reload_surface(&mut self, id: EntityId, text: Arc<str>, cx: &mut Context<Self>) {
        let Some(tab) = self.surface_of_mut(id) else {
            return;
        };
        let key = tab.key.clone();
        let Some(document) = tab.document.as_mut() else {
            return;
        };
        document.reload(text);
        extensions::set_document(&key, Some(document.snapshot()), cx);
        extensions::document_changed(&key, cx);
        cx.notify();
    }

    pub(super) fn surface_of_mut(&mut self, id: EntityId) -> Option<&mut SurfaceTab> {
        self.extensions_ui
            .surfaces
            .iter_mut()
            .find(|tab| tab.body.entity_id() == id)
    }

    /// Looks at the files of the pages that others changed, after files of the folders changed.
    pub(super) fn surfaces_files_changed(
        &mut self,
        changes: &[PathChange],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let touched: Vec<(EntityId, PathBuf)> = self
            .extensions_ui
            .surfaces
            .iter()
            .filter_map(|tab| {
                let document = tab.document.as_ref()?;
                changes
                    .iter()
                    .any(|change| {
                        change.kind != ChangeKind::Removed
                            && same_file(&change.path, &document.path)
                    })
                    .then(|| (tab.body.entity_id(), document.path.clone()))
            })
            .collect();
        for (id, path) in touched {
            let fs = self.document_fs(&path);
            Self::read_into_surface(id, fs, path, false, window, cx);
        }
    }

    /// Takes in `disk`, what the file of the tab `id` holds after another program wrote it.
    fn disk_changed(
        &mut self,
        id: EntityId,
        disk: &Arc<str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(document) = self
            .surface_of_mut(id)
            .and_then(|tab| tab.document.as_mut())
        else {
            return;
        };
        match document.meet(disk) {
            Meeting::Ignore => {}
            Meeting::Reload => self.reload_surface(id, Arc::clone(disk), cx),
            Meeting::Ask => self.ask_about_change(id, Arc::clone(disk), window, cx),
        }
    }

    /// Asks, without stopping anything, whether to take what another program wrote or keep what
    /// the page has.
    fn ask_about_change(
        &mut self,
        id: EntityId,
        disk: Arc<str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(tab) = self.surface_of(id) else {
            return;
        };
        let name = tab
            .document
            .as_ref()
            .and_then(|document| document.path.file_name())
            .map_or_else(String::new, |name| name.to_string_lossy().into_owned());
        let (take, keep) = (cx.entity().downgrade(), cx.entity().downgrade());
        let kept = Arc::clone(&disk);
        let toast = Toast::warning(format!(
            "{name} was changed by another program, and you have unsaved changes in it."
        ))
        .title("Changed on disk")
        .action("Reload", ButtonKind::Danger, move |_, cx: &mut App| {
            let _ = take.update(cx, |this, cx| {
                this.reload_surface(id, Arc::clone(&disk), cx);
            });
        })
        .action(
            "Keep Mine",
            ButtonKind::Secondary,
            move |_, cx: &mut App| {
                let _ = keep.update(cx, |this, cx| this.keep_surface(id, Arc::clone(&kept), cx));
            },
        );
        window.push_notification(toast, cx);
    }

    /// Keeps what the page has over `disk`: the file counts as read, so that the page differs
    /// from it and saving writes the page's text.
    fn keep_surface(&mut self, id: EntityId, disk: Arc<str>, cx: &mut Context<Self>) {
        let Some(tab) = self.surface_of_mut(id) else {
            return;
        };
        let key = tab.key.clone();
        if let Some(document) = tab.document.as_mut() {
            document.saved = disk;
            extensions::set_document(&key, Some(document.snapshot()), cx);
            cx.notify();
        }
    }

    /// Writes the document of the tab `id`, then runs `then`; a failure says so and runs nothing.
    pub(super) fn save_surface_then(
        &mut self,
        id: EntityId,
        window: &mut Window,
        cx: &mut Context<Self>,
        then: Then,
    ) {
        let Some(tab) = self.surface_of(id) else {
            return;
        };
        let Some(document) = &tab.document else {
            then(self, window, cx);
            return;
        };
        let (key, path, text, saved) = (
            tab.key.clone(),
            document.path.clone(),
            Arc::clone(&document.text),
            Arc::clone(&document.saved),
        );
        let fs = self.document_fs(&path);
        cx.spawn_in(window, async move |this, cx| {
            // A file that another program changed since the page read it is not written over
            // without asking, whether or not anything noticed the change.
            let name = file_name(&path);
            let on_disk = cx
                .background_spawn(fs.read(&path))
                .await
                .ok()
                .and_then(|bytes| String::from_utf8(bytes).ok());
            if on_disk.is_some_and(|disk| disk != *saved && disk != *text) {
                let answer = this.update_in(cx, |_, window, cx| {
                    confirm(
                        window,
                        cx,
                        Prompt::new(format!("Overwrite {name}?"))
                            .kind(Kind::Warning)
                            .message(format!(
                                "{name} was changed on disk after it was opened here. Saving \
                                 replaces what is there with your version."
                            ))
                            .primary("Overwrite"),
                    )
                });
                let Ok(answer) = answer else {
                    return;
                };
                if !answer.await.accepted() {
                    return;
                }
            }
            let written = cx
                .background_spawn(fs.write(&path, text.as_bytes().to_vec()))
                .await;
            let _ = this.update_in(cx, |this, window, cx| match written {
                Ok(()) => {
                    if let Some(tab) = this.surface_of_mut(id)
                        && let Some(document) = &mut tab.document
                    {
                        document.saved = text;
                        document.asked = None;
                        extensions::set_document(&key, Some(document.snapshot()), cx);
                        // The page was drawn when it asked to save, before the file was written.
                        extensions::document_changed(&key, cx);
                    }
                    cx.notify();
                    then(this, window, cx);
                }
                Err(error) => {
                    let note = Toast::error(format!("{}: {error}", path.display()))
                        .title("The file could not be saved");
                    window.push_notification(note, cx);
                }
            });
        })
        .detach();
    }

    /// Saves the document of the page showing, if it has one. Whether there was one.
    pub(super) fn save_active_surface(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(key) = self.area.groups.focused_group().active_tab().copied() else {
            return false;
        };
        let Some(tab) = self.surface_for(key).filter(|tab| tab.document.is_some()) else {
            return false;
        };
        let id = tab.body.entity_id();
        self.save_surface_then(id, window, cx, Box::new(|_, _, _| {}));
        true
    }

    /// Opens the file `path` in the editor of an extension: the file is read, then shown in a
    /// tab of the editor's page whose instance is the path.
    pub(crate) fn open_in_extension_editor(
        &mut self,
        path: PathBuf,
        editor: &EditorDecl,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (extension, page) = (editor.extension.clone(), editor.page.clone());
        let instance = path.display().to_string();
        let key = surface_key(&page, Some(&instance));
        if let Some(id) = self
            .surface_at(&key)
            .map(|at| self.extensions_ui.surfaces[at].body.entity_id())
        {
            self.show_surface_tab(id, window, cx);
            return;
        }
        let reading = read_document(self.document_fs(&path), path.clone());
        cx.spawn_in(window, async move |this, cx| {
            let read = cx.background_spawn(reading).await;
            let _ = this.update_in(cx, |this, window, cx| match read {
                Ok(text) => {
                    let title = path
                        .file_name()
                        .map(|name| name.to_string_lossy().into_owned());
                    let contents = Contents {
                        document: Some(SurfaceDocument::new(path, text)),
                        ..Contents::default()
                    };
                    this.open_surface(
                        &extension,
                        &page,
                        Some(&instance),
                        title,
                        None,
                        contents,
                        window,
                        cx,
                    );
                }
                Err(message) => window.push_notification(Toast::error(message), cx),
            });
        })
        .detach();
    }

    /// Opens `path` in the editor an extension declares for its type, when one is the default.
    /// Whether it did.
    pub(super) fn open_with_default_editor(
        &mut self,
        path: &Path,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(name) = path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
        else {
            return false;
        };
        let Some(editor) = extensions::editors_for(&name, cx)
            .into_iter()
            .find(|editor| editor.default)
            .cloned()
        else {
            return false;
        };
        self.open_in_extension_editor(path.to_path_buf(), &editor, window, cx);
        true
    }

    /// Reads the file of a tab that was open when the last run ended, then lets its page start.
    /// The tab is there at once; a file that cannot be read closes it, and says why.
    pub(super) fn restore_document(
        id: EntityId,
        fs: Arc<dyn Fs>,
        path: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        cx.spawn_in(window, async move |this, cx| {
            let read = cx.background_spawn(read_document(fs, path.clone())).await;
            let _ = this.update_in(cx, |this, window, cx| match read {
                Ok(text) => {
                    let contents = Contents {
                        document: Some(SurfaceDocument::new(path, text)),
                        ..Contents::default()
                    };
                    this.start_surface(id, contents, window, cx);
                }
                Err(message) => {
                    window.push_notification(Toast::error(message), cx);
                    this.close_surface(id, window, cx);
                }
            });
        })
        .detach();
    }
}

/// The name of the file `path` as people read it.
fn file_name(path: &Path) -> String {
    path.file_name().map_or_else(
        || path.display().to_string(),
        |name| name.to_string_lossy().into_owned(),
    )
}

#[cfg(test)]
mod tests {
    use std::io;

    use futures::FutureExt as _;
    use futures::future::{BoxFuture, ready};
    use vireo_fs::{DirEntry, FileKind, Metadata};

    use super::*;

    /// A machine that has one file, which no disk here has.
    struct Machine {
        path: PathBuf,
        bytes: Vec<u8>,
    }

    fn unsupported<T: Send + 'static>() -> BoxFuture<'static, io::Result<T>> {
        ready(Err(io::ErrorKind::Unsupported.into())).boxed()
    }

    impl Fs for Machine {
        fn read(&self, path: &Path) -> BoxFuture<'static, io::Result<Vec<u8>>> {
            let found = (path == self.path).then(|| self.bytes.clone());
            ready(found.ok_or_else(|| io::ErrorKind::NotFound.into())).boxed()
        }

        fn metadata(&self, path: &Path) -> BoxFuture<'static, io::Result<Metadata>> {
            let found = (path == self.path).then_some(Metadata {
                kind: FileKind::File,
                len: self.bytes.len() as u64,
                modified: None,
                readonly: false,
            });
            ready(found.ok_or_else(|| io::ErrorKind::NotFound.into())).boxed()
        }

        fn write(&self, _: &Path, _: Vec<u8>) -> BoxFuture<'static, io::Result<()>> {
            unsupported()
        }

        fn read_dir(&self, _: &Path) -> BoxFuture<'static, io::Result<Vec<DirEntry>>> {
            unsupported()
        }

        fn create_dir(&self, _: &Path) -> BoxFuture<'static, io::Result<()>> {
            unsupported()
        }

        fn remove(&self, _: &Path) -> BoxFuture<'static, io::Result<()>> {
            unsupported()
        }

        fn rename(&self, _: &Path, _: &Path) -> BoxFuture<'static, io::Result<()>> {
            unsupported()
        }

        fn is_local(&self) -> bool {
            false
        }
    }

    /// What reading `plan.board.json` of a machine that holds `bytes` there gives.
    fn read_from(bytes: &[u8]) -> Result<String, String> {
        let path = PathBuf::from(if cfg!(windows) {
            r"\\vireo-ssh\box\home\plan.board.json"
        } else {
            "/vireo-ssh/box/home/plan.board.json"
        });
        let machine = Machine {
            path: path.clone(),
            bytes: bytes.to_vec(),
        };
        futures::executor::block_on(read_document(Arc::new(machine), path))
    }

    #[test]
    fn a_document_of_a_remote_folder_is_read_through_its_file_system() {
        let text = r#"{"cards":[]}"#;
        assert_eq!(read_from(text.as_bytes()).as_deref(), Ok(text));
    }

    #[test]
    fn a_document_that_is_not_text_or_is_too_large_is_refused_with_its_path() {
        let not_text = read_from(&[0xff, 0xfe, 0x00]).unwrap_err();
        assert!(
            not_text.contains("plan.board.json") && not_text.contains("UTF-8"),
            "{not_text}"
        );
        let large = read_from(&vec![b' '; usize::try_from(MAX_DOCUMENT).unwrap() + 1]);
        assert!(large.unwrap_err().contains("too large"));
    }

    fn text(text: &str) -> Arc<str> {
        text.into()
    }

    fn document(text: &str, saved: &str) -> SurfaceDocument {
        let mut document = SurfaceDocument::new(PathBuf::from("a.json"), saved.to_owned());
        document.text = self::text(text);
        document
    }

    #[test]
    fn a_document_is_dirty_when_its_text_is_not_what_was_saved() {
        assert!(!document("{}", "{}").is_dirty());
        assert!(document("{ }", "{}").is_dirty());
        assert_eq!(document("a", "b").snapshot().path, "a.json");
    }

    #[test]
    fn changes_step_back_and_forward_again() {
        let start = Instant::now();
        let mut document = document("a", "a");
        assert!(document.set(text("b"), start));
        assert!(document.set(text("c"), start + TYPING_PAUSE));
        assert!(document.step(false));
        assert_eq!(&*document.text, "b");
        assert!(document.step(false));
        assert_eq!(&*document.text, "a");
        assert!(!document.step(false));
        assert!(document.step(true));
        assert_eq!(&*document.text, "b");
    }

    #[test]
    fn a_change_after_stepping_back_ends_the_steps_forward() {
        let start = Instant::now();
        let mut document = document("a", "a");
        document.set(text("b"), start);
        document.step(false);
        document.set(text("c"), start + TYPING_PAUSE * 2);
        assert!(!document.step(true));
        assert!(document.step(false));
        assert_eq!(&*document.text, "a");
    }

    #[test]
    fn typing_in_a_burst_is_one_step() {
        let start = Instant::now();
        let mut document = document("", "");
        for (at, typed) in ["h", "he", "hel"].into_iter().enumerate() {
            let at = u32::try_from(at).unwrap();
            document.set(text(typed), start + Duration::from_millis(100) * at);
        }
        assert!(document.step(false));
        assert_eq!(&*document.text, "");
        assert!(!document.step(false));
    }

    #[test]
    fn a_text_the_page_already_has_is_no_change() {
        let mut document = document("a", "a");
        assert!(!document.set(text("a"), Instant::now()));
        assert!(!document.step(false));
    }

    #[test]
    fn the_steps_are_limited() {
        let start = Instant::now();
        let mut history = History::default();
        for step in 0..HISTORY_STEPS + 20 {
            let before = text(&step.to_string());
            let step = u32::try_from(step).unwrap();
            history.record(&before, start + TYPING_PAUSE * (step + 1));
        }
        assert_eq!(history.past.len(), HISTORY_STEPS);
        assert_eq!(&*history.past[0], "20");
    }

    #[test]
    fn a_file_that_others_changed_is_followed_when_there_is_nothing_to_lose() {
        let mut document = document("a", "a");
        assert_eq!(document.meet(&text("a")), Meeting::Ignore);
        assert_eq!(document.meet(&text("b")), Meeting::Reload);
    }

    #[test]
    fn a_file_that_holds_what_the_page_has_is_not_a_change() {
        let mut document = document("b", "a");
        assert_eq!(document.meet(&text("b")), Meeting::Ignore);
        assert!(!document.is_dirty());
    }

    #[test]
    fn a_page_with_changes_is_asked_about_once_for_each_text_on_disk() {
        let mut document = document("mine", "a");
        assert_eq!(document.meet(&text("theirs")), Meeting::Ask);
        assert_eq!(document.meet(&text("theirs")), Meeting::Ignore);
        assert_eq!(document.meet(&text("theirs again")), Meeting::Ask);
    }

    #[test]
    fn reloading_forgets_the_steps() {
        let start = Instant::now();
        let mut document = document("a", "a");
        document.set(text("b"), start);
        document.reload(text("c"));
        assert!(!document.is_dirty());
        assert!(!document.step(false));
    }

    #[test]
    fn paths_are_the_same_file_by_the_spelling_the_system_goes_by() {
        assert!(same_file(Path::new("a/b.json"), Path::new("a/b.json")));
        assert!(!same_file(Path::new("a/b.json"), Path::new("a/c.json")));
        if cfg!(windows) {
            assert!(same_file(
                Path::new("C:/A/b.json"),
                Path::new("c:\\a\\B.json")
            ));
        }
    }
}
