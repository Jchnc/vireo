//! What extensions remember between runs: a small key/value store each, in two
//! scopes, one for the person and one for each workspace.
//!
//! Values live in memory once read and are written in the background, a moment
//! after the last change and whole, to a temporary file that replaces the old
//! one, so a crash leaves the old or the new file and never half of one.

use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, RecvTimeoutError, Sender, SyncSender};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use serde_json::{Map, Value};

/// The most one scope of one extension may hold, as JSON.
pub(crate) const MAX_STORAGE_BYTES: usize = 1024 * 1024;

/// The longest key.
pub(crate) const MAX_KEY_BYTES: usize = 128;

/// How long the last change waits for another before it is written.
const DEBOUNCE: Duration = Duration::from_millis(300);

/// Which of an extension's stores a key is in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Scope {
    /// Kept for the person, whatever folder is open.
    Global,
    /// Kept for the workspace that is open, see [`WorkspaceKey`].
    Workspace,
}

impl Scope {
    /// The scope a script names it by.
    pub(crate) fn from_name(name: &str) -> Option<Self> {
        match name {
            "global" => Some(Self::Global),
            "workspace" => Some(Self::Workspace),
            _ => None,
        }
    }
}

/// Which workspace a store belongs to, which names its file.
///
/// A workspace saved to a file is that file, so its folders may come and go. One that is not
/// is its folder when it has one, and otherwise the set of its folders, in any order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct WorkspaceKey(u64);

impl WorkspaceKey {
    /// The workspace saved in `file`.
    pub(crate) fn of_file(file: &Path) -> Self {
        Self(hash(format!("file:{}", file.to_string_lossy()).bytes()))
    }

    /// The workspace of `folders` alone; none when there is no folder.
    pub(crate) fn of_folders(folders: &[PathBuf]) -> Option<Self> {
        let mut names: Vec<_> = folders
            .iter()
            .map(|folder| folder.to_string_lossy())
            .collect();
        names.sort();
        // One folder hashes as its own path, as the key of a folder always did.
        (!names.is_empty()).then(|| Self(hash(names.join("\n").bytes())))
    }
}

enum Message {
    Write(PathBuf, Vec<u8>),
    Flush(SyncSender<()>),
}

/// The thread that writes files, started with the first write.
#[derive(Default)]
struct Writer {
    thread: Mutex<Option<(Sender<Message>, JoinHandle<()>)>>,
}

impl Writer {
    fn lock(&self) -> MutexGuard<'_, Option<(Sender<Message>, JoinHandle<()>)>> {
        self.thread.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn write(&self, path: PathBuf, bytes: Vec<u8>) {
        let mut thread = self.lock();
        let (sender, _) = thread.get_or_insert_with(|| {
            let (sender, receiver) = mpsc::channel();
            let handle = thread::Builder::new()
                .name("ext-storage".to_owned())
                .spawn(move || serve(&receiver))
                .expect("a thread can be started");
            (sender, handle)
        });
        let _ = sender.send(Message::Write(path, bytes));
    }

    /// Waits until everything asked for so far is on disk.
    fn flush(&self) {
        let Some((sender, _)) = &*self.lock() else {
            return;
        };
        let (done, wait) = mpsc::sync_channel(0);
        if sender.send(Message::Flush(done)).is_ok() {
            let _ = wait.recv();
        }
    }
}

impl Drop for Writer {
    fn drop(&mut self) {
        let thread = self
            .thread
            .get_mut()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        if let Some((sender, handle)) = thread {
            drop(sender);
            let _ = handle.join();
        }
    }
}

/// Writes what is asked for, the latest of each file, once nothing new comes.
fn serve(receiver: &mpsc::Receiver<Message>) {
    let mut pending: BTreeMap<PathBuf, Vec<u8>> = BTreeMap::new();
    loop {
        let message = if pending.is_empty() {
            receiver.recv().map_err(|_| RecvTimeoutError::Disconnected)
        } else {
            receiver.recv_timeout(DEBOUNCE)
        };
        match message {
            Ok(Message::Write(path, bytes)) => {
                pending.insert(path, bytes);
            }
            Ok(Message::Flush(done)) => {
                write_all(&mut pending);
                let _ = done.send(());
            }
            Err(RecvTimeoutError::Timeout) => write_all(&mut pending),
            Err(RecvTimeoutError::Disconnected) => {
                write_all(&mut pending);
                return;
            }
        }
    }
}

fn write_all(pending: &mut BTreeMap<PathBuf, Vec<u8>>) {
    for (path, bytes) in std::mem::take(pending) {
        if let Err(error) = replace_file(&path, &bytes) {
            tracing::warn!("cannot save {}: {error}", path.display());
        }
    }
}

fn replace_file(path: &Path, bytes: &[u8]) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let temporary = path.with_extension("json.tmp");
    fs::write(&temporary, bytes)?;
    fs::rename(&temporary, path)
}

/// The stores of every extension.
#[derive(Default)]
pub(crate) struct Storage {
    dir: Mutex<Option<PathBuf>>,
    stores: Mutex<HashMap<PathBuf, Map<String, Value>>>,
    writer: Writer,
}

impl Storage {
    /// Keeps the stores in `dir`. Until it is set, they are only remembered while Vireo runs.
    pub(crate) fn set_dir(&self, dir: PathBuf) {
        *self.dir.lock().unwrap_or_else(PoisonError::into_inner) = Some(dir);
    }

    /// Waits until what was set is written.
    pub(crate) fn flush(&self) {
        self.writer.flush();
    }

    /// Deletes everything `extension` stored, in every scope, so that an extension that later
    /// has the same id does not read it.
    pub(crate) fn forget(&self, extension: &str) {
        let mut name = Path::new(extension).components();
        if !matches!(
            (name.next(), name.next()),
            (Some(std::path::Component::Normal(_)), None)
        ) {
            return;
        }
        // What is waiting to be written would bring the folder back.
        self.writer.flush();
        let Some(dir) = self
            .dir
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
        else {
            return;
        };
        let folder = dir.join(extension);
        self.stores
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .retain(|path, _| !path.starts_with(&folder));
        let _ = fs::remove_dir_all(folder);
    }

    /// Where the store of `extension` in `scope` is, for `workspace` when it is a workspace's.
    fn path(
        &self,
        extension: &str,
        scope: Scope,
        workspace: Option<WorkspaceKey>,
    ) -> Option<PathBuf> {
        let dir = self
            .dir
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()?;
        let name = match scope {
            Scope::Global => "global.json".to_owned(),
            Scope::Workspace => format!("workspace-{:016x}.json", workspace?.0),
        };
        Some(dir.join(extension).join(name))
    }

    /// The value of `key`.
    pub(crate) fn get(
        &self,
        extension: &str,
        scope: Scope,
        workspace: Option<WorkspaceKey>,
        key: &str,
    ) -> Option<Value> {
        let path = self.path(extension, scope, workspace)?;
        self.with_store(&path, |values| values.get(key).cloned())
    }

    /// Sets `key`, or removes it with `None`. The store is written soon.
    pub(crate) fn set(
        &self,
        extension: &str,
        scope: Scope,
        workspace: Option<WorkspaceKey>,
        key: &str,
        value: Option<&Value>,
    ) -> Result<(), String> {
        if key.is_empty() || key.len() > MAX_KEY_BYTES {
            return Err(format!(
                "a key is 1 to {MAX_KEY_BYTES} bytes long, not {}",
                key.len()
            ));
        }
        let Some(path) = self.path(extension, scope, workspace) else {
            return Err(match (scope, self.dir_known()) {
                (Scope::Workspace, true) => "no folder is open to keep this for".to_owned(),
                _ => "this Vireo keeps nothing between runs".to_owned(),
            });
        };
        let bytes = self.with_store(&path, |values| {
            let before = values.get(key).cloned();
            match value {
                Some(value) => values.insert(key.to_owned(), value.clone()),
                None => values.remove(key),
            };
            let bytes = serde_json::to_vec(values).unwrap_or_default();
            if bytes.len() > MAX_STORAGE_BYTES {
                // Put back what was there: the store is never left over its size.
                match before {
                    Some(before) => values.insert(key.to_owned(), before),
                    None => values.remove(key),
                };
                return Err(format!(
                    "storage is limited to {} KiB per scope",
                    MAX_STORAGE_BYTES / 1024
                ));
            }
            Ok(bytes)
        })?;
        self.writer.write(path, bytes);
        Ok(())
    }

    fn dir_known(&self) -> bool {
        self.dir
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .is_some()
    }

    /// Runs `f` on the store at `path`, read from the disk the first time.
    fn with_store<T>(&self, path: &Path, f: impl FnOnce(&mut Map<String, Value>) -> T) -> T {
        let mut stores = self.stores.lock().unwrap_or_else(PoisonError::into_inner);
        let values = stores
            .entry(path.to_owned())
            .or_insert_with(|| read_store(path));
        f(values)
    }
}

/// What the file at `path` holds; a missing or damaged one holds nothing.
fn read_store(path: &Path) -> Map<String, Value> {
    let Ok(text) = fs::read_to_string(path) else {
        return Map::new();
    };
    if let Ok(Value::Object(values)) = serde_json::from_str(&text) {
        return values;
    }
    tracing::warn!("ignoring the damaged {}", path.display());
    Map::new()
}

/// A stable number for `bytes`, which names the file of a store.
fn hash(bytes: impl Iterator<Item = u8>) -> u64 {
    bytes.fold(0xcbf2_9ce4_8422_2325, |hash, byte| {
        (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3)
    })
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn storage(dir: &Path) -> Storage {
        let storage = Storage::default();
        storage.set_dir(dir.to_owned());
        storage
    }

    fn key(folder: &str) -> Option<WorkspaceKey> {
        WorkspaceKey::of_folders(&[PathBuf::from(folder)])
    }

    #[test]
    fn what_an_extension_stored_is_gone_when_it_is_forgotten() {
        let dir = tempfile::tempdir().expect("temp dir");
        let storage = storage(dir.path());
        let workspace = key("/work");
        let set = |extension: &str, scope: Scope, workspace: Option<WorkspaceKey>| {
            storage
                .set(extension, scope, workspace, "token", Some(&json!("secret")))
                .expect("stores");
        };
        set("acme.old", Scope::Global, None);
        set("acme.old", Scope::Workspace, workspace);
        set("acme.other", Scope::Global, None);
        storage.flush();
        assert!(dir.path().join("acme.old").is_dir());

        storage.forget("acme.old");
        assert!(!dir.path().join("acme.old").exists());
        assert_eq!(storage.get("acme.old", Scope::Global, None, "token"), None);
        assert_eq!(
            storage.get("acme.old", Scope::Workspace, workspace, "token"),
            None
        );
        // Another extension keeps its own, and a name that is not one folder deletes nothing.
        storage.forget("..");
        storage.forget("acme.other/..");
        assert_eq!(
            storage.get("acme.other", Scope::Global, None, "token"),
            Some(json!("secret"))
        );
        assert!(dir.path().join("acme.other").is_dir());
    }

    #[test]
    fn a_workspace_is_its_file_or_its_folders_in_any_order() {
        let folders = |names: &[&str]| {
            let folders: Vec<PathBuf> = names.iter().map(PathBuf::from).collect();
            WorkspaceKey::of_folders(&folders)
        };
        assert_eq!(folders(&["/a", "/b"]), folders(&["/b", "/a"]));
        assert_ne!(folders(&["/a", "/b"]), folders(&["/a"]));
        assert_ne!(folders(&["/a"]), folders(&["/b"]));
        assert_eq!(folders(&[]), None);
        // Whichever folders come and go, a saved workspace stays itself.
        let file = WorkspaceKey::of_file(Path::new("/w/app.vireo-workspace"));
        assert_eq!(
            file,
            WorkspaceKey::of_file(Path::new("/w/app.vireo-workspace"))
        );
        assert_ne!(Some(file), folders(&["/w/app.vireo-workspace"]));
    }

    #[test]
    fn values_survive_a_restart_in_their_own_scope() {
        let dir = tempfile::tempdir().expect("a folder");
        let folder = key("/work/a");
        {
            let storage = storage(dir.path());
            storage
                .set("acme.x", Scope::Global, None, "theme", Some(&json!("dusk")))
                .expect("set");
            storage
                .set(
                    "acme.x",
                    Scope::Workspace,
                    folder,
                    "pins",
                    Some(&json!(["a", "b"])),
                )
                .expect("set");
            storage.flush();
        }
        let storage = storage(dir.path());
        assert_eq!(
            storage.get("acme.x", Scope::Global, None, "theme"),
            Some(json!("dusk"))
        );
        assert_eq!(
            storage.get("acme.x", Scope::Workspace, folder, "pins"),
            Some(json!(["a", "b"]))
        );
        // Another folder, another extension and the other scope see none of it.
        assert_eq!(
            storage.get("acme.x", Scope::Workspace, key("/work/b"), "pins"),
            None
        );
        assert_eq!(storage.get("acme.y", Scope::Global, None, "theme"), None);
        assert_eq!(storage.get("acme.x", Scope::Global, None, "pins"), None);
    }

    #[test]
    fn dropping_the_storage_writes_what_waits() {
        let dir = tempfile::tempdir().expect("a folder");
        {
            let storage = storage(dir.path());
            storage
                .set("acme.x", Scope::Global, None, "k", Some(&json!(1)))
                .expect("set");
        }
        let text =
            fs::read_to_string(dir.path().join("acme.x").join("global.json")).expect("written");
        assert_eq!(
            serde_json::from_str::<Value>(&text).expect("json"),
            json!({ "k": 1 })
        );
    }

    #[test]
    fn setting_nil_removes_a_key() {
        let dir = tempfile::tempdir().expect("a folder");
        let storage = storage(dir.path());
        storage
            .set("a.b", Scope::Global, None, "k", Some(&json!(true)))
            .expect("set");
        storage
            .set("a.b", Scope::Global, None, "k", None)
            .expect("remove");
        assert_eq!(storage.get("a.b", Scope::Global, None, "k"), None);
    }

    #[test]
    fn a_store_cannot_grow_past_its_size_and_keeps_what_it_had() {
        let dir = tempfile::tempdir().expect("a folder");
        let storage = storage(dir.path());
        storage
            .set("a.b", Scope::Global, None, "k", Some(&json!("small")))
            .expect("set");
        let big = "x".repeat(MAX_STORAGE_BYTES);
        let error = storage
            .set("a.b", Scope::Global, None, "k", Some(&json!(big)))
            .expect_err("too big");
        assert!(error.contains("limited"), "{error}");
        assert_eq!(
            storage.get("a.b", Scope::Global, None, "k"),
            Some(json!("small"))
        );
    }

    #[test]
    fn keys_are_checked_and_a_workspace_needs_a_folder() {
        let dir = tempfile::tempdir().expect("a folder");
        let storage = storage(dir.path());
        assert!(
            storage
                .set("a.b", Scope::Global, None, "", Some(&json!(1)))
                .is_err()
        );
        assert!(
            storage
                .set(
                    "a.b",
                    Scope::Global,
                    None,
                    &"k".repeat(MAX_KEY_BYTES + 1),
                    Some(&json!(1))
                )
                .is_err()
        );
        let error = storage
            .set("a.b", Scope::Workspace, None, "k", Some(&json!(1)))
            .expect_err("no folder");
        assert!(error.contains("no folder"), "{error}");
    }

    #[test]
    fn a_damaged_file_reads_as_empty() {
        let dir = tempfile::tempdir().expect("a folder");
        let path = dir.path().join("a.b").join("global.json");
        fs::create_dir_all(path.parent().expect("parent")).expect("folder");
        fs::write(&path, "{ not json").expect("file");
        let storage = storage(dir.path());
        assert_eq!(storage.get("a.b", Scope::Global, None, "k"), None);
        storage
            .set("a.b", Scope::Global, None, "k", Some(&json!(2)))
            .expect("set");
        assert_eq!(storage.get("a.b", Scope::Global, None, "k"), Some(json!(2)));
    }
}
