//! Pages and web pages: tabs of the editor area an extension fills.
//!
//! A page is a view that has a tab of its own: it is described with the same elements, drawn by
//! the same code and kept up to date by the same runtime. A page can have an *instance* for each
//! document or each name the script gives it, which are tabs of their own that share the render
//! function; the key of an instance is the id of the page, a `#` and the instance. A web page is
//! a page whose content is HTML, drawn by a web view; it hears what the page posts and posts back
//! with the `panel` table its functions receive.

use mlua::{Error, Function, Lua, Result, Table, Value};
use serde_json::Value as Json;

use super::runtime::ViewRuntime;
use crate::api::{json_to_lua, lua_to_json};
use crate::host::{DocumentChange, Request, WebSource};
use crate::snapshot::DocumentSnapshot;

/// Joins the id of a page and its instance in the key of the tab.
pub(crate) const INSTANCE_SEPARATOR: char = '#';

/// The largest document a page may hold or set, in bytes.
pub(crate) const MAX_DOCUMENT_BYTES: usize = 8 * 1024 * 1024;

/// The largest HTML a script may hand to a web page, in bytes.
const MAX_HTML_BYTES: usize = 8 * 1024 * 1024;

/// The id of the page a key names.
pub(crate) fn base_of(key: &str) -> &str {
    key.split_once(INSTANCE_SEPARATOR).map_or(key, |(id, _)| id)
}

/// The instance a key names, when it names one.
pub(crate) fn instance_of(key: &str) -> Option<&str> {
    key.split_once(INSTANCE_SEPARATOR)
        .map(|(_, instance)| instance)
}

/// The functions a web page hears with.
#[derive(Clone, Default)]
pub(super) struct WebHandlers {
    /// Runs with what the page posted and the panel it came from.
    pub(super) message: Option<Function>,
    /// Runs with the panel when the document it shows was changed by something else: a revert,
    /// or the file changing on disk.
    pub(super) document: Option<Function>,
    /// Runs with the panel when its tab is closed.
    pub(super) close: Option<Function>,
}

/// What the instances of a page are made from.
#[derive(Clone)]
pub(super) struct Template {
    pub(super) render: Option<Function>,
    pub(super) web: Option<WebHandlers>,
}

impl ViewRuntime {
    fn is_page(&self, id: &str) -> bool {
        self.pages.contains(id) || self.lock().templates.contains_key(id)
    }

    /// The members only a page's `view` table has: its instance, what to do with its tab, the
    /// document it edits and the way to speak to its web page.
    pub(super) fn page_members(&self, lua: &Lua, object: &Table, key: &str) -> Result<()> {
        if !self.is_page(base_of(key)) {
            return Ok(());
        }
        object.set("instance", instance_of(key))?;
        let meta = |lua: &Lua, title: bool| {
            let runtime = self.clone();
            let key = key.to_owned();
            lua.create_function(move |_, (_, value): (Table, String)| {
                let (title, icon) = if title {
                    (Some(value), None)
                } else {
                    (None, Some(value))
                };
                (runtime.sink)(Request::PageMeta {
                    extension: runtime.extension.to_string(),
                    key: key.clone(),
                    title,
                    icon,
                });
                Ok(())
            })
        };
        object.set("set_title", meta(lua, true)?)?;
        object.set("set_icon", meta(lua, false)?)?;
        let runtime = self.clone();
        let owned = key.to_owned();
        object.set(
            "close",
            lua.create_function(move |_, _: Table| {
                (runtime.sink)(Request::ClosePage {
                    extension: runtime.extension.to_string(),
                    key: owned.clone(),
                });
                Ok(())
            })?,
        )?;
        let runtime = self.clone();
        let owned = key.to_owned();
        object.set(
            "post",
            lua.create_function(move |_, (_, message): (Table, Value)| {
                let message = lua_to_json(&message).map_err(Error::runtime)?;
                (runtime.sink)(Request::WebviewPost {
                    extension: runtime.extension.to_string(),
                    key: owned.clone(),
                    message,
                });
                Ok(())
            })?,
        )?;
        if let Some(document) = self.document_table(lua, key)? {
            object.set("document", document)?;
        }
        Ok(())
    }

    /// The `document` of the page `key`: the file it edits, read from what the interface last
    /// said and changed at once by the script, so that what it reads is what it just set.
    fn document_table(&self, lua: &Lua, key: &str) -> Result<Option<Table>> {
        let Some(document) = self.snapshot.document(key) else {
            return Ok(None);
        };
        let table = lua.create_table()?;
        table.set("path", document.path.as_str())?;
        let current = |runtime: &Self, key: &str| -> Result<std::sync::Arc<DocumentSnapshot>> {
            runtime
                .snapshot
                .document(key)
                .ok_or_else(|| Error::runtime("this page has no document any more"))
        };
        let (runtime, owned) = (self.clone(), key.to_owned());
        table.set(
            "text",
            lua.create_function(move |lua, _: Table| {
                let text = current(&runtime, &owned)?.text.clone();
                lua.create_string(&*text)
            })?,
        )?;
        let (runtime, owned) = (self.clone(), key.to_owned());
        table.set(
            "dirty",
            lua.create_function(move |_, _: Table| Ok(current(&runtime, &owned)?.is_dirty()))?,
        )?;
        let (runtime, owned) = (self.clone(), key.to_owned());
        table.set(
            "set_text",
            lua.create_function(move |_, (_, text): (Table, String)| {
                if text.len() > MAX_DOCUMENT_BYTES {
                    return Err(Error::runtime(format!(
                        "a document is at most {MAX_DOCUMENT_BYTES} bytes"
                    )));
                }
                let old = current(&runtime, &owned)?;
                if &*old.text == text.as_str() {
                    return Ok(());
                }
                runtime.snapshot.set_document(
                    &owned,
                    Some(DocumentSnapshot {
                        path: old.path.clone(),
                        text: text.as_str().into(),
                        saved: old.saved.clone(),
                    }),
                );
                runtime.change_document(&owned, DocumentChange::Set(text));
                Ok(())
            })?,
        )?;
        for (name, change) in [
            ("save", DocumentChange::Save),
            ("revert", DocumentChange::Revert),
        ] {
            let (runtime, owned) = (self.clone(), key.to_owned());
            table.set(
                name,
                lua.create_function(move |_, _: Table| {
                    runtime.change_document(&owned, change.clone());
                    Ok(())
                })?,
            )?;
        }
        table.set_readonly(true);
        Ok(Some(table))
    }

    /// Tells the interface what the script did to a document, and has the page drawn again.
    fn change_document(&self, key: &str, change: DocumentChange) {
        if let Some(slot) = self.lock().slots.get_mut(key) {
            slot.stale = true;
        }
        (self.sink)(Request::Document {
            extension: self.extension.to_string(),
            key: key.to_owned(),
            change,
        });
    }

    /// Makes the instance `key` of a page from what the page is made from, if it has none yet.
    pub(super) fn instantiate(&self, lua: &Lua, key: &str) -> Result<()> {
        let template = {
            let shared = self.lock();
            if shared.slots.contains_key(key) {
                return Ok(());
            }
            match shared.templates.get(base_of(key)) {
                Some(template) => template.clone(),
                None => return Ok(()),
            }
        };
        let slot = self.slot(lua, key, template.render, template.web)?;
        self.lock().slots.insert(key.to_owned(), slot);
        Ok(())
    }

    /// `vireo.pages.register(id, render)`: what a page declared in the manifest shows.
    pub(crate) fn register_page(
        &self,
        lua: &Lua,
        id: &str,
        render: Function,
        options: Option<&Table>,
    ) -> Result<()> {
        self.check_page(id)?;
        if self.lock().templates.contains_key(id) {
            return Err(Error::runtime(format!("page `{id}` is already registered")));
        }
        if let Some(options) = options {
            self.keep_closer(id, options.get::<Option<Function>>("on_close")?);
        }
        self.set_template(lua, id, Some(render), None)
    }

    /// `vireo.webview.register(id, handlers)`: what a web page declared in the manifest hears.
    pub(crate) fn register_web(&self, lua: &Lua, id: &str, handlers: &Table) -> Result<()> {
        self.check_page(id)?;
        if self.lock().templates.contains_key(id) {
            return Err(Error::runtime(format!("page `{id}` is already registered")));
        }
        let handlers = web_handlers(handlers)?;
        self.keep_closer(id, handlers.close.clone());
        self.set_template(lua, id, None, Some(handlers))
    }

    /// Remembers what runs when a tab of the page `id` closes, when there is one; a page opened
    /// again without it keeps the one it had.
    fn keep_closer(&self, id: &str, on_close: Option<Function>) {
        if let Some(on_close) = on_close {
            self.lock().closers.insert(id.to_owned(), on_close);
        }
    }

    fn check_page(&self, id: &str) -> Result<()> {
        if self.pages.contains(id) {
            Ok(())
        } else {
            Err(Error::runtime(format!(
                "page `{id}` is not declared in extension.toml"
            )))
        }
    }

    /// Records what the page `id` is made from, and makes the page itself when it has no
    /// instance, replacing the render function of the one it has.
    fn set_template(
        &self,
        lua: &Lua,
        id: &str,
        render: Option<Function>,
        web: Option<WebHandlers>,
    ) -> Result<()> {
        self.lock().templates.insert(
            id.to_owned(),
            Template {
                render: render.clone(),
                web: web.clone(),
            },
        );
        let slot = self.slot(lua, id, render.clone(), web.clone())?;
        let mut shared = self.lock();
        match shared.slots.get_mut(id) {
            Some(existing) => {
                existing.render = render;
                existing.web = web;
                existing.stale = true;
            }
            None => {
                shared.slots.insert(id.to_owned(), slot);
            }
        }
        Ok(())
    }

    /// `vireo.pages.open(id, options)`: shows a page, with the render function in `options` for
    /// one the manifest does not declare.
    pub(crate) fn open_page(&self, lua: &Lua, id: &str, options: Option<&Table>) -> Result<()> {
        self.check_id(id)?;
        let render = match options {
            Some(options) => options.get::<Option<Function>>("render")?,
            None => None,
        };
        if let Some(options) = options {
            self.keep_closer(id, options.get::<Option<Function>>("on_close")?);
        }
        if let Some(render) = render {
            self.set_template(lua, id, Some(render), None)?;
        } else if !self.lock().templates.contains_key(id) {
            return Err(Error::runtime(format!(
                "page `{id}` has no render function: register it with `vireo.pages.register`, or \
                 give `render` in the options"
            )));
        }
        self.request_open(id, options, None)
    }

    /// `vireo.webview.open(options)`: shows a web page, declared in the manifest or described
    /// by `options`.
    pub(crate) fn open_webview(&self, lua: &Lua, options: &Table) -> Result<()> {
        let id = options
            .get::<Option<String>>("id")?
            .ok_or_else(|| Error::runtime("webview: `id` must be a string"))?;
        self.check_id(&id)?;
        let source = match (
            options.get::<Option<String>>("html")?,
            options.get::<Option<String>>("file")?,
        ) {
            (Some(html), None) => {
                if html.len() > MAX_HTML_BYTES {
                    return Err(Error::runtime(format!(
                        "webview: `html` is at most {MAX_HTML_BYTES} bytes; give a `file`"
                    )));
                }
                Some(WebSource::Html(html))
            }
            (None, Some(file)) => Some(WebSource::File(check_file(&file)?)),
            (None, None) if self.pages.contains(&id) => None,
            (None, None) => {
                return Err(Error::runtime(
                    "webview: give `html` or a `file` of the extension folder",
                ));
            }
            (Some(_), Some(_)) => {
                return Err(Error::runtime("webview: give `html` or `file`, not both"));
            }
        };
        let handlers = web_handlers(options)?;
        self.keep_closer(&id, handlers.close.clone());
        self.set_template(lua, &id, None, Some(handlers))?;
        self.request_open(&id, Some(options), source)
    }

    /// The id of an ad-hoc page or web page starts with the id of the extension.
    fn check_id(&self, id: &str) -> Result<()> {
        let owned = id.starts_with(&format!("{}.", self.extension))
            && !id.contains(INSTANCE_SEPARATOR)
            && id.len() > self.extension.len() + 1;
        if owned || self.pages.contains(id) {
            Ok(())
        } else {
            Err(Error::runtime(format!(
                "page id `{id}` must start with `{}.` and have no `#`",
                self.extension
            )))
        }
    }

    fn request_open(
        &self,
        id: &str,
        options: Option<&Table>,
        web: Option<WebSource>,
    ) -> Result<()> {
        let text = |field: &str| -> Result<Option<String>> {
            match options {
                Some(options) => options.get::<Option<String>>(field),
                None => Ok(None),
            }
        };
        let instance = text("instance")?;
        if instance.as_deref().is_some_and(str::is_empty) {
            return Err(Error::runtime("`instance` must not be empty"));
        }
        (self.sink)(Request::OpenPage {
            extension: self.extension.to_string(),
            page: id.to_owned(),
            instance,
            title: text("title")?,
            icon: text("icon")?,
            web,
        });
        Ok(())
    }

    /// Hands what a web page posted to the function that hears it.
    pub(crate) fn web_message(&self, lua: &Lua, key: &str, message: &Json) -> Result<()> {
        self.instantiate(lua, key)?;
        let (handler, object) = {
            let shared = self.lock();
            let Some(slot) = shared.slots.get(key) else {
                return Ok(());
            };
            let handler = slot.web.as_ref().and_then(|web| web.message.clone());
            (handler, slot.object.clone())
        };
        match handler {
            Some(handler) => handler.call::<()>((json_to_lua(lua, message)?, object)),
            None => Ok(()),
        }
    }

    /// The document of the page `key` changed under it: the page is drawn again, and a web page
    /// hears of it.
    pub(crate) fn document_changed(&self, lua: &Lua, key: &str) -> Result<()> {
        self.instantiate(lua, key)?;
        let object = {
            let mut shared = self.lock();
            let Some(slot) = shared.slots.get_mut(key) else {
                return Ok(());
            };
            slot.stale = true;
            slot.object.clone()
        };
        // The table was made without the document when it did not exist yet.
        self.refresh_document(lua, &object, key)?;
        let handler = self
            .lock()
            .slots
            .get(key)
            .and_then(|slot| slot.web.as_ref()?.document.clone());
        match handler {
            Some(handler) => handler.call::<()>(object),
            None => Ok(()),
        }
    }

    /// The tab of the page `key` was closed: the function that was given as `on_close` runs with
    /// the page.
    pub(crate) fn page_closed(&self, key: &str) -> Result<()> {
        let (handler, object) = {
            let shared = self.lock();
            let Some(slot) = shared.slots.get(key) else {
                return Ok(());
            };
            let Some(handler) = shared.closers.get(base_of(key)).cloned() else {
                return Ok(());
            };
            (handler, slot.object.clone())
        };
        handler.call::<()>(object)
    }

    /// Gives `object` the document of `key`, when it has one it was made without.
    fn refresh_document(&self, lua: &Lua, object: &Table, key: &str) -> Result<()> {
        if object.contains_key("document")? || self.snapshot.document(key).is_none() {
            return Ok(());
        }
        // The table is read-only for scripts; the host may still fill it.
        object.set_readonly(false);
        let result = match self.document_table(lua, key)? {
            Some(document) => object.set("document", document),
            None => Ok(()),
        };
        object.set_readonly(true);
        result
    }
}

/// The functions of a web page in `table`.
fn web_handlers(table: &Table) -> Result<WebHandlers> {
    Ok(WebHandlers {
        message: table.get::<Option<Function>>("on_message")?,
        document: table.get::<Option<Function>>("on_document")?,
        close: table.get::<Option<Function>>("on_close")?,
    })
}

/// A relative path with `/` separators inside the extension folder.
fn check_file(file: &str) -> Result<String> {
    let escapes = file.is_empty()
        || file.starts_with('/')
        || file.contains(['\\', ':'])
        || file
            .split('/')
            .any(|part| part.is_empty() || part == "." || part == "..");
    if escapes {
        return Err(Error::runtime(format!(
            "webview `file` `{file}` must be a relative path with `/` separators inside the \
             extension folder"
        )));
    }
    Ok(file.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_key_is_the_page_and_its_instance() {
        assert_eq!(base_of("acme.board.main"), "acme.board.main");
        assert_eq!(instance_of("acme.board.main"), None);
        assert_eq!(
            base_of("acme.board.main#C:/a/x.board.json"),
            "acme.board.main"
        );
        assert_eq!(
            instance_of("acme.board.main#C:/a/x.board.json"),
            Some("C:/a/x.board.json")
        );
    }

    #[test]
    fn a_web_file_stays_in_the_extension_folder() {
        assert!(check_file("web/index.html").is_ok());
        for bad in [
            "",
            "/x.html",
            "../x.html",
            "a/../x.html",
            "C:/x.html",
            "a\\b.html",
        ] {
            assert!(check_file(bad).is_err(), "{bad}");
        }
    }
}
