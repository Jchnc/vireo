//! The web view on Microsoft `WebView2`.
//!
//! The page lives in a child window of the interface's window. That window,
//! the host, is ours: moving, hiding and cutting it follows the interface
//! without `WebView2` knowing, and the web view's own windows sit inside it.
//! Everything here runs on the interface's thread, where `WebView2` reports
//! back through the message loop the interface already runs.
//!
//! This is the one place that calls the operating system through `unsafe`;
//! each block says what it relies on.

// The calls hand the system pointers to local variables for it to fill in.
#![allow(unsafe_code, clippy::borrow_as_ptr)]

use std::cell::RefCell;
use std::path::Path;
use std::rc::{Rc, Weak};
use std::sync::Once;
use std::time::{Duration, Instant};

use futures::channel::mpsc::UnboundedSender;
use webview2_com::Microsoft::Web::WebView2::Win32::{
    COREWEBVIEW2_CAPTURE_PREVIEW_IMAGE_FORMAT_JPEG, COREWEBVIEW2_COLOR,
    COREWEBVIEW2_FAVICON_IMAGE_FORMAT_PNG, COREWEBVIEW2_KEY_EVENT_KIND,
    COREWEBVIEW2_KEY_EVENT_KIND_KEY_DOWN, COREWEBVIEW2_KEY_EVENT_KIND_SYSTEM_KEY_DOWN,
    COREWEBVIEW2_MOVE_FOCUS_REASON_PROGRAMMATIC, COREWEBVIEW2_PERMISSION_STATE_DENY,
    COREWEBVIEW2_PREFERRED_COLOR_SCHEME_DARK, COREWEBVIEW2_PREFERRED_COLOR_SCHEME_LIGHT,
    CreateCoreWebView2EnvironmentWithOptions, ICoreWebView2, ICoreWebView2_13, ICoreWebView2_15,
    ICoreWebView2_18, ICoreWebView2Controller, ICoreWebView2Controller2, ICoreWebView2Controller3,
    ICoreWebView2Controller4, ICoreWebView2Environment, ICoreWebView2EnvironmentOptions,
    ICoreWebView2Settings2, ICoreWebView2Settings4, ICoreWebView2Settings6,
};
use webview2_com::{
    AcceleratorKeyPressedEventHandler, CallDevToolsProtocolMethodCompletedHandler,
    CapturePreviewCompletedHandler, CreateCoreWebView2ControllerCompletedHandler,
    CreateCoreWebView2EnvironmentCompletedHandler, DocumentTitleChangedEventHandler,
    FaviconChangedEventHandler, FocusChangedEventHandler, GetFaviconCompletedHandler,
    HistoryChangedEventHandler, LaunchingExternalUriSchemeEventHandler,
    NavigationCompletedEventHandler, NavigationStartingEventHandler,
    NewWindowRequestedEventHandler, PermissionRequestedEventHandler, ProcessFailedEventHandler,
    SourceChangedEventHandler, WindowCloseRequestedEventHandler, ZoomFactorChangedEventHandler,
    take_pwstr,
};
use windows::Win32::Foundation::{
    ERROR_FILE_NOT_FOUND, HGLOBAL, HWND, LPARAM, LRESULT, RECT, WPARAM,
};
use windows::Win32::Graphics::Gdi::{
    CombineRgn, CreateRectRgn, DeleteObject, HGDIOBJ, RGN_DIFF, SetWindowRgn,
};
use windows::Win32::System::Com::StructuredStorage::CreateStreamOnHGlobal;
use windows::Win32::System::Com::{IStream, STATFLAG_NONAME, STATSTG, STREAM_SEEK_SET};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::{GetFocus, GetKeyState, SetFocus};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, HMENU, IsChild, RegisterClassW, SW_HIDE,
    SW_SHOWNA, SWP_NOACTIVATE, SWP_NOZORDER, SetWindowPos, ShowWindow, WINDOW_EX_STYLE, WNDCLASSW,
    WS_CHILD, WS_CLIPCHILDREN, WS_CLIPSIBLINGS,
};
use windows::core::{BOOL, HSTRING, Interface as _, PCWSTR, PWSTR, w};

use super::{Chord, Chords, Emulation, Event, Failure, Hole, Layout, Options, Rect};

/// The least the web view draws a page at, in device pixels to a CSS pixel.
const MIN_SCALE: f64 = 0.5;

/// The longest a page is left at the size it has while it is resized: every change of size
/// makes it lay out again, so a drag that moves the pointer a hundred times a second sets
/// the size a few dozen times.
const RESIZE_INTERVAL: Duration = Duration::from_millis(30);

/// The schemes a page may be taken to. `edge:` and its relatives would open
/// the browser's own pages, which can change the profile.
const NAVIGABLE: &[&str] = &[
    "http",
    "https",
    "file",
    "about",
    "data",
    "blob",
    "view-source",
];

/// What was asked of the web view, kept until it can be done and, for
/// what is already done, to know what changed.
#[derive(Default)]
struct State {
    controller: Option<ICoreWebView2Controller>,
    webview: Option<ICoreWebView2>,
    parent: HWND,
    host: HWND,
    /// Where the page is, as it was last put there.
    layout: Option<Layout>,
    /// When the page was last given a size of its own.
    resized_at: Option<Instant>,
    /// What the host window was last cut to, with the size it was cut for.
    cut: (Vec<Hole>, (i32, i32)),
    /// The rasterization scale and the zoom factor last handed over.
    scale: f64,
    zoom_factor: f64,
    /// How much the user zoomed the page with the keyboard or the wheel; the web view's zoom
    /// factor is this times what a shrunk frame needs.
    user_zoom: f64,
    /// What the web view's zoom makes up for the density it cannot draw at.
    fit_zoom: f64,
    /// The width, height and density (see [`scale_key`]) the page's screen was last overridden
    /// to, and whether it is mobile.
    metrics: Option<(u32, u32, u32, bool)>,
    /// Whether the page was last made to look like it has touch, and with which user agent, to
    /// know when it must load again to notice.
    emulated: (bool, Option<String>),
    /// An address to open as soon as there is a web view.
    pending: Option<String>,
    emulation: Option<Emulation>,
    /// The user agent the web view has when nothing is emulated.
    own_user_agent: Option<String>,
    dark: bool,
    background: [u8; 3],
    chords: Chords,
    /// Whether the controller was closed, after which nothing is done.
    closed: bool,
}

struct Shared {
    events: UnboundedSender<Event>,
    state: RefCell<State>,
}

impl Shared {
    fn send(&self, event: Event) {
        let _ = self.events.unbounded_send(event);
    }
}

/// A web view in a child window.
pub struct WebView {
    shared: Rc<Shared>,
}

impl std::fmt::Debug for WebView {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WebView").finish_non_exhaustive()
    }
}

impl WebView {
    /// Whether this platform can show web pages at all.
    pub const AVAILABLE: bool = true;

    /// Starts a web view in a child window of `options.parent`.
    ///
    /// It is ready once [`Event::Ready`] arrives, which is some moments
    /// later: until then commands wait. When there is no web view to be had,
    /// [`Event::Failed`] arrives instead.
    pub fn create(options: &Options, events: UnboundedSender<Event>) -> Self {
        let parent = hwnd(options.parent);
        let shared = Rc::new(Shared {
            events,
            state: RefCell::new(State {
                parent,
                dark: options.dark,
                background: options.background,
                pending: options.url.clone(),
                user_zoom: 1.0,
                fit_zoom: 1.0,
                ..State::default()
            }),
        });
        match create_host(parent) {
            Ok(host) => {
                shared.state.borrow_mut().host = host;
                start(&shared, &options.profile);
            }
            Err(err) => shared.send(Event::Failed(Failure::Other(err.message()))),
        }
        Self { shared }
    }

    /// Opens `url`.
    pub fn navigate(&self, url: &str) {
        let mut state = self.shared.state.borrow_mut();
        let Some(webview) = state.webview.clone() else {
            state.pending = Some(url.to_owned());
            return;
        };
        drop(state);
        // SAFETY: `webview` is a live COM interface used on its own thread;
        // the string outlives the call.
        if let Err(err) = unsafe { webview.Navigate(&HSTRING::from(url)) } {
            tracing::warn!("web view: cannot open {url}: {err}");
        }
    }

    /// Loads the page again.
    pub fn reload(&self) {
        // SAFETY: as in `navigate`.
        self.with_webview(|webview| unsafe { webview.Reload() });
    }

    /// Stops loading the page.
    pub fn stop(&self) {
        // SAFETY: as in `navigate`.
        self.with_webview(|webview| unsafe { webview.Stop() });
    }

    /// Goes to the page before this one.
    pub fn go_back(&self) {
        // SAFETY: as in `navigate`.
        self.with_webview(|webview| unsafe { webview.GoBack() });
    }

    /// Goes to the page after this one.
    pub fn go_forward(&self) {
        // SAFETY: as in `navigate`.
        self.with_webview(|webview| unsafe { webview.GoForward() });
    }

    /// Opens the developer tools in a window of their own.
    pub fn open_devtools(&self) {
        // SAFETY: as in `navigate`.
        self.with_webview(|webview| unsafe { webview.OpenDevToolsWindow() });
    }

    fn with_webview(&self, run: impl FnOnce(&ICoreWebView2) -> windows::core::Result<()>) {
        let webview = self.shared.state.borrow().webview.clone();
        if let Some(webview) = webview
            && let Err(err) = run(&webview)
        {
            tracing::warn!("web view: {err}");
        }
    }

    /// Puts the page where `layout` says and cuts away what it covers.
    ///
    /// A page that is moved follows at once, but one that is resized lays itself out again each
    /// time, so a resize that follows another too soon is left undone and the answer is how
    /// long to wait before asking again.
    pub fn set_layout(&self, layout: &Layout) -> Option<Duration> {
        let mut state = self.shared.state.borrow_mut();
        let Some(now) = state.layout.as_ref() else {
            state.layout = Some(layout.clone());
            state.apply_layout();
            return None;
        };
        if now == layout {
            return None;
        }
        let resizing = (now.bounds.width, now.bounds.height, now.zoom, now.viewport)
            != (
                layout.bounds.width,
                layout.bounds.height,
                layout.zoom,
                layout.viewport,
            );
        if resizing {
            if let Some(wait) = state
                .resized_at
                .and_then(|at| RESIZE_INTERVAL.checked_sub(at.elapsed()))
            {
                return Some(wait);
            }
            state.resized_at = Some(Instant::now());
        }
        state.layout = Some(layout.clone());
        state.apply_layout();
        None
    }

    /// Asks for a picture of the page as it is now, which arrives as [`Event::Snapshot`].
    pub fn capture(&self) {
        let webview = self.shared.state.borrow().webview.clone();
        let shared = Rc::clone(&self.shared);
        let Some(webview) = webview else {
            shared.send(Event::Snapshot(None));
            return;
        };
        // SAFETY: a live web view used on its own thread; the stream is kept alive by the
        // handler until the picture is in it.
        let started = unsafe {
            CreateStreamOnHGlobal(HGLOBAL::default(), true).and_then(|stream| {
                let held = stream.clone();
                let sent = Rc::clone(&shared);
                let done = CapturePreviewCompletedHandler::create(Box::new(move |result| {
                    let picture = result.ok().and_then(|()| read_stream(&held));
                    sent.send(Event::Snapshot(picture));
                    Ok(())
                }));
                webview.CapturePreview(
                    COREWEBVIEW2_CAPTURE_PREVIEW_IMAGE_FORMAT_JPEG,
                    &stream,
                    &done,
                )
            })
        };
        if let Err(err) = started {
            tracing::warn!("web view: cannot take a picture of the page: {err}");
            shared.send(Event::Snapshot(None));
        }
    }

    /// Takes the page out of sight, where it was last placed.
    pub fn hide(&self) {
        let mut state = self.shared.state.borrow_mut();
        if let Some(layout) = &mut state.layout
            && layout.visible
        {
            layout.visible = false;
            state.apply_layout();
        }
    }

    /// Gives the keyboard to the page.
    pub fn focus(&self) {
        let controller = self.shared.state.borrow().controller.clone();
        if let Some(controller) = controller {
            // SAFETY: a live controller used on its own thread.
            let _ = unsafe { controller.MoveFocus(COREWEBVIEW2_MOVE_FOCUS_REASON_PROGRAMMATIC) };
        }
    }

    /// Takes the keyboard back for the interface, if the page has it.
    pub fn release_focus(&self) {
        let state = self.shared.state.borrow();
        if state.host.is_invalid() || state.parent.is_invalid() {
            return;
        }
        // SAFETY: both windows are ours or the interface's and still exist
        // while this view does; focus queries and changes are valid on them.
        unsafe {
            let focused = GetFocus();
            if focused == state.host || IsChild(state.host, focused).as_bool() {
                let _ = SetFocus(Some(state.parent));
            }
        }
    }

    /// Makes the page believe it runs on another kind of device, or on this
    /// one again.
    pub fn emulate(&self, emulation: Option<Emulation>) {
        let mut state = self.shared.state.borrow_mut();
        state.emulation = emulation;
        state.apply_emulation();
    }

    /// Tells pages whether the interface is dark.
    pub fn set_dark(&self, dark: bool) {
        let mut state = self.shared.state.borrow_mut();
        state.dark = dark;
        state.apply_color_scheme();
    }

    /// Sets the color a page shows before it has drawn anything.
    pub fn set_background(&self, background: [u8; 3]) {
        let mut state = self.shared.state.borrow_mut();
        state.background = background;
        state.apply_background();
    }

    /// Sets the keys that belong to the interface.
    pub fn set_chords(&self, chords: Chords) {
        self.shared.state.borrow_mut().chords = chords;
    }
}

impl Drop for WebView {
    fn drop(&mut self) {
        let mut state = self.shared.state.borrow_mut();
        state.closed = true;
        // SAFETY: the controller and the host are ours; closing the
        // controller first lets the web view's own windows go before the
        // host that holds them.
        unsafe {
            if let Some(controller) = state.controller.take() {
                let _ = controller.Close();
            }
            state.webview = None;
            if !state.host.is_invalid() {
                let _ = DestroyWindow(state.host);
            }
        }
    }
}

impl State {
    fn ready(&self) -> bool {
        self.controller.is_some() && !self.closed
    }

    /// Moves and cuts the host window, and sizes the page to it.
    fn apply_layout(&mut self) {
        let (Some(layout), true) = (self.layout.clone(), !self.host.is_invalid()) else {
            return;
        };
        let bounds = layout.bounds;
        let (width, height) = (bounds.width.max(1), bounds.height.max(1));
        // SAFETY: `host` is our live window; the controller, when there is
        // one, is used on its own thread.
        unsafe {
            let _ = SetWindowPos(
                self.host,
                None,
                bounds.x,
                bounds.y,
                width,
                height,
                SWP_NOACTIVATE | SWP_NOZORDER,
            );
            let _ = ShowWindow(self.host, if layout.visible { SW_SHOWNA } else { SW_HIDE });
        }
        if layout.visible {
            self.cut_host(&layout, (width, height));
        }
        if !self.ready() {
            return;
        }
        let Some(controller) = self.controller.clone() else {
            return;
        };
        let mut changed_scale = false;
        // SAFETY: as above.
        unsafe {
            let _ = controller.SetIsVisible(layout.visible);
            // The web view does not draw at less than half a pixel to a CSS pixel; what a page
            // shrunk further needs is made up with its zoom, on top of the user's own.
            let wanted = layout.dpi * layout.zoom;
            let (scale, fit) = if wanted < MIN_SCALE {
                (MIN_SCALE, wanted / MIN_SCALE)
            } else {
                (wanted, 1.0)
            };
            self.fit_zoom = fit;
            if (scale - self.scale).abs() > f64::EPSILON
                && let Ok(controller) = controller.cast::<ICoreWebView2Controller3>()
            {
                let _ = controller.SetShouldDetectMonitorScaleChanges(false);
                let _ = controller.SetRasterizationScale(scale);
                self.scale = scale;
                // The page's density and size were worked out with the old scale.
                changed_scale = true;
            }
            let factor = self.user_zoom * fit;
            if (factor - self.zoom_factor).abs() > f64::EPSILON {
                let _ = controller.SetZoomFactor(factor);
                self.zoom_factor = factor;
            }
            // The scale comes first, so that the new size is laid out with it.
            let _ = controller.SetBounds(RECT {
                left: 0,
                top: 0,
                right: width,
                bottom: height,
            });
            let _ = controller.NotifyParentWindowPositionChanged();
        }
        if changed_scale {
            self.metrics = None;
        }
        self.apply_metrics();
    }

    /// Cuts the holes out of the host window, when they changed.
    fn cut_host(&mut self, layout: &Layout, size: (i32, i32)) {
        let origin = layout.bounds;
        let holes: Vec<Hole> = layout
            .holes
            .iter()
            .filter_map(|hole| {
                let (end_x, end_y) = hole.rect.end();
                let rect = Rect {
                    x: (hole.rect.x - origin.x).max(0),
                    y: (hole.rect.y - origin.y).max(0),
                    width: 0,
                    height: 0,
                };
                let (right, bottom) = (
                    (end_x - origin.x).min(size.0),
                    (end_y - origin.y).min(size.1),
                );
                (right > rect.x && bottom > rect.y).then_some(Hole {
                    rect: Rect {
                        width: right - rect.x,
                        height: bottom - rect.y,
                        ..rect
                    },
                })
            })
            .collect();
        if self.cut == (holes.clone(), size) {
            return;
        }
        // SAFETY: `host` is our live window. A region handed to
        // `SetWindowRgn` belongs to the system afterwards; the parts that
        // were only combined into it are ours to delete.
        unsafe {
            if holes.is_empty() {
                let _ = SetWindowRgn(self.host, None, true);
            } else {
                let whole = CreateRectRgn(0, 0, size.0, size.1);
                for hole in &holes {
                    let part = CreateRectRgn(
                        hole.rect.x,
                        hole.rect.y,
                        hole.rect.x + hole.rect.width,
                        hole.rect.y + hole.rect.height,
                    );
                    CombineRgn(Some(whole), Some(whole), Some(part), RGN_DIFF);
                    let _ = DeleteObject(HGDIOBJ(part.0));
                }
                SetWindowRgn(self.host, Some(whole), true);
            }
        }
        self.cut = (holes, size);
    }

    fn apply_background(&self) {
        let Some(controller) = &self.controller else {
            return;
        };
        let [red, green, blue] = self.background;
        // SAFETY: a live controller used on its own thread.
        unsafe {
            if let Ok(controller) = controller.cast::<ICoreWebView2Controller2>() {
                let _ = controller.SetDefaultBackgroundColor(COREWEBVIEW2_COLOR {
                    A: 255,
                    R: red,
                    G: green,
                    B: blue,
                });
            }
        }
    }

    fn apply_color_scheme(&self) {
        let Some(webview) = &self.webview else {
            return;
        };
        let scheme = if self.dark {
            COREWEBVIEW2_PREFERRED_COLOR_SCHEME_DARK
        } else {
            COREWEBVIEW2_PREFERRED_COLOR_SCHEME_LIGHT
        };
        // SAFETY: a live web view used on its own thread.
        unsafe {
            if let Ok(webview) = webview.cast::<ICoreWebView2_13>()
                && let Ok(profile) = webview.Profile()
            {
                let _ = profile.SetPreferredColorScheme(scheme);
            }
        }
    }

    /// Makes the page look like the device it is to be, and loads it again if what it learns of
    /// the device only shows on a load: the user agent, and whether there is touch.
    fn apply_emulation(&mut self) {
        let Some(webview) = self.webview.clone() else {
            return;
        };
        let touch = self.emulation.as_ref().is_some_and(|e| e.touch);
        let agent = self
            .emulation
            .as_ref()
            .and_then(|e| e.user_agent.clone())
            .or_else(|| self.own_user_agent.clone());
        // SAFETY: a live web view used on its own thread.
        unsafe {
            if let Ok(settings) = webview
                .Settings()
                .and_then(|s| s.cast::<ICoreWebView2Settings2>())
                && let Some(agent) = &agent
            {
                let _ = settings.SetUserAgent(&HSTRING::from(agent.as_str()));
            }
        }
        protocol(
            &webview,
            "Emulation.setTouchEmulationEnabled",
            &format!(r#"{{"enabled":{touch},"maxTouchPoints":5}}"#),
        );
        protocol(
            &webview,
            "Emulation.setEmitTouchEventsForMouse",
            &format!(r#"{{"enabled":{touch},"configuration":"mobile"}}"#),
        );
        self.metrics = None;
        self.apply_metrics();
        let now = (touch, agent);
        if now != self.emulated {
            self.emulated = now;
            // A page tests for touch and reads its user agent as it loads, so it is
            // loaded again, if there is a page to load.
            // SAFETY: as above.
            let source = text_of(|out| unsafe { webview.Source(out) });
            if source.is_some_and(|source| !source.is_empty() && source != "about:blank") {
                // SAFETY: as above.
                let _ = unsafe { webview.Reload() };
            }
        }
    }

    /// Overrides the screen the page sees: its size, which is the frame's, and its density.
    /// That is only done while the page is shown at its size, since a shrunk page keeps the scale
    /// it is drawn at; the emulated view would not follow it as it is resized.
    fn apply_metrics(&mut self) {
        let Some(webview) = self.webview.clone() else {
            return;
        };
        let touch = self.emulation.as_ref().is_some_and(|e| e.touch);
        let wanted = self
            .emulation
            .as_ref()
            .and_then(|emulation| emulation.scale)
            .zip(self.layout.as_ref())
            .filter(|(_, layout)| layout.zoom > 0.999)
            .and_then(|(scale, layout)| {
                layout
                    .viewport
                    .map(|(width, height)| (width, height, scale_key(scale), touch))
            });
        if wanted == self.metrics {
            return;
        }
        match wanted {
            Some((width, height, key, mobile)) => protocol(
                &webview,
                "Emulation.setDeviceMetricsOverride",
                &format!(
                    r#"{{"width":{width},"height":{height},"deviceScaleFactor":{},"mobile":{mobile},"dontSetVisibleSize":true}}"#,
                    unscale_key(key)
                ),
            ),
            None => protocol(&webview, "Emulation.clearDeviceMetricsOverride", "{}"),
        }
        self.metrics = wanted;
    }

    /// Takes in a zoom that was not ours: the user's, with Ctrl and the wheel or the keys.
    fn follow_zoom(&mut self, factor: f64) {
        if (factor - self.zoom_factor).abs() > 1e-6 && self.fit_zoom > 0.0 {
            self.user_zoom = factor / self.fit_zoom;
            self.zoom_factor = factor;
        }
    }
}

/// A density as a whole number, thousandths of a pixel, to compare it by.
fn scale_key(scale: f64) -> u32 {
    // Densities are small and positive, so the cast cannot overflow or lose a sign.
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let key = (scale.clamp(0.0, 100.0) * 1000.0).round() as u32;
    key
}

/// The density a [`scale_key`] stands for.
fn unscale_key(key: u32) -> f64 {
    f64::from(key) / 1000.0
}

/// Sends a `DevTools` protocol command to the page and ignores the answer.
fn protocol(webview: &ICoreWebView2, method: &str, parameters: &str) {
    let done = CallDevToolsProtocolMethodCompletedHandler::create(Box::new(|_, _| Ok(())));
    // SAFETY: a live web view used on its own thread; the strings are
    // copied by the call.
    let _ = unsafe {
        webview.CallDevToolsProtocolMethod(
            &HSTRING::from(method),
            &HSTRING::from(parameters),
            &done,
        )
    };
}

fn hwnd(raw: isize) -> HWND {
    HWND(raw as *mut std::ffi::c_void)
}

/// The host window has nothing to say about messages: the system's own
/// handling is all it needs.
unsafe extern "system" fn host_proc(
    window: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    // SAFETY: the arguments are the ones the system passed in.
    unsafe { DefWindowProcW(window, message, wparam, lparam) }
}

/// Creates the child window that holds the web view.
fn create_host(parent: HWND) -> windows::core::Result<HWND> {
    static REGISTER: Once = Once::new();
    let class = w!("VireoWebHost");
    // SAFETY: the class and window are created with valid arguments, and the
    // window procedure is the system's default one.
    unsafe {
        let instance = GetModuleHandleW(None)?;
        REGISTER.call_once(|| {
            let class = WNDCLASSW {
                lpfnWndProc: Some(host_proc),
                hInstance: instance.into(),
                lpszClassName: class,
                ..WNDCLASSW::default()
            };
            RegisterClassW(&class);
        });
        CreateWindowExW(
            WINDOW_EX_STYLE(0),
            class,
            w!(""),
            WS_CHILD | WS_CLIPCHILDREN | WS_CLIPSIBLINGS,
            0,
            0,
            1,
            1,
            Some(parent),
            Some(HMENU::default()),
            Some(instance.into()),
            None,
        )
    }
}

/// Asks for the environment, which is the profile folder and the browser
/// process behind it; the rest follows in its callback.
fn start(shared: &Rc<Shared>, profile: &Path) {
    let weak = Rc::downgrade(shared);
    let handler = CreateCoreWebView2EnvironmentCompletedHandler::create(Box::new(
        move |result, environment| {
            let Some(shared) = weak.upgrade() else {
                return Ok(());
            };
            match (result, environment) {
                (Ok(()), Some(environment)) => create_controller(&shared, &environment),
                (Err(err), _) => fail(&shared, &err),
                (Ok(()), None) => fail(&shared, &windows::core::Error::empty()),
            }
            Ok(())
        },
    ));
    let _ = std::fs::create_dir_all(profile);
    // SAFETY: the strings live through the call; the handler is kept alive
    // by the system until it has been invoked.
    let started = unsafe {
        CreateCoreWebView2EnvironmentWithOptions(
            PCWSTR::null(),
            &HSTRING::from(profile.as_os_str()),
            None::<&ICoreWebView2EnvironmentOptions>,
            &handler,
        )
    };
    if let Err(err) = started {
        fail(shared, &err);
    }
}

fn fail(shared: &Shared, err: &windows::core::Error) {
    let missing = err.code() == ERROR_FILE_NOT_FOUND.to_hresult();
    shared.send(Event::Failed(if missing {
        Failure::RuntimeMissing
    } else {
        Failure::Other(err.message())
    }));
}

fn create_controller(shared: &Rc<Shared>, environment: &ICoreWebView2Environment) {
    let weak = Rc::downgrade(shared);
    let handler = CreateCoreWebView2ControllerCompletedHandler::create(Box::new(
        move |result, controller| {
            let Some(shared) = weak.upgrade() else {
                return Ok(());
            };
            match (result, controller) {
                (Ok(()), Some(controller)) => {
                    if let Err(err) = configure(&shared, &controller) {
                        fail(&shared, &err);
                    }
                }
                (Err(err), _) => fail(&shared, &err),
                (Ok(()), None) => fail(&shared, &windows::core::Error::empty()),
            }
            Ok(())
        },
    ));
    let host = shared.state.borrow().host;
    // SAFETY: the host window exists until the web view is dropped, which
    // also drops the pending handler's owner.
    if let Err(err) = unsafe { environment.CreateCoreWebView2Controller(host, &handler) } {
        fail(shared, &err);
    }
}

/// Locks the page down, listens to it and carries out what was asked while
/// it started.
fn configure(
    shared: &Rc<Shared>,
    controller: &ICoreWebView2Controller,
) -> windows::core::Result<()> {
    // SAFETY: every interface here belongs to the controller just created
    // and is used on this thread, as are the handlers it is given.
    unsafe {
        let webview = controller.CoreWebView2()?;
        let settings = webview.Settings()?;
        // A page gets nothing of Vireo: no objects of the host, no messages
        // to it, none of the conveniences that keep what the user types.
        settings.SetAreHostObjectsAllowed(false)?;
        settings.SetIsWebMessageEnabled(false)?;
        settings.SetIsStatusBarEnabled(false)?;
        if let Ok(settings) = settings.cast::<ICoreWebView2Settings6>() {
            let _ = settings.SetIsSwipeNavigationEnabled(false);
        }
        if let Ok(settings) = settings.cast::<ICoreWebView2Settings2>() {
            let mut agent = PWSTR::null();
            if settings.UserAgent(&mut agent).is_ok() {
                shared.state.borrow_mut().own_user_agent = Some(take_pwstr(agent));
            }
        }
        if let Ok(settings) = settings.cast::<ICoreWebView2Settings4>() {
            let _ = settings.SetIsPasswordAutosaveEnabled(false);
            let _ = settings.SetIsGeneralAutofillEnabled(false);
        }
        // Files dropped on the page would open in it; they are for the editor.
        if let Ok(controller) = controller.cast::<ICoreWebView2Controller4>() {
            let _ = controller.SetAllowExternalDrop(false);
        }
        listen_to_page(shared, &webview)?;
        listen_to_controller(shared, controller)?;
        let mut state = shared.state.borrow_mut();
        state.controller = Some(controller.clone());
        state.webview = Some(webview.clone());
        state.apply_color_scheme();
        state.apply_background();
        state.apply_emulation();
        state.scale = 0.0;
        state.zoom_factor = 1.0;
        state.apply_layout();
        let pending = state.pending.take();
        drop(state);
        shared.send(Event::Ready);
        if let Some(url) = pending {
            webview.Navigate(&HSTRING::from(url))?;
        }
    }
    Ok(())
}

/// A handler that holds the shared state weakly, so that the web view and
/// its handlers do not keep each other alive.
fn weak_of(shared: &Rc<Shared>) -> Weak<Shared> {
    Rc::downgrade(shared)
}

/// The text a call hands back through a `PWSTR` out parameter.
fn text_of(read: impl FnOnce(&mut PWSTR) -> windows::core::Result<()>) -> Option<String> {
    let mut text = PWSTR::null();
    read(&mut text).ok()?;
    Some(take_pwstr(text))
}

fn listen_to_page(shared: &Rc<Shared>, webview: &ICoreWebView2) -> windows::core::Result<()> {
    listen_to_navigation(shared, webview)?;
    lock_down(webview)?;
    listen_to_life(shared, webview)
}

/// Follows where the page is and what it is called.
fn listen_to_navigation(shared: &Rc<Shared>, webview: &ICoreWebView2) -> windows::core::Result<()> {
    let mut token = Default::default();
    // SAFETY: handlers are COM objects owned by the web view from here on;
    // each closure runs on this thread and only reads what it is handed.
    unsafe {
        let weak = weak_of(shared);
        webview.add_SourceChanged(
            &SourceChangedEventHandler::create(Box::new(move |webview, _| {
                if let (Some(shared), Some(webview)) = (weak.upgrade(), webview)
                    && let Some(url) = text_of(|out| webview.Source(out))
                {
                    shared.send(Event::Url(url));
                }
                Ok(())
            })),
            &mut token,
        )?;

        let weak = weak_of(shared);
        webview.add_DocumentTitleChanged(
            &DocumentTitleChangedEventHandler::create(Box::new(move |webview, _| {
                if let (Some(shared), Some(webview)) = (weak.upgrade(), webview)
                    && let Some(title) = text_of(|out| webview.DocumentTitle(out))
                {
                    shared.send(Event::Title(title));
                }
                Ok(())
            })),
            &mut token,
        )?;

        let weak = weak_of(shared);
        webview.add_NavigationStarting(
            &NavigationStartingEventHandler::create(Box::new(move |_, args| {
                let (Some(shared), Some(args)) = (weak.upgrade(), args) else {
                    return Ok(());
                };
                let uri = text_of(|out| args.Uri(out)).unwrap_or_default();
                if navigable(&uri) {
                    shared.send(Event::Loading(true));
                } else {
                    args.SetCancel(true)?;
                    shared.send(Event::Blocked(uri));
                }
                Ok(())
            })),
            &mut token,
        )?;

        let weak = weak_of(shared);
        webview.add_NavigationCompleted(
            &NavigationCompletedEventHandler::create(Box::new(move |webview, _| {
                if let Some(shared) = weak.upgrade() {
                    shared.send(Event::Loading(false));
                    if let Some(webview) = webview {
                        send_history(&shared, &webview);
                    }
                }
                Ok(())
            })),
            &mut token,
        )?;

        let weak = weak_of(shared);
        webview.add_HistoryChanged(
            &HistoryChangedEventHandler::create(Box::new(move |webview, _| {
                if let (Some(shared), Some(webview)) = (weak.upgrade(), webview) {
                    send_history(&shared, &webview);
                }
                Ok(())
            })),
            &mut token,
        )?;

        let weak = weak_of(shared);
        webview.add_NewWindowRequested(
            &NewWindowRequestedEventHandler::create(Box::new(move |_, args| {
                if let (Some(shared), Some(args)) = (weak.upgrade(), args) {
                    args.SetHandled(true)?;
                    if let Some(uri) = text_of(|out| args.Uri(out)) {
                        shared.send(Event::NewWindow(uri));
                    }
                }
                Ok(())
            })),
            &mut token,
        )?;

        Ok(())
    }
}

/// Refuses what a page may not do.
fn lock_down(webview: &ICoreWebView2) -> windows::core::Result<()> {
    let mut token = Default::default();
    // SAFETY: as in `listen_to_navigation`.
    unsafe {
        // A page gets no access to the camera, the microphone, the
        // location or anything else that asks.
        webview.add_PermissionRequested(
            &PermissionRequestedEventHandler::create(Box::new(|_, args| {
                if let Some(args) = args {
                    args.SetState(COREWEBVIEW2_PERMISSION_STATE_DENY)?;
                }
                Ok(())
            })),
            &mut token,
        )?;

        // Nor may it start another program.
        if let Ok(webview) = webview.cast::<ICoreWebView2_18>() {
            webview.add_LaunchingExternalUriScheme(
                &LaunchingExternalUriSchemeEventHandler::create(Box::new(|_, args| {
                    if let Some(args) = args {
                        args.SetCancel(true)?;
                    }
                    Ok(())
                })),
                &mut token,
            )?;
        }

        Ok(())
    }
}

/// Follows the page's life: closing itself, crashing, and its icon.
fn listen_to_life(shared: &Rc<Shared>, webview: &ICoreWebView2) -> windows::core::Result<()> {
    let mut token = Default::default();
    // SAFETY: as in `listen_to_navigation`.
    unsafe {
        let weak = weak_of(shared);
        webview.add_WindowCloseRequested(
            &WindowCloseRequestedEventHandler::create(Box::new(move |_, _| {
                if let Some(shared) = weak.upgrade() {
                    shared.send(Event::CloseRequested);
                }
                Ok(())
            })),
            &mut token,
        )?;

        let weak = weak_of(shared);
        webview.add_ProcessFailed(
            &ProcessFailedEventHandler::create(Box::new(move |_, _| {
                if let Some(shared) = weak.upgrade() {
                    shared.send(Event::Crashed);
                }
                Ok(())
            })),
            &mut token,
        )?;

        if let Ok(webview) = webview.cast::<ICoreWebView2_15>() {
            let weak = weak_of(shared);
            let favicon_webview = webview.clone();
            webview.add_FaviconChanged(
                &FaviconChangedEventHandler::create(Box::new(move |_, _| {
                    if let Some(shared) = weak.upgrade() {
                        request_favicon(shared, &favicon_webview);
                    }
                    Ok(())
                })),
                &mut token,
            )?;
        }
    }
    Ok(())
}

fn listen_to_controller(
    shared: &Rc<Shared>,
    controller: &ICoreWebView2Controller,
) -> windows::core::Result<()> {
    let mut token = Default::default();
    // SAFETY: as in `listen_to_page`.
    unsafe {
        let weak = weak_of(shared);
        controller.add_AcceleratorKeyPressed(
            &AcceleratorKeyPressedEventHandler::create(Box::new(move |_, args| {
                let (Some(shared), Some(args)) = (weak.upgrade(), args) else {
                    return Ok(());
                };
                let mut kind = COREWEBVIEW2_KEY_EVENT_KIND::default();
                args.KeyEventKind(&mut kind)?;
                if kind != COREWEBVIEW2_KEY_EVENT_KIND_KEY_DOWN
                    && kind != COREWEBVIEW2_KEY_EVENT_KIND_SYSTEM_KEY_DOWN
                {
                    return Ok(());
                }
                let mut key = 0;
                args.VirtualKey(&mut key)?;
                if let Some(chord) = chord_of(key, held(0x11), held(0x12), held(0x10))
                    && shared.state.borrow().chords.contains(&chord)
                {
                    args.SetHandled(true)?;
                    shared.send(Event::Chord(chord));
                }
                Ok(())
            })),
            &mut token,
        )?;

        // A zoom the user made is theirs to keep, whatever the frame's own needs are.
        let weak = weak_of(shared);
        controller.add_ZoomFactorChanged(
            &ZoomFactorChangedEventHandler::create(Box::new(move |controller, _| {
                if let (Some(shared), Some(controller)) = (weak.upgrade(), controller) {
                    let mut factor = 0.0;
                    // Our own change of the zoom can report itself while the state is in
                    // use for it, which is not the user's.
                    if controller.ZoomFactor(&mut factor).is_ok()
                        && let Ok(mut state) = shared.state.try_borrow_mut()
                    {
                        state.follow_zoom(factor);
                    }
                }
                Ok(())
            })),
            &mut token,
        )?;

        let weak = weak_of(shared);
        controller.add_GotFocus(
            &FocusChangedEventHandler::create(Box::new(move |_, _| {
                if let Some(shared) = weak.upgrade() {
                    shared.send(Event::Focus(true));
                }
                Ok(())
            })),
            &mut token,
        )?;
        let weak = weak_of(shared);
        controller.add_LostFocus(
            &FocusChangedEventHandler::create(Box::new(move |_, _| {
                if let Some(shared) = weak.upgrade() {
                    shared.send(Event::Focus(false));
                }
                Ok(())
            })),
            &mut token,
        )?;
    }
    Ok(())
}

fn send_history(shared: &Shared, webview: &ICoreWebView2) {
    let (mut back, mut forward) = (BOOL(0), BOOL(0));
    // SAFETY: a live web view used on its own thread.
    unsafe {
        let _ = webview.CanGoBack(&mut back);
        let _ = webview.CanGoForward(&mut forward);
    }
    shared.send(Event::History {
        can_go_back: back.as_bool(),
        can_go_forward: forward.as_bool(),
    });
}

/// Whether a navigation may go ahead. An address that does not parse is
/// left to the page's own error screen.
fn navigable(uri: &str) -> bool {
    uri.split_once(':')
        .is_none_or(|(scheme, _)| NAVIGABLE.iter().any(|ok| scheme.eq_ignore_ascii_case(ok)))
}

/// Reads the page's icon and sends it.
fn request_favicon(shared: Rc<Shared>, webview: &ICoreWebView2_15) {
    let handler = GetFaviconCompletedHandler::create(Box::new(move |result, stream| {
        let png = result
            .ok()
            .and(stream)
            .and_then(|stream| read_stream(&stream));
        shared.send(Event::Favicon(png));
        Ok(())
    }));
    // SAFETY: a live web view used on its own thread.
    let _ = unsafe { webview.GetFavicon(COREWEBVIEW2_FAVICON_IMAGE_FORMAT_PNG, &handler) };
}

/// Everything in a stream, or `None` when it is empty.
fn read_stream(stream: &IStream) -> Option<Vec<u8>> {
    // SAFETY: the stream is a live COM object; the buffer is as long as the
    // size it reported, and `Read` is told so.
    unsafe {
        stream.Seek(0, STREAM_SEEK_SET, None).ok()?;
        let mut info = STATSTG::default();
        stream.Stat(&mut info, STATFLAG_NONAME).ok()?;
        let len = usize::try_from(info.cbSize)
            .ok()
            .filter(|len| (1..=1 << 22).contains(len))?;
        let mut bytes = vec![0_u8; len];
        let mut read = 0_u32;
        let status = stream.Read(
            bytes.as_mut_ptr().cast(),
            u32::try_from(len).ok()?,
            Some(&mut read),
        );
        if status.is_err() {
            return None;
        }
        bytes.truncate(read as usize);
        (!bytes.is_empty()).then_some(bytes)
    }
}

/// Whether a modifier key is down.
fn held(virtual_key: i32) -> bool {
    // SAFETY: reading the state of a key has no preconditions.
    unsafe { GetKeyState(virtual_key) < 0 }
}

/// The chord of a key press, in the names the keymap uses; `None` for keys
/// that are only modifiers or have no name there.
fn chord_of(virtual_key: u32, ctrl: bool, alt: bool, shift: bool) -> Option<Chord> {
    let key = match virtual_key {
        0x08 => "backspace".to_owned(),
        0x09 => "tab".to_owned(),
        0x0d => "enter".to_owned(),
        0x1b => "escape".to_owned(),
        0x20 => "space".to_owned(),
        0x21 => "pageup".to_owned(),
        0x22 => "pagedown".to_owned(),
        0x23 => "end".to_owned(),
        0x24 => "home".to_owned(),
        0x25 => "left".to_owned(),
        0x26 => "up".to_owned(),
        0x27 => "right".to_owned(),
        0x28 => "down".to_owned(),
        0x2d => "insert".to_owned(),
        0x2e => "delete".to_owned(),
        digit @ 0x30..=0x39 => char::from(u8::try_from(digit).ok()?).to_string(),
        letter @ 0x41..=0x5a => char::from(u8::try_from(letter).ok()? + 32).to_string(),
        function @ 0x70..=0x87 => format!("f{}", function - 0x6f),
        0xba => ";".to_owned(),
        0xbb => "=".to_owned(),
        0xbc => ",".to_owned(),
        0xbd => "-".to_owned(),
        0xbe => ".".to_owned(),
        0xbf => "/".to_owned(),
        0xc0 => "`".to_owned(),
        0xdb => "[".to_owned(),
        0xdc => "\\".to_owned(),
        0xdd => "]".to_owned(),
        0xde => "'".to_owned(),
        _ => return None,
    };
    Some(Chord {
        key,
        ctrl,
        alt,
        shift,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_are_named_as_the_keymap_names_them() {
        let chord = |vk, ctrl, alt, shift| chord_of(vk, ctrl, alt, shift).expect("a named key");
        assert_eq!(chord(0x4c, true, false, false).key, "l");
        assert_eq!(chord(0x57, true, false, false).key, "w");
        assert_eq!(chord(0x70, false, false, false).key, "f1");
        assert_eq!(chord(0x74, false, false, false).key, "f5");
        assert_eq!(chord(0x35, true, false, false).key, "5");
        assert_eq!(chord(0xc0, true, false, false).key, "`");
        assert_eq!(chord(0x09, true, false, true).key, "tab");
        assert!(chord(0x09, true, false, true).shift);
        // Modifiers on their own are not chords.
        assert_eq!(chord_of(0x11, true, false, false), None);
        assert_eq!(chord_of(0x10, false, false, true), None);
    }

    #[test]
    fn only_the_pages_browsers_show_may_be_navigated_to() {
        for ok in [
            "https://a.dev/",
            "HTTP://a.dev",
            "file:///c:/a.html",
            "about:blank",
        ] {
            assert!(navigable(ok), "{ok}");
        }
        for blocked in [
            "edge://settings",
            "chrome://flags",
            "microsoft-edge:https://a.dev",
        ] {
            assert!(!navigable(blocked), "{blocked}");
        }
    }
}
