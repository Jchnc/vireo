//! An in-memory trigram index of a project's text files.
//!
//! The index never decides what a search finds. A search still walks the tree
//! with the same ignore rules as without an index; the index only lets it skip
//! opening a file that it knows cannot match: the file is in the index, its
//! size and modification time are those the index read, and it lacks a
//! trigram the query needs. Everything else, such as new files, changed ones,
//! files over a limit and the whole project while the index is still being
//! built, is searched as before. So an index that is late, partial or wrong
//! about the ignore rules costs time, never results.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fs::{self, Metadata};
use std::mem;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, PoisonError, RwLock};
use std::thread;
use std::time::{Duration, SystemTime};

use ignore::{DirEntry, WalkBuilder, WalkState};
use vireo_platform::priority::Yielding;

use crate::required::{Clause, Requirement};
use crate::text::{SearchOptions, relative_path, walk_builder};
use crate::trigram::{Extraction, Extractor, PostingMap, Postings, Trigram};

/// A file modified this recently may change again within the resolution of
/// its timestamp, so the index does not vouch for it.
const RACY_WINDOW: Duration = Duration::from_secs(2);
/// Most lists intersected for one string: the rarest are enough.
const MAX_LISTS: usize = 16;
/// Files read ahead of the thread that files them into the index.
const QUEUE: usize = 256;
/// The most threads that read files for the index at once. Reading is limited by the disk
/// and the thread that files the text into the index is a single one, so more only take
/// processor time from the window.
const MAX_READERS: usize = 3;

/// How much of a project is indexed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct IndexLimits {
    /// Files larger than this many bytes are left out.
    pub max_file_bytes: u64,
    /// Once the files in the index add up to this many bytes, the rest are
    /// left out. The index takes about half of this in memory.
    pub max_total_bytes: u64,
}

impl Default for IndexLimits {
    fn default() -> Self {
        Self {
            max_file_bytes: 1024 * 1024,
            max_total_bytes: 256 * 1024 * 1024,
        }
    }
}

/// What the index knows of one file.
#[derive(Debug, Clone)]
struct FileEntry {
    size: u64,
    modified: Option<SystemTime>,
    kind: Kind,
    /// Modified so recently that the timestamp may not tell it apart from a
    /// later edit; searches open it regardless.
    racy: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    /// Text, with postings.
    Text,
    /// Has a NUL byte, so no search reports it.
    Binary,
    /// Replaced or removed; its postings are not rewritten until a compaction.
    Dead,
}

impl FileEntry {
    /// Whether the file on disk is the one that was read.
    fn describes(&self, metadata: &Metadata) -> bool {
        !self.racy
            && self.kind != Kind::Dead
            && self.size == metadata.len()
            && self.modified.is_some()
            && self.modified == metadata.modified().ok()
    }
}

/// What reading one file for the index came to.
enum Visit {
    /// The index already describes the file.
    Kept(String),
    /// The file is not to be indexed, as it is too large, or unreadable.
    Dropped(String),
    /// A file to index.
    Read(Reading),
}

impl Visit {
    fn relative(&self) -> &str {
        match self {
            Self::Kept(relative) | Self::Dropped(relative) => relative,
            Self::Read(reading) => &reading.relative,
        }
    }
}

struct Reading {
    relative: String,
    size: u64,
    modified: Option<SystemTime>,
    racy: bool,
    trigrams: Option<Vec<Trigram>>,
}

/// Counts for the status display.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct IndexStats {
    /// Files the index vouches for.
    pub files: usize,
    /// Of those, files with a NUL byte, which searches skip.
    pub binary: usize,
    /// Bytes of text indexed.
    pub bytes: u64,
    /// Distinct trigrams.
    pub trigrams: usize,
    /// Estimated memory held, in bytes.
    pub memory: usize,
    /// Whether every file within the file limit made it in; false once the
    /// total limit left some out.
    pub complete: bool,
}

/// The trigram index of one folder.
#[derive(Debug)]
pub struct TrigramIndex {
    root: PathBuf,
    limits: IndexLimits,
    files: Vec<FileEntry>,
    by_path: HashMap<Box<str>, u32>,
    postings: PostingMap,
    text_bytes: u64,
    dead: usize,
    complete: bool,
    /// Files that were racy when read, to be read again once they settle.
    racy: Vec<Box<str>>,
}

/// Where a refresh looks.
#[derive(Default)]
struct Targets {
    /// Folders to look at in full, relative to the root; `""` is the root.
    trees: BTreeSet<String>,
    /// Single files, by folder.
    files: BTreeMap<String, BTreeSet<String>>,
    /// Paths that no longer exist.
    gone: Vec<String>,
}

impl TrigramIndex {
    /// Reads the files under `root` that a search could look at, in parallel.
    /// Stops early when `stop` returns true, leaving what was read so far.
    pub fn build(root: &Path, limits: IndexLimits, stop: &(dyn Fn() -> bool + Sync)) -> Self {
        let root = std::path::absolute(root).unwrap_or_else(|_| root.to_path_buf());
        let mut index = Self::empty(root, limits);
        let budget = AtomicU64::new(0);
        let complete = AtomicBool::new(true);
        let never_fresh = |_: &str, _: &Metadata| false;
        let walk_root = index.root.clone();
        let reader = Reader {
            root: &walk_root,
            limits,
            budget: &budget,
            complete: &complete,
            stop,
            fresh: &never_fresh,
            only: None,
        };
        if let Ok(walk) = walk_builder(&walk_root, &options_for(limits)) {
            reader.read(&walk, |visit| index.take(visit));
        }
        index.complete = complete.into_inner();
        index.shrink();
        index
    }

    fn empty(root: PathBuf, limits: IndexLimits) -> Self {
        Self {
            root,
            limits,
            files: Vec::new(),
            by_path: HashMap::new(),
            postings: PostingMap::default(),
            text_bytes: 0,
            dead: 0,
            complete: true,
            racy: Vec::new(),
        }
    }

    /// The folder the index describes.
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Brings the index in line with what is on disk at `changed`, which may
    /// be files or folders, present or gone. Only those paths are looked at,
    /// and files the index already describes are not read again.
    pub fn refresh(&mut self, changed: &[PathBuf], stop: &(dyn Fn() -> bool + Sync)) {
        let mut targets = Targets::default();
        // Files that were too fresh to trust get another look.
        for relative in mem::take(&mut self.racy) {
            targets.add_file(&relative);
        }
        for path in changed {
            let Ok(relative) = path.strip_prefix(&self.root) else {
                continue;
            };
            let relative = relative_path(Path::new(""), relative);
            targets.add(&relative, fs::symlink_metadata(path).ok());
        }
        targets.settle();

        for relative in &targets.gone {
            self.remove_within(relative);
        }
        for tree in &targets.trees {
            self.sync(tree, None, stop);
        }
        for (folder, names) in &targets.files {
            self.sync(folder, Some(names), stop);
        }
        self.compact_if_sparse();
        self.shrink();
    }

    /// Looks at one folder, all of it or only `only` in it, and makes the
    /// index agree with it.
    fn sync(
        &mut self,
        folder: &str,
        only: Option<&BTreeSet<String>>,
        stop: &(dyn Fn() -> bool + Sync),
    ) {
        let path = self.root.join(folder);
        let Ok(mut walk) = walk_builder(&path, &options_for(self.limits)) else {
            return;
        };
        if only.is_some() {
            walk.max_depth(Some(1));
        }
        let wanted: Option<HashSet<&str>> =
            only.map(|names| names.iter().map(String::as_str).collect());
        let budget = AtomicU64::new(self.text_bytes);
        let complete = AtomicBool::new(self.complete);
        let fresh = |relative: &str, metadata: &Metadata| {
            self.by_path
                .get(relative)
                .is_some_and(|&id| self.files[id as usize].describes(metadata))
        };
        let reader = Reader {
            root: &self.root,
            limits: self.limits,
            budget: &budget,
            complete: &complete,
            stop,
            fresh: &fresh,
            only: wanted.as_ref(),
        };
        let mut visits = Vec::new();
        reader.read(&walk, |visit| visits.push(visit));
        self.complete = complete.into_inner();

        let mut seen: HashSet<String> = HashSet::new();
        for visit in visits {
            seen.insert(visit.relative().to_owned());
            self.take(visit);
        }
        // Whatever the folder no longer has, or no longer shows to searches.
        let stale: Vec<String> = match only {
            Some(names) => names
                .iter()
                .filter(|name| !seen.contains(name.as_str()))
                .cloned()
                .collect(),
            None => self
                .by_path
                .keys()
                .filter(|key| within(key, folder) && !seen.contains::<str>(key))
                .map(ToString::to_string)
                .collect(),
        };
        for relative in stale {
            self.remove(&relative);
        }
    }

    /// Applies what reading a file came to.
    fn take(&mut self, visit: Visit) {
        match visit {
            Visit::Kept(_) => {}
            Visit::Dropped(relative) => self.remove(&relative),
            Visit::Read(reading) => {
                self.remove(&reading.relative);
                self.insert(reading);
            }
        }
    }

    fn insert(&mut self, reading: Reading) {
        let Ok(id) = u32::try_from(self.files.len()) else {
            return;
        };
        let kind = if let Some(trigrams) = &reading.trigrams {
            for &trigram in trigrams {
                self.postings.entry(trigram).or_default().push(id);
            }
            self.text_bytes += reading.size;
            Kind::Text
        } else {
            Kind::Binary
        };
        self.files.push(FileEntry {
            size: reading.size,
            modified: reading.modified,
            kind,
            racy: reading.racy,
        });
        if reading.racy {
            self.racy.push(reading.relative.as_str().into());
        }
        self.by_path.insert(reading.relative.into(), id);
    }

    /// Forgets one file. Its postings stay until the next compaction, which
    /// is harmless: nothing reaches an entry that `by_path` does not name.
    fn remove(&mut self, relative: &str) {
        let Some(id) = self.by_path.remove(relative) else {
            return;
        };
        let entry = &mut self.files[id as usize];
        if entry.kind == Kind::Text {
            self.text_bytes = self.text_bytes.saturating_sub(entry.size);
        }
        entry.kind = Kind::Dead;
        self.dead += 1;
    }

    /// Forgets a path and everything below it.
    fn remove_within(&mut self, relative: &str) {
        let doomed: Vec<String> = self
            .by_path
            .keys()
            .filter(|key| within(key, relative))
            .map(ToString::to_string)
            .collect();
        for path in doomed {
            self.remove(&path);
        }
    }

    /// Rewrites the lists without the files that are gone, once they are a
    /// fair share of what the lists hold.
    fn compact_if_sparse(&mut self) {
        if self.dead < 1024 || self.dead * 4 < self.files.len() {
            return;
        }
        let mut remap = vec![u32::MAX; self.files.len()];
        let mut kept = Vec::with_capacity(self.files.len() - self.dead);
        for (old, entry) in mem::take(&mut self.files).into_iter().enumerate() {
            if entry.kind != Kind::Dead {
                remap[old] = u32::try_from(kept.len()).unwrap_or(u32::MAX);
                kept.push(entry);
            }
        }
        self.files = kept;
        self.dead = 0;
        for id in self.by_path.values_mut() {
            *id = remap[*id as usize];
        }
        self.postings.retain(|_, list| {
            let mut renumbered = Postings::default();
            for id in list.iter() {
                if let Some(&new) = remap.get(id as usize).filter(|&&new| new != u32::MAX) {
                    renumbered.push(new);
                }
            }
            *list = renumbered;
            !list.is_empty()
        });
        self.postings.shrink_to_fit();
    }

    fn shrink(&mut self) {
        for list in self.postings.values_mut() {
            list.shrink();
        }
        self.postings.shrink_to_fit();
        self.files.shrink_to_fit();
    }

    /// Counts for display.
    pub fn stats(&self) -> IndexStats {
        let live = self.by_path.len();
        let binary = self
            .files
            .iter()
            .filter(|entry| entry.kind == Kind::Binary)
            .count();
        let lists: usize = self
            .postings
            .values()
            .map(|list| list.heap_bytes() + size_of::<Postings>() + size_of::<Trigram>() + 1)
            .sum();
        let paths: usize = self
            .by_path
            .keys()
            .map(|key| key.len() + size_of::<(Box<str>, u32)>() + 1)
            .sum();
        IndexStats {
            files: live,
            binary,
            bytes: self.text_bytes,
            trigrams: self.postings.len(),
            memory: lists + paths + self.files.capacity() * size_of::<FileEntry>(),
            complete: self.complete,
        }
    }

    /// What the index can tell about `query` before any file is opened.
    pub(crate) fn plan(&self, requirement: Option<&Requirement>) -> Plan<'_> {
        Plan {
            index: self,
            candidates: requirement.map(|requirement| self.candidates(requirement)),
        }
    }

    /// The ids of the files that have what `requirement` asks for.
    fn candidates(&self, requirement: &Requirement) -> Vec<u32> {
        let mut result: Option<Vec<u32>> = None;
        for clause in requirement.clauses() {
            let found = self.clause_candidates(clause);
            let narrowed = match result {
                None => found,
                Some(previous) => intersect(&previous, &found),
            };
            if narrowed.is_empty() {
                return narrowed;
            }
            result = Some(narrowed);
        }
        result.unwrap_or_default()
    }

    fn clause_candidates(&self, clause: &Clause) -> Vec<u32> {
        let mut union: Vec<u32> = clause
            .alternatives
            .iter()
            .flat_map(|trigrams| self.all_of(trigrams))
            .collect();
        union.sort_unstable();
        union.dedup();
        union
    }

    /// The files that have every one of `trigrams`.
    fn all_of(&self, trigrams: &[Trigram]) -> Vec<u32> {
        let mut lists: Vec<&Postings> = Vec::with_capacity(trigrams.len());
        for trigram in trigrams {
            match self.postings.get(trigram) {
                Some(list) => lists.push(list),
                None => return Vec::new(),
            }
        }
        lists.sort_by_key(|list| list.len());
        lists.truncate(MAX_LISTS);
        let Some((first, rest)) = lists.split_first() else {
            return Vec::new();
        };
        let mut found: Vec<u32> = first.iter().collect();
        for list in rest {
            let mut ahead = list.iter().peekable();
            found.retain(|&id| {
                while ahead.next_if(|&next| next < id).is_some() {}
                ahead.peek() == Some(&id)
            });
            if found.is_empty() {
                break;
            }
        }
        found
    }
}

/// The ids two sorted lists share.
fn intersect(left: &[u32], right: &[u32]) -> Vec<u32> {
    let mut common = Vec::new();
    let mut right = right.iter().peekable();
    for &id in left {
        while right.next_if(|&&next| next < id).is_some() {}
        if right.peek() == Some(&&id) {
            common.push(id);
        }
    }
    common
}

/// Whether `path` is `folder` or below it. The empty folder is the root.
fn within(path: &str, folder: &str) -> bool {
    folder.is_empty()
        || path == folder
        || path
            .strip_prefix(folder)
            .is_some_and(|rest| rest.starts_with('/'))
}

fn options_for(limits: IndexLimits) -> SearchOptions {
    SearchOptions {
        max_file_size: limits.max_file_bytes,
        // Hidden files are searched on request, so they are indexed.
        include_hidden: true,
        ..SearchOptions::default()
    }
}

impl Targets {
    fn add(&mut self, relative: &str, metadata: Option<Metadata>) {
        match metadata {
            None => self.gone.push(relative.to_owned()),
            _ if relative.is_empty() => {
                self.trees.insert(String::new());
            }
            Some(metadata) if metadata.is_dir() => {
                self.trees.insert(relative.to_owned());
            }
            Some(metadata) if metadata.is_file() => self.add_file(relative),
            // A link is not followed by a search, so it is no file.
            Some(_) => self.gone.push(relative.to_owned()),
        }
    }

    fn add_file(&mut self, relative: &str) {
        let (folder, name) = relative.rsplit_once('/').unwrap_or(("", relative));
        // Changing what is ignored changes the whole folder.
        if name == ".gitignore" || name == ".ignore" {
            self.trees.insert(folder.to_owned());
        } else {
            self.files
                .entry(folder.to_owned())
                .or_default()
                .insert(relative.to_owned());
        }
    }

    /// Leaves out what a folder looked at in full already covers.
    fn settle(&mut self) {
        let trees = mem::take(&mut self.trees);
        self.trees = trees
            .iter()
            .filter(|tree| {
                !trees
                    .iter()
                    .any(|other| other != *tree && within(tree, other))
            })
            .cloned()
            .collect();
        let trees = &self.trees;
        self.files
            .retain(|folder, _| !trees.iter().any(|tree| within(folder, tree)));
    }
}

/// Reads files from a walk, on every core.
struct Reader<'a> {
    root: &'a Path,
    limits: IndexLimits,
    /// Bytes of text indexed so far, across all the readers.
    budget: &'a AtomicU64,
    /// Cleared when the budget left a file out.
    complete: &'a AtomicBool,
    stop: &'a (dyn Fn() -> bool + Sync),
    /// Whether the index already describes this file as it is on disk.
    fresh: &'a (dyn Fn(&str, &Metadata) -> bool + Sync),
    /// The only files to look at, if not all.
    only: Option<&'a HashSet<&'a str>>,
}

impl Reader<'_> {
    /// Passes the outcome for each file of `walk` to `consume`, which runs on
    /// another thread while the files are read around it. The threads that do
    /// the work are in the background: they give way to the interface while
    /// the user works in the window and go at full speed otherwise.
    fn read(&self, walk: &WalkBuilder, mut consume: impl FnMut(Visit) + Send) {
        let (sender, receiver) = mpsc::sync_channel::<Visit>(QUEUE);
        let mut walk = walk.clone();
        walk.threads(readers());
        thread::scope(|scope| {
            scope.spawn(move || {
                let mut yielding = Yielding::new();
                for visit in receiver {
                    yielding.pace();
                    consume(visit);
                }
            });
            walk.build_parallel().run(|| {
                let sender = sender.clone();
                let mut extractor: Option<Extractor> = None;
                // Made once for each thread of the walk, which is where the visitor runs.
                let mut yielding = Yielding::new();
                Box::new(move |entry| {
                    yielding.pace();
                    if (self.stop)() {
                        return WalkState::Quit;
                    }
                    let Ok(entry) = entry else {
                        return WalkState::Continue;
                    };
                    let extractor = extractor.get_or_insert_with(Extractor::new);
                    if let Some(visit) = self.visit(&entry, extractor)
                        && sender.send(visit).is_err()
                    {
                        return WalkState::Quit;
                    }
                    WalkState::Continue
                })
            });
            drop(sender);
        });
    }

    fn visit(&self, entry: &DirEntry, extractor: &mut Extractor) -> Option<Visit> {
        if !entry.file_type().is_some_and(|kind| kind.is_file()) {
            return None;
        }
        let relative = relative_path(self.root, entry.path());
        if self
            .only
            .is_some_and(|only| !only.contains(relative.as_str()))
        {
            return None;
        }
        let Ok(metadata) = entry.metadata() else {
            return Some(Visit::Dropped(relative));
        };
        let size = metadata.len();
        if size > self.limits.max_file_bytes {
            return Some(Visit::Dropped(relative));
        }
        if (self.fresh)(&relative, &metadata) {
            return Some(Visit::Kept(relative));
        }
        let reserved = self.budget.fetch_add(size, Ordering::Relaxed);
        if reserved.saturating_add(size) > self.limits.max_total_bytes {
            self.budget.fetch_sub(size, Ordering::Relaxed);
            self.complete.store(false, Ordering::Relaxed);
            return Some(Visit::Dropped(relative));
        }
        let modified = metadata.modified().ok();
        let read_at = SystemTime::now();
        let racy = modified.is_none_or(|modified| {
            // A time in the future cannot be told from any later one either.
            !read_at
                .duration_since(modified)
                .is_ok_and(|age| age >= RACY_WINDOW)
        });
        let trigrams = match fs::read(entry.path()).map(|content| extractor.extract(&content)) {
            Ok(Extraction::Text(trigrams)) => Some(trigrams),
            Ok(Extraction::Binary) => None,
            // Not something bytes can vouch for, or unreadable: search it.
            Ok(Extraction::Opaque) | Err(_) => {
                self.budget.fetch_sub(size, Ordering::Relaxed);
                return Some(Visit::Dropped(relative));
            }
        };
        if trigrams.is_none() {
            self.budget.fetch_sub(size, Ordering::Relaxed);
        }
        Some(Visit::Read(Reading {
            relative,
            size,
            modified,
            racy,
            trigrams,
        }))
    }
}

/// How many threads read the files: a quarter of the processors, at most [`MAX_READERS`]
/// and at least one.
fn readers() -> usize {
    thread::available_parallelism()
        .map_or(1, |cores| cores.get() / 4)
        .clamp(1, MAX_READERS)
}

/// What an index says about one query.
pub(crate) struct Plan<'a> {
    index: &'a TrigramIndex,
    /// Sorted ids of the files that may match; `None` when the query gives
    /// the index nothing to go by.
    candidates: Option<Vec<u32>>,
}

impl Plan<'_> {
    /// Whether the file can be skipped: the index read this very file, and it
    /// either has a NUL byte or lacks something every match needs.
    pub(crate) fn rules_out(&self, relative: &str, metadata: &Metadata) -> bool {
        let Some(&id) = self.index.by_path.get(relative) else {
            return false;
        };
        let entry = &self.index.files[id as usize];
        if !entry.describes(metadata) {
            return false;
        }
        match entry.kind {
            Kind::Binary => true,
            Kind::Text => self
                .candidates
                .as_ref()
                .is_some_and(|candidates| candidates.binary_search(&id).is_err()),
            Kind::Dead => false,
        }
    }
}

/// An index that a project search, a watcher and a status display share.
///
/// It starts empty, which makes searches scan; [`IndexHandle::build`] fills
/// it in the background, [`IndexHandle::refresh`] keeps it current, and
/// [`IndexHandle::clear`] empties it again. While the index is being
/// refreshed, searches that start scan without it instead of waiting.
#[derive(Clone, Default)]
pub struct IndexHandle(Arc<Shared>);

#[derive(Default)]
struct Shared {
    slot: RwLock<Slot>,
    /// Bumped by every [`IndexHandle::clear`]; builds started before it give up.
    generation: AtomicU64,
}

#[derive(Default)]
struct Slot {
    index: Option<TrigramIndex>,
    building: bool,
    /// Changes that arrived while the index was being built.
    pending: Vec<PathBuf>,
}

/// Where an index stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IndexStatus {
    /// There is none: indexing is off, or nothing was asked for yet.
    Off,
    /// The first build is running.
    Building,
    /// Being brought up to date.
    Updating,
    /// Ready.
    Ready(IndexStats),
}

impl IndexHandle {
    /// Builds the index of `root`, which takes as long as reading its files,
    /// and installs it, unless [`IndexHandle::clear`] was called meanwhile.
    pub fn build(&self, root: &Path, limits: IndexLimits) {
        let generation = self.0.generation.load(Ordering::SeqCst);
        let current = || self.0.generation.load(Ordering::SeqCst) != generation;
        {
            let mut slot = self.write();
            // Cleared since the call was made: there is nothing to build for.
            if current() {
                return;
            }
            slot.building = true;
            slot.index = None;
            slot.pending.clear();
        }
        let mut index = TrigramIndex::build(root, limits, &current);
        let mut slot = self.write();
        if current() {
            return;
        }
        let pending = mem::take(&mut slot.pending);
        if !pending.is_empty() {
            index.refresh(&pending, &current);
        }
        slot.index = Some(index);
        slot.building = false;
    }

    /// Takes in changes to `paths`, or holds them for the build if it has not
    /// finished. Does nothing when there is no index.
    pub fn refresh(&self, paths: &[PathBuf]) {
        let generation = self.0.generation.load(Ordering::SeqCst);
        let current = || self.0.generation.load(Ordering::SeqCst) != generation;
        let mut slot = self.write();
        if let Some(index) = slot.index.as_mut() {
            index.refresh(paths, &current);
        } else if slot.building {
            slot.pending.extend_from_slice(paths);
        }
    }

    /// Drops the index and stops a build that is running.
    pub fn clear(&self) {
        self.0.generation.fetch_add(1, Ordering::SeqCst);
        let mut slot = self.write();
        slot.index = None;
        slot.building = false;
        slot.pending.clear();
    }

    /// How the index stands.
    pub fn status(&self) -> IndexStatus {
        match self.0.slot.try_read() {
            Ok(slot) => status_of(&slot),
            Err(std::sync::TryLockError::Poisoned(poisoned)) => status_of(&poisoned.into_inner()),
            Err(std::sync::TryLockError::WouldBlock) => IndexStatus::Updating,
        }
    }

    /// Runs `search` with the index, or `None` while it is not available.
    pub(crate) fn with_index<R>(&self, search: impl FnOnce(Option<&TrigramIndex>) -> R) -> R {
        match self.0.slot.try_read() {
            Ok(slot) => search(slot.index.as_ref()),
            Err(std::sync::TryLockError::Poisoned(poisoned)) => {
                search(poisoned.into_inner().index.as_ref())
            }
            Err(std::sync::TryLockError::WouldBlock) => search(None),
        }
    }

    fn write(&self) -> std::sync::RwLockWriteGuard<'_, Slot> {
        self.0.slot.write().unwrap_or_else(PoisonError::into_inner)
    }
}

fn status_of(slot: &Slot) -> IndexStatus {
    match &slot.index {
        Some(index) => IndexStatus::Ready(index.stats()),
        None if slot.building => IndexStatus::Building,
        None => IndexStatus::Off,
    }
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, SystemTime};

    use super::*;
    use crate::text::SearchQuery;

    fn long_ago(path: &Path) {
        let when = SystemTime::now() - Duration::from_secs(3600);
        fs::OpenOptions::new()
            .write(true)
            .open(path)
            .and_then(|file| file.set_modified(when))
            .expect("set modification time");
    }

    fn requirement(text: &str) -> Requirement {
        Requirement::of(&SearchQuery {
            text: text.to_owned(),
            case_sensitive: true,
            whole_word: false,
            regex: false,
        })
        .expect("a requirement")
    }

    #[test]
    fn folders_contain_their_paths_and_nothing_alike() {
        assert!(within("a/b", "a"));
        assert!(within("a", "a"));
        assert!(within("a/b/c", "a/b"));
        assert!(!within("ab/c", "a"));
        assert!(!within("a", "a/b"));
        assert!(within("anything", ""));
    }

    #[test]
    fn sorted_lists_intersect() {
        assert_eq!(intersect(&[1, 3, 5, 7], &[3, 4, 5, 8]), [3, 5]);
        assert_eq!(intersect(&[1, 2], &[]), Vec::<u32>::new());
    }

    #[test]
    fn compaction_drops_the_dead_and_keeps_the_rest_reachable() {
        let dir = tempfile::tempdir().expect("temp dir");
        for file in 0..1200 {
            let path = dir.path().join(format!("drop/file{file}.txt"));
            fs::create_dir_all(path.parent().expect("has parent")).expect("dirs");
            fs::write(&path, format!("shared words and unique_{file}\n")).expect("write");
            long_ago(&path);
        }
        for file in 0..50 {
            let path = dir.path().join(format!("keep/file{file}.txt"));
            fs::create_dir_all(path.parent().expect("has parent")).expect("dirs");
            fs::write(&path, format!("shared words and kept_{file}\n")).expect("write");
            long_ago(&path);
        }
        let mut index = TrigramIndex::build(dir.path(), IndexLimits::default(), &|| false);
        assert_eq!(index.stats().files, 1250);

        index.refresh(&[dir.path().join("drop")], &|| false);
        assert_eq!(index.stats().files, 1250, "nothing changed");
        fs::remove_dir_all(dir.path().join("drop")).expect("remove");
        index.refresh(&[dir.path().join("drop")], &|| false);
        let stats = index.stats();
        assert_eq!(stats.files, 50);
        // The dead files were dropped from the lists, not just forgotten.
        assert_eq!(index.files.len(), 50);
        assert_eq!(index.dead, 0);

        let plan = index.plan(Some(&requirement("kept_7")));
        let kept = index.by_path["keep/file7.txt"];
        assert_eq!(plan.candidates, Some(vec![kept]));
        let plan = index.plan(Some(&requirement("unique_7")));
        assert_eq!(plan.candidates, Some(Vec::new()));
        let plan = index.plan(Some(&requirement("shared words")));
        assert_eq!(plan.candidates.map(|found| found.len()), Some(50));
    }

    #[test]
    fn a_handle_holds_changes_that_arrive_while_building() {
        let dir = tempfile::tempdir().expect("temp dir");
        fs::write(dir.path().join("a.txt"), "alpha\n").expect("write");
        let handle = IndexHandle::default();
        handle.refresh(&[dir.path().join("a.txt")]);
        assert_eq!(handle.status(), IndexStatus::Off);
        handle.build(dir.path(), IndexLimits::default());
        let IndexStatus::Ready(stats) = handle.status() else {
            panic!("ready");
        };
        assert_eq!(stats.files, 1);
    }
}
