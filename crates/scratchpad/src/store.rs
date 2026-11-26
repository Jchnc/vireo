//! The files of the scratchpad: finding, creating, moving and removing them.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use crate::drawing::{Board, Shape};
use crate::images::ImageStore;
use crate::index::{Index, Meta};
use crate::item::{FOLDER, ItemRef, Kind, Scope, slug};
use crate::reference::{FileRef, plain_text};
use crate::renames::RenameLog;
use crate::search::Doc;
use crate::todo::TodoList;

/// The title of the list that the todos made from a place in a file go to.
pub const INBOX: &str = "Inbox";
/// The folder removed items are moved to, inside a scope's folder.
const TRASH: &str = ".trash";
/// The file of a scope's folder that keeps its pins and tags.
const INDEX: &str = "index.json";
/// The file of the user's folder that keeps where renamed files went.
const RENAMES: &str = "renames.json";
/// What the name of a drawing's file ends in, without its extension, to name the folder of its
/// pictures.
const IMAGES: &str = "images";
/// How long a title taken from a note's first line is.
const TITLE_LENGTH: usize = 80;

/// One item as the list shows it.
#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    /// Which item it is.
    pub item: ItemRef,
    /// What it is called: the first line of a note, the title of a list or a drawing.
    pub title: String,
    /// Whether it is pinned and what it is tagged with.
    pub meta: Meta,
    /// When its file last changed, in seconds since 1970.
    pub modified: u64,
    /// How many todos are done and how many there are, for a list.
    pub progress: Option<(usize, usize)>,
}

/// Everything found in the scratchpad.
#[derive(Debug, Default)]
pub struct Loaded {
    /// The items, pinned first and the most recently changed first among those.
    pub entries: Vec<Entry>,
    /// What there is to search, one for each entry in the same order.
    pub docs: Vec<Doc>,
}

/// The two folders the scratchpad lives in.
#[derive(Clone, Debug)]
pub struct Store {
    global: PathBuf,
    project: Option<PathBuf>,
    root: Option<PathBuf>,
}

impl Store {
    /// A store whose user-wide items are in `global` and whose project items are in the
    /// `.vireo/scratchpad` folder of `project`, when a project is open.
    pub fn new(global: PathBuf, project: Option<&Path>) -> Self {
        Self {
            global,
            project: project.map(|root| root.join(".vireo").join(FOLDER)),
            root: project.map(Path::to_path_buf),
        }
    }

    /// The folder of a scope, which is none for the project's when no project is open.
    pub fn dir(&self, scope: Scope) -> Option<&Path> {
        match scope {
            Scope::Global => Some(&self.global),
            Scope::Project => self.project.as_deref(),
        }
    }

    /// The project's folder, which links of the project's items are relative to.
    pub fn project_root(&self) -> Option<&Path> {
        self.root.as_deref()
    }

    /// The file of an item.
    pub fn path(&self, item: &ItemRef) -> Option<PathBuf> {
        Some(self.dir(item.scope)?.join(item.kind.dir()).join(&item.file))
    }

    /// The folder of the pictures of a drawing, beside its file. Only a drawing has one.
    pub fn images_dir(&self, item: &ItemRef) -> Option<PathBuf> {
        if item.kind != Kind::Drawing {
            return None;
        }
        let stem = item
            .file
            .rsplit_once('.')
            .map_or(item.file.as_str(), |(stem, _)| stem);
        Some(
            self.dir(item.scope)?
                .join(item.kind.dir())
                .join(format!("{stem}.{IMAGES}")),
        )
    }

    /// The pictures of a drawing.
    pub fn images(&self, item: &ItemRef) -> Option<ImageStore> {
        self.images_dir(item).map(ImageStore::new)
    }

    /// Where renamed files went, as far as Vireo saw them go.
    pub fn renames(&self) -> RenameLog {
        fs::read(self.global.join(RENAMES))
            .map_or_else(|_| RenameLog::default(), |bytes| RenameLog::parse(&bytes))
    }

    /// Remembers that the file or folder `from` went to `to`, so that references to it follow it.
    pub fn record_rename(&self, from: &Path, to: &Path) -> io::Result<()> {
        let mut log = self.renames();
        log.record(from, to);
        fs::create_dir_all(&self.global)?;
        vireo_fs::write_atomic(&self.global.join(RENAMES), &log.to_bytes()?)
    }

    /// The `index.json` of a scope.
    pub fn index_path(&self, scope: Scope) -> Option<PathBuf> {
        Some(self.dir(scope)?.join(INDEX))
    }

    /// Reads everything in both scopes. Files it cannot read are left out and logged; none is
    /// ever changed here.
    pub fn load(&self) -> Loaded {
        let mut found = Vec::new();
        for scope in [Scope::Global, Scope::Project] {
            let Some(dir) = self.dir(scope) else { continue };
            let index = read_index(dir);
            for kind in Kind::ALL {
                let Ok(files) = fs::read_dir(dir.join(kind.dir())) else {
                    continue;
                };
                for file in files.flatten() {
                    let item = ItemRef {
                        scope,
                        kind,
                        file: file.file_name().to_string_lossy().into_owned(),
                    };
                    if !is_item_file(&item.file, kind) {
                        continue;
                    }
                    let meta = index.get(&item);
                    match read_entry(&file.path(), item, meta) {
                        Ok(entry) => found.push(entry),
                        Err(err) => {
                            tracing::warn!(file = %file.path().display(), "cannot read: {err}");
                        }
                    }
                }
            }
        }
        found.sort_by(|(a, _), (b, _)| {
            b.meta
                .pinned
                .cmp(&a.meta.pinned)
                .then(b.modified.cmp(&a.modified))
                .then(a.title.cmp(&b.title))
        });
        let (entries, docs) = found.into_iter().unzip();
        Loaded { entries, docs }
    }

    /// Makes a new item with a file of its own, named after `title`, and returns it. Notes start
    /// with the title as a heading.
    pub fn create(&self, scope: Scope, kind: Kind, title: &str) -> io::Result<ItemRef> {
        let title = title.trim();
        let contents = match kind {
            Kind::Note if title.is_empty() => String::new().into_bytes(),
            Kind::Note => format!("# {title}\n\n").into_bytes(),
            Kind::Idea => format!("{title}\n").into_bytes(),
            Kind::Todo => TodoList::new(title).to_bytes()?,
            Kind::Drawing => Board::new(title).saved().to_bytes()?,
        };
        self.create_with(scope, kind, &slug(title, kind), &contents)
    }

    /// The list that todos made from a place in a file go to: the one of a scope that is titled
    /// [`INBOX`], made when there is none.
    pub fn inbox(&self, scope: Scope) -> io::Result<ItemRef> {
        let dir = self
            .dir(scope)
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "no project is open"))?
            .join(Kind::Todo.dir());
        let mut files: Vec<_> = fs::read_dir(&dir)
            .into_iter()
            .flatten()
            .flatten()
            .map(|file| file.file_name().to_string_lossy().into_owned())
            .filter(|file| is_item_file(file, Kind::Todo))
            .collect();
        files.sort();
        for file in files {
            let titled = fs::read(dir.join(&file))
                .ok()
                .and_then(|bytes| TodoList::parse(&bytes).ok())
                .is_some_and(|list| list.title == INBOX);
            if titled {
                return Ok(ItemRef {
                    scope,
                    kind: Kind::Todo,
                    file,
                });
            }
        }
        self.create(scope, Kind::Todo, INBOX)
    }

    /// Adds a todo about a place to a list that is not open anywhere, and writes the list.
    pub fn add_todo(&self, item: &ItemRef, text: &str, link: Option<FileRef>) -> io::Result<()> {
        let path = self
            .path(item)
            .ok_or_else(|| io::Error::from(io::ErrorKind::NotFound))?;
        let mut list = self.read_todos(item)?;
        list.add_linked(text, link)
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "the todo is blank"))?;
        vireo_fs::write_atomic(&path, &list.to_bytes()?)
    }

    /// Jots down an idea: a file of its own holding `text`.
    pub fn capture_idea(&self, scope: Scope, text: &str) -> io::Result<ItemRef> {
        let first = text
            .lines()
            .find(|line| !line.trim().is_empty())
            .unwrap_or_default();
        self.create_with(
            scope,
            Kind::Idea,
            &slug(first, Kind::Idea),
            format!("{}\n", text.trim()).as_bytes(),
        )
    }

    fn create_with(
        &self,
        scope: Scope,
        kind: Kind,
        stem: &str,
        contents: &[u8],
    ) -> io::Result<ItemRef> {
        let dir = self
            .dir(scope)
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "no project is open"))?
            .join(kind.dir());
        fs::create_dir_all(&dir)?;
        let (path, file) = reserve(&dir, stem, kind.extension())?;
        vireo_fs::write_atomic(&path, contents)?;
        Ok(ItemRef { scope, kind, file })
    }

    /// Reads a list of todos. A file that does not parse is renamed aside, so it is never
    /// overwritten by the empty list that would take its place, and the error says where it went.
    pub fn read_todos(&self, item: &ItemRef) -> io::Result<TodoList> {
        self.read_parsed(item, TodoList::parse)
    }

    /// Reads a drawing, as [`Self::read_todos`] reads a list.
    pub fn read_board(&self, item: &ItemRef) -> io::Result<Board> {
        self.read_parsed(item, Board::parse)
    }

    fn read_parsed<T>(
        &self,
        item: &ItemRef,
        parse: impl FnOnce(&[u8]) -> Result<T, serde_json::Error>,
    ) -> io::Result<T> {
        let path = self
            .path(item)
            .ok_or_else(|| io::Error::from(io::ErrorKind::NotFound))?;
        let bytes = fs::read(&path)?;
        parse(&bytes).map_err(|err| match set_aside(&path) {
            Ok(aside) => io::Error::new(
                io::ErrorKind::InvalidData,
                format!("{err}; the file was kept as {}", aside.display()),
            ),
            Err(_) => io::Error::new(io::ErrorKind::InvalidData, err),
        })
    }

    /// Moves an item to the scope's trash folder, from where it can be taken back by hand, and
    /// returns where it went.
    pub fn delete(&self, item: &ItemRef) -> io::Result<PathBuf> {
        let path = self
            .path(item)
            .ok_or_else(|| io::Error::from(io::ErrorKind::NotFound))?;
        let dir = self
            .dir(item.scope)
            .map(|dir| dir.join(TRASH))
            .ok_or_else(|| io::Error::from(io::ErrorKind::NotFound))?;
        fs::create_dir_all(&dir)?;
        let (target, _) = reserve(&dir, &format!("{}-{}", now(), item.file), "")?;
        fs::rename(&path, &target)?;
        // A drawing's pictures go with it, under the same name with the folder's.
        if let Some(images) = self.images_dir(item).filter(|images| images.is_dir()) {
            let beside = dir.join(format!(
                "{}.{IMAGES}",
                target.file_name().map_or_else(
                    || item.file.clone(),
                    |name| name.to_string_lossy().into_owned(),
                )
            ));
            fs::rename(images, beside)?;
        }
        self.update_meta(item, |meta| *meta = Meta::default())?;
        Ok(target)
    }

    /// Moves an item to the other scope, with its pin and tags, and returns where it is now.
    pub fn move_to(&self, item: &ItemRef, scope: Scope) -> io::Result<ItemRef> {
        if item.scope == scope {
            return Ok(item.clone());
        }
        let path = self
            .path(item)
            .ok_or_else(|| io::Error::from(io::ErrorKind::NotFound))?;
        let meta = read_index(self.dir(item.scope).unwrap_or(&self.global)).get(item);
        let stem = item
            .file
            .rsplit_once('.')
            .map_or(item.file.as_str(), |(stem, _)| stem);
        let moved = self.create_with(scope, item.kind, stem, &fs::read(&path)?)?;
        if let (Some(from), Some(to)) = (self.images_dir(item), self.images_dir(&moved)) {
            copy_files(&from, &to)?;
        }
        self.update_meta(&moved, |new| *new = meta)?;
        self.delete(item)?;
        Ok(moved)
    }

    /// Changes the pin and tags of an item and writes the scope's index.
    pub fn update_meta(&self, item: &ItemRef, change: impl FnOnce(&mut Meta)) -> io::Result<()> {
        let Some(dir) = self.dir(item.scope) else {
            return Ok(());
        };
        let mut index = read_index(dir);
        index.update(item, change);
        fs::create_dir_all(dir)?;
        vireo_fs::write_atomic(&dir.join(INDEX), &index.to_bytes()?)
    }

    /// Every tag in use, each once, in alphabetical order.
    pub fn tags(entries: &[Entry]) -> Vec<String> {
        let mut tags: Vec<String> = entries
            .iter()
            .flat_map(|entry| entry.meta.tags.clone())
            .collect();
        tags.sort();
        tags.dedup();
        tags
    }
}

/// Seconds since 1970 now.
fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_secs())
}

/// Whether `file` is an item of `kind`, not a temporary file of a write or something else.
fn is_item_file(file: &str, kind: Kind) -> bool {
    !file.starts_with('.')
        && Path::new(file)
            .extension()
            .is_some_and(|ext| ext == kind.extension())
}

/// Copies the files of the folder `from`, when there is one, into `to`, which is made. The
/// folder holds files only: the pictures of a drawing.
fn copy_files(from: &Path, to: &Path) -> io::Result<()> {
    let Ok(files) = fs::read_dir(from) else {
        return Ok(());
    };
    fs::create_dir_all(to)?;
    for file in files.flatten() {
        if file.file_type().is_ok_and(|kind| kind.is_file()) {
            fs::copy(file.path(), to.join(file.file_name()))?;
        }
    }
    Ok(())
}

/// Takes a name no file has, `stem` with a number after it when it is taken, by creating the
/// file empty, so that two at once do not take the same.
fn reserve(dir: &Path, stem: &str, extension: &str) -> io::Result<(PathBuf, String)> {
    for attempt in 1..10_000 {
        let name = match (attempt, extension) {
            (1, "") => stem.to_owned(),
            (1, ext) => format!("{stem}.{ext}"),
            (n, "") => format!("{stem}-{n}"),
            (n, ext) => format!("{stem}-{n}.{ext}"),
        };
        let path = dir.join(&name);
        match fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
        {
            Ok(_) => return Ok((path, name)),
            Err(err) if err.kind() == io::ErrorKind::AlreadyExists => {}
            Err(err) => return Err(err),
        }
    }
    Err(io::Error::new(io::ErrorKind::AlreadyExists, "no free name"))
}

/// Renames a file that cannot be read to the same name ending in `.corrupt`.
fn set_aside(path: &Path) -> io::Result<PathBuf> {
    let dir = path.parent().unwrap_or(Path::new("."));
    let name = path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();
    let (target, _) = reserve(dir, &format!("{name}.corrupt"), "")?;
    fs::rename(path, &target)?;
    Ok(target)
}

/// Reads a scope's index; one that cannot be read is set aside and the scope starts without.
fn read_index(dir: &Path) -> Index {
    let path = dir.join(INDEX);
    let Ok(bytes) = fs::read(&path) else {
        return Index::default();
    };
    serde_json::from_slice(&bytes).unwrap_or_else(|err| {
        tracing::warn!(path = %path.display(), "the index is unreadable, starting a new one: {err}");
        let _ = set_aside(&path);
        Index::default()
    })
}

/// What the file of one item says of it, and what to search in it.
fn read_entry(path: &Path, item: ItemRef, meta: Meta) -> io::Result<(Entry, Doc)> {
    let modified = fs::metadata(path)?
        .modified()
        .ok()
        .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
        .map_or(0, |since| since.as_secs());
    let bytes = fs::read(path)?;
    let (title, body, progress) = match item.kind {
        Kind::Note | Kind::Idea => {
            let text = String::from_utf8_lossy(&bytes);
            // What a title and a search see is what is read: a reference as its label.
            let text = plain_text(&text).into_owned();
            (note_title(&text), text, None)
        }
        Kind::Todo => {
            let list = TodoList::parse(&bytes).map_err(io::Error::from)?;
            let body = list
                .items
                .iter()
                .map(|todo| todo.text.as_str())
                .collect::<Vec<_>>()
                .join("\n");
            let title = if list.title.is_empty() {
                "Todo list".to_owned()
            } else {
                list.title.clone()
            };
            (title, body, Some(list.counts()))
        }
        Kind::Drawing => {
            let board = Board::parse(&bytes).map_err(io::Error::from)?;
            let words: Vec<_> = board
                .elements()
                .iter()
                .filter_map(|element| match &element.shape {
                    Shape::Text { text, .. } => Some(plain_text(text)),
                    _ => None,
                })
                .collect();
            let title = if board.title().is_empty() {
                "Drawing".to_owned()
            } else {
                board.title().to_owned()
            };
            (title, words.join("\n"), None)
        }
    };
    let doc = Doc::new(item.clone(), title.clone(), meta.tags.clone(), body);
    Ok((
        Entry {
            item,
            title,
            meta,
            modified,
            progress,
        },
        doc,
    ))
}

/// The title of a note: its first line without the marks of Markdown.
fn note_title(text: &str) -> String {
    let line = text
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .unwrap_or_default();
    let line = line
        .trim_start_matches(['#', '>', '-', '*', ' '])
        .trim_start_matches("[ ]")
        .trim_start_matches("[x]")
        .trim();
    if line.is_empty() {
        return "Untitled".to_owned();
    }
    line.chars().take(TITLE_LENGTH).collect()
}

#[cfg(test)]
mod tests {
    use tempfile::TempDir;

    use super::*;

    fn store(project: bool) -> (TempDir, Store) {
        let dir = TempDir::new().expect("a temporary folder");
        let global = dir.path().join("config").join(FOLDER);
        let project = project.then(|| dir.path().join("project"));
        (dir, Store::new(global, project.as_deref()))
    }

    fn titles(store: &Store) -> Vec<String> {
        store
            .load()
            .entries
            .into_iter()
            .map(|entry| entry.title)
            .collect()
    }

    #[test]
    fn a_note_title_is_its_first_line_without_markdown() {
        assert_eq!(note_title("\n## Parser plan\nbody"), "Parser plan");
        assert_eq!(note_title("- [ ] buy milk"), "buy milk");
        assert_eq!(note_title("  \n\n"), "Untitled");
        assert_eq!(note_title(&"x".repeat(200)).chars().count(), TITLE_LENGTH);
    }

    #[test]
    fn items_are_created_with_a_file_of_their_own() {
        let (_dir, store) = store(true);
        let a = store
            .create(Scope::Global, Kind::Note, "Parser plan")
            .expect("creates");
        let b = store
            .create(Scope::Global, Kind::Note, "Parser plan")
            .expect("creates");
        assert_eq!(
            (a.file.as_str(), b.file.as_str()),
            ("parser-plan.md", "parser-plan-2.md")
        );
        let todo = store
            .create(Scope::Project, Kind::Todo, "Release")
            .expect("creates");
        assert!(
            store
                .path(&todo)
                .expect("a path")
                .ends_with(".vireo/scratchpad/todos/release.json")
                || store
                    .path(&todo)
                    .expect("a path")
                    .ends_with(".vireo\\scratchpad\\todos\\release.json")
        );
        let text = fs::read_to_string(store.path(&a).expect("a path")).expect("reads");
        assert_eq!(text, "# Parser plan\n\n");
    }

    #[test]
    fn a_project_item_needs_a_project() {
        let (_dir, store) = store(false);
        assert!(store.create(Scope::Project, Kind::Note, "x").is_err());
    }

    #[test]
    fn the_list_has_everything_pinned_first_then_the_newest() {
        let (_dir, store) = store(true);
        let old = store
            .create(Scope::Global, Kind::Note, "Old")
            .expect("creates");
        let list = store
            .create(Scope::Project, Kind::Todo, "Release")
            .expect("creates");
        store
            .create(Scope::Global, Kind::Drawing, "Sketch")
            .expect("creates");
        let loaded = store.load();
        assert_eq!(loaded.entries.len(), 3);
        assert_eq!(loaded.docs.len(), 3);
        store
            .update_meta(&old, |meta| meta.pinned = true)
            .expect("writes");
        assert_eq!(store.load().entries[0].item, old);
        assert_eq!(
            store
                .load()
                .entries
                .iter()
                .find(|e| e.item == list)
                .expect("listed")
                .progress,
            Some((0, 0))
        );
    }

    #[test]
    fn what_a_file_says_is_what_is_searched() {
        let (_dir, store) = store(false);
        let note = store
            .create(Scope::Global, Kind::Note, "Plan")
            .expect("creates");
        fs::write(
            store.path(&note).expect("a path"),
            "# Plan\n\nrefactor the lexer",
        )
        .expect("writes");
        let mut list = TodoList::new("Chores");
        list.add("water the plants");
        let todo = store
            .create(Scope::Global, Kind::Todo, "Chores")
            .expect("creates");
        fs::write(
            store.path(&todo).expect("a path"),
            list.to_bytes().expect("serializes"),
        )
        .expect("writes");
        let loaded = store.load();
        let bodies: Vec<_> = loaded.docs.iter().map(|doc| doc.body.clone()).collect();
        assert!(bodies.iter().any(|body| body.contains("lexer")));
        assert!(bodies.iter().any(|body| body.contains("plants")));
        assert_eq!(
            loaded
                .entries
                .iter()
                .find(|e| e.item == todo)
                .expect("listed")
                .progress,
            Some((0, 1))
        );
    }

    #[test]
    fn a_removed_item_goes_to_the_trash_and_its_data_with_it() {
        let (_dir, store) = store(false);
        let note = store
            .create(Scope::Global, Kind::Note, "Gone")
            .expect("creates");
        store
            .update_meta(&note, |meta| meta.tags = vec!["x".into()])
            .expect("writes");
        let trashed = store.delete(&note).expect("deletes");
        assert!(trashed.exists());
        assert_eq!(titles(&store), Vec::<String>::new());
        assert_eq!(
            fs::read_to_string(trashed).expect("reads"),
            "# Gone\n\n",
            "the text is untouched"
        );
        let fresh = store
            .create(Scope::Global, Kind::Note, "Gone")
            .expect("creates");
        assert!(
            store
                .load()
                .entries
                .iter()
                .all(|e| e.item != fresh || e.meta.tags.is_empty())
        );
    }

    #[test]
    fn an_item_moves_to_the_other_scope_with_its_tags() {
        let (_dir, store) = store(true);
        let note = store
            .create(Scope::Global, Kind::Note, "Travels")
            .expect("creates");
        store
            .update_meta(&note, |meta| {
                meta.pinned = true;
                meta.tags = vec!["a".into()];
            })
            .expect("writes");
        let moved = store.move_to(&note, Scope::Project).expect("moves");
        assert_eq!(moved.scope, Scope::Project);
        let loaded = store.load();
        assert_eq!(loaded.entries.len(), 1);
        assert_eq!(loaded.entries[0].item, moved);
        assert!(loaded.entries[0].meta.pinned);
        assert_eq!(loaded.entries[0].meta.tags, ["a"]);
    }

    #[test]
    fn a_file_that_does_not_parse_is_set_aside_and_never_overwritten() {
        let (_dir, store) = store(false);
        let todo = store
            .create(Scope::Global, Kind::Todo, "Broken")
            .expect("creates");
        let path = store.path(&todo).expect("a path");
        fs::write(&path, "{ not json").expect("writes");
        let err = store.read_todos(&todo).expect_err("does not parse");
        assert!(err.to_string().contains(".corrupt"));
        assert!(!path.exists());
        let kept = fs::read_dir(path.parent().expect("a folder"))
            .expect("lists")
            .flatten()
            .any(|file| fs::read_to_string(file.path()).is_ok_and(|text| text == "{ not json"));
        assert!(kept, "the bytes are still there");
    }

    #[test]
    fn an_unreadable_index_is_set_aside_and_the_items_still_list() {
        let (_dir, store) = store(false);
        store
            .create(Scope::Global, Kind::Note, "Kept")
            .expect("creates");
        let index = store.index_path(Scope::Global).expect("a path");
        fs::write(&index, "garbage").expect("writes");
        assert_eq!(titles(&store), ["Kept"]);
        assert!(!index.exists());
    }

    #[test]
    fn files_that_are_not_items_are_not_listed() {
        let (_dir, store) = store(false);
        let note = store
            .create(Scope::Global, Kind::Note, "Real")
            .expect("creates");
        let dir = store
            .path(&note)
            .expect("a path")
            .parent()
            .expect("a folder")
            .to_path_buf();
        fs::write(dir.join(".real.md.vireo-tmp-1-0"), "x").expect("writes");
        fs::write(dir.join("readme.txt"), "x").expect("writes");
        assert_eq!(titles(&store), ["Real"]);
    }

    #[test]
    fn an_idea_is_a_file_holding_what_was_typed() {
        let (_dir, store) = store(false);
        let idea = store
            .capture_idea(Scope::Global, "  try a rope for the log view\nmaybe  ")
            .expect("captures");
        assert_eq!(idea.kind, Kind::Idea);
        assert!(idea.file.starts_with("try-a-rope"));
        let text = fs::read_to_string(store.path(&idea).expect("a path")).expect("reads");
        assert_eq!(text, "try a rope for the log view\nmaybe\n");
        assert_eq!(titles(&store), ["try a rope for the log view"]);
    }

    #[test]
    fn tags_in_use_are_listed_once() {
        let (_dir, store) = store(false);
        let a = store
            .create(Scope::Global, Kind::Note, "A")
            .expect("creates");
        let b = store
            .create(Scope::Global, Kind::Note, "B")
            .expect("creates");
        store
            .update_meta(&a, |meta| meta.tags = vec!["rust".into(), "idea".into()])
            .expect("writes");
        store
            .update_meta(&b, |meta| meta.tags = vec!["rust".into()])
            .expect("writes");
        assert_eq!(Store::tags(&store.load().entries), ["idea", "rust"]);
    }

    /// A drawing with one picture kept beside it.
    fn drawing_with_picture(store: &Store) -> (ItemRef, String) {
        let drawing = store
            .create(Scope::Global, Kind::Drawing, "Sketch")
            .expect("creates");
        let mut picture = tiny_skia::Pixmap::new(4, 4).expect("a pixmap");
        picture.fill(tiny_skia::Color::from_rgba8(0, 128, 255, 255));
        let added = store
            .images(&drawing)
            .expect("a drawing has pictures")
            .add(&picture.encode_png().expect("encodes"))
            .expect("added");
        (drawing, added.file)
    }

    #[test]
    fn only_a_drawing_has_a_folder_of_pictures_beside_its_file() {
        let (_dir, store) = store(false);
        let note = store
            .create(Scope::Global, Kind::Note, "N")
            .expect("creates");
        assert!(store.images(&note).is_none());
        let (drawing, _) = drawing_with_picture(&store);
        let images = store.images_dir(&drawing).expect("a folder");
        assert_eq!(
            images.parent(),
            store.path(&drawing).as_deref().and_then(Path::parent)
        );
        assert!(images.is_dir());
        assert!(
            images
                .file_name()
                .is_some_and(|name| name.to_string_lossy().ends_with(".images"))
        );
        // The folder is not taken for an item.
        assert_eq!(store.load().entries.len(), 2);
    }

    #[test]
    fn a_removed_drawing_takes_its_pictures_to_the_trash() {
        let (_dir, store) = store(false);
        let (drawing, file) = drawing_with_picture(&store);
        let folder = store.images_dir(&drawing).expect("a folder");
        let trashed = store.delete(&drawing).expect("deletes");
        assert!(!folder.exists());
        let beside = trashed.with_file_name(format!(
            "{}.images",
            trashed.file_name().expect("a name").to_string_lossy()
        ));
        assert!(
            beside.join(&file).is_file(),
            "the picture is kept in the trash"
        );
    }

    #[test]
    fn a_drawing_moved_to_the_other_scope_brings_its_pictures() {
        let (_dir, store) = store(true);
        let (drawing, file) = drawing_with_picture(&store);
        let moved = store.move_to(&drawing, Scope::Project).expect("moves");
        let pictures = store.images(&moved).expect("a drawing has pictures");
        assert!(pictures.path(&file).expect("a name of ours").is_file());
        assert!(!store.images_dir(&drawing).expect("a folder").exists());
    }

    #[test]
    fn todos_from_a_place_go_to_one_list_that_is_made_once() {
        let (_dir, store) = store(true);
        let first = store.inbox(Scope::Project).expect("made");
        assert_eq!(store.inbox(Scope::Project).expect("found"), first);
        assert_ne!(
            store.inbox(Scope::Global).expect("made").scope,
            first.scope,
            "each scope has its own"
        );
        let at = FileRef::new(None, "src/main.rs", Some(7), "let a = 1;");
        store
            .add_todo(&first, "  handle the error  ", Some(at.clone()))
            .expect("added");
        store.add_todo(&first, "second", None).expect("added");
        let list = store.read_todos(&first).expect("reads");
        assert_eq!(list.title, INBOX);
        assert_eq!(list.items.len(), 2);
        assert_eq!(list.items[0].text, "handle the error");
        assert_eq!(list.items[0].link.as_ref(), Some(&at));
        assert!(store.add_todo(&first, "   ", None).is_err());
        assert_eq!(
            store.load().entries.len(),
            2,
            "still one list in each scope"
        );
    }

    #[test]
    fn the_inbox_is_found_among_other_lists_by_its_title() {
        let (_dir, store) = store(false);
        let other = store
            .create(Scope::Global, Kind::Todo, "Chores")
            .expect("creates");
        let inbox = store.inbox(Scope::Global).expect("made");
        assert_ne!(inbox, other);
        assert_eq!(store.inbox(Scope::Global).expect("found"), inbox);
        assert_eq!(store.load().entries.len(), 2);
    }

    #[test]
    fn renames_are_kept_and_followed_across_stores() {
        let (dir, store) = store(false);
        assert!(store.renames().is_empty());
        store
            .record_rename(Path::new("/p/a.rs"), Path::new("/p/b.rs"))
            .expect("recorded");
        let again = Store::new(dir.path().join("config").join(FOLDER), None);
        assert_eq!(
            again.renames().follow(Path::new("/p/a.rs")),
            Some(PathBuf::from("/p/b.rs"))
        );
    }
}
