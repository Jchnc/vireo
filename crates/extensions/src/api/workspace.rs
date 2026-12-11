//! `vireo.workspace`: folders, files and the work that waits for the disk.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use futures::executor::block_on;
use futures::future::join_all;
use globset::Glob;
use ignore::gitignore::{Gitignore, GitignoreBuilder};
use ignore::{Match, WalkBuilder};
use mlua::{Error, Function, Lua, Result, Table};
use serde_json::Value as Json;
use vireo_fs::{DirEntry, FileKind, Fs};

use super::access::Access;
use super::{Env, Registry, files};
use crate::contributions::Permission;
use crate::host::{Interest, Request};
use crate::snapshot::Folder;
use std::sync::Arc;

/// Largest file `read_file` returns.
const MAX_FILE_BYTES: u64 = 8 * 1024 * 1024;

/// Most paths `find_files` returns.
const MAX_FOUND: usize = 5_000;

/// How long `find_files` looks before it returns what it has.
const FIND_BUDGET: Duration = Duration::from_secs(5);

/// Requests in flight across all extensions; more are refused instead of
/// piling up threads.
const MAX_IN_FLIGHT: usize = 16;

/// Requests in flight for one extension, which is half of what all of them share: one that
/// issues slow calls without end cannot leave the others with none.
const MAX_IN_FLIGHT_PER_EXTENSION: usize = 8;

static IN_FLIGHT: AtomicUsize = AtomicUsize::new(0);

/// One of the places for a request that runs on a thread of its own, given back on drop.
struct Slot {
    own: Arc<AtomicUsize>,
}

impl Slot {
    /// A place for a request of the extension that `own` counts, or none when it has its share
    /// or all extensions together have the most that run.
    fn take(own: &Arc<AtomicUsize>) -> Option<Self> {
        if own.fetch_add(1, Ordering::AcqRel) >= MAX_IN_FLIGHT_PER_EXTENSION {
            own.fetch_sub(1, Ordering::AcqRel);
            return None;
        }
        if IN_FLIGHT.fetch_add(1, Ordering::AcqRel) >= MAX_IN_FLIGHT {
            IN_FLIGHT.fetch_sub(1, Ordering::AcqRel);
            own.fetch_sub(1, Ordering::AcqRel);
            return None;
        }
        Some(Self {
            own: Arc::clone(own),
        })
    }
}

impl Drop for Slot {
    fn drop(&mut self) {
        IN_FLIGHT.fetch_sub(1, Ordering::AcqRel);
        self.own.fetch_sub(1, Ordering::AcqRel);
    }
}

/// Runs `work` on a thread of its own and calls `callback` with its result
/// on the extension's thread. The script never waits for the disk or the
/// network.
pub(super) fn run_blocking(
    env: &Env,
    lua: &Lua,
    callback: Function,
    name: &'static str,
    work: impl FnOnce() -> std::result::Result<Json, String> + Send + 'static,
) -> Result<()> {
    let slot = Slot::take(&env.context.in_flight)
        .ok_or_else(|| Error::runtime("too many requests are running; wait for one to finish"))?;
    let token = env.ask(lua, callback, false)?;
    let answer = env.answerer(&token);
    thread::Builder::new()
        .name(format!("ext-{name}"))
        .spawn(move || {
            let result = work();
            drop(slot);
            answer(result);
        })
        .map_err(Error::external)?;
    Ok(())
}

pub(super) fn workspace_table(
    lua: &Lua,
    env: &Env,
    registry: &Registry,
    interest: &Arc<Interest>,
) -> Result<Table> {
    let open = {
        let env = env.clone();
        lua.create_function(move |_, path: String| {
            // Opening a file hands its text to every extension, so it reaches only what reading does.
            let (_, path) = Access::of(&env)
                .resolve_new(&path)
                .map_err(Error::runtime)?;
            env.context
                .send(Request::OpenFile(path.display().to_string()));
            Ok(())
        })?
    };
    let folders = {
        let env = env.clone();
        lua.create_function(move |lua, (): ()| {
            let list = lua.create_table()?;
            for folder in env.context.shared.folders() {
                list.push(folder.display().to_string())?;
            }
            Ok(list)
        })?
    };
    let read_file = {
        let env = env.clone();
        lua.create_function(move |lua, (path, callback): (String, Function)| {
            let access = Access::of(&env);
            run_blocking(&env, lua, callback, "read-file", move || {
                let (fs, path) = access.resolve(&path)?;
                read_text(&*fs, &path).map(Json::String)
            })
        })?
    };
    let find_files = {
        let env = env.clone();
        lua.create_function(move |lua, (pattern, callback): (String, Function)| {
            let glob = Glob::new(&pattern)
                .map_err(|error| Error::runtime(format!("invalid pattern `{pattern}`: {error}")))?
                .compile_matcher();
            let folders = env.context.shared.folder_list();
            run_blocking(&env, lua, callback, "find-files", move || {
                Ok(Json::Array(
                    find(&folders, &glob)
                        .into_iter()
                        .map(Json::String)
                        .collect(),
                ))
            })
        })?
    };
    let table = lua.create_table()?;
    table.set("open", open)?;
    table.set("folders", folders)?;
    table.set("read_file", read_file)?;
    table.set("find_files", find_files)?;
    files::install_watch(lua, env, registry, interest, &table)?;
    if env.context.manifest.has_permission(Permission::FilesWrite) {
        files::install_writes(lua, env, &table)?;
    }
    table.set_readonly(true);
    Ok(table)
}

pub(super) fn read_text(fs: &dyn Fs, path: &Path) -> std::result::Result<String, String> {
    let facts = block_on(fs.metadata(path)).map_err(|error| error.to_string())?;
    if facts.kind != FileKind::File {
        return Err(format!("{} is not a file", path.display()));
    }
    if facts.len > MAX_FILE_BYTES {
        return Err(format!("{} is larger than 8 MiB", path.display()));
    }
    let bytes = block_on(fs.read(path)).map_err(|error| error.to_string())?;
    if bytes.len() as u64 > MAX_FILE_BYTES {
        return Err(format!("{} is larger than 8 MiB", path.display()));
    }
    String::from_utf8(bytes).map_err(|_| format!("{} is not valid UTF-8 text", path.display()))
}

/// Files in `folders` whose path relative to their folder matches `glob`, skipping hidden files
/// and what `.gitignore` excludes.
fn find(folders: &[Folder], glob: &globset::GlobMatcher) -> Vec<String> {
    let deadline = Instant::now() + FIND_BUDGET;
    let mut found = Vec::new();
    for folder in folders {
        if folder.fs.is_local() {
            find_local(&folder.root, glob, deadline, &mut found);
        } else {
            find_remote(folder, glob, deadline, &mut found);
        }
        if found.len() >= MAX_FOUND || Instant::now() > deadline {
            break;
        }
    }
    found
}

fn find_local(
    root: &Path,
    glob: &globset::GlobMatcher,
    deadline: Instant,
    found: &mut Vec<String>,
) {
    for entry in WalkBuilder::new(root)
        .build()
        .filter_map(std::result::Result::ok)
    {
        if found.len() >= MAX_FOUND || Instant::now() > deadline {
            return;
        }
        if !entry.file_type().is_some_and(|kind| kind.is_file()) {
            continue;
        }
        let relative = entry.path().strip_prefix(root).unwrap_or(entry.path());
        if glob.is_match(relative) {
            found.push(entry.path().display().to_string());
        }
    }
}

/// The `.gitignore` files that apply below a folder, as each was read: where it is, and what it
/// excludes, the outermost first.
type Ignores = Arc<Vec<(PathBuf, Gitignore)>>;

/// A folder of another machine waiting to be listed.
struct Waiting {
    directory: PathBuf,
    ignores: Ignores,
}

/// [`find_local`] for a folder on another machine, listed through its file system a level of
/// folders at a time: every folder of a level is listed at once, and so is every `.gitignore`
/// those listings show, so that a tree costs a few round trips for each level and not one for
/// each folder. Each folder obeys the `.gitignore` files above it and its own, the nearest
/// one winning, as git reads them.
fn find_remote(
    folder: &Folder,
    glob: &globset::GlobMatcher,
    deadline: Instant,
    found: &mut Vec<String>,
) {
    let mut level = vec![Waiting {
        directory: folder.root.clone(),
        ignores: Arc::default(),
    }];
    while !level.is_empty() {
        if found.len() >= MAX_FOUND || Instant::now() > deadline {
            return;
        }
        let listings = block_on(join_all(
            level
                .iter()
                .map(|waiting| folder.fs.read_dir(&waiting.directory)),
        ));
        let listings: Vec<Vec<DirEntry>> = listings
            .into_iter()
            .map(std::result::Result::unwrap_or_default)
            .collect();
        let ignores = block_on(join_all(
            level
                .iter()
                .zip(&listings)
                .map(|(waiting, entries)| ignores_of(folder, waiting, entries)),
        ));
        let mut next = Vec::new();
        for (mut entries, ignores) in listings.into_iter().zip(ignores) {
            entries.sort_by(|a, b| a.name.cmp(&b.name));
            for entry in entries {
                let is_directory = entry.kind == FileKind::Dir;
                if entry.name.starts_with('.') || is_ignored(&ignores, &entry.path, is_directory) {
                    continue;
                }
                match entry.kind {
                    FileKind::Dir => next.push(Waiting {
                        directory: entry.path,
                        ignores: Arc::clone(&ignores),
                    }),
                    FileKind::File
                        if glob.is_match(
                            entry.path.strip_prefix(&folder.root).unwrap_or(&entry.path),
                        ) =>
                    {
                        found.push(entry.path.display().to_string());
                        if found.len() >= MAX_FOUND {
                            return;
                        }
                    }
                    _ => {}
                }
            }
        }
        level = next;
    }
}

/// The `.gitignore` files that apply in `waiting`: those above it, and its own when `entries`,
/// its listing, shows one.
async fn ignores_of(folder: &Folder, waiting: &Waiting, entries: &[DirEntry]) -> Ignores {
    let own = entries
        .iter()
        .any(|entry| entry.name == ".gitignore" && entry.kind == FileKind::File);
    if !own {
        return Arc::clone(&waiting.ignores);
    }
    let Ok(bytes) = folder.fs.read(&waiting.directory.join(".gitignore")).await else {
        return Arc::clone(&waiting.ignores);
    };
    let mut builder = GitignoreBuilder::new("");
    for line in String::from_utf8_lossy(&bytes).lines() {
        // A pattern that does not parse is left out, as git leaves it out.
        let _ = builder.add_line(None, line);
    }
    let Ok(own) = builder.build() else {
        return Arc::clone(&waiting.ignores);
    };
    let mut all = (*waiting.ignores).clone();
    all.push((waiting.directory.clone(), own));
    Arc::new(all)
}

/// Whether the `.gitignore` files exclude `path`: the nearest that says anything about it
/// decides, so that a folder can take back what one above excluded.
fn is_ignored(ignores: &[(PathBuf, Gitignore)], path: &Path, is_directory: bool) -> bool {
    for (directory, ignore) in ignores.iter().rev() {
        let Ok(relative) = path.strip_prefix(directory) else {
            continue;
        };
        match ignore.matched_path_or_any_parents(relative, is_directory) {
            Match::Ignore(_) => return true,
            Match::Whitelist(_) => return false,
            Match::None => {}
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_extension_cannot_take_every_place() {
        let greedy = Arc::new(AtomicUsize::new(0));
        let other = Arc::new(AtomicUsize::new(0));
        let held: Vec<Slot> = (0..MAX_IN_FLIGHT_PER_EXTENSION)
            .map(|_| Slot::take(&greedy).expect("its share"))
            .collect();
        assert!(Slot::take(&greedy).is_none(), "more than its share");
        assert_eq!(greedy.load(Ordering::Acquire), MAX_IN_FLIGHT_PER_EXTENSION);
        assert!(
            Slot::take(&other).is_some(),
            "another extension still gets one"
        );
        drop(held);
        assert_eq!(greedy.load(Ordering::Acquire), 0);
        assert!(Slot::take(&greedy).is_some(), "places come back");
    }
}
