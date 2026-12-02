//! The web view itself: a child window of the interface's window that shows
//! a page, and the messages that pass between it and the workspace.
//!
//! Commands go in through the methods of [`WebView`]; what happens in the
//! page comes out as [`Event`]s on the channel it was created with. The
//! methods are called on the interface's thread, and so are the callbacks of
//! the systems that deliver theirs through its message loop (`WebView2` on
//! Windows, `WKWebView` on macOS); `WebKitGTK` has a thread of its own that
//! sends the events from there.
//!
//! One engine for each system: `webview2` on Windows, `wkwebview` on macOS,
//! `webkitgtk` on Linux under X11, and a stub for everything else. What they
//! have in common, which is every decision that needs no window, is in
//! `serve` and `cutout`, and tested there.

use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::Arc;

#[cfg(any(windows, target_os = "linux", target_os = "macos"))]
mod cutout;
#[cfg(any(target_os = "linux", target_os = "macos", test))]
mod keys;
#[cfg(any(windows, target_os = "linux", target_os = "macos"))]
mod serve;

#[cfg(windows)]
mod webview2;
#[cfg(windows)]
pub use webview2::WebView;

#[cfg(target_os = "linux")]
mod webkitgtk;
#[cfg(target_os = "linux")]
pub use webkitgtk::WebView;

#[cfg(target_os = "macos")]
mod wkwebview;
#[cfg(target_os = "macos")]
pub use wkwebview::WebView;

#[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
mod stub;
#[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
pub use stub::WebView;

/// The scheme of the pretend server that serves the files of an extension's panel. Windows lets
/// the page believe it is on `https`; `WKWebView` and `WebKitGTK` can only serve a scheme of their
/// own, so there it is `vireo-ext`.
pub const PANEL_SCHEME: &str = if cfg!(windows) { "https" } else { "vireo-ext" };

/// What is missing when [`Failure::RuntimeMissing`] is reported, and where to get it.
#[derive(Debug, Clone, Copy)]
pub struct Runtime {
    /// What a page needs, to finish "This page needs …".
    pub needs: &'static str,
    /// A button that takes the user to it, as its label and address, where there is a download.
    pub get: Option<(&'static str, &'static str)>,
}

/// What to tell the user when [`Failure::Wayland`] is reported.
pub const WAYLAND_HELP: &str = "Vireo shows a page in a window inside its own, which Wayland does not allow. Start Vireo with WAYLAND_DISPLAY unset to run it through XWayland, where pages work.";

/// The web view's runtime on this system.
pub const RUNTIME: Runtime = if cfg!(windows) {
    Runtime {
        needs: "the Microsoft Edge WebView2 runtime, which comes with Windows 11 and Edge.",
        get: Some((
            "Get WebView2",
            "https://developer.microsoft.com/microsoft-edge/webview2/",
        )),
    }
} else {
    Runtime {
        needs: "WebKitGTK 4.1. Install it with your package manager: libwebkit2gtk-4.1-0 on Debian and Ubuntu, webkit2gtk4.1 on Fedora, webkit2gtk-4.1 on Arch.",
        get: None,
    }
};

/// A rectangle in physical pixels.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Rect {
    /// Distance from the left edge.
    pub x: i32,
    /// Distance from the top edge.
    pub y: i32,
    /// Width.
    pub width: i32,
    /// Height.
    pub height: i32,
}

impl Rect {
    /// The corner past the bottom right, `(x + width, y + height)`.
    pub fn end(&self) -> (i32, i32) {
        (self.x + self.width, self.y + self.height)
    }
}

/// A part of the page that something drawn by the interface covers: a menu,
/// a toast, the command palette. The page is cut away there so that the
/// interface shows through.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Hole {
    /// What is covered, in the window's pixels. The hole is square even where what covers it is
    /// rounded: a round one would show the page through the corners.
    pub rect: Rect,
}

/// Where the page is, in the window's pixels, and how it is seen.
#[derive(Debug, Clone, PartialEq)]
pub struct Layout {
    /// The rectangle the page fills.
    pub bounds: Rect,
    /// Whether the page is shown at all; it is not while its tab is behind
    /// another.
    pub visible: bool,
    /// What the page is drawn at, relative to the screen's own scale: 1 for
    /// the usual, less for a responsive frame that is shrunk to fit.
    pub zoom: f64,
    /// The size of the screen a responsive frame stands for, in CSS pixels; `None` when the
    /// page fills the space as it is.
    pub viewport: Option<(u32, u32)>,
    /// The screen's own scale factor, which the page's pixels are scaled by.
    pub dpi: f64,
    /// What is drawn over the page.
    pub holes: Vec<Hole>,
}

/// Pretending to be another kind of device.
#[derive(Debug, Clone, PartialEq)]
pub struct Emulation {
    /// The user agent the page sees.
    pub user_agent: Option<String>,
    /// Touch events and a coarse pointer, as a phone or a tablet has.
    pub touch: bool,
    /// The density of the screen the page sees, in device pixels to a CSS pixel, so that
    /// `devicePixelRatio` and the media queries that ask for it answer as the device would;
    /// `None` leaves the screen's own. Its size is the layout's [`Layout::viewport`].
    pub scale: Option<f64>,
}

/// A key and the modifiers held with it, in the names the keymap uses.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Chord {
    /// The key: `a`, `3`, `f5`, `tab`, `escape`, `pageup`, `-`.
    pub key: String,
    /// Whether Ctrl is held.
    pub ctrl: bool,
    /// Whether Alt is held.
    pub alt: bool,
    /// Whether Shift is held.
    pub shift: bool,
}

/// The keys that belong to the interface rather than the page: the
/// workspace tells the web view which, and presses of them are handed over
/// instead of reaching the page.
pub type Chords = HashSet<Chord>;

/// Why no page can be shown.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Failure {
    /// The system's web view is not installed: the Edge `WebView2` runtime, or `WebKitGTK`. See
    /// [`RUNTIME`].
    RuntimeMissing,
    /// This platform has no web view.
    Unsupported,
    /// The window is a Wayland one, and Wayland does not let a window show a page inside it: the
    /// page would need a surface of its own, which the compositor places where it likes.
    Wayland,
    /// Something else went wrong, as the system described it.
    Other(String),
}

/// What happens in the page.
#[derive(Debug, Clone, PartialEq)]
pub enum Event {
    /// The web view is up; commands sent before are carried out.
    Ready,
    /// There is no web view.
    Failed(Failure),
    /// The page is at this address now.
    Url(String),
    /// The page has this title.
    Title(String),
    /// The page's icon, as a PNG, or none when it has no icon.
    Favicon(Option<Vec<u8>>),
    /// A page started or finished loading.
    Loading(bool),
    /// Whether there is a page to go back or forward to.
    History {
        /// A page before this one.
        can_go_back: bool,
        /// A page after this one.
        can_go_forward: bool,
    },
    /// The page asks for a window of its own, with this address.
    NewWindow(String),
    /// The page was asked to go somewhere the browser does not allow.
    Blocked(String),
    /// A key of the interface was pressed while the page had the keyboard.
    Chord(Chord),
    /// The page took the keyboard or gave it up.
    Focus(bool),
    /// The page asks to be closed, as `window.close()` does.
    CloseRequested,
    /// The process that draws the page ended without being asked to.
    Crashed,
    /// What the page looks like, as a JPEG, asked for with [`WebView::capture`]; `None` when
    /// it could not be had.
    Snapshot(Option<Vec<u8>>),
    /// The page of a panel posted this message, as JSON.
    Message(String),
}

/// What makes a web view the panel of an extension rather than a browser page: the page is
/// the extension's own, its files are served from its folder and nothing else is loaded, and it
/// can post messages to the extension and hear its.
#[derive(Debug, Clone)]
pub struct Panel {
    /// The name of the pretend server the page is at; `https://<host>/` is the folder.
    pub host: String,
    /// The folder of the extension, the only place files are served from.
    pub root: PathBuf,
    /// A document that is served at `/__html` instead of a file, for a panel the script wrote.
    pub html: Option<Arc<str>>,
    /// Whether the page may load from, and be taken to, other places on the network.
    pub network: bool,
    /// What runs in every document before its own scripts: the bridge and the theme.
    pub script: String,
}

/// What a web view is made with.
#[derive(Debug, Clone)]
pub struct Options {
    /// The window it is a child of, as the platform names it: the `HWND` on Windows, the `NSView`
    /// of the window on macOS, the X11 window on Linux. Zero where the window has none, as a
    /// Wayland window does not.
    pub parent: isize,
    /// The folder that holds the cookies, cache and storage of every page it
    /// shows, kept apart from any other browser's.
    pub profile: PathBuf,
    /// Whether the interface is dark, which pages that ask see as well.
    pub dark: bool,
    /// The color a page shows before it has drawn anything, as red, green
    /// and blue; the interface's own, so a dark one does not flash white.
    pub background: [u8; 3],
    /// What to show first.
    pub url: Option<String>,
    /// Set for the panel of an extension.
    pub panel: Option<Panel>,
}
