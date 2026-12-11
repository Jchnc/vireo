//! Widgets: views an extension puts between the lines of an editor.
//!
//! A widget is a view like any other, drawn by the same code, kept up to date by the same runtime
//! and answered by the same events; it differs in where it lives. A script gives one with a
//! decoration (`{ line = 12, below = ui.stack{ ... } }`), either as a tree, which is drawn at
//! once, or as a function, which is called when the widget first comes on screen and again after
//! everything that could change it. The runtime keeps one slot for each widget, named by the id
//! of the extension, `.widget`, a `#` and a number, and drops the slots of widgets a later call
//! no longer names.

use std::collections::HashMap;

use mlua::{Function, Lua, Result, Value};

use super::runtime::{Shared, ViewRuntime};
use super::surface::INSTANCE_SEPARATOR;

/// The most widgets one file may have.
pub(crate) const MAX_WIDGETS: usize = 1_000;

/// What a widget shows, as the script gave it.
pub(crate) enum WidgetSource {
    /// An element, which is what the widget shows until the script sets another.
    Tree(Value),
    /// A function that returns the element, called with the `view` table.
    Render(Function),
}

/// The widgets of one file: the slot of each, by the key the script gave it.
type Slots = HashMap<String, String>;

impl Shared {
    /// Drops the slots of the widgets `gone` and keeps their numbers for the next widgets.
    fn release_widgets(&mut self, gone: Vec<String>) {
        for id in gone {
            self.slots.remove(&id);
            if let Some(number) = id
                .rsplit_once(INSTANCE_SEPARATOR)
                .and_then(|(_, number)| number.parse().ok())
            {
                self.free_widgets.push(number);
            }
        }
    }
}

impl ViewRuntime {
    /// Makes `widgets`, which a script set for `file`, what the file has: a key that was there
    /// keeps its slot and gets the new source, a new one gets a slot, and a key that is gone
    /// loses its slot. Returns the id of the slot of each widget, in order.
    pub(crate) fn set_widgets(
        &self,
        lua: &Lua,
        file: &str,
        widgets: Vec<(String, WidgetSource)>,
    ) -> Result<Vec<String>> {
        let mut ids = Vec::with_capacity(widgets.len());
        for (key, _) in &widgets {
            let mut shared = self.lock();
            let known = shared.widgets.entry(file.to_owned()).or_default();
            if let Some(id) = known.get(key) {
                ids.push(id.clone());
                continue;
            }
            let number = shared.free_widgets.pop().unwrap_or_else(|| {
                shared.widget_count += 1;
                shared.widget_count
            });
            let id = format!("{}.widget{INSTANCE_SEPARATOR}{number}", self.extension);
            shared
                .widgets
                .entry(file.to_owned())
                .or_default()
                .insert(key.clone(), id.clone());
            ids.push(id);
        }
        for (id, (_, source)) in ids.iter().zip(widgets) {
            self.put_widget(lua, id, source)?;
        }
        let mut shared = self.lock();
        let keep: std::collections::HashSet<&String> = ids.iter().collect();
        let known: &mut Slots = shared.widgets.entry(file.to_owned()).or_default();
        let gone: Vec<String> = known
            .values()
            .filter(|id| !keep.contains(id))
            .cloned()
            .collect();
        known.retain(|_, id| keep.contains(id));
        if known.is_empty() {
            shared.widgets.remove(file);
        }
        shared.release_widgets(gone);
        Ok(ids)
    }

    /// Drops the widgets of `file`, or of every file.
    pub(crate) fn clear_widgets(&self, file: Option<&str>) {
        let mut shared = self.lock();
        let gone: Vec<String> = match file {
            Some(file) => shared
                .widgets
                .remove(file)
                .map(|known| known.into_values().collect())
                .unwrap_or_default(),
            None => std::mem::take(&mut shared.widgets)
                .into_values()
                .flat_map(HashMap::into_values)
                .collect(),
        };
        shared.release_widgets(gone);
    }

    /// Gives the slot `id` what it shows, making the slot when there is none.
    fn put_widget(&self, lua: &Lua, id: &str, source: WidgetSource) -> Result<()> {
        // A tree is shown as it is given, so it is drawn without waiting to be seen.
        let (render, seen) = match source {
            WidgetSource::Tree(tree) => (
                lua.create_function(move |_, _: Value| Ok(tree.clone()))?,
                true,
            ),
            WidgetSource::Render(render) => (render, false),
        };
        let exists = self.lock().slots.contains_key(id);
        if exists {
            self.with_slot(id, |slot| {
                slot.render = Some(render);
                slot.stale = true;
                slot.shown |= seen;
            });
            return Ok(());
        }
        let mut slot = self.slot(lua, id, Some(render), None)?;
        slot.shown = seen;
        slot.stale = seen;
        self.lock().slots.insert(id.to_owned(), slot);
        Ok(())
    }
}
