//! The web view itself: a child window of the interface's window that shows
//! a page, and the messages that pass between it and the workspace.
//!
//! Commands go in through the methods of [`WebView`]; what happens in the
//! page comes out as [`Event`]s on the channel it was created with. Both
//! sides live on the interface's thread, since `WebView2` delivers its
//! callbacks through that thread's message loop.

use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::Arc;

#[cfg(windows)]
mod webview2;
#[cfg(windows)]
pub use webview2::WebView;

#[cfg(not(windows))]
mod stub;
#[cfg(not(windows))]
pub use stub::WebView;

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
    /// The Edge `WebView2` runtime is not installed.
    RuntimeMissing,
    /// This platform has no web view.
    Unsupported,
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
    /// The window it is a child of, as the platform names it.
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
