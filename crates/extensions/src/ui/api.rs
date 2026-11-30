//! `vireo.ui` and `vireo.views`, the script side of a view.

use mlua::{Error, Function, Lua, Result, Table, Value};

use super::runtime::ViewRuntime;

/// The elements `vireo.ui` makes. Each one is a function that takes the
/// element's table and returns it marked with its kind, so a script reads as
/// the interface it describes: `ui.list{ ui.row{ label = "a" } }`.
const ELEMENTS: [&str; 12] = [
    "section", "list", "row", "text", "button", "link", "input", "toggle", "select", "progress",
    "empty", "divider",
];

/// `vireo.ui`: the helpers that build elements.
pub(crate) fn ui_table(lua: &Lua) -> Result<Table> {
    let ui = lua.create_table()?;
    for kind in ELEMENTS {
        ui.set(
            kind,
            lua.create_function(move |lua, arg: Value| element(lua, kind, arg))?,
        )?;
    }
    ui.set_readonly(true);
    Ok(ui)
}

/// The table of an element: `arg` itself, marked with `kind`, or a new one
/// for the forms that need no table (`ui.text("words")`, `ui.divider()`).
fn element(lua: &Lua, kind: &'static str, arg: Value) -> Result<Table> {
    let table = match (kind, arg) {
        ("text", Value::String(content)) => {
            let table = lua.create_table()?;
            table.set("content", content)?;
            table
        }
        ("divider", Value::Nil) => lua.create_table()?,
        (_, Value::Table(table)) => table,
        (kind, other) => {
            return Err(Error::runtime(format!(
                "`ui.{kind}` takes a table, not a {}",
                other.type_name()
            )));
        }
    };
    table.raw_set("kind", kind)?;
    Ok(table)
}

/// `vireo.views`: where a script says what its views show.
pub(crate) fn views_table(lua: &Lua, runtime: &ViewRuntime) -> Result<Table> {
    let register = {
        let runtime = runtime.clone();
        lua.create_function(move |lua, (id, render): (String, Function)| {
            runtime.register(lua, &id, render)
        })?
    };
    let badge = {
        let runtime = runtime.clone();
        lua.create_function(move |_, (id, count): (String, Option<f64>)| {
            runtime.set_badge(&id, count)
        })?
    };
    let tools = {
        let runtime = runtime.clone();
        lua.create_function(move |_, (id, tools): (String, Value)| runtime.set_tools(&id, &tools))?
    };
    let views = lua.create_table()?;
    views.set("register", register)?;
    views.set("set_badge", badge)?;
    views.set("set_tools", tools)?;
    views.set_readonly(true);
    Ok(views)
}
