//! The web view on `WebKitGTK`, for the window of an X11 session.
//!
//! GPUI is not GTK, and `WebKitGTK` is a GTK widget that needs GTK's main loop. So the page lives
//! on a thread of its own that runs that loop ([`runtime`]), in a GTK window that is embedded in
//! the interface's own X window as a child of it (`GtkPlug`, which is what `XEmbed` is). That
//! window is moved, sized and cut to follow a rectangle of the interface, as `WebView2`'s host
//! window is on Windows. Every call here is made on the interface's thread and handed over as a
//! job; what happens in the page comes back as [`Event`]s from the GTK thread.
//!
//! A Wayland window cannot hold another window, so there the page is reported as not available
//! ([`Failure::Wayland`]): the compositor places a surface of its own where it likes, and that
//! cannot follow a rectangle of ours. Under `XWayland`, which a session offers when Vireo is started
//! with `WAYLAND_DISPLAY` unset, the window is an X11 one and it works.
//!
//! None of the libraries are linked: they are opened when the first page asks ([`api`]), so Vireo
//! starts on a system that has none of them, and the page says what to install.
//!
//! This is the one other place besides `WebView2`'s that calls a system through `unsafe`.

// The calls hand the libraries pointers, which they fill in or keep.
#![allow(unsafe_code)]

mod api;
mod page;
mod runtime;

use std::cell::RefCell;
use std::ffi::c_ulong;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use futures::channel::mpsc::UnboundedSender;

use self::api::{Api, CairoRect, Ptr};
use self::page::{Page, Widgets};
use super::cutout::relative_holes;
use super::serve::deliver_script;
use super::{Chords, Emulation, Event, Failure, Hole, Layout, Options, Rect};

/// What was last asked of the window, to hand over only what changed.
#[derive(Default)]
struct Placed {
    rect: Option<Rect>,
    visible: Option<bool>,
    zoom: Option<f64>,
    /// What the window was cut to, with the size it was cut for.
    cut: Option<(Vec<Hole>, (i32, i32))>,
    /// The user agent that was last asked for.
    agent: Option<String>,
}

/// What changed in the window's place, which the GTK thread carries out.
struct Update {
    rect: Option<Rect>,
    visible: Option<bool>,
    zoom: Option<f64>,
    cut: Option<(Vec<Hole>, (i32, i32))>,
}

/// A web view in a GTK window inside the interface's.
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
    /// `parent`: an X11 window has one, a Wayland window does not.
    pub fn available(parent: isize) -> bool {
        parent != 0
    }

    /// Starts a web view inside the X11 window `options.parent`.
    ///
    /// It is ready once [`Event::Ready`] arrives, which is some moments later: the libraries are
    /// opened and GTK started first, the first time. Until then commands wait. When there is no
    /// web view to be had, [`Event::Failed`] arrives instead.
    pub fn create(options: &Options, events: UnboundedSender<Event>) -> Self {
        let parent = c_ulong::try_from(options.parent).unwrap_or(0);
        let page = Arc::new(Page {
            events,
            panel: options.panel.clone(),
            chords: Mutex::new(Chords::new()),
            parent,
            widgets: Mutex::new(None),
            own_user_agent: Mutex::new(None),
            focused: AtomicBool::new(false),
        });
        if Self::available(options.parent) {
            let (made, options) = (Arc::clone(&page), options.clone());
            let job = Box::new(move |api: &'static Api| {
                page::set_dark(api, options.dark);
                page::create(api, &made, &options);
                made.with_widgets(|widgets| {
                    page::set_background(api, widgets.view, options.background);
                });
            });
            runtime::post(job, Some(&page.events));
        } else {
            page.send(Event::Failed(Failure::Wayland));
        }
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

    /// Puts the page where `layout` says and cuts away what it covers. Moving and cutting a
    /// window is cheap, so every change is carried out at once and nobody has to wait.
    pub fn set_layout(&self, layout: &Layout) -> Option<Duration> {
        let rect = Rect {
            width: layout.bounds.width.max(1),
            height: layout.bounds.height.max(1),
            ..layout.bounds
        };
        let size = (rect.width, rect.height);
        // The page is drawn at the zoom of the interface, which is also the scale of its screen:
        // GTK has no scale of its own to draw an X window at, as GPUI has.
        let zoom = layout.zoom * layout.dpi;
        let holes = relative_holes(layout, size);
        let mut placed = self.placed.borrow_mut();
        let update = Update {
            rect: (placed.rect != Some(rect)).then_some(rect),
            visible: (placed.visible != Some(layout.visible)).then_some(layout.visible),
            zoom: placed
                .zoom
                .is_none_or(|before| (before - zoom).abs() > f64::EPSILON)
                .then_some(zoom),
            cut: placed
                .cut
                .as_ref()
                .is_none_or(|(before, was)| (before, *was) != (&holes, size))
                .then_some((holes, size)),
        };
        placed.rect = Some(rect);
        placed.visible = Some(layout.visible);
        placed.zoom = Some(zoom);
        if let Some(cut) = &update.cut {
            placed.cut = Some(cut.clone());
        }
        drop(placed);
        if update.rect.is_some()
            || update.visible.is_some()
            || update.zoom.is_some()
            || update.cut.is_some()
        {
            self.run(move |api, widgets| apply(api, widgets, &update));
        }
        None
    }

    /// Asks for a picture of the page, which `WebKitGTK` could give as a surface of cairo's but
    /// that this does not read yet: the answer is that there is none.
    pub fn capture(&self) {
        self.page.send(Event::Snapshot(None));
    }

    /// Takes the page out of sight, where it was last placed.
    pub fn hide(&self) {
        let mut placed = self.placed.borrow_mut();
        if placed.visible == Some(true) {
            placed.visible = Some(false);
            drop(placed);
            self.run(|api, widgets| {
                // SAFETY: a live plug, on the GTK thread.
                unsafe { (api.widget_hide)(widgets.plug) };
            });
        }
    }

    /// Gives the keyboard to the page.
    pub fn focus(&self) {
        self.run(|api, widgets| {
            // SAFETY: a live view, on the GTK thread.
            unsafe { (api.widget_grab_focus)(widgets.view) };
            page::give_keyboard(api, widgets.xid);
        });
    }

    /// Takes the keyboard back for the interface, if the page has it.
    pub fn release_focus(&self) {
        let page = Arc::clone(&self.page);
        self.run(move |api, _| {
            if page.focused.load(std::sync::atomic::Ordering::Relaxed) {
                page::give_keyboard(api, page.parent);
            }
        });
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

    /// Sets the keys that belong to the interface.
    pub fn set_chords(&self, chords: Chords) {
        *self
            .page
            .chords
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = chords;
    }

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
    // SAFETY: a live plug and view on the GTK thread, which has a window since it was realized.
    unsafe {
        let window = (api.widget_window)(widgets.plug);
        if let Some(rect) = update.rect {
            (api.window_move_resize)(window, rect.x, rect.y, rect.width, rect.height);
        }
        match update.visible {
            Some(true) => (api.widget_show_all)(widgets.plug),
            Some(false) => (api.widget_hide)(widgets.plug),
            None => {}
        }
        if let Some(zoom) = update.zoom {
            (api.set_zoom)(widgets.view, zoom);
        }
        if let Some((holes, size)) = &update.cut {
            cut(api, window, holes, *size);
        }
    }
}

/// Cuts `holes` out of the window of `size`, or the whole of it back in when there are none.
///
/// # Safety
/// `window` is a live `GdkWindow`, and this runs on the GTK thread.
unsafe fn cut(api: &Api, window: Ptr, holes: &[Hole], size: (i32, i32)) {
    // SAFETY: as the caller promises; the region is made here and given back after the window
    // has taken its own copy of it.
    unsafe {
        if holes.is_empty() {
            (api.window_shape)(window, std::ptr::null_mut(), 0, 0);
            return;
        }
        let whole = CairoRect {
            x: 0,
            y: 0,
            width: size.0,
            height: size.1,
        };
        let region = (api.region_new)(&raw const whole);
        for hole in holes {
            let part = CairoRect {
                x: hole.rect.x,
                y: hole.rect.y,
                width: hole.rect.width,
                height: hole.rect.height,
            };
            (api.region_subtract)(region, &raw const part);
        }
        (api.window_shape)(window, region, 0, 0);
        (api.region_destroy)(region);
    }
}
