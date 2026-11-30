//! `vireo.workspace` functions that change files and hear about changes: `write_file`,
//! `create_dir`, `rename`, `delete`, `apply_edit` and `watch`.
//!
//! The four that change files and `apply_edit` exist only with the `files:write` permission.
//! Changes are made through the file system of the folder that holds the path, so a folder on
//! another machine is changed over its own connection, and nothing waits on the script's thread.

use std::path::Path;
use std::sync::Arc;

use futures::executor::block_on;
use globset::{Glob, GlobSet, GlobSetBuilder};
use mlua::{Error, Function, Lua, Result, Table, Value};
use serde_json::Value as Json;
use vireo_fs::{ChangeKind, PathChange};

use super::access::Access;
use super::convert::position_from_lua;
use super::workspace::run_blocking;
use super::{Env, Registry};
use crate::host::{Interest, Request, TextEdit};
use crate::snapshot::Folder;
use crate::system::FileEdits;

/// Largest file `write_file` writes.
const MAX_WRITE_BYTES: usize = 8 * 1024 * 1024;

/// Most files and most edits one `apply_edit` holds.
const MAX_EDIT_FILES: usize = 1_000;
const MAX_EDITS: usize = 50_000;

/// What `vireo.workspace.watch` hears: the paths that match any of its globs.
pub(crate) struct Watch {
    globs: GlobSet,
}

impl Watch {
    /// The changes of `changes` that lie in one of `folders` and whose path from it matches.
    pub(crate) fn matching<'a>(
        &self,
        folders: &[Folder],
        changes: &'a [PathChange],
    ) -> Vec<&'a PathChange> {
        changes
            .iter()
            .filter(|change| {
                folders
                    .iter()
                    .find_map(|folder| change.path.strip_prefix(&folder.root).ok())
                    .is_some_and(|relative| self.globs.is_match(relative))
            })
            .collect()
    }
}

/// The word a script reads a kind of change as.
pub(crate) fn kind_name(kind: ChangeKind) -> &'static str {
    match kind {
        ChangeKind::Created => "created",
        ChangeKind::Modified => "changed",
        ChangeKind::Removed => "deleted",
    }
}

/// `watch(globs, handler)`: `globs` is a glob or a table of them, matched against paths
/// relative to each open folder. The handler is called with a list of `{ path, kind }`, one batch
/// at a time, on the script's thread; the returned handle's `stop` ends it.
pub(super) fn install_watch(
    lua: &Lua,
    env: &Env,
    registry: &Registry,
    interest: &Arc<Interest>,
    table: &Table,
) -> Result<()> {
    let watch = {
        let env = env.clone();
        let watches = Arc::clone(&registry.watches);
        let interest = Arc::clone(interest);
        lua.create_function(move |lua, (globs, handler): (Value, Function)| {
            let globs = globs_of(&globs)?;
            let id = env.listen(handler)?;
            watches
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .push((id, Watch { globs }));
            interest.watch();
            let stop = {
                let (env, watches) = (env.clone(), Arc::clone(&watches));
                lua.create_function(move |_, _: Value| {
                    watches
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner)
                        .retain(|(watch, _)| *watch != id);
                    env.forget(id)
                })?
            };
            let handle = lua.create_table()?;
            handle.set("stop", stop)?;
            handle.set_readonly(true);
            Ok(handle)
        })?
    };
    table.set("watch", watch)
}

fn globs_of(value: &Value) -> Result<GlobSet> {
    let patterns: Vec<String> = match value {
        Value::String(pattern) => vec![pattern.to_str()?.to_owned()],
        Value::Table(list) => list.sequence_values::<String>().collect::<Result<_>>()?,
        _ => {
            return Err(Error::runtime(
                "`watch` takes a glob such as \"src/**/*.rs\" or a table of globs",
            ));
        }
    };
    if patterns.is_empty() {
        return Err(Error::runtime("`watch` needs at least one glob"));
    }
    let mut builder = GlobSetBuilder::new();
    for pattern in &patterns {
        builder.add(
            Glob::new(pattern)
                .map_err(|error| Error::runtime(format!("invalid glob `{pattern}`: {error}")))?,
        );
    }
    builder
        .build()
        .map_err(|error| Error::runtime(error.to_string()))
}

/// The functions that change files.
pub(super) fn install_writes(lua: &Lua, env: &Env, table: &Table) -> Result<()> {
    let write_file = {
        let env = env.clone();
        lua.create_function(
            move |lua, (path, text, callback): (String, mlua::LuaString, Function)| {
                let bytes = text.as_bytes().to_vec();
                if bytes.len() > MAX_WRITE_BYTES {
                    return Err(Error::runtime("`write_file` writes at most 8 MiB"));
                }
                let access = Access::of(&env);
                run_blocking(&env, lua, callback, "write-file", move || {
                    let (fs, path) = access.resolve_new(&path)?;
                    if let Some(parent) = path.parent() {
                        block_on(fs.create_dir(parent)).map_err(|error| failed(&path, &error))?;
                    }
                    block_on(fs.write(&path, bytes)).map_err(|error| failed(&path, &error))?;
                    Ok(Json::Bool(true))
                })
            },
        )?
    };
    let create_dir = {
        let env = env.clone();
        lua.create_function(move |lua, (path, callback): (String, Function)| {
            let access = Access::of(&env);
            run_blocking(&env, lua, callback, "create-dir", move || {
                let (fs, path) = access.resolve_new(&path)?;
                block_on(fs.create_dir(&path)).map_err(|error| failed(&path, &error))?;
                Ok(Json::Bool(true))
            })
        })?
    };
    let rename = {
        let env = env.clone();
        lua.create_function(
            move |lua, (from, to, callback): (String, String, Function)| {
                let access = Access::of(&env);
                run_blocking(&env, lua, callback, "rename", move || {
                    let (fs, from) = access.resolve(&from)?;
                    let (to_fs, to) = access.resolve_new(&to)?;
                    if fs.is_local() != to_fs.is_local() {
                        return Err("a file cannot be moved to another machine".to_owned());
                    }
                    if access.holds_a_folder(&from) {
                        return Err(format!("{} is an open folder", from.display()));
                    }
                    if block_on(fs.metadata(&to)).is_ok() {
                        return Err(format!("{} exists already", to.display()));
                    }
                    if let Some(parent) = to.parent() {
                        block_on(fs.create_dir(parent)).map_err(|error| failed(&to, &error))?;
                    }
                    block_on(fs.rename(&from, &to)).map_err(|error| failed(&from, &error))?;
                    Ok(Json::Bool(true))
                })
            },
        )?
    };
    let delete = {
        let env = env.clone();
        lua.create_function(move |lua, (path, callback): (String, Function)| {
            let access = Access::of(&env);
            run_blocking(&env, lua, callback, "delete", move || {
                let (fs, path) = access.resolve(&path)?;
                if access.holds_a_folder(&path) {
                    return Err(format!(
                        "{} is an open folder, or holds one",
                        path.display()
                    ));
                }
                block_on(fs.remove(&path)).map_err(|error| failed(&path, &error))?;
                Ok(Json::Bool(true))
            })
        })?
    };
    let apply_edit = {
        let env = env.clone();
        lua.create_function(move |lua, (edit, callback): (Table, Function)| {
            let (title, preview, files) = read_workspace_edit(&env, &edit)?;
            let token = env.ask(lua, callback, false)?;
            env.context.send(Request::ApplyEdits {
                extension: env.context.id.clone(),
                title,
                preview,
                files,
                token,
            });
            Ok(())
        })?
    };
    table.set("write_file", write_file)?;
    table.set("create_dir", create_dir)?;
    table.set("rename", rename)?;
    table.set("delete", delete)?;
    table.set("apply_edit", apply_edit)
}

fn failed(path: &Path, error: &std::io::Error) -> String {
    format!("{}: {error}", path.display())
}

/// `{ title?, preview?, files = { { path, edits = { { from, to?, text } } } } }` as what the
/// interface applies. Paths are resolved here, so a script cannot edit what it cannot read.
fn read_workspace_edit(env: &Env, edit: &Table) -> Result<(Option<String>, bool, Vec<FileEdits>)> {
    let title: Option<String> = edit.get("title")?;
    let preview = edit.get::<Option<bool>>("preview")?.unwrap_or(false);
    let files: Table = edit
        .get::<Option<Table>>("files")?
        .ok_or_else(|| Error::runtime("`apply_edit` needs a table of `files`"))?;
    let access = Access::of(env);
    let mut out: Vec<FileEdits> = Vec::new();
    let mut total = 0;
    for file in files.sequence_values::<Table>() {
        let file = file?;
        if out.len() == MAX_EDIT_FILES {
            return Err(Error::runtime(format!(
                "an edit touches at most {MAX_EDIT_FILES} files"
            )));
        }
        let path: String = file
            .get::<Option<String>>("path")?
            .ok_or_else(|| Error::runtime("each file of an edit needs a `path`"))?;
        let (_, resolved) = access.resolve(&path).map_err(Error::runtime)?;
        let mut edits = Vec::new();
        for item in file
            .get::<Option<Table>>("edits")?
            .ok_or_else(|| Error::runtime(format!("`{path}` needs a table of `edits`")))?
            .sequence_values::<Table>()
        {
            total += 1;
            if total > MAX_EDITS {
                return Err(Error::runtime(format!(
                    "an edit holds at most {MAX_EDITS} changes"
                )));
            }
            edits.push(read_edit(&item?)?);
        }
        if let Some(same) = out
            .iter_mut()
            .find(|known| Path::new(&known.path) == resolved)
        {
            same.edits.extend(edits);
        } else {
            out.push(FileEdits {
                path: resolved.display().to_string(),
                edits,
            });
        }
    }
    if out.is_empty() {
        return Err(Error::runtime("`apply_edit` has no files to change"));
    }
    Ok((title, preview, out))
}

fn read_edit(item: &Table) -> Result<TextEdit> {
    let from: Table = item
        .get::<Option<Table>>("from")?
        .ok_or_else(|| Error::runtime("an edit needs `from = { line, col }`"))?;
    let start = position_from_lua(&from, "`from`")?;
    let end = match item.get::<Option<Table>>("to")? {
        Some(to) => position_from_lua(&to, "`to`")?,
        None => start,
    };
    if end < start {
        return Err(Error::runtime("an edit's `to` comes before its `from`"));
    }
    Ok(TextEdit {
        start,
        end,
        text: item.get::<Option<String>>("text")?.unwrap_or_default(),
    })
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;

    fn change(path: &str, kind: ChangeKind) -> PathChange {
        PathChange {
            path: PathBuf::from(path),
            kind,
        }
    }

    fn watch(patterns: &[&str]) -> Watch {
        let mut builder = GlobSetBuilder::new();
        for pattern in patterns {
            builder.add(Glob::new(pattern).expect("a glob"));
        }
        Watch {
            globs: builder.build().expect("a set"),
        }
    }

    #[test]
    fn a_watch_hears_the_paths_that_match_from_each_folder() {
        let folders = [Folder::local("/work/app"), Folder::local("/work/docs")];
        let changes = [
            change("/work/app/src/main.rs", ChangeKind::Modified),
            change("/work/app/README.md", ChangeKind::Created),
            change("/work/docs/guide/intro.md", ChangeKind::Removed),
            change("/elsewhere/lib.rs", ChangeKind::Modified),
        ];
        let heard = watch(&["src/**/*.rs", "**/*.md"]).matching(&folders, &changes);
        let paths: Vec<_> = heard.iter().map(|change| change.path.as_path()).collect();
        assert_eq!(
            paths,
            [
                Path::new("/work/app/src/main.rs"),
                Path::new("/work/app/README.md"),
                Path::new("/work/docs/guide/intro.md"),
            ]
        );
    }

    #[test]
    fn kinds_read_as_words() {
        assert_eq!(kind_name(ChangeKind::Created), "created");
        assert_eq!(kind_name(ChangeKind::Modified), "changed");
        assert_eq!(kind_name(ChangeKind::Removed), "deleted");
    }
}
