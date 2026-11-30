//! `vireo.json`: reading and writing JSON, which the documents of custom editors often are.

use mlua::{Error, Lua, Result, Table, Value};
use serde_json::Value as Json;

use super::convert::{json_to_lua, lua_to_json};

/// The largest text `vireo.json.decode` reads, in bytes.
const MAX_BYTES: usize = 8 * 1024 * 1024;

/// `vireo.json.decode(text)` and `vireo.json.encode(value, pretty?)`.
///
/// A table that is a list, or empty, is written as a JSON array, and any other as an object whose
/// keys come out in order, so that writing the same value twice writes the same text. JSON's
/// `null` is nil, which is not kept in a table: a key with `null` is simply absent.
pub(super) fn json_table(lua: &Lua) -> Result<Table> {
    let decode = lua.create_function(|lua, text: mlua::LuaString| {
        let text = text.to_str()?;
        if text.len() > MAX_BYTES {
            return Ok((
                Value::Nil,
                Some(format!("the text is over {MAX_BYTES} bytes")),
            ));
        }
        match serde_json::from_str::<Json>(&text) {
            Ok(json) => Ok((json_to_lua(lua, &json)?, None)),
            Err(error) => Ok((Value::Nil, Some(error.to_string()))),
        }
    })?;
    let encode = lua.create_function(|_, (value, pretty): (Value, Option<bool>)| {
        let json = lua_to_json(&value).map_err(Error::runtime)?;
        if pretty.unwrap_or(false) {
            serde_json::to_string_pretty(&json)
        } else {
            serde_json::to_string(&json)
        }
        .map_err(Error::external)
    })?;
    let table = lua.create_table()?;
    table.set("decode", decode)?;
    table.set("encode", encode)?;
    table.set_readonly(true);
    Ok(table)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(source: &str) -> String {
        let lua = Lua::new();
        lua.globals()
            .set("json", json_table(&lua).expect("table"))
            .expect("global");
        lua.load(source).eval::<String>().expect("runs")
    }

    #[test]
    fn what_is_encoded_decodes_to_the_same_value_with_keys_in_order() {
        let text = run(
            r#"return json.encode({ title = "T", cards = { { id = "b", n = 2 }, { id = "a", n = 1.5 } }, done = false })"#,
        );
        assert_eq!(
            text,
            r#"{"cards":[{"id":"b","n":2},{"id":"a","n":1.5}],"done":false,"title":"T"}"#
        );
        let again = run(&format!(
            "local value = json.decode('{text}')\nreturn json.encode(value)"
        ));
        assert_eq!(again, text);
    }

    #[test]
    fn a_mistake_in_the_text_is_an_answer_not_an_error() {
        let message = run(r#"local value, err = json.decode("{ nope")
            return tostring(value) .. ": " .. err"#);
        assert!(message.starts_with("nil: "), "{message}");
    }

    #[test]
    fn pretty_text_is_indented() {
        let text = run(r"return json.encode({ a = { 1, 2 } }, true)");
        assert!(text.contains("\n  \"a\": ["), "{text}");
    }
}
