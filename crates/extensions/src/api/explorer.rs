//! `vireo.explorer`: marks on the files and folders of the explorer.
//!
//! The script hands over the whole set of marks, which the interface keeps and looks up as it
//! draws a row; the script is never asked while the explorer scrolls, and a mark that has not
//! changed costs nothing.

use std::path::Path;
use std::sync::Arc;

use mlua::{Error, Lua, Result, Table};

use super::Env;
use crate::decoration::Tone;
use crate::host::Request;
use crate::system::FileMark;

/// Most marks one call sets.
const MAX_MARKS: usize = 50_000;

/// Most characters of a badge; the row has room for little more.
const MAX_BADGE: usize = 3;

pub(super) fn explorer_table(lua: &Lua, env: &Env) -> Result<Table> {
    let decorate = {
        let env = env.clone();
        lua.create_function(move |_, items: Table| {
            let marks = read_marks(&env, &items)?;
            env.context.send(Request::DecorateFiles {
                extension: env.context.id.clone(),
                marks: marks.into(),
            });
            Ok(())
        })?
    };
    let clear = {
        let env = env.clone();
        lua.create_function(move |_, (): ()| {
            env.context.send(Request::DecorateFiles {
                extension: env.context.id.clone(),
                marks: Arc::from([]),
            });
            Ok(())
        })?
    };
    let table = lua.create_table()?;
    table.set("decorate", decorate)?;
    table.set("clear", clear)?;
    table.set_readonly(true);
    Ok(table)
}

fn read_marks(env: &Env, items: &Table) -> Result<Vec<FileMark>> {
    let root = env.context.shared.folders().into_iter().next();
    let mut marks = Vec::new();
    for item in items.sequence_values::<Table>() {
        let item = item?;
        if marks.len() == MAX_MARKS {
            return Err(Error::runtime(format!(
                "`decorate` sets at most {MAX_MARKS} marks"
            )));
        }
        let path: String = item
            .get::<Option<String>>("path")?
            .ok_or_else(|| Error::runtime("a mark needs a `path`"))?;
        let given = Path::new(&path);
        let full = if given.is_absolute() {
            given.to_owned()
        } else {
            root.as_ref()
                .ok_or_else(|| Error::runtime("no folder is open; pass absolute paths"))?
                .join(given)
        };
        let tone = match item.get::<Option<String>>("tone")? {
            Some(name) => Tone::from_name(&name).ok_or_else(|| {
                Error::runtime(format!(
                    "unknown tone `{name}`; expected \"accent\", \"info\", \"success\", \
                     \"warning\", \"error\" or \"muted\""
                ))
            })?,
            None => Tone::Accent,
        };
        let badge: Option<String> = item.get("badge")?;
        marks.push(FileMark {
            path: full.display().to_string(),
            badge: badge
                .map(|badge| badge.chars().take(MAX_BADGE).collect::<String>())
                .filter(|badge| !badge.is_empty()),
            tone,
            tooltip: item.get("tooltip")?,
        });
    }
    Ok(marks)
}
