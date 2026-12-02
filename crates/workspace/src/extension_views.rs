//! The views extensions contribute, drawn with Vireo's own widgets.
//!
//! An extension describes a view as a tree of elements; this module turns the tree into the
//! sections, rows and fields every view of the sidebar is made of, so an extension's view
//! follows the theme and the zoom, folds, scrolls, takes the keyboard and opens its menus like
//! the views Vireo ships. Nothing here runs a script: updates arrive from the extension's
//! thread, are applied once per frame, and what the person does is sent back as events. A slow
//! extension therefore shows a quiet placeholder where its view will be, and never holds up
//! the window.

mod chart;
mod draw;
mod id;
mod inline;
mod lines;
mod nav;
mod rich;
mod selection;
mod table;
mod view;
mod widget;

// The derive inside `actions!` expands to `gpui::...` paths.
use vireo_ui::gpui;
use vireo_ui::gpui::{App, KeyBinding, actions};

use crate::actions::{RedoDocument, UndoDocument};

pub(crate) use id::ViewId;
pub(crate) use view::{ExtensionView, Surface, tools};

pub(crate) const KEY_CONTEXT: &str = "ExtensionView";

actions!(
    extension_view,
    [
        SelectPrevious,
        SelectNext,
        SelectFirst,
        SelectLast,
        Expand,
        Collapse,
        Activate,
        ExtendPrevious,
        ExtendNext,
        SelectAll
    ]
);

/// Binds the keys of the rows of a view.
pub(crate) fn init(cx: &mut App) {
    let context = Some(KEY_CONTEXT);
    cx.bind_keys([
        KeyBinding::new("up", SelectPrevious, context),
        KeyBinding::new("down", SelectNext, context),
        KeyBinding::new("home", SelectFirst, context),
        KeyBinding::new("end", SelectLast, context),
        KeyBinding::new("right", Expand, context),
        KeyBinding::new("left", Collapse, context),
        KeyBinding::new("enter", Activate, context),
        KeyBinding::new("space", Activate, context),
        KeyBinding::new("shift-up", ExtendPrevious, context),
        KeyBinding::new("shift-down", ExtendNext, context),
        KeyBinding::new(vireo_ui::secondary!("a"), SelectAll, context),
        KeyBinding::new(vireo_ui::secondary!("z"), UndoDocument, context),
        KeyBinding::new(vireo_ui::secondary!("y"), RedoDocument, context),
        KeyBinding::new(vireo_ui::secondary!("shift-z"), RedoDocument, context),
    ]);
}
