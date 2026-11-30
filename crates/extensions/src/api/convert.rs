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
