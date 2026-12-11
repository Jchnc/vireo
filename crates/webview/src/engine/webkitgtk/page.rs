//! A page on the GTK thread: its widgets, and what happens in it.
//!
//! Everything here runs on the thread of GTK's main loop, from a job or from a signal. The signals
//! are C callbacks that each get the page's state as their last argument, which is an `Arc` that
//! the connection owns until the widget goes.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::ffi::{CStr, CString, c_char, c_int, c_uint};
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU32};
use std::sync::{Arc, Mutex};

use futures::channel::mpsc::UnboundedSender;

use super::api::{Api, Callback, Ptr, Rgba};
use super::helper;
use super::picture::on_damage;
use crate::engine::serve::{Answer, answer_for, navigable, panel_may_open, served_headers};
use crate::engine::{Event, Frame, Options, PANEL_SCHEME, Panel};

/// The widgets of a page, once they exist.
pub(super) struct Widgets {
    /// The window of GTK that the page is drawn in, which is never shown on any screen.
    pub window: Ptr,
    /// The web view in it.
    pub view: Ptr,
}

// SAFETY: the pointers are only used on the GTK thread; they are held where other threads can
// reach them only so that the page's state is one thing.
unsafe impl Send for Widgets {}

/// What a page is, which the thread of the interface and the GTK thread share.
pub(super) struct Page {
    pub events: UnboundedSender<Event>,
    /// Set for the panel of an extension.
    pub panel: Option<Panel>,
    /// The widgets, from when the page was made until it is closed.
    pub widgets: Mutex<Option<Widgets>>,
    /// The user agent the web view has when nothing is emulated.
    pub own_user_agent: Mutex<Option<String>>,
    /// The picture of the page that the interface has not taken yet.
    pub picture: Mutex<Option<Frame>>,
    /// The pixels of the last picture that was handed over, to tell a page that changed from one
    /// that was only drawn again.
    pub previous: Mutex<Vec<u8>>,
    /// Whether the interface has been told that there is a picture to take.
    pub announced: AtomicBool,
    /// The pointer's buttons that are down, as GDK has them in the state of an event.
    pub held: AtomicU32,
    /// Whether the interface asked for the selection, which is when the page may say it copied.
    pub copy_asked: helper::CopyAsked,
}

impl Page {
    pub fn send(&self, event: Event) {
        let _ = self.events.unbounded_send(event);
    }

    /// Runs `with` on the page's widgets, when it has any.
    pub fn with_widgets<T>(&self, with: impl FnOnce(&Widgets) -> T) -> Option<T> {
        self.widgets
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .as_ref()
            .map(with)
    }
}

thread_local! {
    /// The web context that every page is made in, which is the profile: its cookies, cache and
    /// storage are shared by the pages, as `WebView2`'s are by the pages of a profile folder.
    static CONTEXT: Cell<Ptr> = const { Cell::new(std::ptr::null_mut()) };
    /// The pages by their web view, which a request for a file of a panel names.
    static PAGES: RefCell<HashMap<usize, Arc<Page>>> = RefCell::new(HashMap::new());
}

/// The window of the view itself, which is what the events of the pointer and the keyboard are
/// addressed to. It is null until the offscreen window has been shown for the first time.
pub(super) fn view_window(api: &Api, widgets: &Widgets) -> Ptr {
    // SAFETY: a live view, on the GTK thread.
    unsafe { (api.widget_window)(widgets.view) }
}

/// A string for a C function, without the NULs a page's address could carry.
pub(super) fn cstring(text: &str) -> CString {
    CString::new(text.replace('\0', "")).unwrap_or_default()
}

/// The text of a string that a C function returned, when there is one.
///
/// # Safety
/// `text` is null or a NUL-terminated string that lives through the call.
unsafe fn text_of(text: *const c_char) -> Option<String> {
    // SAFETY: as the caller promises.
    (!text.is_null()).then(|| {
        unsafe { CStr::from_ptr(text) }
            .to_string_lossy()
            .into_owned()
    })
}

/// Connects `handler` to `signal` of `instance`, with the page as the last argument.
macro_rules! connect {
    ($api:expr, $instance:expr, $signal:expr, $page:expr, $handler:ident: $signature:ty) => {{
        let handler: $signature = $handler;
        // SAFETY: the handler has the signature GTK calls this signal with, and the page's `Arc`
        // is given to the connection, which gives it back through `release` when it ends.
        unsafe {
            let handler = std::mem::transmute::<$signature, Callback>(handler);
            let data = Arc::into_raw(Arc::clone($page)).cast_mut().cast();
            ($api.signal_connect)($instance, $signal.as_ptr(), handler, data, Some(release), 0);
        }
    }};
}

/// Lets go of the page a connection held.
unsafe extern "C" fn release(data: Ptr) {
    // SAFETY: `data` is the pointer `connect!` made from an `Arc`.
    drop(unsafe { Arc::from_raw(data.cast::<Page>()) });
}

/// The page a signal was connected for.
///
/// # Safety
/// `data` is what `connect!` handed to GTK, which lives as long as the connection does.
pub(super) unsafe fn page_of<'a>(data: Ptr) -> &'a Page {
    // SAFETY: as the caller promises.
    unsafe { &*data.cast::<Page>() }
}

/// Makes the widgets of a page and starts it.
pub(super) fn create(api: &'static Api, page: &Arc<Page>, options: &Options) {
    let context = context(api, &options.profile);
    // SAFETY: on the GTK thread, with the libraries loaded and GTK initialized.
    let (view, window) = unsafe {
        let manager = (api.content_manager_new)();
        install_helper(api, manager, page);
        if let Some(panel) = &page.panel {
            install_bridge(api, manager, page, panel);
        }
        let view = (api.object_new)(
            (api.view_type)(),
            c"web-context".as_ptr(),
            context,
            c"user-content-manager".as_ptr(),
            manager,
            std::ptr::null::<c_char>(),
        );
        // The web view keeps the manager it was made with.
        (api.object_unref)(manager);
        let window = (api.offscreen_new)();
        (api.container_add)(window, view);
        (view, window)
    };
    *page
        .widgets
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(Widgets { window, view });
    PAGES.with(|pages| pages.borrow_mut().insert(view as usize, Arc::clone(page)));
    listen(api, page, window, view);
    // SAFETY: as above.
    unsafe {
        let settings = (api.view_settings)(view);
        (api.set_developer_extras)(settings, 1);
        let agent = text_of((api.get_user_agent)(settings));
        *page
            .own_user_agent
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = agent;
    }
    page.send(Event::Ready);
    if let Some(url) = &options.url {
        load(api, view, url);
    }
}

/// Puts `source` in every document, as early as there is one: before the page's own scripts. It
/// runs in the top frame only.
fn add_user_script(api: &Api, manager: Ptr, source: &str) {
    let script = cstring(source);
    // SAFETY: on the GTK thread; the string lives through the calls, which copy it.
    unsafe {
        let user = (api.user_script_new)(
            script.as_ptr(),
            1,
            0,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
        );
        (api.add_script)(manager, user);
        (api.script_unref)(user);
    }
}

/// Puts the bridge of a panel in every document it opens, and listens to what the page posts.
fn install_bridge(api: &'static Api, manager: Ptr, page: &Arc<Page>, panel: &Panel) {
    // SAFETY: on the GTK thread; the name lives through the call, which copies it.
    unsafe { (api.register_handler)(manager, c"vireo".as_ptr()) };
    add_user_script(api, manager, &panel.script);
    connect!(api, manager, c"script-message-received::vireo", page, on_message: unsafe extern "C" fn(Ptr, Ptr, Ptr));
}

/// Puts the script that tells how the pointer should look and what is copied in every document,
/// and listens to it.
fn install_helper(api: &'static Api, manager: Ptr, page: &Arc<Page>) {
    // SAFETY: as in `install_bridge`.
    unsafe { (api.register_handler)(manager, helper::HANDLER.as_ptr()) };
    add_user_script(api, manager, helper::SCRIPT);
    connect!(api, manager, c"script-message-received::vireoview", page, on_helper: unsafe extern "C" fn(Ptr, Ptr, Ptr));
}

/// Opens `url`.
pub(super) fn load(api: &Api, view: Ptr, url: &str) {
    let url = cstring(url);
    // SAFETY: a live view on the GTK thread; the string is copied by the call.
    unsafe { (api.load_uri)(view, url.as_ptr()) };
}

/// Runs a script in the page.
pub(super) fn run_script(api: &Api, view: Ptr, script: &str) {
    let script = cstring(script);
    // SAFETY: a live view on the GTK thread; the script is copied by the call, and no answer is
    // wanted.
    unsafe {
        if let Some(evaluate) = api.evaluate_javascript {
            evaluate(
                view,
                script.as_ptr(),
                -1,
                std::ptr::null(),
                std::ptr::null(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
            );
        } else if let Some(run) = api.run_javascript {
            run(
                view,
                script.as_ptr(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
            );
        }
    }
}

/// Paints the page in `background` where it has drawn nothing yet.
pub(super) fn set_background(api: &Api, view: Ptr, [red, green, blue]: [u8; 3]) {
    let color = Rgba {
        red: f64::from(red) / 255.0,
        green: f64::from(green) / 255.0,
        blue: f64::from(blue) / 255.0,
        alpha: 1.0,
    };
    // SAFETY: a live view on the GTK thread; the color is copied by the call.
    unsafe { (api.set_background)(view, &raw const color) };
}

/// Tells GTK, and so the pages that ask, whether the interface is dark.
pub(super) fn set_dark(api: &Api, dark: bool) {
    // SAFETY: on the GTK thread; the property is a boolean and the list ends with a null.
    unsafe {
        let settings = (api.gtk_settings)();
        if !settings.is_null() {
            (api.object_set)(
                settings,
                c"gtk-application-prefer-dark-theme".as_ptr(),
                c_int::from(dark),
                std::ptr::null::<c_char>(),
            );
        }
    }
}

/// The context pages are made in: one for the profile, which also serves the files of panels.
fn context(api: &'static Api, profile: &Path) -> Ptr {
    if let Some(existing) = CONTEXT.with(|context| {
        let context = context.get();
        (!context.is_null()).then_some(context)
    }) {
        return existing;
    }
    let (data, cache) = (profile.join("data"), profile.join("cache"));
    let _ = std::fs::create_dir_all(&data);
    let _ = std::fs::create_dir_all(&cache);
    let (data, cache) = (
        cstring(&data.to_string_lossy()),
        cstring(&cache.to_string_lossy()),
    );
    // SAFETY: on the GTK thread; the strings are copied by the calls, and the scheme handler has
    // the signature the context calls it with.
    let context = unsafe {
        let manager = (api.data_manager_new)(
            c"base-data-directory".as_ptr(),
            data.as_ptr(),
            c"base-cache-directory".as_ptr(),
            cache.as_ptr(),
            std::ptr::null::<c_char>(),
        );
        let context = (api.context_new)(manager);
        (api.object_unref)(manager);
        // The icons of pages are kept with the rest of the profile, where the page can be asked for
        // its own.
        if let Some(set_directory) = api.favicon_directory {
            let icons = cstring(&profile.join("icons").to_string_lossy());
            set_directory(context, icons.as_ptr());
        }
        let handler: unsafe extern "C" fn(Ptr, Ptr) = on_request;
        let handler = std::mem::transmute::<unsafe extern "C" fn(Ptr, Ptr), Callback>(handler);
        let scheme = cstring(PANEL_SCHEME);
        (api.register_scheme)(
            context,
            scheme.as_ptr(),
            handler,
            std::ptr::null_mut(),
            None,
        );
        // A page of a panel is the extension's own, so the web treats it as it does a site of its
        // own: secure, and allowed to ask its own server for what it needs.
        let security = (api.security_manager)(context);
        (api.scheme_secure)(security, scheme.as_ptr());
        (api.scheme_cors)(security, scheme.as_ptr());
        context
    };
    CONTEXT.with(|cell| cell.set(context));
    context
}

/// Listens to the page: where it is, what it is called, and what it asks of the interface.
fn listen(api: &'static Api, page: &Arc<Page>, window: Ptr, view: Ptr) {
    connect!(api, window, c"damage-event", page, on_damage: unsafe extern "C" fn(Ptr, Ptr, Ptr) -> c_int);
    connect!(api, view, c"load-changed", page, on_load_changed: unsafe extern "C" fn(Ptr, c_int, Ptr));
    connect!(api, view, c"load-failed", page, on_load_failed: unsafe extern "C" fn(Ptr, c_int, Ptr, Ptr, Ptr) -> c_int);
    connect!(api, view, c"notify::uri", page, on_uri: unsafe extern "C" fn(Ptr, Ptr, Ptr));
    connect!(api, view, c"notify::favicon", page, on_favicon: unsafe extern "C" fn(Ptr, Ptr, Ptr));
    connect!(api, view, c"notify::title", page, on_title: unsafe extern "C" fn(Ptr, Ptr, Ptr));
    connect!(api, view, c"decide-policy", page, on_policy: unsafe extern "C" fn(Ptr, Ptr, c_int, Ptr) -> c_int);
    connect!(api, view, c"create", page, on_create: unsafe extern "C" fn(Ptr, Ptr, Ptr) -> Ptr);
    connect!(api, view, c"close", page, on_close: unsafe extern "C" fn(Ptr, Ptr));
    connect!(api, view, c"web-process-terminated", page, on_terminated: unsafe extern "C" fn(Ptr, c_int, Ptr));
    connect!(api, view, c"permission-request", page, on_permission: unsafe extern "C" fn(Ptr, Ptr, Ptr) -> c_int);
}

/// Sends where the page can go from here.
fn send_history(api: &Api, page: &Page, view: Ptr) {
    // SAFETY: a live view on the GTK thread.
    let (can_go_back, can_go_forward) = unsafe {
        (
            (api.can_go_back)(view) != 0,
            (api.can_go_forward)(view) != 0,
        )
    };
    page.send(Event::History {
        can_go_back,
        can_go_forward,
    });
}

unsafe extern "C" fn on_load_changed(view: Ptr, event: c_int, data: Ptr) {
    let (api, page) = (api(), unsafe { page_of(data) });
    match event {
        // Started: the icon of the page that was is not the new page's.
        0 => {
            page.send(Event::Loading(true));
            page.send(Event::Favicon(None));
        }
        // Committed: the page is the new one, and history has moved.
        2 => send_history(api, page, view),
        // Finished.
        3 => {
            page.send(Event::Loading(false));
            send_history(api, page, view);
        }
        _ => {}
    }
}

/// Collects what cairo writes of a picture as a PNG.
unsafe extern "C" fn collect(bytes: Ptr, data: *const u8, length: c_uint) -> c_int {
    // SAFETY: `bytes` is the `Vec` that `on_favicon` passed, and cairo gives `length` bytes at
    // `data`.
    unsafe {
        bytes
            .cast::<Vec<u8>>()
            .as_mut()
            .expect("the vector of on_favicon")
            .extend_from_slice(std::slice::from_raw_parts(data, length as usize));
    }
    // Cairo's status for success.
    0
}

/// The page's icon is known, or has changed: it is sent as a PNG.
unsafe extern "C" fn on_favicon(view: Ptr, _: Ptr, data: Ptr) {
    let api = api();
    let mut png: Vec<u8> = Vec::new();
    // SAFETY: a live view, whose icon is a cairo surface it owns; the vector outlives the call.
    let written = unsafe {
        let icon = (api.view_favicon)(view);
        !icon.is_null() && (api.surface_png)(icon, collect, (&raw mut png).cast()) == 0
    };
    if written && !png.is_empty() {
        unsafe { page_of(data) }.send(Event::Favicon(Some(png)));
    }
}

unsafe extern "C" fn on_load_failed(_: Ptr, _: c_int, _: Ptr, _: Ptr, data: Ptr) -> c_int {
    unsafe { page_of(data) }.send(Event::Loading(false));
    // The page's own error screen is shown.
    0
}

unsafe extern "C" fn on_uri(view: Ptr, _: Ptr, data: Ptr) {
    // SAFETY: a live view, and a string it owns.
    if let Some(url) = unsafe { text_of((api().view_uri)(view)) } {
        unsafe { page_of(data) }.send(Event::Url(url));
    }
}

unsafe extern "C" fn on_title(view: Ptr, _: Ptr, data: Ptr) {
    // SAFETY: as in `on_uri`.
    if let Some(title) = unsafe { text_of((api().view_title)(view)) } {
        unsafe { page_of(data) }.send(Event::Title(title));
    }
}

/// The address a navigation action goes to.
///
/// # Safety
/// `action` is a live `WebKitNavigationAction`.
unsafe fn action_uri(api: &Api, action: Ptr) -> String {
    // SAFETY: as the caller promises; the request and its string belong to the action.
    unsafe { text_of((api.request_address)((api.action_request)(action))) }.unwrap_or_default()
}

unsafe extern "C" fn on_policy(_: Ptr, decision: Ptr, kind: c_int, data: Ptr) -> c_int {
    // Only the navigation of a frame is a question here; the rest goes as the web view likes.
    if kind != 0 {
        return 0;
    }
    let (api, page) = (api(), unsafe { page_of(data) });
    // SAFETY: a decision of the navigation kind, which has an action.
    let uri = unsafe { action_uri(api, (api.decision_action)(decision)) };
    let allowed = match &page.panel {
        Some(panel) => panel_may_open(panel, &uri),
        None => navigable(&uri),
    };
    if allowed {
        return 0;
    }
    // SAFETY: a live decision, which is answered once.
    unsafe { (api.decision_ignore)(decision) };
    page.send(Event::Blocked(uri));
    1
}

unsafe extern "C" fn on_create(_: Ptr, action: Ptr, data: Ptr) -> Ptr {
    let (api, page) = (api(), unsafe { page_of(data) });
    // SAFETY: a live action.
    page.send(Event::NewWindow(unsafe { action_uri(api, action) }));
    // No window of its own: the interface opens a tab for it.
    std::ptr::null_mut()
}

unsafe extern "C" fn on_close(_: Ptr, data: Ptr) {
    unsafe { page_of(data) }.send(Event::CloseRequested);
}

unsafe extern "C" fn on_terminated(_: Ptr, _: c_int, data: Ptr) {
    unsafe { page_of(data) }.send(Event::Crashed);
}

/// A page gets no access to the camera, the microphone, the location or anything else that asks.
unsafe extern "C" fn on_permission(_: Ptr, request: Ptr, _: Ptr) -> c_int {
    // SAFETY: a live request, answered once.
    unsafe { (api().permission_deny)(request) };
    1
}

/// What the page of a panel posted, as the JSON text it sent.
unsafe extern "C" fn on_message(_: Ptr, result: Ptr, data: Ptr) {
    let api = api();
    // SAFETY: GDK passes a live result of a script message; the string it makes is ours to free.
    unsafe {
        let text = (api.value_string)((api.result_value)(result));
        if let Some(json) = text_of(text) {
            page_of(data).send(Event::Message(json));
        }
        if !text.is_null() {
            (api.free)(text.cast());
        }
    }
}

/// What the script that runs in every page told: the cursor it wants, or the text that was copied.
unsafe extern "C" fn on_helper(_: Ptr, result: Ptr, data: Ptr) {
    let api = api();
    // SAFETY: as in `on_message`.
    unsafe {
        let text = (api.value_string)((api.result_value)(result));
        let json = text_of(text);
        tracing::trace!("web page: said {json:?}");
        let page = page_of(data);
        let event = json.and_then(|json| helper::event_of(&json));
        if let Some(event) = event.and_then(|event| page.copy_asked.admit(event)) {
            page.send(event);
        }
        if !text.is_null() {
            (api.free)(text.cast());
        }
    }
}

/// Answers a request for a file of a panel's pretend server.
unsafe extern "C" fn on_request(request: Ptr, _: Ptr) {
    let api = api();
    // SAFETY: a live request, which is finished once.
    let (uri, view) = unsafe {
        (
            text_of((api.request_uri)(request)).unwrap_or_default(),
            (api.request_view)(request),
        )
    };
    let page = PAGES.with(|pages| pages.borrow().get(&(view as usize)).cloned());
    let panel = page.as_ref().and_then(|page| page.panel.as_ref());
    // Pages that are not a panel's have no pretend server.
    let answer = panel.map_or(Answer::Refuse, |panel| answer_for(panel, &uri));
    respond(api, request, &answer, panel);
}

/// Gives the request its answer: a status, the headers of a served file and its bytes.
fn respond(api: &Api, request: Ptr, answer: &Answer, panel: Option<&Panel>) {
    let (status, reason) = match answer.status() {
        Some(status) if !matches!(answer, Answer::Pass) => status,
        // What the page may have from the network is not this server's to give.
        _ => (403, "Blocked"),
    };
    let (bytes, headers) = match (answer, panel) {
        (Answer::Serve { mime, bytes }, Some(panel)) => {
            (bytes.as_slice(), served_headers(panel, mime).to_vec())
        }
        _ => (&[][..], Vec::new()),
    };
    let reason = cstring(reason);
    // SAFETY: on the GTK thread, with a live request. The bytes are copied to memory that the
    // stream frees; the response takes the headers; what was made here is let go of after the
    // request, which holds its own references.
    unsafe {
        let buffer = (api.malloc)(bytes.len().max(1));
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), buffer.cast::<u8>(), bytes.len());
        let length = isize::try_from(bytes.len()).unwrap_or(isize::MAX);
        let stream = (api.memory_stream)(buffer, length, Some(api.free));
        let response = (api.response_new)(stream, i64::try_from(length).unwrap_or(i64::MAX));
        (api.response_status)(response, u32::from(status), reason.as_ptr());
        if !headers.is_empty() {
            let list = (api.headers_new)(1);
            for (name, value) in &headers {
                (api.headers_append)(list, cstring(name).as_ptr(), cstring(value).as_ptr());
            }
            (api.response_headers)(response, list);
        }
        (api.request_finish)(request, response);
        (api.object_unref)(response);
        (api.object_unref)(stream);
    }
}

/// Closes the page: takes it out of the registry and destroys its widgets, which lets go of what
/// the signals hold.
pub(super) fn close(api: &Api, page: &Arc<Page>) {
    let widgets = page
        .widgets
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .take();
    if let Some(widgets) = widgets {
        PAGES.with(|pages| pages.borrow_mut().remove(&(widgets.view as usize)));
        // SAFETY: the window is ours and alive; destroying it destroys the web view in it.
        unsafe { (api.widget_destroy)(widgets.window) };
    }
}

/// The libraries, which a signal's callback reaches since it has no way to be handed them: they are
/// loaded once and never closed.
pub(super) fn api() -> &'static Api {
    super::runtime::api().expect("a signal comes from a page, and a page needs the libraries")
}
