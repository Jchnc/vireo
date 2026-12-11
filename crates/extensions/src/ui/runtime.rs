//! The views of one extension, on its own thread.
//!
//! A script registers a render function per view. This module calls it when
//! the view is first shown and after everything that could change it, turns
//! what it returns into a [`ViewTree`](super::ViewTree), and tells the
//! interface only when the tree is not the one it already has.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use mlua::{Error, Function, Lua, Result, Table, Value};

use super::build::{self, Built};
use super::surface::{Template, base_of};
use super::tree::{HandlerId, ToolAction, ViewTool, ViewTree};
use super::{ViewEvent, ViewState, ViewUpdate, ViewValue};
use crate::host::{Request, RequestSink};
use crate::manifest::MAX_VIEW_TOOLS;
use crate::worker::describe;

/// What the script registered for one view, and what the interface knows of it.
pub(super) struct Slot {
    /// What describes it; a web page has none, and nothing is ever drawn of it.
    pub(super) render: Option<Function>,
    /// The functions a web page hears with.
    pub(super) web: Option<super::surface::WebHandlers>,
    /// The `view` table the render function is called with.
    pub(super) object: Table,
    /// The interface shows the view; until it does nothing is drawn.
    pub(super) shown: bool,
    /// The render function is due.
    pub(super) stale: bool,
    /// A tree the script handed over with `view:render(tree)`.
    pub(super) pushed: Option<Value>,
    /// The tree the interface has.
    pub(super) last: Option<Arc<ViewTree>>,
    /// The functions the ids of `last` name.
    pub(super) handlers: HashMap<String, Function>,
    /// Rows with lazy children that the person opened.
    pub(super) open_lazy: HashSet<String>,
    /// The latest event the interface sent that has been dealt with.
    pub(super) handled: u64,
    /// The interface waits to hear that `handled` was reached.
    pub(super) owed: bool,
}

#[derive(Default)]
pub(super) struct Shared {
    pub(super) slots: HashMap<String, Slot>,
    /// What a page that has an instance for each document or each name is made from, by the
    /// id of the page.
    pub(super) templates: HashMap<String, Template>,
    /// What runs when a tab of a page closes, by the id of the page.
    pub(super) closers: HashMap<String, Function>,
    /// The functions of the tools a script set in the headers of its views, by view and then by
    /// the id the interface sends back.
    tools: HashMap<String, HashMap<String, Function>>,
    /// The slot of each widget, by the file it is in and the key the script gave it.
    pub(super) widgets: HashMap<String, HashMap<String, String>>,
    /// How many numbers widgets were given, which numbers the next new one.
    pub(super) widget_count: u64,
    /// The numbers of widgets that are gone, which the next widgets take before a new number is
    /// made: the interface keeps every id it is shown for as long as it runs, so a script that
    /// sets widgets of ever new keys would otherwise grow it without end.
    pub(super) free_widgets: Vec<u64>,
}

/// The state of an extension's views: shared by the functions of `vireo.views`
/// and the worker, which feeds it events and asks it to update the interface.
#[derive(Clone)]
pub(crate) struct ViewRuntime {
    pub(super) extension: Arc<str>,
    pub(super) sink: RequestSink,
    declared: Arc<HashSet<String>>,
    /// The pages the manifest declares.
    pub(super) pages: Arc<HashSet<String>>,
    /// What the interface told the host, which the `document` of a page reads.
    pub(super) snapshot: Arc<crate::snapshot::Shared>,
    shared: Arc<Mutex<Shared>>,
}

impl ViewRuntime {
    pub(crate) fn new(
        extension: &str,
        (declared, pages): (HashSet<String>, HashSet<String>),
        snapshot: Arc<crate::snapshot::Shared>,
        sink: RequestSink,
    ) -> Self {
        Self {
            extension: extension.into(),
            sink,
            declared: Arc::new(declared),
            pages: Arc::new(pages),
            snapshot,
            shared: Arc::new(Mutex::new(Shared::default())),
        }
    }

    pub(super) fn lock(&self) -> MutexGuard<'_, Shared> {
        self.shared.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// How many views, pages and web pages the script holds: what it registered or opened.
    pub(crate) fn counts(&self) -> (usize, usize, usize) {
        let shared = self.lock();
        let mut counts = (0, 0, 0);
        for (key, slot) in &shared.slots {
            if self.declared.contains(key.as_str()) {
                counts.0 += 1;
            } else if slot.render.is_some() {
                counts.1 += 1;
            } else {
                counts.2 += 1;
            }
        }
        counts
    }

    /// `vireo.views.register(id, render)`.
    pub(crate) fn register(&self, lua: &Lua, id: &str, render: Function) -> Result<()> {
        if !self.declared.contains(id) {
            return Err(Error::runtime(format!(
                "view `{id}` is not declared in extension.toml"
            )));
        }
        if self.lock().slots.contains_key(id) {
            return Err(Error::runtime(format!("view `{id}` is already registered")));
        }
        let slot = self.slot(lua, id, Some(render), None)?;
        self.lock().slots.insert(id.to_owned(), slot);
        Ok(())
    }

    /// A slot for the view or page `key`, which nothing has been shown of yet.
    pub(super) fn slot(
        &self,
        lua: &Lua,
        key: &str,
        render: Option<Function>,
        web: Option<super::surface::WebHandlers>,
    ) -> Result<Slot> {
        Ok(Slot {
            render,
            web,
            object: self.object(lua, key)?,
            shown: false,
            stale: false,
            pushed: None,
            last: None,
            handlers: HashMap::new(),
            open_lazy: HashSet::new(),
            handled: 0,
            owed: false,
        })
    }

    /// The `view` table a render function receives.
    fn object(&self, lua: &Lua, id: &str) -> Result<Table> {
        let object = lua.create_table()?;
        object.set("id", base_of(id))?;
        self.page_members(lua, &object, id)?;
        let runtime = self.clone();
        let view = id.to_owned();
        object.set(
            "render",
            lua.create_function(move |_, (_, tree): (Table, Value)| {
                runtime.with_slot(&view, |slot| slot.pushed = Some(tree));
                Ok(())
            })?,
        )?;
        let runtime = self.clone();
        let view = id.to_owned();
        object.set(
            "refresh",
            lua.create_function(move |_, _: Table| {
                runtime.with_slot(&view, |slot| slot.stale = true);
                Ok(())
            })?,
        )?;
        let runtime = self.clone();
        let view = id.to_owned();
        object.set(
            "set_badge",
            lua.create_function(move |_, (_, count): (Table, Option<f64>)| {
                runtime.set_badge(&view, count)
            })?,
        )?;
        let runtime = self.clone();
        let view = id.to_owned();
        object.set(
            "set_tools",
            lua.create_function(move |_, (_, tools): (Table, Value)| {
                runtime.set_tools(&view, &tools)
            })?,
        )?;
        object.set_readonly(true);
        Ok(object)
    }

    /// Whether the manifest declares the view `id`; the functions that name a view before it
    /// is drawn say what is wrong when it does not.
    fn check_declared(&self, id: &str) -> Result<()> {
        if self.declared.contains(id) {
            Ok(())
        } else {
            Err(Error::runtime(format!(
                "view `{id}` is not declared in extension.toml"
            )))
        }
    }

    /// `vireo.views.set_badge(id, count)`: the count on the icon of a view, or none with `nil`.
    /// It needs no render function, so a view can carry one before it is first drawn.
    pub(crate) fn set_badge(&self, id: &str, count: Option<f64>) -> Result<()> {
        self.check_declared(id)?;
        if count.is_some_and(|count| count.fract() != 0.0 || count < 0.0) {
            return Err(Error::runtime(
                "`set_badge` takes a whole number from 0, or nil to remove the count",
            ));
        }
        // The cast keeps a whole number from 0; a larger one is shown as the largest.
        #[expect(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let count = count.map(|count| count as u32);
        (self.sink)(Request::ViewBadge {
            extension: self.extension.to_string(),
            view: id.to_owned(),
            count,
        });
        Ok(())
    }

    /// `vireo.views.set_tools(id, tools)`: the buttons in the header of a view, in place of
    /// those the manifest declares, which come back with `nil`.
    pub(crate) fn set_tools(&self, id: &str, tools: &Value) -> Result<()> {
        self.check_declared(id)?;
        let (tools, handlers) = match tools {
            Value::Nil => (None, HashMap::new()),
            Value::Table(list) => {
                let (tools, handlers) = tools_of(list)?;
                (Some(tools), handlers)
            }
            other => {
                return Err(Error::runtime(format!(
                    "tools are a table of tables, or nil, not a {}",
                    other.type_name()
                )));
            }
        };
        self.lock().tools.insert(id.to_owned(), handlers);
        (self.sink)(Request::ViewTools {
            extension: self.extension.to_string(),
            view: id.to_owned(),
            tools,
        });
        Ok(())
    }

    pub(super) fn with_slot(&self, id: &str, change: impl FnOnce(&mut Slot)) {
        if let Some(slot) = self.lock().slots.get_mut(id) {
            change(slot);
        }
    }

    /// Takes in an event of the interface. The functions it names run now;
    /// the view is drawn again by [`flush`](Self::flush).
    pub(crate) fn event(&self, lua: &Lua, id: &str, event: ViewEvent, seq: u64) -> Result<()> {
        // A page that has an instance for each document is made when its first one is shown.
        if matches!(event, ViewEvent::Show) {
            self.instantiate(lua, id)?;
        }
        let call = {
            let mut shared = self.lock();
            // A tool of the header is a function of the script that no tree names.
            if let ViewEvent::Run { handler, value } = &event
                && let Some(function) = shared
                    .tools
                    .get(id)
                    .and_then(|tools| tools.get(handler))
                    .cloned()
            {
                let value = value.clone();
                if let Some(slot) = shared.slots.get_mut(id) {
                    slot.handled = seq;
                    slot.owed = true;
                    slot.stale = true;
                }
                drop(shared);
                return call_with(&function, value);
            }
            let Some(slot) = shared.slots.get_mut(id) else {
                drop(shared);
                // A view the manifest declares and the script never registered would wait for
                // ever; say so instead.
                (self.sink)(Request::ViewUpdate(ViewUpdate {
                    extension: self.extension.to_string(),
                    view: id.to_owned(),
                    handled: seq,
                    state: ViewState::Failed(
                        "the script did not register this view with `vireo.views.register`"
                            .to_owned(),
                    ),
                }));
                return Ok(());
            };
            slot.handled = seq;
            slot.owed = true;
            match event {
                ViewEvent::Show => {
                    slot.shown = true;
                    slot.stale = true;
                    None
                }
                ViewEvent::Expand { row, open } => {
                    if open {
                        slot.open_lazy.insert(row);
                    } else {
                        slot.open_lazy.remove(&row);
                    }
                    slot.stale = true;
                    None
                }
                ViewEvent::Run { handler, value } => {
                    slot.stale = true;
                    // A function of a tree that has since been replaced is simply gone.
                    slot.handlers
                        .get(&handler)
                        .cloned()
                        .map(|function| (function, value))
                }
            }
        };
        match call {
            Some((function, value)) => call_with(&function, value),
            None => Ok(()),
        }
    }

    /// The views that have something to tell the interface.
    pub(crate) fn due(&self) -> Vec<String> {
        let mut due: Vec<String> = self
            .lock()
            .slots
            .iter()
            .filter(|(_, slot)| {
                slot.render.is_some()
                    && slot.shown
                    && (slot.stale || slot.pushed.is_some() || slot.owed)
            })
            .map(|(id, _)| id.clone())
            .collect();
        due.sort_unstable();
        due
    }

    /// Draws the view again as far as the script asked, and tells the
    /// interface. A failure is the view's to show, not the script's to
    /// raise: the interface says what went wrong where the view was.
    pub(crate) fn flush(&self, id: &str) {
        let state = match self.render(id) {
            Ok(state) => state,
            Err(error) => {
                tracing::warn!("[{}] view `{id}` failed: {error}", self.extension);
                Some(ViewState::Failed(describe(&error)))
            }
        };
        let handled = {
            let mut shared = self.lock();
            let Some(slot) = shared.slots.get_mut(id) else {
                return;
            };
            slot.owed = false;
            slot.handled
        };
        if let Some(state) = state {
            (self.sink)(Request::ViewUpdate(ViewUpdate {
                extension: self.extension.to_string(),
                view: id.to_owned(),
                handled,
                state,
            }));
        }
    }

    /// What the interface should have of the view now; `None` when it has
    /// nothing to be told yet.
    fn render(&self, id: &str) -> Result<Option<ViewState>> {
        let (render, object, stale) = {
            let mut shared = self.lock();
            let Some(slot) = shared.slots.get_mut(id) else {
                return Ok(None);
            };
            let stale = std::mem::take(&mut slot.stale);
            (slot.render.clone(), slot.object.clone(), stale)
        };
        let Some(render) = render else {
            return Ok(None);
        };
        // The function may hand the tree back, or push it with `view:render`.
        let returned = if stale {
            render.call::<Value>(object)?
        } else {
            Value::Nil
        };
        let (pushed, open_lazy) = {
            let mut shared = self.lock();
            let Some(slot) = shared.slots.get_mut(id) else {
                return Ok(None);
            };
            let pushed = if returned.is_nil() {
                slot.pushed.take()
            } else {
                slot.pushed = None;
                Some(returned)
            };
            (pushed, slot.open_lazy.clone())
        };
        let Some(root) = pushed else {
            // Nothing new was drawn; the interface still hears its events were dealt with.
            return Ok(self.lock().slots.get(id).and_then(|slot| {
                slot.last
                    .as_ref()
                    .map(|tree| ViewState::Ready(Arc::clone(tree)))
            }));
        };
        let Built { tree, handlers } = build::build(&root, &open_lazy)?;
        let mut shared = self.lock();
        let Some(slot) = shared.slots.get_mut(id) else {
            return Ok(None);
        };
        slot.handlers = handlers;
        let shared_tree = match &slot.last {
            Some(last) if **last == tree => Arc::clone(last),
            _ => {
                let tree = Arc::new(tree);
                slot.last = Some(Arc::clone(&tree));
                tree
            }
        };
        Ok(Some(ViewState::Ready(shared_tree)))
    }
}

/// Calls the function of an element with what the person did to it.
fn call_with(function: &Function, value: ViewValue) -> Result<()> {
    match value {
        ViewValue::None => function.call::<()>(()),
        ViewValue::Text(text) => function.call::<()>(text),
        ViewValue::Bool(flag) => function.call::<()>(flag),
        ViewValue::Keys { key, keys } => function.call::<()>((key, keys)),
        ViewValue::Move {
            keys,
            target,
            after,
            from,
        } => function.call::<()>((keys, target, if after { "after" } else { "before" }, from)),
    }
}

/// The tools a script describes: tables with an `icon`, a `tooltip` and either an `on_click`
/// function or a `command`, and the functions by the id the interface names them with.
fn tools_of(list: &Table) -> Result<(Vec<ViewTool>, HashMap<String, Function>)> {
    let mut tools = Vec::new();
    let mut handlers = HashMap::new();
    for (index, tool) in list.sequence_values::<Table>().enumerate() {
        let tool = tool?;
        if tools.len() == MAX_VIEW_TOOLS {
            return Err(Error::runtime(format!(
                "a view has at most {MAX_VIEW_TOOLS} tools"
            )));
        }
        let text = |field: &str| -> Result<String> {
            tool.get::<Option<String>>(field)?
                .filter(|value| !value.trim().is_empty())
                .ok_or_else(|| {
                    Error::runtime(format!("tool {}: `{field}` must be a string", index + 1))
                })
        };
        let (icon, tooltip) = (text("icon")?, text("tooltip")?);
        let action = match (
            tool.get::<Option<Function>>("on_click")?,
            tool.get::<Option<String>>("command")?,
        ) {
            (Some(function), None) => {
                let id = format!("tool-{index}");
                handlers.insert(id.clone(), function);
                ToolAction::Handler(HandlerId::from(id))
            }
            (None, Some(command)) => ToolAction::Command(command),
            _ => {
                return Err(Error::runtime(format!(
                    "tool {} needs an `on_click` function or a `command`, and not both",
                    index + 1
                )));
            }
        };
        tools.push(ViewTool {
            icon,
            tooltip,
            disabled: tool.get::<Option<bool>>("disabled")?.unwrap_or(false),
            action,
        });
    }
    Ok((tools, handlers))
}
