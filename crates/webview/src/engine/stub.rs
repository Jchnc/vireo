//! The web view of platforms that have none: it reports itself as
//! unavailable, and the browser tab shows a page that says so.

use std::time::Duration;

use futures::channel::mpsc::UnboundedSender;

use super::{Chords, Emulation, Event, Failure, Layout, Options};

/// A web view that is never up.
#[derive(Debug)]
pub struct WebView;

impl WebView {
    /// Whether this platform can show web pages in the window that has the native handle
    /// `parent`: it cannot.
    pub fn available(_parent: isize) -> bool {
        false
    }

    /// Reports that there is no web view.
    #[allow(
        clippy::needless_pass_by_value,
        reason = "the signature of the web view that has a window"
    )]
    pub fn create(_options: &Options, events: UnboundedSender<Event>) -> Self {
        let _ = events.unbounded_send(Event::Failed(Failure::Unsupported));
        Self
    }

    /// Does nothing.
    pub fn navigate(&self, _url: &str) {}

    /// Does nothing.
    pub fn reload(&self) {}

    /// Does nothing.
    pub fn stop(&self) {}

    /// Does nothing.
    pub fn go_back(&self) {}

    /// Does nothing.
    pub fn go_forward(&self) {}

    /// Does nothing, and never has to wait.
    pub fn set_layout(&self, _layout: &Layout) -> Option<Duration> {
        None
    }

    /// Does nothing.
    pub fn capture(&self) {}

    /// Does nothing.
    pub fn hide(&self) {}

    /// Does nothing.
    pub fn focus(&self) {}

    /// Does nothing.
    pub fn release_focus(&self) {}

    /// Does nothing.
    pub fn open_devtools(&self) {}

    /// Does nothing.
    pub fn emulate(&self, _emulation: Option<Emulation>) {}

    /// Does nothing.
    pub fn set_dark(&self, _dark: bool) {}

    /// Does nothing.
    pub fn set_background(&self, _background: [u8; 3]) {}

    /// Does nothing.
    pub fn set_chords(&self, _chords: Chords) {}

    /// Does nothing.
    pub fn post(&self, _json: &str) {}

    /// Does nothing.
    pub fn run_script(&self, _script: &str) {}
}
