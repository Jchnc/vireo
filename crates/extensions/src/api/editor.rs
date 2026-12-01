//! `vireo.editor` and `vireo.decorations`.

use std::sync::Arc;

use mlua::{Error, Function, Lua, Result, Table, Value};

use super::Env;
use super::convert::{lua_to_json, position_from_lua, position_to_lua};
use crate::decoration::{Decoration, DecorationKind, Piece, RowsSide, Tone};
use crate::host::{Request, TextEdit};
use crate::snapshot::{EditorSnapshot, Position, Selection};

/// Largest document `vireo.editor.text` returns; `line` reads any size.
const MAX_TEXT_BYTES: usize = 8 * 1024 * 1024;

/// Most decorations one call may set.
const MAX_DECORATIONS: usize = 20_000;

/// Longest text a decoration draws after a line.
const MAX_AFTER_CHARS: usize = 200;

/// Most rows one block of a decoration has, and most pieces one row has.
const MAX_ROWS: usize = 32;
const MAX_PIECES: usize = 12;

fn active(env: &Env) -> Option<Arc<EditorSnapshot>> {
    env.context.shared.editor()
}

fn range_to_lua(lua: &Lua, start: Position, end: Position) -> Result<Table> {
    let table = lua.create_table_with_capacity(0, 2)?;
    table.set("from", position_to_lua(lua, start)?)?;
    table.set("to", position_to_lua(lua, end)?)?;
    Ok(table)
}

fn selection_to_lua(lua: &Lua, selection: Selection) -> Result<Table> {
    range_to_lua(lua, selection.start(), selection.end())
}

/// The characters of `snapshot` between two positions, which are in order.
fn slice(snapshot: &EditorSnapshot, start: Position, end: Position) -> String {
    let at = |position: Position| {
        let line = (position.line as usize).min(snapshot.line_count() - 1);
        let first = snapshot.text.line_to_char(line);
        let length = snapshot.line_len(line).unwrap_or(0);
        first + (position.column as usize).min(length)
    };
    snapshot.text.slice(at(start)..at(end)).to_string()
}

/// The functions that read the active editor, and always answer from the
/// snapshot: nothing here waits for the interface.
fn add_readers(lua: &Lua, env: &Env, table: &Table) -> Result<()> {
    let read = |lua: &Lua, name: &str, body: fn(&Lua, &EditorSnapshot) -> Result<Value>| {
        let env = env.clone();
        let function = lua.create_function(move |lua, (): ()| match active(&env) {
            Some(snapshot) => body(lua, &snapshot),
            None => Ok(Value::Nil),
        })?;
        table.set(name, function)
    };
    read(lua, "path", |lua, snapshot| {
        Ok(snapshot
            .file
            .as_deref()
            .map(|file| lua.create_string(file))
            .transpose()?
            .map_or(Value::Nil, Value::String))
    })?;
    read(lua, "language", |lua, snapshot| {
        Ok(snapshot
            .language
            .as_deref()
            .map(|language| lua.create_string(language))
            .transpose()?
            .map_or(Value::Nil, Value::String))
    })?;
    read(lua, "text", |lua, snapshot| {
        if snapshot.text.len_bytes() > MAX_TEXT_BYTES {
            return Err(Error::runtime(
                "the document is too large for `text`; read it with `line`",
            ));
        }
        Ok(Value::String(lua.create_string(snapshot.text.to_string())?))
    })?;
    read(lua, "line_count", |_, snapshot| {
        Ok(Value::Integer(
            i64::try_from(snapshot.line_count()).unwrap_or(i64::MAX),
        ))
    })?;
    read(lua, "cursor", |lua, snapshot| {
        let head = snapshot
            .selections
            .first()
            .map_or_else(Position::default, |s| s.head);
        Ok(Value::Table(position_to_lua(lua, head)?))
    })?;
    read(lua, "selection", |lua, snapshot| {
        let primary = snapshot.selections.first().copied().unwrap_or_default();
        Ok(Value::Table(selection_to_lua(lua, primary)?))
    })?;
    read(lua, "selections", |lua, snapshot| {
        let list = lua.create_table()?;
        for selection in &snapshot.selections {
            list.push(selection_to_lua(lua, *selection)?)?;
        }
        Ok(Value::Table(list))
    })?;
    read(lua, "selected_text", |lua, snapshot| {
        let primary = snapshot.selections.first().copied().unwrap_or_default();
        let text = slice(snapshot, primary.start(), primary.end());
        Ok(Value::String(lua.create_string(text)?))
    })?;
    Ok(())
}

pub(super) fn editor_table(lua: &Lua, env: &Env) -> Result<Table> {
    let table = lua.create_table()?;
    add_readers(lua, env, &table)?;
    let line = {
        let env = env.clone();
        lua.create_function(move |lua, number: i64| {
            let Some(snapshot) = active(&env) else {
                return Ok(Value::Nil);
            };
            let found = usize::try_from(number - 1)
                .ok()
                .and_then(|index| snapshot.line(index));
            found
                .map(|text| lua.create_string(text))
                .transpose()
                .map(|text| text.map_or(Value::Nil, Value::String))
        })?
    };
    table.set("line", line)?;

    let insert = {
        let env = env.clone();
        lua.create_function(move |_, text: String| {
            env.context.send(Request::InsertText(text));
            Ok(())
        })?
    };
    table.set("insert", insert)?;
    let replace = {
        let env = env.clone();
        lua.create_function(move |_, text: String| {
            env.context.send(Request::ReplaceSelection(text));
            Ok(())
        })?
    };
    table.set("replace_selection", replace)?;
    let edit = {
        let env = env.clone();
        lua.create_function(move |lua, (edits, callback): (Table, Option<Function>)| {
            let snapshot = active(&env).ok_or_else(|| Error::runtime("no editor is open"))?;
            let edits = parse_edits(&edits, &snapshot)?;
            let token = callback
                .map(|callback| env.ask(lua, callback, false))
                .transpose()?;
            env.context.send(Request::Edit {
                extension: env.context.id.clone(),
                file: snapshot.file.clone(),
                version: snapshot.version,
                edits,
                token,
            });
            Ok(())
        })?
    };
    table.set("edit", edit)?;
    let select = {
        let env = env.clone();
        lua.create_function(move |_, range: Table| {
            let snapshot = active(&env).ok_or_else(|| Error::runtime("no editor is open"))?;
            let (start, end) = range_of(&range, &snapshot)?;
            env.context.send(Request::Select {
                extension: env.context.id.clone(),
                file: snapshot.file.clone(),
                start,
                end,
            });
            Ok(())
        })?
    };
    table.set("select", select)?;
    table.set_readonly(true);
    Ok(table)
}

/// The `from` and `to` of `item` (`to` defaults to `from`) as positions in the document.
fn range_of(item: &Table, snapshot: &EditorSnapshot) -> Result<(Position, Position)> {
    let start = position_from_lua(&item.get::<Table>("from")?, "`from`")?;
    let end = match item.get::<Option<Table>>("to")? {
        Some(to) => position_from_lua(&to, "`to`")?,
        None => start,
    };
    for position in [start, end] {
        let length = snapshot.line_len(position.line as usize).ok_or_else(|| {
            Error::runtime(format!(
                "line {} is outside the document of {} lines",
                position.line + 1,
                snapshot.line_count()
            ))
        })?;
        if position.column as usize > length {
            return Err(Error::runtime(format!(
                "column {} is past the end of line {}",
                position.column + 1,
                position.line + 1
            )));
        }
    }
    if end < start {
        return Err(Error::runtime("`to` comes before `from`"));
    }
    Ok((start, end))
}

/// Reads `{ { from = pos, to = pos, text = "..." }, ... }` and checks it
/// against the document: positions inside it, ranges in order, none overlapping.
fn parse_edits(list: &Table, snapshot: &EditorSnapshot) -> Result<Vec<TextEdit>> {
    let mut edits = Vec::new();
    for item in list.sequence_values::<Table>() {
        let item = item?;
        let (start, end) = range_of(&item, snapshot)?;
        let text: Option<String> = item.get("text")?;
        edits.push(TextEdit {
            start,
            end,
            text: text.unwrap_or_default(),
        });
    }
    edits.sort_by_key(|edit| (edit.start, edit.end));
    if edits.windows(2).any(|pair| pair[1].start < pair[0].end) {
        return Err(Error::runtime("edits must not overlap"));
    }
    Ok(edits)
}

pub(super) fn decorations_table(lua: &Lua, env: &Env) -> Result<Table> {
    let set = {
        let env = env.clone();
        lua.create_function(move |_, (path, items): (Option<String>, Table)| {
            let file = target_file(&env, path)?;
            let items = parse_decorations(&items)?;
            env.context.send(Request::Decorate {
                extension: env.context.id.clone(),
                file,
                items,
            });
            Ok(())
        })?
    };
    let clear = {
        let env = env.clone();
        lua.create_function(move |_, path: Option<String>| {
            match path {
                Some(file) => env.context.send(Request::Decorate {
                    extension: env.context.id.clone(),
                    file,
                    items: Arc::from([]),
                }),
                None => env.context.send(Request::ClearDecorations {
                    extension: env.context.id.clone(),
                }),
            }
            Ok(())
        })?
    };
    let table = lua.create_table()?;
    table.set("set", set)?;
    table.set("clear", clear)?;
    table.set_readonly(true);
    Ok(table)
}

/// The file decorations go to: the one named, else the active editor's.
fn target_file(env: &Env, path: Option<String>) -> Result<String> {
    path.or_else(|| active(env).and_then(|snapshot| snapshot.file.clone()))
        .ok_or_else(|| Error::runtime("no file is open to decorate; pass a path"))
}

fn parse_decorations(list: &Table) -> Result<Arc<[Decoration]>> {
    let mut found = Vec::new();
    for item in list.sequence_values::<Table>() {
        if found.len() == MAX_DECORATIONS {
            return Err(Error::runtime(format!(
                "at most {MAX_DECORATIONS} decorations can be set at once"
            )));
        }
        found.push(parse_decoration(&item?)?);
    }
    found.sort_by_key(|decoration| decoration.start);
    Ok(found.into())
}

/// The rows of a block: a text, or a list of rows, each a text or a list of pieces, each a text or
/// `{ text, tone, command, args }`.
fn parse_rows(value: &Value) -> Result<Vec<Vec<Piece>>> {
    let rows = match value {
        Value::String(_) => vec![value.clone()],
        Value::Table(list) => list
            .clone()
            .sequence_values::<Value>()
            .collect::<Result<_>>()?,
        _ => {
            return Err(Error::runtime(
                "`above` and `below` take a text or a list of rows",
            ));
        }
    };
    if rows.is_empty() || rows.len() > MAX_ROWS {
        return Err(Error::runtime(format!(
            "a block has from 1 to {MAX_ROWS} rows"
        )));
    }
    rows.iter().map(parse_row).collect()
}

fn parse_row(row: &Value) -> Result<Vec<Piece>> {
    let pieces = match row {
        Value::String(_) => vec![row.clone()],
        Value::Table(list) => list
            .clone()
            .sequence_values::<Value>()
            .collect::<Result<_>>()?,
        _ => return Err(Error::runtime("a row is a text or a list of pieces")),
    };
    if pieces.len() > MAX_PIECES {
        return Err(Error::runtime(format!(
            "a row has at most {MAX_PIECES} pieces"
        )));
    }
    pieces.iter().map(parse_piece).collect()
}

fn parse_piece(piece: &Value) -> Result<Piece> {
    let plain = |text: &mlua::LuaString| -> Result<String> {
        Ok(text
            .to_str()?
            .chars()
            .take(MAX_AFTER_CHARS)
            .collect::<String>())
    };
    match piece {
        Value::String(text) => Ok(Piece {
            text: plain(text)?,
            tone: Tone::Muted,
            command: None,
            args: None,
        }),
        Value::Table(table) => {
            let text: mlua::LuaString = table
                .get("text")
                .map_err(|_| Error::runtime("a piece needs a `text`"))?;
            let tone = match table.get::<Option<String>>("tone")? {
                None => Tone::Muted,
                Some(name) => Tone::from_name(&name).ok_or_else(|| {
                    Error::runtime(format!(
                        "unknown tone `{name}`; expected \"accent\", \"info\", \"success\", \
                         \"warning\", \"error\" or \"muted\""
                    ))
                })?,
            };
            let args: Value = table.get("args")?;
            Ok(Piece {
                text: plain(&text)?,
                tone,
                command: table.get("command")?,
                args: (!args.is_nil())
                    .then(|| lua_to_json(&args).map_err(Error::runtime))
                    .transpose()?,
            })
        }
        _ => Err(Error::runtime("a piece is a text or a table with a `text`")),
    }
}

fn parse_decoration(item: &Table) -> Result<Decoration> {
    let after: Option<String> = item.get("after")?;
    let icon: Option<String> = item.get("icon")?;
    let highlight: Option<bool> = item.get("highlight")?;
    let underline: Option<bool> = item.get("underline")?;
    let above: Value = item.get("above")?;
    let below: Value = item.get("below")?;
    let kinds = [
        after.is_some(),
        icon.is_some(),
        highlight == Some(true),
        underline == Some(true),
        !above.is_nil(),
        !below.is_nil(),
    ];
    if kinds.into_iter().filter(|set| *set).count() != 1 {
        return Err(Error::runtime(
            "a decoration needs exactly one of `highlight`, `after`, `icon`, `underline`, \
             `above` or `below`",
        ));
    }
    let kind = if !above.is_nil() || !below.is_nil() {
        let (side, rows) = if above.is_nil() {
            (RowsSide::Below, &below)
        } else {
            (RowsSide::Above, &above)
        };
        DecorationKind::Rows {
            side,
            rows: parse_rows(rows)?,
        }
    } else if let Some(text) = after {
        DecorationKind::After(text.chars().take(MAX_AFTER_CHARS).collect())
    } else if let Some(name) = icon {
        let valid = !name.is_empty()
            && name.len() <= 64
            && name
                .bytes()
                .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-');
        if !valid {
            return Err(Error::runtime(format!(
                "icon `{name}` is not a Lucide icon name such as \"triangle-alert\""
            )));
        }
        DecorationKind::Icon(name)
    } else if highlight == Some(true) {
        DecorationKind::Highlight
    } else {
        DecorationKind::Underline
    };

    let (start, end) = if matches!(kind, DecorationKind::Underline) {
        let start = position_from_lua(&item.get::<Table>("from")?, "`from`")?;
        let end = position_from_lua(&item.get::<Table>("to")?, "`to`")?;
        if end <= start {
            return Err(Error::runtime(
                "an underline's `to` must come after its `from`",
            ));
        }
        (start, end)
    } else {
        let line: u32 = item
            .get::<Option<u32>>("line")?
            .filter(|line| *line >= 1)
            .ok_or_else(|| Error::runtime("a decoration needs a `line`, counted from 1"))?;
        (Position::new(line - 1, 0), Position::new(line - 1, 0))
    };

    let default = if matches!(kind, DecorationKind::After(_)) {
        Tone::Muted
    } else {
        Tone::Accent
    };
    let tone = match item.get::<Option<String>>("tone")? {
        None => default,
        Some(name) => Tone::from_name(&name).ok_or_else(|| {
            Error::runtime(format!(
                "unknown tone `{name}`; expected \"accent\", \"info\", \"success\", \
                 \"warning\", \"error\" or \"muted\""
            ))
        })?,
    };
    Ok(Decoration {
        kind,
        start,
        end,
        tone,
    })
}
