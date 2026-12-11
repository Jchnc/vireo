//! The web view on `WebKitGTK`, for Wayland and X11 alike.
//!
//! GPUI is not GTK, and `WebKitGTK` is a GTK widget that needs GTK's main loop. So the page lives
//! on a thread of its own that runs that loop ([`runtime`]), in a GTK window that is never shown on
//! any screen: a `GtkOffscreenWindow`, which draws its widgets into a picture in memory. Each time
//! it is drawn the picture is read out ([`picture`]) and handed to the interface, which draws it
//! where the page goes, so the page is part of the interface's own frame and not a window of its
//! own, which is what Wayland cannot have. Menus, dialogs and toasts then lie over the page as they
//! lie over anything, and need no cutting out of it.
//!
//! What the user does to the page comes the other way: the interface sees the pointer and the
//! keyboard, and tells the page ([`input`]) what they did, as the events GTK would have had.
//!
//! Every call here is made on the interface's thread and handed over as a job; what happens in the
//! page comes back as [`Event`]s from the GTK thread.
//!
//! None of the libraries are linked: they are opened when the first page asks ([`api`]), so Vireo
//! starts on a system that has none of them, and the page says what to install.
//!
//! This is the one other place besides `WebView2`'s that calls a system through `unsafe`.

// The calls hand the libraries pointers, which they fill in or keep.
#![allow(unsafe_code)]

mod api;
mod helper;
mod input;
mod page;
mod picture;
mod runtime;

use std::cell::RefCell;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use futures::channel::mpsc::UnboundedSender;

use self::api::Api;
use self::page::{Page, Widgets};
use super::keys::keyval_of;
use super::serve::deliver_script;
use super::{Chords, Emulation, Event, Frame, Layout, Modifiers, Options, Pointer};

/// What was last asked of the window, to hand over only what changed.
#[derive(Default)]
struct Placed {
    size: Option<(i32, i32)>,
    visible: Option<bool>,
    zoom: Option<f64>,
    /// The user agent that was last asked for.
    agent: Option<String>,
}

/// What changed in the window's place, which the GTK thread carries out.
struct Update {
    size: Option<(i32, i32)>,
    visible: Option<bool>,
    zoom: Option<f64>,
}

/// A web view in a GTK window that is drawn but not shown.
pub struct WebView {
    page: Arc<Page>,
    placed: RefCell<Placed>,
}

impl std::fmt::Debug for WebView {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WebView").finish_non_exhaustive()
    }
}

impl WebView {
    /// Whether this platform can show web pages in the window that has the native handle
    /// `parent`: it can in any, as the page is not a window of its own.
    pub fn available(_parent: isize) -> bool {
        true
    }

    /// Starts a web view. `options.parent` is not used: the page is not inside a window.
    ///
    /// It is ready once [`Event::Ready`] arrives, which is some moments later: the libraries are
    /// opened and GTK started first, the first time. Until then commands wait. When there is no
    /// web view to be had, [`Event::Failed`] arrives instead.
    pub fn create(options: &Options, events: UnboundedSender<Event>) -> Self {
        let page = Arc::new(Page {
            events,
            panel: options.panel.clone(),
            widgets: Mutex::new(None),
            own_user_agent: Mutex::new(None),
            picture: Mutex::new(None),
            previous: Mutex::new(Vec::new()),
            announced: std::sync::atomic::AtomicBool::new(false),
            held: AtomicU32::new(0),
            copy_asked: helper::CopyAsked::default(),
        });
        let (made, options) = (Arc::clone(&page), options.clone());
        let job = Box::new(move |api: &'static Api| {
            page::set_dark(api, options.dark);
            page::create(api, &made, &options);
            made.with_widgets(|widgets| {
                page::set_background(api, widgets.view, options.background);
            });
        });
        runtime::post(job, Some(&page.events));
        Self {
            page,
            placed: RefCell::new(Placed::default()),
        }
    }

    /// Hands `work` to the GTK thread, to be done with the page's widgets if it still has any.
    fn run(&self, work: impl FnOnce(&'static Api, &Widgets) + Send + 'static) {
        let page = Arc::clone(&self.page);
        runtime::post(
            Box::new(move |api| {
                page.with_widgets(|widgets| work(api, widgets));
            }),
            None,
        );
    }

    /// Opens `url`.
    pub fn navigate(&self, url: &str) {
        let url = url.to_owned();
        self.run(move |api, widgets| page::load(api, widgets.view, &url));
    }

    /// Loads the page again.
    pub fn reload(&self) {
        // SAFETY: a live view, on the GTK thread.
        self.run(|api, widgets| unsafe { (api.reload)(widgets.view) });
    }

    /// Stops loading the page.
    pub fn stop(&self) {
        // SAFETY: as in `reload`.
        self.run(|api, widgets| unsafe { (api.stop_loading)(widgets.view) });
    }

    /// Goes to the page before this one.
    pub fn go_back(&self) {
        // SAFETY: as in `reload`.
        self.run(|api, widgets| unsafe { (api.go_back)(widgets.view) });
    }

    /// Goes to the page after this one.
    pub fn go_forward(&self) {
        // SAFETY: as in `reload`.
        self.run(|api, widgets| unsafe { (api.go_forward)(widgets.view) });
    }

    /// Opens the developer tools, in a window of their own.
    pub fn open_devtools(&self) {
        // SAFETY: as in `reload`; the inspector belongs to the view.
        self.run(|api, widgets| unsafe {
            (api.inspector_show)((api.inspector)(widgets.view));
        });
    }

    /// Makes the page the size and the zoom `layout` says. Where the page goes is the interface's
    /// to say, since it draws the picture; the holes need no cutting for the same reason.
    pub fn set_layout(&self, layout: &Layout) -> Option<Duration> {
        let size = (layout.bounds.width.max(1), layout.bounds.height.max(1));
        // The page is drawn at the zoom of the interface, which is also the scale of its screen:
        // GTK has no scale of its own to draw an offscreen window at, as GPUI has.
        let zoom = layout.zoom * layout.dpi;
        let mut placed = self.placed.borrow_mut();
        let update = Update {
            size: (placed.size != Some(size)).then_some(size),
            visible: (placed.visible != Some(layout.visible)).then_some(layout.visible),
            zoom: placed
                .zoom
                .is_none_or(|before| (before - zoom).abs() > f64::EPSILON)
                .then_some(zoom),
        };
        placed.size = Some(size);
        placed.visible = Some(layout.visible);
        placed.zoom = Some(zoom);
        drop(placed);
        if update.size.is_some() || update.visible.is_some() || update.zoom.is_some() {
            self.run(move |api, widgets| apply(api, widgets, &update));
        }
        None
    }

    /// Does nothing: a dialog that covers the page is asked for a picture of it to stand in, and
    /// the interface draws the page itself, so what covers it covers that picture and none is
    /// needed.
    pub fn capture(&self) {}

    /// Takes the page out of sight, where it was last placed.
    pub fn hide(&self) {
        let mut placed = self.placed.borrow_mut();
        if placed.visible == Some(true) {
            placed.visible = Some(false);
            drop(placed);
            self.run(|api, widgets| {
                // SAFETY: a live window, on the GTK thread.
                unsafe { (api.widget_hide)(widgets.window) };
            });
        }
    }

    /// Gives the keyboard to the page.
    pub fn focus(&self) {
        self.run(|api, widgets| {
            let window = page::view_window(api, widgets);
            input::focus(api, widgets.view, window, true);
        });
    }

    /// Takes the keyboard back for the interface, if the page has it.
    pub fn release_focus(&self) {
        self.run(|api, widgets| {
            let window = page::view_window(api, widgets);
            input::focus(api, widgets.view, window, false);
        });
    }

    /// Takes the picture of the page that is waiting, if there is one: the interface does so when
    /// it hears [`Event::Frame`], and again whenever it draws.
    pub fn take_frame(&self) -> Option<Frame> {
        // Cleared first, so that a picture that arrives meanwhile is announced again.
        self.page.announced.store(false, Ordering::Release);
        self.page
            .picture
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take()
    }

    /// Lets the page hear what the pointer does, in the pixels of the page.
    pub fn pointer(&self, pointer: Pointer, modifiers: Modifiers) {
        let page = Arc::clone(&self.page);
        self.run(move |api, widgets| {
            let window = page::view_window(api, widgets);
            if !window.is_null() {
                input::pointer(api, window, &page.held, pointer, modifiers);
            }
        });
    }

    /// Lets the page hear a key go down or come up, named as the keymap names it, with the text it
    /// types if it types any. Whether the page has a use for the key: a key that is only a
    /// modifier, or that has no name, is not sent.
    pub fn key(&self, key: &str, text: Option<&str>, pressed: bool, modifiers: Modifiers) -> bool {
        let Some(symbol) = keyval_of(key, text, modifiers.shift) else {
            return false;
        };
        self.run(move |api, widgets| {
            let window = page::view_window(api, widgets);
            if !window.is_null() {
                input::key(api, window, symbol, pressed, modifiers);
            }
        });
        true
    }

    /// Types `text` into the page, which is what an input method hands over once the user has
    /// composed it.
    pub fn insert_text(&self, text: &str) {
        let text = text.to_owned();
        self.run(move |api, widgets| {
            let window = page::view_window(api, widgets);
            if !window.is_null() {
                input::text(api, window, &text);
            }
        });
    }

    /// Copies what is selected in the page, which arrives as [`Event::Copied`]; with `cut`, takes
    /// it out of the page too. The page's own clipboard is not the user's, as a session without a
    /// window that has the focus gives it none, so the interface keeps the clipboard.
    pub fn copy(&self, cut: bool) {
        self.page.copy_asked.ask();
        self.run_script(&format!("window.__vireoCopy&&window.__vireoCopy({cut})"));
    }

    /// Types `text` into the page as a paste does, at once and with its line breaks.
    pub fn paste(&self, text: &str) {
        if let Ok(quoted) = serde_json::to_string(text) {
            self.run_script(&format!(
                "window.__vireoPaste&&window.__vireoPaste({quoted})"
            ));
        }
    }

    /// Makes the page believe it runs on another kind of device, or on this one again. Of a
    /// device, `WebKitGTK` takes only the user agent: it has no touch screen to pretend to have,
    /// and no density to override, so those are the page's own.
    pub fn emulate(&self, emulation: Option<Emulation>) {
        let agent = emulation.and_then(|emulation| emulation.user_agent);
        if self.placed.borrow().agent == agent {
            return;
        }
        self.placed.borrow_mut().agent.clone_from(&agent);
        let page = Arc::clone(&self.page);
        self.run(move |api, widgets| {
            let own = page
                .own_user_agent
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .clone();
            let Some(agent) = agent.or(own) else {
                return;
            };
            let agent = page::cstring(&agent);
            // SAFETY: a live view, on the GTK thread; the string is copied by the call.
            unsafe { (api.set_user_agent)((api.view_settings)(widgets.view), agent.as_ptr()) };
            // A page reads its user agent as it loads, so it is loaded again, if it has one.
            // SAFETY: as above; the address belongs to the view.
            let loaded = unsafe { (api.view_uri)(widgets.view) };
            if !loaded.is_null() {
                // SAFETY: as above.
                unsafe { (api.reload)(widgets.view) };
            }
        });
    }

    /// Tells pages whether the interface is dark.
    pub fn set_dark(&self, dark: bool) {
        runtime::post(Box::new(move |api| page::set_dark(api, dark)), None);
    }

    /// Sets the color a page shows before it has drawn anything.
    pub fn set_background(&self, background: [u8; 3]) {
        self.run(move |api, widgets| page::set_background(api, widgets.view, background));
    }

    /// Does nothing: the keys that belong to the interface are the interface's before the page
    /// is asked, since it is the interface that sees the keyboard.
    pub fn set_chords(&self, _chords: Chords) {}

    /// Sends a message, as JSON, to the page of a panel, where `vireo.onmessage` hears it.
    pub fn post(&self, json: &str) {
        if let Some(script) = deliver_script(json) {
            self.run_script(&script);
        } else {
            tracing::warn!("web view: a message that is not JSON was not sent");
        }
    }

    /// Runs a script in the page.
    pub fn run_script(&self, script: &str) {
        let script = script.to_owned();
        self.run(move |api, widgets| page::run_script(api, widgets.view, &script));
    }
}

impl Drop for WebView {
    fn drop(&mut self) {
        let page = Arc::clone(&self.page);
        runtime::post(Box::new(move |api| page::close(api, &page)), None);
    }
}

/// Carries out a change of the window's place, on the GTK thread.
fn apply(api: &Api, widgets: &Widgets, update: &Update) {
    // SAFETY: a live window and view on the GTK thread.
    unsafe {
        if let Some((width, height)) = update.size {
            (api.widget_size)(widgets.view, width, height);
        }
        match update.visible {
            Some(true) => (api.widget_show_all)(widgets.window),
            Some(false) => (api.widget_hide)(widgets.window),
            None => {}
        }
        if let Some(zoom) = update.zoom {
            (api.set_zoom)(widgets.view, zoom);
        }
    }
}
