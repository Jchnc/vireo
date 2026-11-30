//! `vireo.workspace`: folders, files and the work that waits for the disk.

use std::fs;
use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use globset::Glob;
use ignore::WalkBuilder;
use mlua::{Error, Function, Lua, Result, Table};
use serde_json::Value as Json;

use super::Env;
use crate::contributions::Permission;
use crate::host::Request;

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
                let path = access.resolve(&path)?;
                read_text(&path).map(Json::String)
            })
        })?
    };
    let find_files = {
        let env = env.clone();
        lua.create_function(move |lua, (pattern, callback): (String, Function)| {
            let glob = Glob::new(&pattern)
                .map_err(|error| Error::runtime(format!("invalid pattern `{pattern}`: {error}")))?
                .compile_matcher();
            let roots = env.context.shared.folders();
            run_blocking(&env, lua, callback, "find-files", move || {
                Ok(Json::Array(
                    find(&roots, &glob).into_iter().map(Json::String).collect(),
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
    folders: Vec<PathBuf>,
    anywhere: bool,
}

impl Access {
    fn of(env: &Env) -> Self {
        Self {
            folders: env.context.shared.folders(),
            anywhere: env
                .context
                .manifest
                .has_permission(Permission::FilesOutsideProject),
        }
    }

    /// The absolute path of `path`, relative ones taken from the first folder.
    fn resolve(&self, path: &str) -> std::result::Result<PathBuf, String> {
        let given = Path::new(path);
        let full = if given.is_absolute() {
            given.to_owned()
        } else {
            self.folders
                .first()
                .ok_or("no folder is open; pass an absolute path")?
                .join(given)
        };
        let full = fs::canonicalize(&full).map_err(|error| format!("{path}: {error}"))?;
        let inside = self
            .folders
            .iter()
            .any(|folder| fs::canonicalize(folder).is_ok_and(|folder| full.starts_with(folder)));
        if inside || self.anywhere {
            Ok(full)
        } else {
            Err(format!(
                "{path} is outside the open folders; the extension needs the \
                 `files:outside-project` permission"
            ))
        }
    }
}

fn read_text(path: &Path) -> std::result::Result<String, String> {
    let file = fs::File::open(path).map_err(|error| error.to_string())?;
    let mut bytes = Vec::new();
    file.take(MAX_FILE_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| error.to_string())?;
    if bytes.len() as u64 > MAX_FILE_BYTES {
        return Err(format!("{} is larger than 8 MiB", path.display()));
    }
    String::from_utf8(bytes).map_err(|_| format!("{} is not valid UTF-8 text", path.display()))
}

/// Files in `roots` whose path relative to their folder matches `glob`,
/// skipping hidden files and what `.gitignore` excludes.
fn find(roots: &[PathBuf], glob: &globset::GlobMatcher) -> Vec<String> {
    let deadline = Instant::now() + FIND_BUDGET;
    let mut found = Vec::new();
    for root in roots {
        for entry in WalkBuilder::new(root)
            .build()
            .filter_map(std::result::Result::ok)
        {
            if found.len() >= MAX_FOUND || Instant::now() > deadline {
                return found;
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
    found
}
