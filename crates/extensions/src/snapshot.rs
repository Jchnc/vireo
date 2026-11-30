//! What extension threads may read without asking the interface: the state
//! the interface pushes to the host when it changes.

use std::collections::HashMap;
use std::fmt;
use std::path::PathBuf;
use std::sync::mpsc::Sender;
use std::sync::{Arc, PoisonError, RwLock};

use ropey::Rope;
use serde_json::{Map, Value};
use vireo_fs::Fs;

use crate::languages::Providers;
use crate::storage::{Storage, WorkspaceKey};
use crate::worker::Job;

/// A place in a document. Both parts count from zero; `column` counts
/// characters, not bytes.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord)]
pub struct Position {
    /// Line, where the first line is 0.
    pub line: u32,
    /// Character within the line, where the first one is 0.
    pub column: u32,
}

impl Position {
    /// A position from its line and column.
    pub const fn new(line: u32, column: u32) -> Self {
        Self { line, column }
    }
}

/// A selection: the anchor stays where it was put, the head moves.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Selection {
    /// The end that stays when the selection grows.
    pub anchor: Position,
    /// The end the cursor is at.
    pub head: Position,
}

impl Selection {
    /// The start of the selection, whichever end comes first.
    pub fn start(&self) -> Position {
        self.anchor.min(self.head)
    }

    /// The end of the selection, whichever end comes last.
    pub fn end(&self) -> Position {
        self.anchor.max(self.head)
    }
}

/// The active editor as of the last time the interface reported it. Taking
/// one is cheap: the text is a shared rope, not a copy.
#[derive(Debug, Clone)]
pub struct EditorSnapshot {
    /// Path of the file, when it has one.
    pub file: Option<String>,
    /// Language of the file as Vireo names it.
    pub language: Option<String>,
    /// The document.
    pub text: Rope,
    /// The selections, the primary one first. Never empty.
    pub selections: Vec<Selection>,
    /// Changes whenever the document does; edits made against an older
    /// version are refused.
    pub version: u64,
}

impl EditorSnapshot {
    /// Number of lines; a document that ends with a line break has an empty last line.
    pub fn line_count(&self) -> usize {
        self.text.len_lines()
    }

    /// The characters in line `line` (from 0), without its line break.
    pub fn line_len(&self, line: usize) -> Option<usize> {
        (line < self.line_count()).then(|| self.line(line).map_or(0, |text| text.chars().count()))
    }

    /// The text of line `line` (from 0), without its line break.
    pub fn line(&self, line: usize) -> Option<String> {
        (line < self.line_count()).then(|| {
            let text = self.text.line(line).to_string();
            text.trim_end_matches(['\n', '\r']).to_owned()
        })
    }
}

/// A file opened in a page of an extension that edits its type, as of the last time the
/// interface or the page's script changed it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DocumentSnapshot {
    /// Path of the file.
    pub path: String,
    /// What the file holds now, with what the page changed and has not saved.
    pub text: Arc<str>,
    /// What the file holds on disk.
    pub saved: Arc<str>,
}

impl DocumentSnapshot {
    /// Whether the page changed the text since it was saved.
    pub fn is_dirty(&self) -> bool {
        self.text != self.saved
    }
}

/// A folder open in the window, and the file system its files are on: the local disk, or the
/// machine of a remote folder, whose paths are only meaningful to that file system.
#[derive(Clone)]
pub struct Folder {
    /// The folder, as the window names it.
    pub root: PathBuf,
    /// Where the files under it are read from.
    pub fs: Arc<dyn Fs>,
}

impl Folder {
    /// A folder on this computer.
    pub fn local(root: impl Into<PathBuf>) -> Self {
        Self {
            root: root.into(),
            fs: vireo_fs::local(),
        }
    }
}

impl fmt::Debug for Folder {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Folder")
            .field("root", &self.root)
            .field("local", &self.fs.is_local())
            .finish()
    }
}

/// State shared by the interface and every extension thread.
#[derive(Default)]
pub(crate) struct Shared {
    editor: RwLock<Option<Arc<EditorSnapshot>>>,
    folders: RwLock<Vec<Folder>>,
    /// The file the open workspace is saved in, if it is.
    workspace_file: RwLock<Option<PathBuf>>,
    /// The documents open in pages, by the key of the page.
    documents: RwLock<HashMap<String, Arc<DocumentSnapshot>>>,
    /// Setting values people have set, by extension id.
    settings: RwLock<HashMap<String, Map<String, Value>>>,
    /// What extensions remember between runs.
    pub(crate) storage: Storage,
    /// The language providers the scripts registered.
    pub(crate) providers: Providers,
    /// The queue of each running extension, by id, which calls from another extension go to.
    mailboxes: RwLock<HashMap<String, Sender<Job>>>,
}

impl Shared {
    pub(crate) fn editor(&self) -> Option<Arc<EditorSnapshot>> {
        self.editor
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    pub(crate) fn set_editor(&self, snapshot: Option<EditorSnapshot>) {
        *self.editor.write().unwrap_or_else(PoisonError::into_inner) = snapshot.map(Arc::new);
    }

    pub(crate) fn document(&self, key: &str) -> Option<Arc<DocumentSnapshot>> {
        self.documents
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .get(key)
            .cloned()
    }

    pub(crate) fn set_document(&self, key: &str, document: Option<DocumentSnapshot>) {
        let mut all = self
            .documents
            .write()
            .unwrap_or_else(PoisonError::into_inner);
        match document {
            Some(document) => {
                all.insert(key.to_owned(), Arc::new(document));
            }
            None => {
                all.remove(key);
            }
        }
    }

    /// The open folders, the project first.
    pub(crate) fn folder_list(&self) -> Vec<Folder> {
        self.folders
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// The paths of the open folders.
    pub(crate) fn folders(&self) -> Vec<PathBuf> {
        self.folder_list()
            .into_iter()
            .map(|folder| folder.root)
            .collect()
    }

    pub(crate) fn set_folders(&self, folders: Vec<Folder>) {
        *self.folders.write().unwrap_or_else(PoisonError::into_inner) = folders;
    }

    pub(crate) fn set_workspace_file(&self, file: Option<PathBuf>) {
        *self
            .workspace_file
            .write()
            .unwrap_or_else(PoisonError::into_inner) = file;
    }

    /// Names the open workspace for the stores kept for it; none while nothing is open.
    pub(crate) fn workspace_key(&self) -> Option<WorkspaceKey> {
        let file = self
            .workspace_file
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        match file {
            Some(file) => Some(WorkspaceKey::of_file(&file)),
            None => WorkspaceKey::of_folders(&self.folders()),
        }
    }

    pub(crate) fn add_mailbox(&self, extension: &str, jobs: Sender<Job>) {
        self.mailboxes
            .write()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(extension.to_owned(), jobs);
    }

    pub(crate) fn remove_mailbox(&self, extension: &str) {
        self.mailboxes
            .write()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(extension);
    }

    pub(crate) fn clear_mailboxes(&self) {
        self.mailboxes
            .write()
            .unwrap_or_else(PoisonError::into_inner)
            .clear();
    }

    /// The queue of the running extension `extension`.
    pub(crate) fn mailbox(&self, extension: &str) -> Option<Sender<Job>> {
        self.mailboxes
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .get(extension)
            .cloned()
    }

    pub(crate) fn setting(&self, extension: &str, key: &str) -> Option<Value> {
        self.settings
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .get(extension)
            .and_then(|values| values.get(key))
            .cloned()
    }

    /// Replaces the values of `extension` and returns the keys that now differ.
    pub(crate) fn replace_settings(
        &self,
        extension: &str,
        values: Map<String, Value>,
    ) -> Vec<String> {
        let mut all = self
            .settings
            .write()
            .unwrap_or_else(PoisonError::into_inner);
        let old = all.remove(extension).unwrap_or_default();
        let mut changed: Vec<String> = values
            .iter()
            .filter(|(key, value)| old.get(*key) != Some(value))
            .map(|(key, _)| key.clone())
            .chain(old.keys().filter(|key| !values.contains_key(*key)).cloned())
            .collect();
        changed.sort_unstable();
        all.insert(extension.to_owned(), values);
        changed
    }
}
