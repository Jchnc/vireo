//! Telling a native window which parts of it the interface draws over.
//!
//! Added by Vireo; the dialogs, sheets and toasts of this crate report what
//! they cover through it, and Vireo's own menus and panels through the
//! re-export in `vireo-ui`.
//!
//! A web page lives in a window of the operating system, and such a window
//! is always above what GPUI draws in its parent. A menu, a toast or the
//! command palette that opens over the page would be hidden behind it. So
//! whatever opens over the editor area reports the rectangle it covers while
//! it is laid out, with [`occluder`], and the page takes the reports of each
//! frame ([`take`]) and cuts those rectangles out of its window.
//!
//! Reports cost nothing when no native window is watching: [`watch`] counts
//! the watchers, and a report with none is dropped.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

use gpui::{App, Bounds, Global, IntoElement, Pixels, Styled as _, Window, WindowId, canvas, px};

/// More reports than a frame can have: a leak guard for frames that nobody
/// takes the reports of.
const LIMIT: usize = 64;

/// What is drawn over a window, by the window.
#[derive(Default)]
struct Registry {
    watchers: Arc<AtomicUsize>,
    reports: Rc<RefCell<HashMap<WindowId, Vec<Covered>>>>,
}

impl Global for Registry {}

/// A rectangle the interface covers and how round its corners are.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Covered {
    /// The covered rectangle, in the window's logical pixels.
    pub bounds: Bounds<Pixels>,
    /// The radius of its corners.
    pub radius: Pixels,
}

/// Proof that something is taking the reports; they are kept while it lives.
pub struct Watch(Arc<AtomicUsize>);

impl Drop for Watch {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::Relaxed);
    }
}

/// Starts taking reports, until the guard is dropped.
pub fn watch(cx: &mut App) -> Watch {
    let watchers = cx.default_global::<Registry>().watchers.clone();
    watchers.fetch_add(1, Ordering::Relaxed);
    Watch(watchers)
}

/// Reports that `bounds` of `window` is covered by something the interface
/// draws.
pub fn report(window: &Window, cx: &mut App, bounds: Bounds<Pixels>, radius: Pixels) {
    let registry = cx.default_global::<Registry>();
    if registry.watchers.load(Ordering::Relaxed) == 0 {
        return;
    }
    let mut reports = registry.reports.borrow_mut();
    let covered = reports.entry(window.window_handle().window_id()).or_default();
    if covered.len() < LIMIT {
        covered.push(Covered { bounds, radius });
    }
}

/// What was reported for `window` since the last time, in the order of
/// reporting.
pub fn take(window: &Window, cx: &mut App) -> Vec<Covered> {
    let registry = cx.default_global::<Registry>();
    let mut reports = registry.reports.borrow_mut();
    reports
        .get_mut(&window.window_handle().window_id())
        .map(std::mem::take)
        .unwrap_or_default()
}

/// An element that covers its parent, draws nothing, and reports the parent's
/// bounds as covered. Put it among the children of the thing that opens over
/// the page.
pub fn occluder(radius: Pixels) -> impl IntoElement {
    canvas(
        move |bounds, window, cx| report(window, cx, bounds, radius),
        |_, (), _, _| {},
    )
    .absolute()
    .size_full()
}

/// An occluder for a thing with square corners.
pub fn occluder_square() -> impl IntoElement {
    occluder(px(0.0))
}
