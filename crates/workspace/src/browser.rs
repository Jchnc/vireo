//! The browser tab: an address bar over a web page.
//!
//! The page is drawn by the operating system's web view, in a window that
//! follows a rectangle of this view (see [`vireo_webview`]); everything
//! around it is drawn here: the address bar, the buttons, the responsive
//! frame and the pages that stand in for a web view that is starting,
//! missing or gone. What the user does in the page never reaches the
//! interface, and what the interface draws over the page is cut out of it
//! (see [`vireo_ui::occlusion`]).

mod grips;
mod home;
mod page;
mod responsive;
mod ruler;
#[cfg(target_os = "linux")]
pub(crate) mod surface;
mod toolbar;

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use futures::StreamExt as _;
use futures::channel::mpsc;
use vireo_ui::ActiveVireoTheme as _;
use vireo_ui::gpui::component::WindowExt as _;
use vireo_ui::gpui::component::input::{InputEvent, InputState};
use vireo_ui::gpui::component::{ActiveTheme as _, v_flex};
use vireo_ui::gpui::prelude::FluentBuilder as _;
use vireo_ui::gpui::{
    App, AppContext as _, ClipboardItem, Context, Entity, EventEmitter, FocusHandle, Focusable,
    Image, ImageFormat, InteractiveElement as _, IntoElement, Keystroke, Modifiers,
    ParentElement as _, Render, Styled as _, Subscription, Task, Window, actions,
};
#[cfg(target_os = "linux")]
use vireo_ui::gpui::{KeyDownEvent, KeyUpEvent};
use vireo_ui::occlusion::{self, Watch};
use vireo_webview::address;
use vireo_webview::dev_server::DevServer;
use vireo_webview::device::{Drag, Frame, Saved, Screen};
use vireo_webview::{Chord, Chords, Emulation, Event, Failure, Options, WebView};

pub(crate) use home::announce;
use page::{Paint, Shadow};
pub(crate) use page::{background, background_rgb};

// The derive inside `actions!` expands to `gpui::...` paths.
use vireo_ui::gpui;

use crate::actions::KEY_CONTEXT as WORKSPACE_CONTEXT;

/// The key context of the tab, so its keys do not reach the editors.
pub(crate) const KEY_CONTEXT: &str = "Browser";

/// How long after a change the page reloads, so that a build writing many
/// files reloads once.
const RELOAD_DELAY: Duration = Duration::from_millis(250);

/// What the user agent of a phone says when a frame pretends to be one.
const MOBILE_AGENT: &str = "Mozilla/5.0 (Linux; Android 14; Pixel 8) AppleWebKit/537.36 \
    (KHTML, like Gecko) Chrome/130.0.0.0 Mobile Safari/537.36";

actions!(
    browser,
    [
        FocusAddress,
        Reload,
        StopLoading,
        GoBack,
        GoForward,
        OpenInSystemBrowser,
        ToggleResponsive,
        RotateDevice,
        ToggleDevTools,
        ToggleLiveReload,
        CopyAddress,
    ]
);

/// Registers the keys of the browser tab. Call once at startup.
pub(crate) fn init(cx: &mut App) {
    use vireo_ui::gpui::KeyBinding;
    home::init(cx);
    let context = Some(KEY_CONTEXT);
    cx.bind_keys([
        KeyBinding::new(vireo_ui::secondary!("l"), FocusAddress, context),
        KeyBinding::new("alt-d", FocusAddress, context),
        KeyBinding::new("f5", Reload, context),
        KeyBinding::new(vireo_ui::secondary!("r"), Reload, context),
        KeyBinding::new("escape", StopLoading, context),
        KeyBinding::new("alt-left", GoBack, context),
        KeyBinding::new("alt-right", GoForward, context),
        KeyBinding::new(vireo_ui::secondary!("shift-m"), ToggleResponsive, context),
        KeyBinding::new("f12", ToggleDevTools, context),
        KeyBinding::new(vireo_ui::secondary!("shift-i"), ToggleDevTools, context),
    ]);
}

/// What the tab asks of the workspace.
pub(crate) enum BrowserEvent {
    /// The page asked for a window of its own, or a link in it asks for a tab.
    NewTab(String),
    /// The page closed itself.
    Close,
    /// The page is somewhere else now, which a session keeps.
    Navigated,
    /// The devices saved for responsive mode changed, which the settings file keeps.
    Devices(Vec<Saved>),
}

/// How far the web view is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Status {
    /// Starting, which takes a moment the first time.
    Starting,
    /// Showing pages.
    Ready,
    /// There is no web view.
    Failed(Failure),
    /// The process that draws the page ended.
    Crashed,
}

/// A resize of the frame by hand that is under way.
struct Resizing {
    /// How the pointer moves the frame's sides.
    drag: Drag,
    /// The frame as it was when the drag began, which giving the drag up puts back.
    origin: Frame,
}

/// A browser tab.
pub(crate) struct BrowserView {
    webview: Rc<WebView>,
    status: Status,
    /// Where the page is; empty for a new tab.
    url: String,
    title: String,
    favicon: Option<Arc<Image>>,
    loading: bool,
    /// Whether there is a page to go back or forward to.
    reach: (bool, bool),
    address: Entity<InputState>,
    /// The page's own focus, which the keyboard is on while it is in the page.
    page_focus: FocusHandle,
    /// Where the page is drawn and where what is done to it is heard, as it is not a window.
    #[cfg(target_os = "linux")]
    surface: Rc<surface::Surface>,
    /// The frame of a device the page is shown in, while responsive mode is on.
    frame: Option<Frame>,
    /// How the page was last made to look like a device.
    emulated: Option<Emulation>,
    width: Entity<InputState>,
    height: Entity<InputState>,
    /// The size the two boxes show, which they are brought to while nobody types in them.
    shown_size: (u32, u32),
    /// The devices saved for the picker, from the settings.
    devices: Vec<Saved>,
    /// The name being asked for to save the frame as a device, and the keys it listens to.
    naming: Option<(Entity<InputState>, Subscription)>,
    /// A resize of the frame by hand that is under way.
    drag: Option<Resizing>,
    /// Whether the ruler shows the bands between the breakpoints.
    show_bands: bool,
    /// Reload when a file of the folder changes.
    live_reload: bool,
    /// What painting the page area noted: its size, how much the page is shrunk, and what
    /// stands for the page while a dialog covers it.
    paint: Rc<Paint>,
    /// The servers that are running, which a new tab lists.
    servers: Vec<DevServer>,
    looking: Option<Task<()>>,
    reloading: Option<Task<()>>,
    /// The tabs the page asked for lately.
    popups: Popups,
    /// The colors the page was last told of.
    colors: (bool, [u8; 3]),
    _watch: Watch,
    _subscriptions: Vec<Subscription>,
    _events: Task<()>,
}

impl EventEmitter<BrowserEvent> for BrowserView {}

impl Focusable for BrowserView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.page_focus.clone()
    }
}

/// Where the web view keeps its cookies, cache and storage: in the
/// configuration folder of Vireo, apart from every other browser's. Without one, in a folder
/// of the person's own, since what is kept there is their sessions on the sites they visit.
pub(crate) fn profile_dir() -> PathBuf {
    match vireo_platform::config_dir() {
        Some(config) => config.join("webview").join("profile"),
        None => private_or_fresh(&vireo_platform::private::user_dir("webview-profile")),
    }
}

/// `dir` made as a folder of the person's own, or, when someone else made it first, a folder
/// under a name that no one could have chosen beforehand.
fn private_or_fresh(dir: &Path) -> PathBuf {
    let Err(error) = vireo_platform::private::make_private_dir(dir) else {
        return dir.to_path_buf();
    };
    tracing::warn!("web view profile: {error}; using a folder for this run only");
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| since.as_nanos());
    let fresh = std::env::temp_dir().join(format!("vireo-webview-{}-{nanos}", std::process::id()));
    if let Err(error) = vireo_platform::private::make_private_dir(&fresh) {
        tracing::warn!("web view profile: {error}");
    }
    fresh
}

/// Whether `url` is a web address, the only kind of place a page is let open a tab or a window
/// for: other addresses are a file or a document of the page's own making.
pub(crate) fn is_web_address(url: &str) -> bool {
    url::Url::parse(url).is_ok_and(|url| matches!(url.scheme(), "http" | "https"))
}

/// The tabs a page asked for lately. A page that asks without end would fill the window with
/// web views, so it is let have a few at a time.
#[derive(Default)]
struct Popups {
    asked: VecDeque<Instant>,
}

impl Popups {
    /// The most tabs a page may ask for in [`Self::WITHIN`].
    const MOST: usize = 3;
    const WITHIN: Duration = Duration::from_secs(10);

    /// Notes a request at `now`, and whether the tab may open.
    fn allow(&mut self, now: Instant) -> bool {
        while self
            .asked
            .front()
            .is_some_and(|first| now.duration_since(*first) > Self::WITHIN)
        {
            self.asked.pop_front();
        }
        if self.asked.len() >= Self::MOST {
            return false;
        }
        self.asked.push_back(now);
        true
    }
}

impl BrowserView {
    /// A tab that opens `url`, or an empty one with the address bar to type in.
    pub(crate) fn new(
        url: Option<String>,
        live_reload: bool,
        devices: Vec<Saved>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let (sender, mut receiver) = mpsc::unbounded();
        let (options_dark, options_background) = (cx.theme().is_dark(), background_rgb(cx));
        let options = Options {
            parent: vireo_ui::web_view_parent(window).unwrap_or_default(),
            profile: profile_dir(),
            dark: options_dark,
            background: options_background,
            url: url.clone(),
            panel: None,
        };
        let webview = Rc::new(WebView::create(&options, sender));
        let events = cx.spawn_in(window, async move |this, cx| {
            while let Some(event) = receiver.next().await {
                if this
                    .update_in(cx, |this, window, cx| this.handle(event, window, cx))
                    .is_err()
                {
                    break;
                }
            }
        });

        let address = cx.new(|cx| {
            let mut state = InputState::new(window, cx).placeholder("Search or enter an address");
            if let Some(url) = &url {
                state.set_value(address::display(url), window, cx);
            }
            state
        });
        let (width, height) = (
            cx.new(|cx| InputState::new(window, cx)),
            cx.new(|cx| InputState::new(window, cx)),
        );
        let page_focus = cx.focus_handle();
        #[cfg(target_os = "linux")]
        let surface = surface::Surface::new(Rc::clone(&webview), page_focus.clone());
        #[cfg(target_os = "linux")]
        cx.on_release({
            let surface = Rc::clone(&surface);
            move |_, cx| surface.release(cx)
        })
        .detach();
        let mut subscriptions = vec![
            cx.subscribe_in(&address, window, Self::address_event),
            cx.subscribe_in(&width, window, Self::size_event),
            cx.subscribe_in(&height, window, Self::size_event),
        ];
        // Leaving the tab for another part of the window gives the keyboard
        // back to the interface; coming back puts it in the page.
        subscriptions.push(cx.on_focus_out(&page_focus, window, |this, _, _, _| {
            this.webview.release_focus();
        }));
        subscriptions.push(cx.on_focus_in(&page_focus, window, |this, window, _| {
            if this.page_focus.is_focused(window) {
                this.webview.focus();
            }
        }));
        let blank = url.is_none();
        let mut view = Self {
            webview,
            status: Status::Starting,
            url: url.unwrap_or_default(),
            title: String::new(),
            favicon: None,
            loading: false,
            reach: (false, false),
            address,
            #[cfg(target_os = "linux")]
            surface,
            page_focus,
            frame: None,
            emulated: None,
            width,
            height,
            shown_size: (0, 0),
            devices,
            naming: None,
            drag: None,
            show_bands: true,
            live_reload,
            paint: Paint::new(),
            servers: Vec::new(),
            looking: None,
            reloading: None,
            popups: Popups::default(),
            colors: (options_dark, options_background),
            _watch: occlusion::watch(cx),
            _subscriptions: subscriptions,
            _events: events,
        };
        if blank {
            view.look_for_servers(cx);
        }
        view
    }

    /// Takes in the devices the settings save, for the picker.
    pub(crate) fn set_devices(&mut self, devices: Vec<Saved>, cx: &mut Context<Self>) {
        if self.devices != devices {
            self.devices = devices;
            cx.notify();
        }
    }

    /// What the tab shows as its name.
    pub(crate) fn title(&self) -> String {
        if !self.title.trim().is_empty() {
            return self.title.trim().to_owned();
        }
        if self.url.is_empty() {
            return "New Tab".to_owned();
        }
        address::fallback_title(&self.url)
    }

    /// Where the page is, empty for a new tab.
    pub(crate) fn url(&self) -> &str {
        &self.url
    }

    /// The icon of the page, when it has one.
    pub(crate) fn favicon(&self) -> Option<&Arc<Image>> {
        self.favicon.as_ref()
    }

    /// Whether a page is loading.
    pub(crate) fn is_loading(&self) -> bool {
        self.loading
    }

    /// The web view, which the workspace hides while the tab is not shown.
    pub(crate) fn webview(&self) -> &Rc<WebView> {
        &self.webview
    }

    /// Sets the keys that belong to Vireo instead of to the page.
    pub(crate) fn set_chords(&self, chords: Chords) {
        self.webview.set_chords(chords);
    }

    fn handle(&mut self, event: Event, window: &mut Window, cx: &mut Context<Self>) {
        match event {
            Event::Ready => {
                self.status = Status::Ready;
                if self.url.is_empty() {
                    self.focus_address(window, cx);
                }
            }
            Event::Failed(failure) => self.status = Status::Failed(failure),
            Event::Crashed => self.status = Status::Crashed,
            Event::Url(url) => {
                self.url = url;
                if !self.address.focus_handle(cx).is_focused(window) {
                    self.show_address(window, cx);
                }
                cx.emit(BrowserEvent::Navigated);
            }
            Event::Title(title) => {
                self.title = title;
                self.remember(cx);
            }
            Event::Favicon(png) => {
                self.favicon =
                    png.map(|bytes| Arc::new(Image::from_bytes(ImageFormat::Png, bytes)));
            }
            Event::Loading(loading) => {
                self.loading = loading;
                if !loading {
                    self.remember(cx);
                }
            }
            Event::History {
                can_go_back,
                can_go_forward,
            } => {
                self.reach = (can_go_back, can_go_forward);
            }
            Event::NewWindow(url) if !is_web_address(&url) => Self::blocked(&url, window, cx),
            Event::NewWindow(_) if !self.popups.allow(Instant::now()) => {
                window.push_notification(
                    vireo_ui::toast::Toast::warning("The page asked for too many tabs.")
                        .title("The browser opened no more"),
                    cx,
                );
            }
            Event::NewWindow(url) => cx.emit(BrowserEvent::NewTab(url)),
            Event::Blocked(url) => Self::blocked(&url, window, cx),
            Event::Chord(chord) => {
                // The keymap runs actions on this tab, which is being updated now.
                let stroke = keystroke(chord);
                window.defer(cx, move |window, cx| {
                    window.dispatch_keystroke(stroke, cx);
                });
            }
            Event::Focus(true) => window.focus(&self.page_focus, cx),
            Event::Focus(false) | Event::Message(_) => {}
            Event::CloseRequested => cx.emit(BrowserEvent::Close),
            Event::Snapshot(picture) => self.take_picture(picture),
            #[cfg(target_os = "linux")]
            Event::Cursor(cursor) => self.surface.set_cursor(cursor),
            // The page is painted again, which takes the picture; there is no more to do.
            #[cfg(not(target_os = "linux"))]
            Event::Cursor(_) => {}
            Event::Copied(text) => cx.write_to_clipboard(ClipboardItem::new_string(text)),
            Event::Frame => {}
        }
        cx.notify();
    }

    /// Says that the browser does not go to `url`.
    fn blocked(url: &str, window: &mut Window, cx: &mut Context<Self>) {
        let shown = url.chars().take(80).collect::<String>();
        window.push_notification(
            vireo_ui::toast::Toast::warning(shown).title("The browser does not open this address"),
            cx,
        );
    }

    /// Takes the picture of the page that was asked for, when a dialog still covers it.
    fn take_picture(&mut self, picture: Option<Vec<u8>>) {
        let mut shadow = self.paint.shadow.borrow_mut();
        if matches!(*shadow, Shadow::Waiting) {
            *shadow = match picture {
                Some(bytes) => Shadow::Held(Arc::new(Image::from_bytes(ImageFormat::Jpeg, bytes))),
                None => Shadow::Failed,
            };
        }
    }

    /// Puts the address of the page in the address bar.
    fn show_address(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = address::display(&self.url);
        self.address
            .update(cx, |state, cx| state.set_value(text, window, cx));
    }

    fn address_event(
        &mut self,
        _: &Entity<InputState>,
        event: &InputEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            InputEvent::PressEnter { .. } => {
                let typed = self.address.read(cx).value().to_string();
                self.go(&typed, window, cx);
            }
            InputEvent::Focus => {
                cx.notify();
                self.webview.release_focus();
                // As in other browsers, a click or Tab into the address takes all of it, so that
                // typing replaces it. That waits for the click that focused the field to place
                // its cursor, which the selection would otherwise be undone by.
                cx.defer_in(window, |this, window, cx| {
                    this.address
                        .update(cx, |state, cx| state.select_all(window, cx));
                });
            }
            InputEvent::Blur => {
                self.show_address(window, cx);
                cx.notify();
            }
            InputEvent::Change => {}
        }
    }

    /// Opens what was typed in the address bar: an address or a search.
    pub(crate) fn go(&mut self, typed: &str, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(resolved) = address::resolve(typed) {
            self.open(resolved.url().as_str(), window, cx);
        }
    }

    /// Opens the page at `url`, and gives the keyboard to it.
    pub(crate) fn open(&mut self, url: &str, window: &mut Window, cx: &mut Context<Self>) {
        url.clone_into(&mut self.url);
        self.looking = None;
        self.loading = true;
        self.webview.navigate(url);
        self.show_address(window, cx);
        window.focus(&self.page_focus, cx);
        cx.notify();
    }

    fn focus_address(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let handle = self.address.focus_handle(cx);
        window.focus(&handle, cx);
        self.address
            .update(cx, |state, cx| state.select_all(window, cx));
    }

    pub(crate) fn reload(&mut self, cx: &mut Context<Self>) {
        if self.url.is_empty() {
            return;
        }
        self.loading = true;
        self.webview.reload();
        cx.notify();
    }

    /// Reloads the page after a short wait, if the tab is set to; many
    /// changes in a row cause one reload.
    pub(crate) fn changed_on_disk(&mut self, cx: &mut Context<Self>) {
        if !self.live_reload || self.url.is_empty() {
            return;
        }
        self.reloading = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(RELOAD_DELAY).await;
            let _ = this.update(cx, |this, cx| {
                this.reloading = None;
                this.reload(cx);
            });
        }));
    }

    fn go_back(&mut self, cx: &mut Context<Self>) {
        self.webview.go_back();
        cx.notify();
    }

    fn go_forward(&mut self, cx: &mut Context<Self>) {
        self.webview.go_forward();
        cx.notify();
    }

    fn stop(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.cancel_drag(cx) {
            return;
        }
        if self.naming.is_some() {
            self.cancel_naming(window, cx);
            return;
        }
        if self.loading {
            self.webview.stop();
            self.loading = false;
        } else if self.address.focus_handle(cx).is_focused(window) {
            self.show_address(window, cx);
            window.focus(&self.page_focus, cx);
        }
        cx.notify();
    }

    fn open_in_system_browser(&self, cx: &mut Context<Self>) {
        if !self.url.is_empty() {
            cx.open_url(&self.url);
        }
    }

    fn toggle_live_reload(&mut self, cx: &mut Context<Self>) {
        self.live_reload = !self.live_reload;
        cx.notify();
    }

    /// Turns responsive mode on, with a phone, or off.
    fn toggle_responsive(&mut self, cx: &mut Context<Self>) {
        let frame = match self.frame {
            Some(_) => None,
            None => Some(Frame::new(Screen::from(vireo_webview::device::PRESETS[1]))),
        };
        self.naming = None;
        self.drag = None;
        self.apply_frame(frame, cx);
    }

    /// Shows the page in `frame`, or fills the tab with it.
    fn apply_frame(&mut self, frame: Option<Frame>, cx: &mut Context<Self>) {
        // What the page is told of its device rarely changes, and a drag asks for a new frame at
        // every step, so the answer is only worked out when the screen differs.
        let screen = |frame: &Option<Frame>| {
            frame
                .as_ref()
                .map(|frame| (frame.screen.mobile, frame.screen.touch, frame.screen.scale))
        };
        let changed = screen(&self.frame) != screen(&frame);
        self.frame = frame;
        if changed {
            let emulation = self.frame.as_ref().map(|frame| Emulation {
                user_agent: frame.screen.mobile.then(|| MOBILE_AGENT.to_owned()),
                touch: frame.screen.touch,
                scale: frame.screen.scale,
            });
            if emulation != self.emulated {
                self.webview.emulate(emulation.clone());
                self.emulated = emulation;
            }
        }
        cx.notify();
    }

    fn rotate(&mut self, cx: &mut Context<Self>) {
        if let Some(frame) = self.frame.clone() {
            self.apply_frame(Some(frame.rotate()), cx);
        }
    }

    /// Brings the two boxes of the responsive bar to the frame's size, unless someone is typing
    /// in one.
    fn show_size(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(size) = self.frame.as_ref().map(Frame::size) else {
            return;
        };
        let typing = [&self.width, &self.height]
            .iter()
            .any(|input| input.focus_handle(cx).is_focused(window));
        if size == self.shown_size || typing {
            return;
        }
        self.shown_size = size;
        for (input, value) in [(&self.width, size.0), (&self.height, size.1)] {
            input.update(cx, |state, cx| {
                state.set_value(value.to_string(), window, cx);
            });
        }
    }

    /// Reads the size typed into the two boxes of the responsive bar.
    fn size_event(
        &mut self,
        _: &Entity<InputState>,
        event: &InputEvent,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !matches!(event, InputEvent::PressEnter { .. } | InputEvent::Blur) {
            return;
        }
        let read = |input: &Entity<InputState>| input.read(cx).value().trim().parse::<u32>().ok();
        let (Some(frame), Some(width), Some(height)) =
            (self.frame.clone(), read(&self.width), read(&self.height))
        else {
            return;
        };
        if (width, height) == frame.size() {
            // The boxes held something else, or nothing that is a size: show the size again.
            self.shown_size = (0, 0);
            cx.notify();
        } else {
            self.apply_frame(Some(frame.resized(width, height)), cx);
        }
    }
}

/// The keystroke the keymap sees for a chord of the page.
pub(crate) fn keystroke(chord: Chord) -> Keystroke {
    Keystroke {
        modifiers: Modifiers {
            control: chord.ctrl,
            alt: chord.alt,
            shift: chord.shift,
            ..Modifiers::default()
        },
        key: chord.key,
        key_char: None,
    }
}

/// The keys that belong to Vireo even while a page has the keyboard: the
/// first stroke of each binding of the whole window or of the tab, when it
/// is a chord with Ctrl or Alt or a function key. What a page does with
/// plain keys, and with the editing keys of the editors, stays the page's.
pub(crate) fn interface_chords(cx: &App) -> Chords {
    cx.key_bindings()
        .borrow()
        .bindings()
        .filter_map(|binding| {
            let stroke = binding.keystrokes().first()?;
            let context = binding.predicate().map(|predicate| predicate.to_string());
            interface_chord(context.as_deref(), stroke.key(), *stroke.modifiers())
        })
        .collect()
}

/// The chord of the first stroke of a binding made in `context`, when it is one that Vireo
/// keeps from the page.
fn interface_chord(context: Option<&str>, key: &str, modifiers: Modifiers) -> Option<Chord> {
    let ours = context.is_none_or(|context| context == WORKSPACE_CONTEXT || context == KEY_CONTEXT);
    let function =
        key.len() > 1 && key.starts_with('f') && key[1..].chars().all(|c| c.is_ascii_digit());
    (ours && !modifiers.platform && (modifiers.control || modifiers.alt || function)).then(|| {
        Chord {
            key: key.to_owned(),
            ctrl: modifiers.control,
            alt: modifiers.alt,
            shift: modifiers.shift,
        }
    })
}

impl Render for BrowserView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // Pages that ask see the theme, and a page that has not drawn yet shows its color.
        let colors = (cx.theme().is_dark(), background_rgb(cx));
        if colors != self.colors {
            self.webview.set_dark(colors.0);
            self.webview.set_background(colors.1);
            self.colors = colors;
        }
        let background = vireo_ui::color(cx.vireo_theme().colors.editor_background);
        // The boxes of the size follow the frame once a drag is over; it shows its size itself.
        if self.drag.is_none()
            && self
                .frame
                .as_ref()
                .map(Frame::size)
                .is_some_and(|size| size != self.shown_size)
        {
            cx.defer_in(window, Self::show_size);
        }
        let responsive = self.frame.clone().map(|frame| {
            (
                self.render_responsive_bar(&frame, cx),
                self.render_ruler(&frame, cx),
            )
        });
        let toolbar = self.render_toolbar(window, cx);
        let tab = v_flex()
            .id("browser")
            .key_context(KEY_CONTEXT)
            .track_focus(&self.page_focus)
            .size_full()
            .bg(background)
            .on_action(cx.listener(|this, _: &FocusAddress, window, cx| {
                this.focus_address(window, cx);
            }))
            .on_action(cx.listener(|this, _: &Reload, _, cx| this.reload(cx)))
            .on_action(cx.listener(|this, _: &StopLoading, window, cx| this.stop(window, cx)))
            .on_action(cx.listener(|this, _: &GoBack, _, cx| this.go_back(cx)))
            .on_action(cx.listener(|this, _: &GoForward, _, cx| this.go_forward(cx)))
            .on_action(cx.listener(|this, _: &OpenInSystemBrowser, _, cx| {
                this.open_in_system_browser(cx);
            }))
            .on_action(cx.listener(|this, _: &ToggleResponsive, _, cx| {
                this.toggle_responsive(cx);
            }))
            .on_action(cx.listener(|this, _: &RotateDevice, _, cx| this.rotate(cx)))
            .on_action(cx.listener(|this, _: &ToggleDevTools, _, _| this.webview.open_devtools()))
            .on_action(cx.listener(|this, _: &ToggleLiveReload, _, cx| {
                this.toggle_live_reload(cx);
            }))
            .on_action(cx.listener(|this, _: &CopyAddress, _, cx| {
                cx.write_to_clipboard(ClipboardItem::new_string(this.url.clone()));
            }));
        // Where the page is a window of its own it hears the keyboard itself, and the interface
        // hears of the pointer only when it goes down outside it, which takes the keyboard back.
        // Where the interface draws the page, both are the interface's to hand over.
        #[cfg(not(target_os = "linux"))]
        let tab =
            tab.capture_any_mouse_down(cx.listener(|this, _, _, _| this.webview.release_focus()));
        #[cfg(target_os = "linux")]
        let tab = tab
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                if this.page_focus.is_focused(window) && this.surface.key_down(event, cx) {
                    cx.stop_propagation();
                }
            }))
            .on_key_up(cx.listener(|this, event: &KeyUpEvent, window, _| {
                if this.page_focus.is_focused(window) {
                    this.surface.key_up(event);
                }
            }));
        tab.child(toolbar)
            .when_some(responsive, |tab, (bar, ruler)| tab.child(bar).child(ruler))
            .child(self.render_page(cx))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn modifiers(control: bool, alt: bool, shift: bool) -> Modifiers {
        Modifiers {
            control,
            alt,
            shift,
            ..Modifiers::default()
        }
    }

    #[test]
    fn only_web_addresses_open_a_tab_for_a_page() {
        assert!(is_web_address("https://a.dev/x"));
        assert!(is_web_address("HTTP://a.dev"));
        for other in [
            "file:///etc/hosts",
            "file://host/share/run.exe",
            "data:text/html,a",
            "about:blank",
            "javascript:alert(1)",
            "not an address",
        ] {
            assert!(!is_web_address(other), "{other}");
        }
    }

    #[test]
    fn a_page_gets_a_few_tabs_at_a_time() {
        let start = Instant::now();
        let mut popups = Popups::default();
        for at in 0..Popups::MOST {
            assert!(popups.allow(start + Duration::from_millis(at as u64)));
        }
        assert!(!popups.allow(start + Duration::from_secs(1)));
        assert!(!popups.allow(start + Popups::WITHIN));
        // Once the first ones are old enough, it may ask again.
        assert!(popups.allow(start + Popups::WITHIN + Duration::from_secs(1)));
    }

    #[test]
    fn a_profile_of_the_person_is_made_where_it_can_be_and_elsewhere_when_not() {
        let root = tempfile::tempdir().expect("a folder");
        let wanted = root.path().join("profile");
        assert_eq!(private_or_fresh(&wanted), wanted);
        assert!(wanted.is_dir());
        // A file where the folder should be is not a folder of the person's own.
        let taken = root.path().join("taken");
        std::fs::write(&taken, "x").expect("a file");
        let fresh = private_or_fresh(&taken);
        assert_ne!(fresh, taken);
        assert!(fresh.is_dir());
        std::fs::remove_dir_all(fresh).expect("removed");
    }

    #[test]
    fn the_keys_of_the_window_and_the_tab_are_kept_from_the_page() {
        let ctrl = modifiers(true, false, false);
        let chord = |context, key, held| interface_chord(context, key, held);
        assert_eq!(
            chord(Some("Workspace"), "w", ctrl),
            Some(Chord {
                key: "w".into(),
                ctrl: true,
                alt: false,
                shift: false
            })
        );
        assert!(chord(Some("Browser"), "l", ctrl).is_some());
        assert!(chord(None, "p", modifiers(true, false, true)).is_some());
        assert!(chord(Some("Workspace"), "left", modifiers(false, true, false)).is_some());
    }

    #[test]
    fn function_keys_count_without_a_modifier() {
        let plain = modifiers(false, false, false);
        assert!(interface_chord(Some("Workspace"), "f5", plain).is_some());
        assert!(interface_chord(Some("Workspace"), "f12", plain).is_some());
        // A key that only starts with an f is not one.
        assert!(interface_chord(Some("Workspace"), "find", plain).is_none());
    }

    #[test]
    fn what_the_page_types_with_stays_the_pages() {
        let plain = modifiers(false, false, false);
        assert!(interface_chord(Some("Workspace"), "a", plain).is_none());
        assert!(interface_chord(Some("Workspace"), "a", modifiers(false, false, true)).is_none());
        assert!(interface_chord(Some("Workspace"), "enter", plain).is_none());
    }

    #[test]
    fn the_keys_of_other_parts_of_the_window_are_not_kept() {
        let ctrl = modifiers(true, false, false);
        assert!(interface_chord(Some("Editor"), "c", ctrl).is_none());
        assert!(interface_chord(Some("Terminal"), "c", ctrl).is_none());
        assert!(interface_chord(Some("Editor && mode == full"), "f", ctrl).is_none());
    }

    #[test]
    fn keys_of_other_platforms_are_left_alone() {
        let command = Modifiers {
            platform: true,
            control: true,
            ..Modifiers::default()
        };
        assert!(interface_chord(Some("Workspace"), "w", command).is_none());
    }
}
