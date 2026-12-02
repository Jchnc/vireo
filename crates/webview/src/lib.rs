//! The web view behind Vireo's browser tab, and what the browser needs to
//! decide without one.
//!
//! GPUI draws no web content, so the page is shown by the operating
//! system's own web view ([`engine`]): Microsoft `WebView2` on Windows and
//! `WKWebView` on macOS, in a window or a view that follows a rectangle of
//! the interface, and `WebKitGTK` on Linux, whose page is drawn offscreen and
//! handed to the interface as pictures, under Wayland and X11 alike. Every
//! other platform gets a stub that reports the web view as unavailable, so
//! the workspace builds the same everywhere and only
//! [`engine::WebView::create`] tells them apart.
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
    Button, Chord, Chords, Cursor, Emulation, Event, Failure, Frame, Hole, Layout, Modifiers,
    Options, PANEL_SCHEME, Panel, Pointer, RUNTIME, Rect, Runtime, WebView,
};
