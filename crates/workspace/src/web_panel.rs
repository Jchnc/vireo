//! A web page of an extension, shown in a tab.
//!
//! The page is drawn by the web view, in a window laid over a rectangle of this view, as the
//! browser's pages are. It is the extension's own: its files are served from the extension's
//! folder and nothing else, it hears the theme as CSS variables that follow the interface, and
//! it talks to its script through `vireo.postMessage` and `vireo.onmessage`. The web view starts
//! when the tab is opened, never before.

use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;

use futures::StreamExt as _;
use futures::channel::mpsc;
use vireo_ui::ActiveVireoTheme as _;
use vireo_ui::gpui::assets::IconName;
use vireo_ui::gpui::component::{ActiveTheme as _, Icon, h_flex, v_flex};
use vireo_ui::gpui::{
    App, Bounds, ClipboardItem, Context, EventEmitter, FocusHandle, Focusable,
    InteractiveElement as _, IntoElement, ParentElement as _, Pixels, Render, Styled as _, Task,
    Window, canvas, div,
};
#[cfg(target_os = "linux")]
use vireo_ui::gpui::{Div, KeyDownEvent, KeyUpEvent, Stateful};
use vireo_ui::loading::{Spinner, after_delay};
use vireo_ui::occlusion;
use vireo_ui::zoom::zoomed;
use vireo_webview::{
    Event, Failure, Hole, Layout, Options, PANEL_SCHEME, Panel, RUNTIME, Rect, WebView,
};

use crate::browser;

/// The bridge that runs in every document of a panel.
const BRIDGE: &str = include_str!("web_panel/bridge.js");

/// What a panel tells the window.
pub(crate) enum WebPanelEvent {
    /// The page posted this message, as JSON.
    Message(String),
    /// The page asked to be closed.
    Close,
}

impl EventEmitter<WebPanelEvent> for WebPanel {}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Status {
    Starting,
    Ready,
    Failed(Failure),
    Crashed,
}

/// Where a panel's document comes from.
pub(crate) enum Source {
    /// An HTML file of the extension folder, by its path inside it.
    File(String),
    /// A document a script wrote.
    Html(Arc<str>),
}

/// A web page of an extension.
pub(crate) struct WebPanel {
    webview: Rc<WebView>,
    /// Where the page is drawn and where what is done to it is heard, as it is not a window.
    #[cfg(target_os = "linux")]
    surface: Rc<browser::surface::Surface>,
    status: Status,
    /// Whether the page was started with the network, which a later change of the permission
    /// does not reach.
    network: bool,
    focus: FocusHandle,
    /// The CSS the page was last given, to send it again only when the theme changed.
    theme: String,
    /// What the script posted, which the page hears once its first document has loaded.
    outbox: Outbox,
    _events: Task<()>,
    /// Lets what the interface draws over the page cut it away: a menu, the palette, a toast.
    _watch: occlusion::Watch,
}

/// What a script posted to its page. The page can hear it only once its first document has
/// loaded, since before that there is no listener; until then it waits, in order, and none of it
/// is lost.
#[derive(Default)]
struct Outbox {
    open: bool,
    waiting: Vec<String>,
}

impl Outbox {
    /// Takes a message. It comes back when the page can hear it now; otherwise it is kept.
    fn post(&mut self, json: String) -> Option<String> {
        if self.open {
            Some(json)
        } else {
            self.waiting.push(json);
            None
        }
    }

    /// The page has loaded: what waited, in the order it was posted, to be sent now. Later
    /// loads of the page have nothing left to send.
    fn loaded(&mut self) -> Vec<String> {
        self.open = true;
        std::mem::take(&mut self.waiting)
    }
}

impl Focusable for WebPanel {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

/// The CSS variables of the theme the page sees, and the plain defaults of a document.
fn theme_css(cx: &App) -> String {
    let theme = cx.theme();
    let colors = &cx.vireo_theme().colors;
    let mode = if theme.is_dark() { "dark" } else { "light" };
    let (ui, mono) = (&theme.font_family, &theme.mono_font_family);
    format!(
        ":root{{color-scheme:{mode};\
         --vireo-background:{};--vireo-surface:{};--vireo-elevated:{};--vireo-border:{};\
         --vireo-border-focused:{};--vireo-text:{};--vireo-text-muted:{};--vireo-text-disabled:{};\
         --vireo-accent:{};--vireo-accent-text:{};--vireo-hover:{};--vireo-active:{};\
         --vireo-selection:{};--vireo-error:{};--vireo-warning:{};--vireo-success:{};--vireo-info:{};\
         --vireo-editor-background:{};--vireo-editor-text:{};\
         --vireo-font:\"{ui}\",system-ui,sans-serif;--vireo-mono-font:\"{mono}\",monospace;\
         --vireo-radius:6px}}\
         :where(html){{background:var(--vireo-background);color:var(--vireo-text);\
         font:13px/1.45 var(--vireo-font)}}\
         :where(code,pre,kbd){{font-family:var(--vireo-mono-font)}}\
         :where(a){{color:var(--vireo-accent)}}\
         ::selection{{background:var(--vireo-selection)}}\
         :where(button,input,select,textarea){{font:inherit;color:inherit;\
         border:1px solid var(--vireo-border);border-radius:var(--vireo-radius);\
         background:var(--vireo-surface);padding:4px 10px;outline:none}}\
         :where(button){{cursor:pointer}}\
         :where(button:hover){{background:var(--vireo-hover)}}\
         :where(button:active){{background:var(--vireo-active)}}\
         :where(button:disabled,input:disabled){{color:var(--vireo-text-disabled);cursor:default}}\
         :where(input,select,textarea):focus{{border-color:var(--vireo-border-focused)}}\
         :where(button):focus-visible{{border-color:var(--vireo-border-focused)}}",
        colors.background,
        colors.surface,
        colors.elevated_surface,
        colors.border,
        colors.border_focused,
        colors.text,
        colors.text_muted,
        colors.text_disabled,
        colors.accent,
        colors.accent_foreground,
        colors.hover,
        colors.active,
        colors.selection,
        colors.error,
        colors.warning,
        colors.success,
        colors.info,
        colors.editor_background,
        colors.editor_foreground,
    )
}

/// Runs before the page's own scripts in a panel that has no network. A peer connection reaches
/// the STUN and TURN servers it is given without the content security policy or the pretend
/// server being asked, and what it sends can carry data out, so a panel without the network has
/// none.
const WITHOUT_PEER_CONNECTIONS: &str = "\
for (const name of ['RTCPeerConnection', 'webkitRTCPeerConnection']) {
  try { Object.defineProperty(window, name, { value: undefined, writable: false, configurable: false }); } catch (_) {}
}
";

/// The script that runs in every document of a panel, before its own scripts.
fn panel_script(theme: &str, network: bool) -> String {
    let bridge = BRIDGE.replace(
        "__VIREO_THEME__",
        &serde_json::to_string(theme).unwrap_or_else(|_| "\"\"".to_owned()),
    );
    if network {
        bridge
    } else {
        format!("{WITHOUT_PEER_CONNECTIONS}{bridge}")
    }
}

/// The name of the pretend server of the extension `id`: `https://<host>/` is its folder. The
/// dots of the id cannot stay, since a name below another's could set what the other reads; they
/// become a single dash, and the dashes of the id are doubled so that no two ids share a name.
pub(crate) fn host_of(id: &str) -> String {
    format!(
        "{}.vireo-ext.invalid",
        id.replace('-', "--").replace('.', "-")
    )
}

/// Whether the page of a panel may take the user to `url` in the browser: a web address, and
/// only for a panel that may use the network, since the address itself can carry what the
/// extension read.
fn may_open_link(url: &str, network: bool) -> bool {
    network && browser::is_web_address(url)
}

impl WebPanel {
    /// Starts a web view for the page of the extension `id`, whose folder is `dir`.
    pub(crate) fn new(
        id: &str,
        dir: PathBuf,
        source: &Source,
        network: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let host = host_of(id);
        let theme = theme_css(cx);
        let (path, html) = match source {
            Source::File(file) => (file.clone(), None),
            Source::Html(html) => ("__html".to_owned(), Some(Arc::clone(html))),
        };
        let mut url =
            url::Url::parse(&format!("{PANEL_SCHEME}://{host}/")).expect("a valid address");
        if let Ok(joined) = url.join(&path) {
            url = joined;
        }
        let script = panel_script(&theme, network);
        let (sender, mut receiver) = mpsc::unbounded();
        let options = Options {
            parent: vireo_ui::web_view_parent(window).unwrap_or_default(),
            profile: browser::profile_dir(),
            dark: cx.theme().is_dark(),
            background: browser::background_rgb(cx),
            url: Some(url.to_string()),
            panel: Some(Panel {
                host,
                root: dir,
                html,
                network,
                script,
            }),
        };
        let webview = Rc::new(WebView::create(&options, sender));
        webview.set_chords(browser::interface_chords(cx));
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
        let focus = cx.focus_handle();
        #[cfg(target_os = "linux")]
        let surface = browser::surface::Surface::new(Rc::clone(&webview), focus.clone());
        #[cfg(target_os = "linux")]
        cx.on_release({
            let surface = Rc::clone(&surface);
            move |_, cx| surface.release(cx)
        })
        .detach();
        Self {
            #[cfg(target_os = "linux")]
            surface,
            webview,
            status: Status::Starting,
            network,
            focus,
            theme,
            outbox: Outbox::default(),
            _events: events,
            _watch: occlusion::watch(cx),
        }
    }

    /// Whether the page was started with the network.
    pub(crate) fn network(&self) -> bool {
        self.network
    }

    /// The web view, which the window hides while the tab is behind another.
    pub(crate) fn webview(&self) -> &WebView {
        &self.webview
    }

    /// Tells the page which keys are the interface's.
    pub(crate) fn set_chords(&self, cx: &App) {
        self.webview.set_chords(browser::interface_chords(cx));
    }

    /// Sends a message, as JSON, which the page's `onmessage` hears. Messages sent before the
    /// page has loaded wait for it.
    pub(crate) fn post(&mut self, json: String) {
        if let Some(json) = self.outbox.post(json) {
            self.webview.post(&json);
        }
    }

    /// Gives the page the theme when it changed.
    fn sync_theme(&mut self, cx: &App) {
        let css = theme_css(cx);
        if css == self.theme {
            return;
        }
        self.webview.set_dark(cx.theme().is_dark());
        self.webview.set_background(browser::background_rgb(cx));
        if let Ok(quoted) = serde_json::to_string(&css) {
            self.webview.run_script(&format!("vireo.__theme({quoted})"));
        }
        self.theme = css;
    }

    fn handle(&mut self, event: Event, window: &mut Window, cx: &mut Context<Self>) {
        match event {
            Event::Ready => self.status = Status::Ready,
            Event::Failed(failure) => self.status = Status::Failed(failure),
            Event::Crashed => self.status = Status::Crashed,
            Event::Loading(false) => {
                for json in self.outbox.loaded() {
                    self.webview.post(&json);
                }
            }
            Event::Message(json) => cx.emit(WebPanelEvent::Message(json)),
            Event::Chord(chord) => {
                let stroke = browser::keystroke(chord);
                window.defer(cx, move |window, cx| {
                    window.dispatch_keystroke(stroke, cx);
                });
            }
            Event::Focus(true) => window.focus(&self.focus, cx),
            #[cfg(target_os = "linux")]
            Event::Cursor(cursor) => self.surface.set_cursor(cursor),
            Event::Copied(text) => cx.write_to_clipboard(ClipboardItem::new_string(text)),
            Event::CloseRequested => cx.emit(WebPanelEvent::Close),
            Event::NewWindow(url) if may_open_link(&url, self.network) => {
                vireo_ui::link::open(&url, cx);
            }
            _ => {}
        }
        cx.notify();
    }
}

/// A whole number of device pixels, which is what a window can be placed at.
#[allow(clippy::cast_possible_truncation)]
fn device_pixels(logical: f32, scale: f32) -> i32 {
    (logical * scale).round() as i32
}

/// The zoom the page is drawn at: the window's, as the interface is.
fn zoom() -> f64 {
    f64::from(vireo_ui::zoom::factor())
}

/// Puts the window of the page over `bounds`, and cuts away what the interface draws over it.
fn place(
    webview: &WebView,
    visible: bool,
    bounds: Bounds<Pixels>,
    window: &mut Window,
    cx: &mut App,
) {
    let scale = window.scale_factor();
    let rect = |bounds: Bounds<Pixels>| Rect {
        x: device_pixels(f32::from(bounds.origin.x), scale),
        y: device_pixels(f32::from(bounds.origin.y), scale),
        width: device_pixels(f32::from(bounds.size.width), scale),
        height: device_pixels(f32::from(bounds.size.height), scale),
    };
    let holes = occlusion::take(window, cx)
        .into_iter()
        .map(|covered| Hole {
            rect: rect(covered.bounds),
        })
        .collect();
    webview.set_layout(&Layout {
        bounds: rect(bounds),
        visible,
        zoom: zoom(),
        viewport: None,
        dpi: f64::from(scale),
        holes,
    });
}

#[cfg(target_os = "linux")]
impl WebPanel {
    /// Lets the page hear the keyboard, which the interface hears first where it draws the page.
    fn hear_keys(panel: Stateful<Div>, cx: &mut Context<Self>) -> Stateful<Div> {
        panel
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                if this.focus.is_focused(window) && this.surface.key_down(event, cx) {
                    cx.stop_propagation();
                }
            }))
            .on_key_up(cx.listener(|this, event: &KeyUpEvent, window, _| {
                if this.focus.is_focused(window) {
                    this.surface.key_up(event);
                }
            }))
    }
}

impl Render for WebPanel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.sync_theme(cx);
        let theme = cx.theme().clone();
        let showing = self.status == Status::Ready;
        let webview = Rc::clone(&self.webview);
        #[cfg(target_os = "linux")]
        let surface = Rc::clone(&self.surface);
        let note = |icon: IconName, title: &str, detail: &str| {
            v_flex()
                .gap(zoomed(6.0))
                .items_center()
                .max_w(zoomed(360.0))
                .child(
                    Icon::new(icon)
                        .size(zoomed(28.0))
                        .text_color(theme.muted_foreground.opacity(0.6)),
                )
                .child(div().text_size(zoomed(14.0)).child(title.to_owned()))
                .child(
                    div()
                        .text_size(zoomed(12.0))
                        .text_color(theme.muted_foreground)
                        .text_center()
                        .child(detail.to_owned()),
                )
        };
        let standin = match &self.status {
            Status::Starting => Some(
                after_delay(
                    v_flex().items_center().child(Spinner::new().size(18.0)),
                    "web-panel-starting",
                )
                .into_any_element(),
            ),
            Status::Failed(Failure::RuntimeMissing) => Some(
                note(
                    IconName::TriangleAlert,
                    "The web view is not installed",
                    &format!("This page needs {}", RUNTIME.needs),
                )
                .into_any_element(),
            ),
            Status::Failed(Failure::Unsupported) => Some(
                note(
                    IconName::Globe,
                    "Web pages are not available here",
                    "This platform has no web view yet.",
                )
                .into_any_element(),
            ),
            Status::Failed(Failure::Other(reason)) => Some(
                note(
                    IconName::TriangleAlert,
                    "The web view did not start",
                    reason,
                )
                .into_any_element(),
            ),
            Status::Crashed => Some(
                note(
                    IconName::TriangleAlert,
                    "This page stopped working",
                    "The process that draws it ended. Close the tab and open it again.",
                )
                .into_any_element(),
            ),
            Status::Ready => None,
        };
        let panel = div().id("web-panel").track_focus(&self.focus);
        #[cfg(target_os = "linux")]
        let panel = Self::hear_keys(panel, cx);
        panel
            .relative()
            .size_full()
            .bg(browser::background(cx))
            .children(standin.map(|standin| {
                h_flex()
                    .absolute()
                    .size_full()
                    .items_center()
                    .justify_center()
                    .child(standin)
            }))
            .child(
                canvas(
                    |bounds, _, _| bounds,
                    move |_, bounds, window, cx| {
                        place(&webview, showing, bounds, window, cx);
                        #[cfg(target_os = "linux")]
                        surface.paint(bounds, zoom(), showing, window);
                    },
                )
                .absolute()
                .size_full(),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::{Outbox, host_of, may_open_link, panel_script};

    #[test]
    fn extensions_whose_ids_differ_only_by_a_dot_or_a_dash_have_their_own_origin() {
        assert_ne!(host_of("acme.notes"), host_of("acme-notes"));
        assert_eq!(host_of("acme.notes"), "acme-notes.vireo-ext.invalid");
        assert_eq!(host_of("acme-notes"), "acme--notes.vireo-ext.invalid");
        // A name below another's is not a name that setting cookies on the other reaches.
        assert!(!host_of("x.acme").ends_with(&format!(".{}", host_of("acme"))));
    }

    #[test]
    fn a_panel_without_the_network_has_no_peer_connections() {
        let closed = panel_script("--a: 1;", false);
        assert!(closed.contains("RTCPeerConnection"));
        assert!(closed.contains("--a: 1;"));
        assert!(!panel_script("--a: 1;", true).contains("RTCPeerConnection"));
    }

    #[test]
    fn a_panel_opens_a_web_address_in_the_browser_only_with_the_network() {
        assert!(may_open_link("https://a.dev/?q=1", true));
        assert!(may_open_link("http://a.dev/", true));
        assert!(!may_open_link("https://a.dev/?d=secret", false));
        assert!(!may_open_link("file:///etc/passwd", true));
        assert!(!may_open_link("data:text/html,a", true));
    }

    #[test]
    fn what_is_posted_before_the_page_loads_waits_in_order() {
        let mut outbox = Outbox::default();
        assert_eq!(outbox.post("1".to_owned()), None);
        assert_eq!(outbox.post("2".to_owned()), None);
        assert_eq!(outbox.loaded(), ["1", "2"]);
    }

    #[test]
    fn what_is_posted_after_the_page_loaded_goes_at_once() {
        let mut outbox = Outbox::default();
        assert_eq!(outbox.loaded(), Vec::<String>::new());
        assert_eq!(outbox.post("3".to_owned()), Some("3".to_owned()));
    }

    #[test]
    fn a_page_that_loads_again_gets_nothing_twice() {
        let mut outbox = Outbox::default();
        outbox.post("1".to_owned());
        assert_eq!(outbox.loaded(), ["1"]);
        assert_eq!(outbox.loaded(), Vec::<String>::new());
    }
}
