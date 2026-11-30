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
use super::tree::ViewTree;
use super::{ViewEvent, ViewState, ViewUpdate, ViewValue};
use crate::host::{Request, RequestSink};
use crate::worker::describe;

/// What the script registered for one view, and what the interface knows of it.
struct Slot {
    render: Function,
    /// The `view` table the render function is called with.
    object: Table,
    /// The interface shows the view; until it does nothing is drawn.
    shown: bool,
    /// The render function is due.
    stale: bool,
    /// A tree the script handed over with `view:render(tree)`.
    pushed: Option<Value>,
    /// The tree the interface has.
    last: Option<Arc<ViewTree>>,
    /// The functions the ids of `last` name.
    handlers: HashMap<String, Function>,
    /// Rows with lazy children that the person opened.
    open_lazy: HashSet<String>,
    /// The latest event the interface sent that has been dealt with.
    handled: u64,
    /// The interface waits to hear that `handled` was reached.
    owed: bool,
}

#[derive(Default)]
struct Shared {
    slots: HashMap<String, Slot>,
}

/// The state of an extension's views: shared by the functions of `vireo.views`
/// and the worker, which feeds it events and asks it to update the interface.
#[derive(Clone)]
pub(crate) struct ViewRuntime {
    extension: Arc<str>,
    sink: RequestSink,
    declared: Arc<HashSet<String>>,
    shared: Arc<Mutex<Shared>>,
}

impl ViewRuntime {
    pub(crate) fn new(extension: &str, declared: HashSet<String>, sink: RequestSink) -> Self {
        Self {
            extension: extension.into(),
            sink,
            declared: Arc::new(declared),
            shared: Arc::new(Mutex::new(Shared::default())),
        }
    }

    fn lock(&self) -> MutexGuard<'_, Shared> {
        self.shared.lock().unwrap_or_else(PoisonError::into_inner)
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
        let object = self.object(lua, id)?;
        self.lock().slots.insert(
            id.to_owned(),
            Slot {
                render,
                object,
                shown: false,
                stale: false,
                pushed: None,
                last: None,
                handlers: HashMap::new(),
                open_lazy: HashSet::new(),
                handled: 0,
                owed: false,
            },
        );
        Ok(())
    }

    /// The `view` table a render function receives.
    fn object(&self, lua: &Lua, id: &str) -> Result<Table> {
        let object = lua.create_table()?;
        object.set("id", id)?;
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
                if count.is_some_and(|count| count.fract() != 0.0 || count < 0.0) {
                    return Err(Error::runtime(
                        "`set_badge` takes a whole number from 0, or nil to remove the count",
                    ));
                }
                // The cast keeps a whole number from 0; a larger one is shown as the largest.
                #[expect(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
                let count = count.map(|count| count as u32);
                (runtime.sink)(Request::ViewBadge {
                    extension: runtime.extension.to_string(),
                    view: view.clone(),
                    count,
                });
                Ok(())
            })?,
        )?;
        object.set_readonly(true);
        Ok(object)
    }

    fn with_slot(&self, id: &str, change: impl FnOnce(&mut Slot)) {
        if let Some(slot) = self.lock().slots.get_mut(id) {
            change(slot);
        }
    }

    /// Takes in an event of the interface. The functions it names run now;
    /// the view is drawn again by [`flush`](Self::flush).
    pub(crate) fn event(&self, id: &str, event: ViewEvent, seq: u64) -> Result<()> {
        let call = {
            let mut shared = self.lock();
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
        if let Some((function, value)) = call {
            match value {
                ViewValue::None => function.call::<()>(())?,
                ViewValue::Text(text) => function.call::<()>(text)?,
                ViewValue::Bool(flag) => function.call::<()>(flag)?,
            }
        }
        Ok(())
    }

    /// The views that have something to tell the interface.
    pub(crate) fn due(&self) -> Vec<String> {
        let mut due: Vec<String> = self
            .lock()
            .slots
            .iter()
            .filter(|(_, slot)| slot.shown && (slot.stale || slot.pushed.is_some() || slot.owed))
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
