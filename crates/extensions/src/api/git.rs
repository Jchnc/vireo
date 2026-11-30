//! `vireo.git`: read-only questions about the repositories of the open folders.
//!
//! Every function runs on a thread of its own and answers through a callback, so a slow
//! repository never holds the script or the window up. Nothing here changes a repository.

use std::path::{Path, PathBuf};

use mlua::{Error, Function, Lua, Result, Table, Value};
use serde_json::{Value as Json, json};
use vireo_git::{ChangeKind, Changes, FileChange, Repository};

use super::Env;
use super::access::Access;
use super::convert::options_and_callback;
use super::workspace::{read_text, run_blocking};

/// Most commits `log` returns.
const MAX_LOG: usize = 500;
const DEFAULT_LOG: usize = 50;

/// Most tags `tags` returns.
const MAX_TAGS: usize = 200;

pub(super) fn git_table(lua: &Lua, env: &Env) -> Result<Table> {
    let table = lua.create_table()?;
    table.set("status", status(lua, env)?)?;
    table.set("branch", branch(lua, env)?)?;
    table.set("log", log(lua, env)?)?;
    table.set("tags", tags(lua, env)?)?;
    table.set("diff", diff(lua, env)?)?;
    table.set("blame", blame(lua, env)?)?;
    table.set_readonly(true);
    Ok(table)
}

/// The repository that holds `base`.
fn open(base: &Path) -> std::result::Result<Repository, String> {
    Repository::discover(base)
        .map_err(|error| error.to_string())?
        .ok_or_else(|| format!("{} is not in a git repository", base.display()))
}

/// The folder a question without a path is about: the first one open.
fn first_folder(env: &Env) -> std::result::Result<PathBuf, String> {
    env.context
        .shared
        .folders()
        .into_iter()
        .next()
        .ok_or_else(|| "no folder is open".to_owned())
}

/// The repository that holds the file `path`, which must be one the script may reach.
fn repository_of(
    access: &Access,
    path: &str,
) -> std::result::Result<(Repository, PathBuf), String> {
    let (_, full) = access.resolve(path)?;
    let folder = full.parent().unwrap_or(&full);
    Ok((open(folder)?, full))
}

/// `status(callback)`: the branch and every changed file of the first folder's repository.
fn status(lua: &Lua, env: &Env) -> Result<Function> {
    let env = env.clone();
    lua.create_function(move |lua, callback: Function| {
        let folder = first_folder(&env);
        run_blocking(&env, lua, callback, "git-status", move || {
            let repo = open(&folder?)?;
            let changes = repo.changes().map_err(|error| error.to_string())?;
            let (ahead, behind) = repo.ahead_behind().unwrap_or((0, 0));
            Ok(json!({
                "root": repo.workdir().display().to_string(),
                "branch": repo.branch(),
                "detached": repo.is_detached(),
                "ahead": ahead,
                "behind": behind,
                "changes": change_list(&changes),
            }))
        })
    })
}

fn change_list(changes: &Changes) -> Vec<Json> {
    let entry = |change: &vireo_git::Change, staged: bool, conflicted: bool| {
        let (kind, from) = match &change.kind {
            _ if conflicted => ("conflicted", None),
            FileChange::Added => ("added", None),
            FileChange::Modified => ("modified", None),
            FileChange::Deleted => ("deleted", None),
            FileChange::Renamed { from } => ("renamed", Some(from.display().to_string())),
            FileChange::Untracked => ("untracked", None),
            FileChange::TypeChange => ("typechange", None),
        };
        json!({
            "path": change.path.display().to_string(),
            "kind": kind,
            "staged": staged,
            "from": from,
        })
    };
    changes
        .staged
        .iter()
        .map(|change| entry(change, true, false))
        .chain(
            changes
                .unstaged
                .iter()
                .map(|change| entry(change, false, false)),
        )
        .chain(
            changes
                .conflicted
                .iter()
                .map(|change| entry(change, false, true)),
        )
        .collect()
}

/// `branch(callback)`: the short name of the current branch, or of the commit when `HEAD` is
/// detached; nil when there is no repository.
fn branch(lua: &Lua, env: &Env) -> Result<Function> {
    let env = env.clone();
    lua.create_function(move |lua, callback: Function| {
        let folder = first_folder(&env);
        run_blocking(&env, lua, callback, "git-branch", move || {
            let repo = open(&folder?)?;
            Ok(repo.branch().map_or(Json::Null, Json::String))
        })
    })
}

/// `log(options?, callback)`: `options` is `{ limit, since, path }`.
fn log(lua: &Lua, env: &Env) -> Result<Function> {
    let env = env.clone();
    lua.create_function(move |lua, (options, callback): (Value, Option<Function>)| {
        let (options, callback) = options_and_callback(options, callback);
        let callback = callback.ok_or_else(|| Error::runtime("`log` needs a callback"))?;
        let (limit, since, path) = match options {
            Value::Table(options) => (
                options.get::<Option<usize>>("limit")?,
                options.get::<Option<String>>("since")?,
                options.get::<Option<String>>("path")?,
            ),
            Value::Nil => (None, None, None),
            _ => return Err(Error::runtime("`log` options must be a table")),
        };
        let limit = limit.unwrap_or(DEFAULT_LOG).clamp(1, MAX_LOG);
        let access = Access::of(&env);
        let folder = first_folder(&env);
        run_blocking(&env, lua, callback, "git-log", move || {
            let commits = match path {
                Some(path) => {
                    let (repo, full) = repository_of(&access, &path)?;
                    repo.file_history(&full, limit)
                        .map_err(|error| error.to_string())?
                        .into_iter()
                        .map(|commit| {
                            json!({
                                "id": commit.id,
                                "short_id": commit.short_id,
                                "author": commit.author,
                                "date": commit.date,
                                "subject": commit.subject,
                            })
                        })
                        .collect()
                }
                None => open(&folder?)?
                    .log(limit, since.as_deref())
                    .map_err(|error| error.to_string())?
                    .into_iter()
                    .map(|commit| {
                        json!({
                            "id": commit.id,
                            "short_id": commit.short_id,
                            "author": commit.author,
                            "time": commit.time,
                            "subject": commit.subject,
                        })
                    })
                    .collect::<Vec<_>>(),
            };
            Ok(Json::Array(commits))
        })
    })
}

/// `tags(callback)`: the names of the newest tags, newest first.
fn tags(lua: &Lua, env: &Env) -> Result<Function> {
    let env = env.clone();
    lua.create_function(move |lua, callback: Function| {
        let folder = first_folder(&env);
        run_blocking(&env, lua, callback, "git-tags", move || {
            let tags = open(&folder?)?
                .tags(MAX_TAGS)
                .map_err(|error| error.to_string())?;
            Ok(Json::Array(tags.into_iter().map(Json::String).collect()))
        })
    })
}

/// `diff(path, callback)`: the hunks of a file on disk against `HEAD`.
fn diff(lua: &Lua, env: &Env) -> Result<Function> {
    let env = env.clone();
    lua.create_function(move |lua, (path, callback): (String, Function)| {
        let access = Access::of(&env);
        run_blocking(&env, lua, callback, "git-diff", move || {
            let (repo, full) = repository_of(&access, &path)?;
            let (fs, full_path) = access.resolve(&path)?;
            let base = repo
                .head_text(&full)
                .map_err(|error| error.to_string())?
                .unwrap_or_default();
            let current = read_text(&*fs, &full_path)?.replace("\r\n", "\n");
            let base_lines: Vec<&str> = base.lines().collect();
            let lines: Vec<&str> = current.lines().collect();
            let hunks = vireo_git::hunks(&base, &current)
                .into_iter()
                .map(|hunk| {
                    let slice = |all: &[&str], rows: &std::ops::Range<u32>| -> Vec<String> {
                        all.iter()
                            .skip(rows.start as usize)
                            .take(rows.len())
                            .map(|line| (*line).to_owned())
                            .collect()
                    };
                    json!({
                        "kind": match hunk.kind {
                            ChangeKind::Added => "added",
                            ChangeKind::Modified => "modified",
                            ChangeKind::Deleted => "deleted",
                        },
                        "old_line": hunk.base_rows.start + 1,
                        "old_count": hunk.base_rows.len(),
                        "new_line": hunk.rows.start + 1,
                        "new_count": hunk.rows.len(),
                        "removed": slice(&base_lines, &hunk.base_rows),
                        "added": slice(&lines, &hunk.rows),
                    })
                })
                .collect::<Vec<_>>();
            Ok(json!({ "path": full_path.display().to_string(), "hunks": hunks }))
        })
    })
}

/// `blame(path, line, callback)`: the commit that last changed line `line` (from 1) of a file;
/// nil for a line that is not committed yet.
fn blame(lua: &Lua, env: &Env) -> Result<Function> {
    let env = env.clone();
    lua.create_function(
        move |lua, (path, line, callback): (String, usize, Function)| {
            if line == 0 {
                return Err(Error::runtime("`blame` counts lines from 1"));
            }
            let access = Access::of(&env);
            run_blocking(&env, lua, callback, "git-blame", move || {
                let (repo, full) = repository_of(&access, &path)?;
                let blame = repo.blame(&full, None).map_err(|error| error.to_string())?;
                Ok(match blame.commit_of(line - 1) {
                    Some(commit) if !commit.is_uncommitted() => json!({
                        "id": commit.id,
                        "short_id": commit.short_id(),
                        "author": commit.author,
                        "time": commit.time,
                        "summary": commit.summary,
                    }),
                    _ => Json::Null,
                })
            })
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use vireo_git::Change;

    #[test]
    fn changes_list_staged_then_unstaged_then_conflicted() {
        let at = |name: &str, kind: FileChange| Change {
            path: PathBuf::from(name),
            kind,
        };
        let changes = Changes {
            staged: vec![at("a", FileChange::Added)],
            unstaged: vec![at("b", FileChange::Untracked)],
            conflicted: vec![at("c", FileChange::Modified)],
        };
        let listed = change_list(&changes);
        let kinds: Vec<_> = listed
            .iter()
            .map(|entry| {
                (
                    entry["kind"].as_str().unwrap_or_default(),
                    entry["staged"].as_bool(),
                )
            })
            .collect();
        assert_eq!(
            kinds,
            [
                ("added", Some(true)),
                ("untracked", Some(false)),
                ("conflicted", Some(false)),
            ]
        );
    }
}
