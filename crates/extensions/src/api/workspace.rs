//! `vireo.workspace`: folders, files and the work that waits for the disk.

use std::collections::VecDeque;
use std::fs;
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use futures::executor::block_on;
use globset::Glob;
use ignore::WalkBuilder;
use ignore::gitignore::{Gitignore, GitignoreBuilder};
use mlua::{Error, Function, Lua, Result, Table};
use serde_json::Value as Json;
use vireo_fs::{FileKind, Fs};

use super::Env;
use crate::contributions::Permission;
use crate::host::Request;
use crate::snapshot::Folder;

/// Largest file `read_file` returns.
const MAX_FILE_BYTES: u64 = 8 * 1024 * 1024;

/// Most paths `find_files` returns.
const MAX_FOUND: usize = 5_000;

/// How long `find_files` looks before it returns what it has.
const FIND_BUDGET: Duration = Duration::from_secs(5);

/// Requests in flight across all extensions; more are refused instead of
/// piling up threads.
const MAX_IN_FLIGHT: usize = 16;

static IN_FLIGHT: AtomicUsize = AtomicUsize::new(0);

struct Slot;

impl Slot {
    fn take() -> Option<Self> {
        (IN_FLIGHT.fetch_add(1, Ordering::AcqRel) < MAX_IN_FLIGHT)
            .then_some(Self)
            .or_else(|| {
                IN_FLIGHT.fetch_sub(1, Ordering::AcqRel);
                None
            })
    }
}

impl Drop for Slot {
    fn drop(&mut self) {
        IN_FLIGHT.fetch_sub(1, Ordering::AcqRel);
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
    let slot = Slot::take()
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

pub(super) fn workspace_table(lua: &Lua, env: &Env) -> Result<Table> {
    let open = {
        let env = env.clone();
        lua.create_function(move |_, path: String| {
            env.context.send(Request::OpenFile(path));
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
    table.set_readonly(true);
    Ok(table)
}

/// Which files a script may read: those inside the open folders, and any
/// with the `files:outside-project` permission.
struct Access {
    folders: Vec<Folder>,
    anywhere: bool,
}

impl Access {
    fn of(env: &Env) -> Self {
        Self {
            folders: env.context.shared.folder_list(),
            anywhere: env
                .context
                .manifest
                .has_permission(Permission::FilesOutsideProject),
        }
    }

    /// The file system that holds `path` and its absolute path there, relative ones taken from
    /// the first folder. A file of a folder on another machine is read through that folder's
    /// own file system, and only by its path under the folder: it has no disk here to look at.
    fn resolve(&self, path: &str) -> std::result::Result<(Arc<dyn Fs>, PathBuf), String> {
        let given = Path::new(path);
        let full = if given.is_absolute() {
            given.to_owned()
        } else {
            self.folders
                .first()
                .ok_or("no folder is open; pass an absolute path")?
                .root
                .join(given)
        };
        if let Some(folder) = self
            .folders
            .iter()
            .find(|folder| !folder.fs.is_local() && full.starts_with(&folder.root))
        {
            if full
                .components()
                .any(|part| matches!(part, Component::ParentDir))
            {
                return Err(format!("{path} leaves the folder it starts in"));
            }
            return Ok((Arc::clone(&folder.fs), full));
        }
        if is_network(&full) && !self.lexically_inside_local(&full) {
            return Err(format!(
                "{path} is a network path outside the open folders; extensions cannot read it"
            ));
        }
        let full = fs::canonicalize(&full).map_err(|error| format!("{path}: {error}"))?;
        let inside = self.folders.iter().any(|folder| {
            folder.fs.is_local()
                && fs::canonicalize(&folder.root).is_ok_and(|root| full.starts_with(root))
        });
        if inside || self.anywhere {
            Ok((vireo_fs::local(), full))
        } else {
            Err(format!(
                "{path} is outside the open folders; the extension needs the \
                 `files:outside-project` permission"
            ))
        }
    }

    /// Whether `path` lies under an open local folder by its spelling alone, with no `..`.
    fn lexically_inside_local(&self, path: &Path) -> bool {
        !path
            .components()
            .any(|part| matches!(part, Component::ParentDir))
            && self
                .folders
                .iter()
                .any(|folder| folder.fs.is_local() && path.starts_with(&folder.root))
    }
}

/// Whether `path` names a share on another machine (`\\host\share`). Such a path is refused
/// before anything looks at it: on Windows even resolving one connects to the host and offers
/// it the user's credentials.
fn is_network(path: &Path) -> bool {
    use std::path::Prefix;
    matches!(
        path.components().next(),
        Some(Component::Prefix(prefix))
            if matches!(prefix.kind(), Prefix::UNC(..) | Prefix::VerbatimUNC(..))
    )
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    #[test]
    fn a_share_on_another_machine_is_a_network_path() {
        assert!(is_network(Path::new(r"\\host\share\file.txt")));
        assert!(is_network(Path::new(r"\\?\UNC\host\share\file.txt")));
        assert!(!is_network(Path::new(r"C:\project\file.txt")));
        assert!(!is_network(Path::new(r"\\?\C:\project\file.txt")));
    }

    #[test]
    fn a_network_path_outside_the_folders_is_refused_unresolved() {
        let access = Access {
            folders: Vec::new(),
            anywhere: true,
        };
        let refused = access.resolve(r"\\vireo-qa-unreachable\share\secret.txt");
        assert!(refused.is_err_and(|error| error.contains("network path")));
    }
}

fn read_text(fs: &dyn Fs, path: &Path) -> std::result::Result<String, String> {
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

/// [`find_local`] for a folder on another machine, listed through its file system one folder
/// at a time, the nearest first. It reads the `.gitignore` at the top of the folder and no
/// other, which keeps the listing from reading a file in every folder.
fn find_remote(
    folder: &Folder,
    glob: &globset::GlobMatcher,
    deadline: Instant,
    found: &mut Vec<String>,
) {
    let ignored = remote_ignore(folder);
    let mut waiting = VecDeque::from([folder.root.clone()]);
    while let Some(directory) = waiting.pop_front() {
        if found.len() >= MAX_FOUND || Instant::now() > deadline {
            return;
        }
        let Ok(mut entries) = block_on(folder.fs.read_dir(&directory)) else {
            continue;
        };
        entries.sort_by(|a, b| a.name.cmp(&b.name));
        for entry in entries {
            let relative = entry.path.strip_prefix(&folder.root).unwrap_or(&entry.path);
            let is_directory = entry.kind == FileKind::Dir;
            if entry.name.starts_with('.')
                || ignored
                    .matched_path_or_any_parents(relative, is_directory)
                    .is_ignore()
            {
                continue;
            }
            match entry.kind {
                FileKind::Dir => waiting.push_back(entry.path),
                FileKind::File if glob.is_match(relative) => {
                    found.push(entry.path.display().to_string());
                    if found.len() >= MAX_FOUND {
                        return;
                    }
                }
                _ => {}
            }
        }
    }
}

/// What the `.gitignore` at the top of `folder` excludes; nothing when it has none.
fn remote_ignore(folder: &Folder) -> Gitignore {
    let mut builder = GitignoreBuilder::new("");
    let top = block_on(folder.fs.read(&folder.root.join(".gitignore"))).unwrap_or_default();
    for line in String::from_utf8_lossy(&top).lines() {
        // A pattern that does not parse is left out, as git leaves it out.
        let _ = builder.add_line(None, line);
    }
    builder.build().unwrap_or_else(|_| Gitignore::empty())
}
