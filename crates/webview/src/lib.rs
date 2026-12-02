//! The web view behind Vireo's browser tab, and what the browser needs to
//! decide without one.
//!
//! GPUI draws no web content, so the page is shown by the operating
//! system's own web view, in a window or a view that follows a rectangle of
//! the interface ([`engine`]): Microsoft `WebView2` on Windows, `WKWebView`
//! on macOS and `WebKitGTK` on Linux under X11. Every other platform gets a
//! stub that reports the web view as unavailable, so the workspace builds the
//! same everywhere and only [`engine::WebView::create`] tells them apart.
//!
//! Everything that is a decision rather than a window lives in plain modules
//! that are tested without a window: [`address`] turns what was typed into an
//! address, [`route`] decides where a link opens, [`device`] lays a phone,
//! tablet or custom size out in the space there is, and [`dev_server`] finds
//! the addresses of local servers in a terminal's output, and [`recent`]
//! remembers the pages that were visited.

#![warn(missing_docs)]

pub mod address;
pub mod dev_server;
pub mod device;
pub mod engine;
pub mod recent;
pub mod route;

pub use engine::{
    Chord, Chords, Emulation, Event, Failure, Hole, Layout, Options, PANEL_SCHEME, Panel, RUNTIME,
    Rect, Runtime, WAYLAND_HELP, WebView,
};
