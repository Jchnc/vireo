//! The `vireo` global and the sandboxed `require` that scripts see.

use std::collections::HashSet;
use std::fs;
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;

use mlua::{Error, Function, Lua, Result, Table, Value, Variadic};

use crate::host::{Level, Request, RequestSink};
use crate::ui::{self, ViewRuntime};

/// Largest script or module file a VM will compile.
const MAX_SOURCE_BYTES: u64 = 4 * 1024 * 1024;

/// Everything the Lua-facing functions need to know about their extension.
pub(crate) struct ApiContext {
    pub id: String,
    pub name: String,
    pub version: String,
    pub declared_commands: HashSet<String>,
    pub declared_views: HashSet<String>,
    pub dir: PathBuf,
    pub sink: RequestSink,
}

/// Script-side state the worker reads when it dispatches jobs.
pub(crate) struct Registry {
    /// Command id → handler.
    pub commands: Table,
    /// `{ save = {fn...}, open = {fn...} }`.
    pub handlers: Table,
    /// The views the script registered.
    pub views: ViewRuntime,
}

/// Builds the global environment: `vireo`, `print`, `require`, and removes
/// everything that could reach outside the VM. Must run before
/// `Lua::sandbox`, which freezes the globals.
pub(crate) fn install(lua: &Lua, context: &Arc<ApiContext>) -> Result<Registry> {
    let globals = lua.globals();
    let tostring: Function = globals.get("tostring")?;

    // `loadstring` is added by mlua, `debug` can inspect and patch other
    // functions' internals; neither is needed by extensions.
    globals.set("loadstring", Value::Nil)?;
    globals.set("debug", Value::Nil)?;

    let log = {
        let id = context.id.clone();
        lua.create_function(move |_, args: Variadic<Value>| {
            let mut line = String::new();
            for (index, value) in args.into_iter().enumerate() {
                if index > 0 {
                    line.push(' ');
                }
                line.push_str(&tostring.call::<String>(value)?);
            }
            tracing::info!("[{id}] {line}");
            Ok(())
        })?
    };
    globals.set("print", log.clone())?;

    let registry = Registry {
        commands: lua.create_table()?,
        handlers: lua.create_table()?,
        views: ViewRuntime::new(
            &context.id,
            context.declared_views.clone(),
            Arc::clone(&context.sink),
        ),
    };
    registry.handlers.set("save", lua.create_table()?)?;
    registry.handlers.set("open", lua.create_table()?)?;

    let vireo = lua.create_table()?;
    vireo.set("log", log)?;
    vireo.set("extension", extension_table(lua, context)?)?;
    vireo.set(
        "commands",
        commands_table(lua, context, &registry.commands)?,
    )?;
    vireo.set("window", window_table(lua, context)?)?;
    vireo.set("editor", editor_table(lua, context)?)?;
    vireo.set("workspace", workspace_table(lua, context)?)?;
    vireo.set("ui", ui::ui_table(lua)?)?;
    vireo.set("views", ui::views_table(lua, &registry.views)?)?;
    vireo.set("on", on_function(lua, &registry.handlers)?)?;
    vireo.set_readonly(true);
    globals.set("vireo", vireo)?;

    globals.set("require", require_function(lua, context)?)?;
    Ok(registry)
}

fn extension_table(lua: &Lua, context: &ApiContext) -> Result<Table> {
    let table = lua.create_table()?;
    table.set("id", context.id.as_str())?;
    table.set("name", context.name.as_str())?;
    table.set("version", context.version.as_str())?;
    table.set_readonly(true);
    Ok(table)
}

fn commands_table(lua: &Lua, context: &Arc<ApiContext>, registry: &Table) -> Result<Table> {
    let context = Arc::clone(context);
    let registry = registry.clone();
    let register = lua.create_function(move |_, (id, handler): (String, Function)| {
        if !context.declared_commands.contains(&id) {
            return Err(Error::runtime(format!(
                "command `{id}` is not declared in extension.toml"
            )));
        }
        if registry.contains_key(id.as_str())? {
            return Err(Error::runtime(format!(
                "command `{id}` is already registered"
            )));
        }
        registry.set(id, handler)
    })?;
    let table = lua.create_table()?;
    table.set("register", register)?;
    table.set_readonly(true);
    Ok(table)
}

fn on_function(lua: &Lua, handlers: &Table) -> Result<Function> {
    let handlers = handlers.clone();
    lua.create_function(move |_, (event, handler): (String, Function)| {
        let list: Table = match event.as_str() {
            "save" | "open" => handlers.get(event.as_str())?,
            _ => {
                return Err(Error::runtime(format!(
                    "unknown event `{event}`; expected \"save\" or \"open\""
                )));
            }
        };
        list.push(handler)
    })
}

fn window_table(lua: &Lua, context: &Arc<ApiContext>) -> Result<Table> {
    let message = {
        let context = Arc::clone(context);
        lua.create_function(move |_, (text, level): (String, Option<String>)| {
            let level = match level.as_deref() {
                None | Some("info") => Level::Info,
                Some("warning") => Level::Warning,
                Some("error") => Level::Error,
                Some(other) => {
                    return Err(Error::runtime(format!(
                        "invalid level `{other}`; expected \"info\", \"warning\" or \"error\""
                    )));
                }
            };
            (context.sink)(Request::ShowMessage {
                extension: context.id.clone(),
                level,
                text,
            });
            Ok(())
        })?
    };
    let status = {
        let context = Arc::clone(context);
        lua.create_function(move |_, (key, text): (String, Option<String>)| {
            (context.sink)(Request::SetStatus {
                extension: context.id.clone(),
                key,
                text,
            });
            Ok(())
        })?
    };
    let table = lua.create_table()?;
    table.set("show_message", message)?;
    table.set("set_status", status)?;
    table.set_readonly(true);
    Ok(table)
}

fn editor_table(lua: &Lua, context: &Arc<ApiContext>) -> Result<Table> {
    let insert = {
        let context = Arc::clone(context);
        lua.create_function(move |_, text: String| {
            (context.sink)(Request::InsertText(text));
            Ok(())
        })?
    };
    let replace = {
        let context = Arc::clone(context);
        lua.create_function(move |_, text: String| {
            (context.sink)(Request::ReplaceSelection(text));
            Ok(())
        })?
    };
    let table = lua.create_table()?;
    table.set("insert", insert)?;
    table.set("replace_selection", replace)?;
    table.set_readonly(true);
    Ok(table)
}

fn workspace_table(lua: &Lua, context: &Arc<ApiContext>) -> Result<Table> {
    let context = Arc::clone(context);
    let open = lua.create_function(move |_, path: String| {
        (context.sink)(Request::OpenFile(path));
        Ok(())
    })?;
    let table = lua.create_table()?;
    table.set("open", open)?;
    table.set_readonly(true);
    Ok(table)
}

/// `require("name")` loads `name.luau` or `name/init.luau` from the extension
/// folder, runs it once and caches its result.
fn require_function(lua: &Lua, context: &Arc<ApiContext>) -> Result<Function> {
    let context = Arc::clone(context);
    let cache = lua.create_table()?;
    // Marks modules that are still running so a cycle fails instead of recursing.
    let loading = lua.create_table()?;
    lua.create_function(move |lua, name: String| {
        let (key, path) = resolve_module(&context.dir, &name)?;
        if let Some(value) = cache.get::<Option<Value>>(key.as_str())? {
            return Ok(value);
        }
        if loading.contains_key(key.as_str())? {
            return Err(Error::runtime(format!("cyclic require of `{name}`")));
        }
        let source = read_source(&path)?;
        loading.set(key.as_str(), true)?;
        let result = lua
            .load(source)
            .set_name(format!("={}/{key}.luau", context.id))
            .call::<Value>(());
        loading.set(key.as_str(), Value::Nil)?;
        let value = match result? {
            Value::Nil => Value::Boolean(true),
            value => value,
        };
        cache.set(key, value.clone())?;
        Ok(value)
    })
}

fn read_source(path: &Path) -> Result<Vec<u8>> {
    let too_large = || Error::runtime(format!("`{}` is too large", path.display()));
    let size = fs::metadata(path).map_err(Error::external)?.len();
    if size > MAX_SOURCE_BYTES {
        return Err(too_large());
    }
    fs::read(path).map_err(Error::external)
}

/// Maps a module name to its normalized key and file, refusing anything that
/// is not a plain relative path or that resolves outside `dir` (symlinks).
fn resolve_module(dir: &Path, name: &str) -> Result<(String, PathBuf)> {
    let trimmed = name.strip_prefix("./").unwrap_or(name);
    let trimmed = trimmed.strip_suffix(".luau").unwrap_or(trimmed);
    let plain = !trimmed.is_empty()
        && !trimmed.contains(['\\', ':'])
        && trimmed
            .split('/')
            .all(|part| !part.is_empty() && part != "." && part != "..")
        && Path::new(trimmed)
            .components()
            .all(|component| matches!(component, Component::Normal(_)));
    if !plain {
        return Err(Error::runtime(format!(
            "module `{name}` must be a relative name inside the extension folder"
        )));
    }

    let root = fs::canonicalize(dir).map_err(Error::external)?;
    let candidates = [
        dir.join(format!("{trimmed}.luau")),
        dir.join(trimmed).join("init.luau"),
    ];
    for candidate in candidates {
        let Ok(resolved) = fs::canonicalize(&candidate) else {
            continue;
        };
        if !resolved.starts_with(&root) {
            return Err(Error::runtime(format!(
                "module `{name}` resolves outside the extension folder"
            )));
        }
        if resolved.is_file() {
            return Ok((trimmed.to_owned(), resolved));
        }
    }
    Err(Error::runtime(format!("module `{name}` not found")))
}
