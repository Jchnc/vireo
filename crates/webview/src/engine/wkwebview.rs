//! The web view on `WKWebView`, for the window of a Mac.
//!
//! The page is a view that is a child of the interface's own: GPUI draws the window into one
//! `NSView`, and a `WKWebView` added to it sits above what GPUI drew, where the interface wants
//! the page. That view is moved, sized and masked to follow a rectangle of the interface, as
//! `WebView2`'s host window is on Windows. Everything here runs on the main thread, which is also
//! the interface's, and `WebKit` calls back on it.
//!
//! The pretend server of an extension's panel is a URL scheme of the web view's own
//! ([`PANEL_SCHEME`]), since `WebKit` does not let a program answer for `https`.
//!
//! This was written without a Mac to try it on: CI builds it, and the points where it relies on
//! how `AppKit` lays views and layers out are named where they are.

// The calls hand the system pointers and objects, which it keeps or fills in.
#![allow(unsafe_code)]

mod classes;

use std::cell::RefCell;
use std::path::Path;
use std::ptr;
use std::rc::{Rc, Weak};
use std::time::Duration;

use block2::RcBlock;
use futures::channel::mpsc::UnboundedSender;
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, ProtocolObject};
use objc2::{AnyThread, MainThreadMarker, MainThreadOnly, sel};
use objc2_app_kit::{
    NSAppearance, NSAppearanceCustomization, NSAppearanceNameAqua, NSAppearanceNameDarkAqua,
    NSBitmapImageFileType, NSBitmapImageRep, NSColor, NSImage, NSView,
};
use objc2_core_foundation::{CGPoint, CGRect, CGSize};
use objc2_core_graphics::CGMutablePath;
use objc2_foundation::{
    NSDictionary, NSError, NSKeyValueObservingOptions, NSNumber, NSObjectNSKeyValueCoding,
    NSObjectNSKeyValueObserverRegistration, NSObjectProtocol, NSOperatingSystemVersion, NSPoint,
    NSProcessInfo, NSRect, NSSize, NSString, NSURL, NSURLRequest, NSUUID, ns_string,
};
use objc2_quartz_core::CAShapeLayer;
use objc2_web_kit::{
    WKSnapshotConfiguration, WKUserContentController, WKUserScript, WKUserScriptInjectionTime,
    WKWebView, WKWebViewConfiguration, WKWebsiteDataStore,
};

use self::classes::{Delegate, PageView};
use super::cutout::{relative_holes, visible_rects};
use super::serve::{deliver_script, is_own_address, profile_uuid, uuid_text};
use super::{Chord, Chords, Emulation, Event, Failure, Hole, Layout, Options, PANEL_SCHEME, Panel};

/// What a page reports as it changes, which the delegate watches.
const WATCHED: [&str; 5] = ["URL", "title", "loading", "canGoBack", "canGoForward"];

/// What the web view and its delegate share: where events go, and the page's settings.
pub(super) struct Shared {
    events: UnboundedSender<Event>,
    /// Set for the panel of an extension.
    pub panel: Option<Panel>,
    /// What was made of the page; none when it could not be.
    state: RefCell<Option<State>>,
}

impl Shared {
    pub(super) fn send(&self, event: Event) {
        let _ = self.events.unbounded_send(event);
    }

    /// Whether `chord` is a key of the interface.
    pub(super) fn is_the_interfaces(&self, chord: &Chord) -> bool {
        self.state.try_borrow().is_ok_and(|state| {
            state
                .as_ref()
                .is_some_and(|state| state.chords.contains(chord))
        })
    }

    /// Reports what changed about the page that `key` names.
    pub(super) fn changed(&self, key: &str, web_view: &WKWebView) {
        // SAFETY: plain reads of the web view's state, on its own thread.
        let event = unsafe {
            match key {
                "URL" => web_view
                    .URL()
                    .and_then(|url| url.absoluteString())
                    .map(|url| Event::Url(url.to_string())),
                "title" => web_view
                    .title()
                    .map(|title| Event::Title(title.to_string())),
                "loading" => Some(Event::Loading(web_view.isLoading())),
                "canGoBack" | "canGoForward" => Some(Event::History {
                    can_go_back: web_view.canGoBack(),
                    can_go_forward: web_view.canGoForward(),
                }),
                _ => None,
            }
        };
        if let Some(event) = event {
            self.send(event);
        }
    }

    /// Runs `with` on the page's state, when there is a page and it is not in use.
    fn with<T>(&self, with: impl FnOnce(&mut State) -> T) -> Option<T> {
        self.state.try_borrow_mut().ok()?.as_mut().map(with)
    }
}

/// What was asked of the web view and what was done about it.
struct State {
    parent: Retained<NSView>,
    view: Retained<PageView>,
    delegate: Retained<Delegate>,
    controller: Retained<WKUserContentController>,
    /// The layer that cuts the page, made when something first covers it.
    mask: Option<Retained<CAShapeLayer>>,
    chords: Chords,
    /// Where the page was last put.
    layout: Option<Layout>,
    /// What the page was last cut to, with the size it was cut for.
    cut: (Vec<Hole>, (i32, i32)),
    /// The user agent that was last asked for.
    agent: Option<String>,
}

/// A web view in a view of the interface's window.
pub struct WebView {
    shared: Rc<Shared>,
}

impl std::fmt::Debug for WebView {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WebView").finish_non_exhaustive()
    }
}

impl WebView {
    /// Whether this platform can show web pages in the window that has the native handle
    /// `parent`: a window of a Mac has its view.
    pub fn available(parent: isize) -> bool {
        parent != 0
    }

    /// Starts a web view inside the view `options.parent`, which is the `NSView` of the window.
    ///
    /// It is ready once [`Event::Ready`] arrives, which is at once: the system's web view is
    /// always there. A page that cannot be had is reported as [`Event::Failed`].
    pub fn create(options: &Options, events: UnboundedSender<Event>) -> Self {
        let shared = Rc::new_cyclic(|weak| {
            let made = make_state(options, weak.clone());
            match &made {
                Ok(_) => {
                    let _ = events.unbounded_send(Event::Ready);
                }
                Err(failure) => {
                    let _ = events.unbounded_send(Event::Failed(failure.clone()));
                }
            }
            Shared {
                events,
                panel: options.panel.clone(),
                state: RefCell::new(made.ok()),
            }
        });
        if let Some(url) = &options.url {
            shared.with(|state| load(&state.view, url));
        }
        Self { shared }
    }

    /// Opens `url`.
    pub fn navigate(&self, url: &str) {
        self.shared.with(|state| load(&state.view, url));
    }

    /// Loads the page again.
    pub fn reload(&self) {
        // SAFETY: a live web view, on the main thread.
        self.shared.with(|state| unsafe { state.view.reload() });
    }

    /// Stops loading the page.
    pub fn stop(&self) {
        // SAFETY: as in `reload`.
        self.shared
            .with(|state| unsafe { state.view.stopLoading() });
    }

    /// Goes to the page before this one.
    pub fn go_back(&self) {
        // SAFETY: as in `reload`.
        self.shared.with(|state| unsafe { state.view.goBack() });
    }

    /// Goes to the page after this one.
    pub fn go_forward(&self) {
        // SAFETY: as in `reload`.
        self.shared.with(|state| unsafe { state.view.goForward() });
    }

    /// Opens the developer tools. `WebKit` has no call for it that is public, so this asks the
    /// view's inspector, which the system's own browsers use, when this version of macOS has one;
    /// the page can in any case be inspected from the Develop menu of Safari.
    pub fn open_devtools(&self) {
        self.shared.with(|state| {
            let selector = sel!(_inspector);
            if state.view.respondsToSelector(selector) {
                // SAFETY: the view answers the selector, which gives an object that shows itself.
                unsafe {
                    let inspector: Option<Retained<AnyObject>> =
                        objc2::msg_send![&*state.view, _inspector];
                    if let Some(inspector) = inspector {
                        let _: () = objc2::msg_send![&*inspector, show];
                    }
                }
            } else {
                tracing::info!("web view: inspect the page from Safari's Develop menu");
            }
        });
    }

    /// Puts the page where `layout` says and cuts away what it covers. Moving and masking a view
    /// is cheap, so every change is carried out at once and nobody has to wait.
    pub fn set_layout(&self, layout: &Layout) -> Option<Duration> {
        self.shared.with(|state| {
            if state.layout.as_ref() != Some(layout) {
                state.layout = Some(layout.clone());
                state.place();
            }
        });
        None
    }

    /// Asks for a picture of the page as it is now, which arrives as [`Event::Snapshot`].
    pub fn capture(&self) {
        let shared = Rc::downgrade(&self.shared);
        let handler = RcBlock::new(move |image: *mut NSImage, _error: *mut NSError| {
            // SAFETY: `WebKit` passes an image or null, which lives through the call.
            let picture = unsafe { image.as_ref() }.and_then(jpeg_of);
            if let Some(shared) = shared.upgrade() {
                shared.send(Event::Snapshot(picture));
            }
        });
        let started = self.shared.with(|state| {
            // SAFETY: a live web view, on the main thread; the block is copied by the call.
            unsafe {
                state.view.takeSnapshotWithConfiguration_completionHandler(
                    None::<&WKSnapshotConfiguration>,
                    &handler,
                );
            }
        });
        if started.is_none() {
            self.shared.send(Event::Snapshot(None));
        }
    }

    /// Takes the page out of sight, where it was last placed.
    pub fn hide(&self) {
        self.shared.with(|state| {
            if let Some(layout) = &mut state.layout
                && layout.visible
            {
                layout.visible = false;
                state.view.setHidden(true);
            }
        });
    }

    /// Gives the keyboard to the page.
    pub fn focus(&self) {
        self.shared.with(|state| {
            if let Some(window) = state.view.window() {
                window.makeFirstResponder(Some(&state.view));
            }
        });
    }

    /// Takes the keyboard back for the interface, if the page has it.
    pub fn release_focus(&self) {
        self.shared.with(|state| {
            let Some(window) = state.view.window() else {
                return;
            };
            let focused = window.firstResponder().is_some_and(|responder| {
                ptr::eq(&raw const *responder, (&raw const *state.view).cast())
            });
            if focused {
                window.makeFirstResponder(Some(&state.parent));
            }
        });
    }

    /// Makes the page believe it runs on another kind of device, or on this one again. Of a
    /// device, `WKWebView` takes only the user agent: it has no touch screen to pretend to have
    /// and no density to override, so those are the page's own.
    pub fn emulate(&self, emulation: Option<Emulation>) {
        let agent = emulation.and_then(|emulation| emulation.user_agent);
        self.shared.with(|state| {
            if state.agent == agent {
                return;
            }
            let text = agent.as_deref().map(NSString::from_str);
            // SAFETY: a live web view, on the main thread.
            unsafe {
                state.view.setCustomUserAgent(text.as_deref());
                // A page reads its user agent as it loads, so it is loaded again, if it has one.
                if state.view.URL().is_some() {
                    state.view.reload();
                }
            }
            state.agent = agent;
        });
    }

    /// Tells pages whether the interface is dark.
    pub fn set_dark(&self, dark: bool) {
        self.shared.with(|state| state.set_dark(dark));
    }

    /// Sets the color a page shows before it has drawn anything.
    pub fn set_background(&self, background: [u8; 3]) {
        self.shared.with(|state| state.set_background(background));
    }

    /// Sets the keys that belong to the interface.
    pub fn set_chords(&self, chords: Chords) {
        self.shared.with(|state| state.chords = chords);
    }

    /// Sends a message, as JSON, to the page of a panel, where `vireo.onmessage` hears it.
    pub fn post(&self, json: &str) {
        if let Some(script) = deliver_script(json) {
            // What the extension says is for its own page, not for a site the panel was taken to.
            let on_own_page = self.shared.with(|state| {
                // SAFETY: a live web view, on the main thread.
                let address = unsafe { state.view.URL() }
                    .and_then(|url| url.absoluteString())
                    .map(|address| address.to_string());
                match (&self.shared.panel, address) {
                    (Some(panel), Some(address)) => is_own_address(panel, &address),
                    _ => false,
                }
            });
            if on_own_page == Some(true) {
                self.run_script(&script);
            }
        } else {
            tracing::warn!("web view: a message that is not JSON was not sent");
        }
    }

    /// Runs a script in the page.
    pub fn run_script(&self, script: &str) {
        let script = NSString::from_str(script);
        // SAFETY: a live web view, on the main thread; no answer is wanted.
        self.shared.with(|state| unsafe {
            state
                .view
                .evaluateJavaScript_completionHandler(&script, None);
        });
    }
}

impl Drop for WebView {
    fn drop(&mut self) {
        let state = self.shared.state.borrow_mut().take();
        if let Some(state) = state {
            // SAFETY: the page is ours and live. What watched it is let go before it goes, and
            // the delegates are cleared since the system keeps them without asking.
            unsafe {
                for key in WATCHED {
                    state
                        .view
                        .removeObserver_forKeyPath(&state.delegate, &NSString::from_str(key));
                }
                state.view.setNavigationDelegate(None);
                state.view.setUIDelegate(None);
                state
                    .controller
                    .removeScriptMessageHandlerForName(ns_string!("vireo"));
                state.view.removeFromSuperview();
            }
        }
    }
}

impl State {
    /// Moves, shows and masks the page.
    ///
    /// A view is placed in its parent's own points, from the corner that its parent counts from:
    /// the interface's `NSView` counts from the bottom unless it says it is flipped.
    fn place(&mut self) {
        let Some(layout) = self.layout.clone() else {
            return;
        };
        let scale = if layout.dpi > 0.0 { layout.dpi } else { 1.0 };
        let bounds = layout.bounds;
        let (width, height) = (
            f64::from(bounds.width.max(1)) / scale,
            f64::from(bounds.height.max(1)) / scale,
        );
        let (x, from_top) = (f64::from(bounds.x) / scale, f64::from(bounds.y) / scale);
        // SAFETY: live views, on the main thread.
        unsafe {
            let y = if self.parent.isFlipped() {
                from_top
            } else {
                self.parent.bounds().size.height - from_top - height
            };
            self.view
                .setFrame(NSRect::new(NSPoint::new(x, y), NSSize::new(width, height)));
            self.view.setHidden(!layout.visible);
            // The page is drawn at the zoom of the interface; the screen's own scale is the
            // system's.
            if (self.view.pageZoom() - layout.zoom).abs() > f64::EPSILON {
                self.view.setPageZoom(layout.zoom);
            }
        }
        self.cut_page(&layout, scale, (width, height));
    }

    /// Masks the page so that what the interface draws over it shows through.
    ///
    /// The mask is a layer of the rectangles that are left, in the page layer's own points, which
    /// count from the top when the view is flipped and from the bottom when it is not.
    fn cut_page(&mut self, layout: &Layout, scale: f64, (width, height): (f64, f64)) {
        let size = (layout.bounds.width.max(1), layout.bounds.height.max(1));
        let holes = relative_holes(layout, size);
        // Without holes there is nothing to cut, whatever the size is.
        let cut = (holes.clone(), if holes.is_empty() { (0, 0) } else { size });
        if self.cut == cut {
            return;
        }
        self.cut = cut;
        // SAFETY: live views and layers, on the main thread; the path is copied by the layer.
        unsafe {
            self.view.setWantsLayer(true);
            let Some(layer) = self.view.layer() else {
                return;
            };
            if holes.is_empty() {
                layer.setMask(None);
                return;
            }
            let flipped = self.view.isFlipped();
            let path = CGMutablePath::new();
            for rect in visible_rects(size, &holes) {
                let (left, top) = (f64::from(rect.x) / scale, f64::from(rect.y) / scale);
                let (w, h) = (
                    f64::from(rect.width) / scale,
                    f64::from(rect.height) / scale,
                );
                let bottom = if flipped { top } else { height - top - h };
                CGMutablePath::add_rect(
                    Some(&path),
                    ptr::null(),
                    CGRect::new(CGPoint::new(left, bottom), CGSize::new(w, h)),
                );
            }
            let mask = self.mask.get_or_insert_with(CAShapeLayer::new);
            mask.setFrame(CGRect::new(
                CGPoint::new(0.0, 0.0),
                CGSize::new(width, height),
            ));
            mask.setPath(Some(&path));
            layer.setMask(Some(mask));
        }
    }

    fn set_dark(&self, dark: bool) {
        // SAFETY: the two names are the system's own appearances, which live for the program.
        unsafe {
            let name = if dark {
                NSAppearanceNameDarkAqua
            } else {
                NSAppearanceNameAqua
            };
            self.view
                .setAppearance(NSAppearance::appearanceNamed(name).as_deref());
        }
    }

    fn set_background(&self, [red, green, blue]: [u8; 3]) {
        let channel = |value: u8| f64::from(value) / 255.0;
        let color = NSColor::colorWithSRGBRed_green_blue_alpha(
            channel(red),
            channel(green),
            channel(blue),
            1.0,
        );
        // SAFETY: the view answers the selector from macOS 12 on, which is asked first.
        unsafe {
            if self
                .view
                .respondsToSelector(sel!(setUnderPageBackgroundColor:))
            {
                self.view.setUnderPageBackgroundColor(Some(&color));
            }
        }
    }
}

/// Opens `url` in `view`.
fn load(view: &WKWebView, url: &str) {
    let Some(url) = NSURL::URLWithString(&NSString::from_str(url)) else {
        tracing::warn!("web view: cannot open {url}");
        return;
    };
    // SAFETY: a live web view, on the main thread.
    unsafe {
        view.loadRequest(&NSURLRequest::requestWithURL(&url));
    }
}

/// Makes the views of a page, or says why it cannot be had.
fn make_state(options: &Options, shared: Weak<Shared>) -> Result<State, Failure> {
    let mtm = MainThreadMarker::new()
        .ok_or_else(|| Failure::Other("a web view is made on the main thread".to_owned()))?;
    let address = usize::try_from(options.parent).map_err(|_| Failure::Unsupported)?;
    // SAFETY: the window's own `NSView`, which GPUI keeps for as long as the window lives, and so
    // for as long as the page that is inside it.
    let parent = unsafe { Retained::retain(ptr::with_exposed_provenance_mut::<NSView>(address)) }
        .ok_or(Failure::Unsupported)?;
    let delegate = Delegate::new(mtm, shared.clone());
    // SAFETY: the configuration is made and used on the main thread, and handed to the view that
    // keeps it.
    let (configuration, controller) = unsafe {
        let configuration = WKWebViewConfiguration::new(mtm);
        let controller = configuration.userContentController();
        configuration.setWebsiteDataStore(&data_store(&options.profile, mtm));
        // The developer tools need this preference, which only a key of the object can set.
        let preferences = configuration.preferences();
        preferences.setValue_forKey(
            Some(&NSNumber::new_bool(true)),
            ns_string!("developerExtrasEnabled"),
        );
        if let Some(panel) = &options.panel {
            install_panel(mtm, &configuration, &controller, &delegate, panel);
        }
        (configuration, controller)
    };
    let frame = NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(1.0, 1.0));
    let view = PageView::new(mtm, shared, frame, &configuration);
    // SAFETY: the view and its delegate are live, on the main thread. The view does not keep its
    // delegates, which the state does; what watches it is removed when it is closed.
    unsafe {
        view.setNavigationDelegate(Some(ProtocolObject::from_ref(&*delegate)));
        view.setUIDelegate(Some(ProtocolObject::from_ref(&*delegate)));
        view.setAllowsBackForwardNavigationGestures(false);
        view.setAllowsMagnification(false);
        view.setAllowsLinkPreview(false);
        // Files dropped on the page would open in it; they are for the editor.
        view.unregisterDraggedTypes();
        // Inspectable from Safari, which macOS 13.3 asks pages to say.
        if view.respondsToSelector(sel!(setInspectable:)) {
            view.setInspectable(true);
        }
        for key in WATCHED {
            view.addObserver_forKeyPath_options_context(
                &delegate,
                &NSString::from_str(key),
                NSKeyValueObservingOptions::New,
                ptr::null_mut(),
            );
        }
        // Hidden until the interface has said where it goes.
        view.setHidden(true);
        parent.addSubview(&view);
    }
    let state = State {
        parent,
        view,
        delegate,
        controller,
        mask: None,
        chords: Chords::new(),
        layout: None,
        cut: (Vec::new(), (0, 0)),
        agent: None,
    };
    state.set_dark(options.dark);
    state.set_background(options.background);
    Ok(state)
}

/// Gives a panel its bridge and its pretend server: the bridge runs in every document before the
/// page's own scripts, the page's messages come to the delegate, and so do the requests for
/// files.
///
/// # Safety
/// On the main thread, before the configuration is given to a view.
unsafe fn install_panel(
    mtm: MainThreadMarker,
    configuration: &WKWebViewConfiguration,
    controller: &WKUserContentController,
    delegate: &Retained<Delegate>,
    panel: &Panel,
) {
    // SAFETY: as the caller promises.
    unsafe {
        let script = WKUserScript::initWithSource_injectionTime_forMainFrameOnly(
            WKUserScript::alloc(mtm),
            &NSString::from_str(&panel.script),
            WKUserScriptInjectionTime::AtDocumentStart,
            true,
        );
        controller.addUserScript(&script);
        controller.addScriptMessageHandler_name(
            ProtocolObject::from_ref(&**delegate),
            ns_string!("vireo"),
        );
        configuration.setURLSchemeHandler_forURLScheme(
            Some(ProtocolObject::from_ref(&**delegate)),
            &NSString::from_str(PANEL_SCHEME),
        );
    }
}

/// The store of the pages' cookies, cache and storage. From macOS 14 on it can be named, so that
/// it is Vireo's own and stays the same between runs; before that, it is the one the program has.
fn data_store(profile: &Path, mtm: MainThreadMarker) -> Retained<WKWebsiteDataStore> {
    let named =
        NSProcessInfo::processInfo().isOperatingSystemAtLeastVersion(NSOperatingSystemVersion {
            majorVersion: 14,
            minorVersion: 0,
            patchVersion: 0,
        });
    // SAFETY: the store is asked for on the main thread, with an identifier that is a UUID.
    unsafe {
        if named {
            let text = NSString::from_str(&uuid_text(profile_uuid(profile)));
            match NSUUID::initWithUUIDString(NSUUID::alloc(), &text) {
                Some(identifier) => WKWebsiteDataStore::dataStoreForIdentifier(&identifier, mtm),
                None => WKWebsiteDataStore::defaultDataStore(mtm),
            }
        } else {
            WKWebsiteDataStore::defaultDataStore(mtm)
        }
    }
}

/// A picture as a JPEG, or none when it cannot be made into one.
fn jpeg_of(image: &NSImage) -> Option<Vec<u8>> {
    // SAFETY: plain conversions of an image the caller holds.
    unsafe {
        let tiff = image.TIFFRepresentation()?;
        let bitmap = NSBitmapImageRep::imageRepWithData(&tiff)?;
        let properties = NSDictionary::new();
        let data =
            bitmap.representationUsingType_properties(NSBitmapImageFileType::JPEG, &properties)?;
        Some(data.to_vec())
    }
}
