//! Moving values and positions between Luau and Rust.

use mlua::{Error, Function, Lua, Result, Table, Value};
use serde_json::Value as Json;

use crate::snapshot::Position;

/// A JSON value as the Luau value a script expects.
pub(crate) fn json_to_lua(lua: &Lua, value: &Json) -> Result<Value> {
    Ok(match value {
        Json::Null => Value::Nil,
        Json::Bool(flag) => Value::Boolean(*flag),
        Json::Number(number) => Value::Number(number.as_f64().unwrap_or_default()),
        Json::String(text) => Value::String(lua.create_string(text)?),
        Json::Array(items) => {
            let table = lua.create_table()?;
            for item in items {
                table.push(json_to_lua(lua, item)?)?;
            }
            Value::Table(table)
        }
        Json::Object(entries) => {
            let table = lua.create_table()?;
            for (key, item) in entries {
                table.set(key.as_str(), json_to_lua(lua, item)?)?;
            }
            Value::Table(table)
        }
    })
}

/// The deepest table `lua_to_json` follows, which also stops a table that holds itself.
const MAX_JSON_DEPTH: usize = 32;

/// A Luau value as JSON, for what a script stores: nil, booleans, finite numbers, strings
/// and tables. A table of the keys 1 to n is an array, any other with string keys an object.
pub(crate) fn lua_to_json(value: &Value) -> std::result::Result<Json, String> {
    lua_to_json_at(value, 0)
}

fn lua_to_json_at(value: &Value, depth: usize) -> std::result::Result<Json, String> {
    if depth > MAX_JSON_DEPTH {
        return Err(format!(
            "a stored value is nested more than {MAX_JSON_DEPTH} deep, or holds itself"
        ));
    }
    Ok(match value {
        Value::Nil => Json::Null,
        Value::Boolean(flag) => Json::Bool(*flag),
        Value::Integer(number) => Json::from(*number),
        Value::Number(number) => Json::Number(
            serde_json::Number::from_f64(*number)
                .ok_or_else(|| "a stored number must be finite".to_owned())?,
        ),
        Value::String(text) => Json::String(
            text.to_str()
                .map_err(|_| "a stored string must be text".to_owned())?
                .to_owned(),
        ),
        Value::Table(table) => {
            let length = table.raw_len();
            let pairs = table.pairs::<Value, Value>().count();
            if pairs == length {
                let items = (1..=length)
                    .map(|index| {
                        let item: Value =
                            table.raw_get(index).map_err(|error| error.to_string())?;
                        lua_to_json_at(&item, depth + 1)
                    })
                    .collect::<std::result::Result<Vec<_>, _>>()?;
                Json::Array(items)
            } else {
                let mut pairs = Vec::new();
                for pair in table.pairs::<Value, Value>() {
                    let (key, item) = pair.map_err(|error| error.to_string())?;
                    let Value::String(key) = key else {
                        return Err("a stored table is a list or has only text keys".to_owned());
                    };
                    let key = key.to_str().map_err(|_| "keys must be text".to_owned())?;
                    pairs.push((key.to_owned(), item));
                }
                // In order, so that the same table is always the same text.
                pairs.sort_by(|a, b| a.0.cmp(&b.0));
                let mut entries = serde_json::Map::new();
                for (key, item) in pairs {
                    entries.insert(key, lua_to_json_at(&item, depth + 1)?);
                }
                Json::Object(entries)
            }
        }
        other => {
            return Err(format!(
                "a {} cannot be stored; use text, numbers, booleans and tables",
                other.type_name()
            ));
        }
    })
}

/// A position as the script sees it: `{ line = 1, col = 1 }`, both from 1.
pub(super) fn position_to_lua(lua: &Lua, position: Position) -> Result<Table> {
    let table = lua.create_table_with_capacity(0, 2)?;
    table.set("line", position.line + 1)?;
    table.set("col", position.column + 1)?;
    Ok(table)
}

/// `{ line = .., col = .. }` back to a position; fields count from 1.
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "the value is checked to be a whole number within range first"
)]
pub(super) fn position_from_lua(table: &Table, what: &str) -> Result<Position> {
    let part = |name: &str| -> Result<u32> {
        let value: f64 = table.get(name).map_err(|_| {
            Error::runtime(format!("{what} needs a number `{name}`, counted from 1"))
        })?;
        if value.fract() != 0.0 || value < 1.0 || value > f64::from(u32::MAX) {
            return Err(Error::runtime(format!(
                "{what}: `{name}` must be a whole number from 1, got {value}"
            )));
        }
        Ok(value as u32 - 1)
    };
    Ok(Position::new(part("line")?, part("col")?))
}

/// Splits `(options, callback)` for functions whose options may be left out:
/// `f(callback)` and `f(options, callback)` both work.
pub(super) fn options_and_callback(
    options: Value,
    callback: Option<Function>,
) -> (Value, Option<Function>) {
    match (options, callback) {
        (Value::Function(function), None) => (Value::Nil, Some(function)),
        other => other,
    }
}
