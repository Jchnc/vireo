//! The request tab: compose a request, send it, read the answer.
//!
//! A tab holds one request as a [`vireo_chirp::draft::Draft`]: a method and an address with its
//! parameters, headers, a body of one of several kinds, and how it signs in. It sends it on a
//! thread of its own through [`vireo_chirp`], and shows what comes back: the status, the time,
//! the size and the headers, the body formatted and colored by the editor's own view, a picture
//! as a picture, a stream of events as it arrives. Beside it a list holds what was sent and the
//! requests saved as `.http` files in the folder.
//!
//! The tabs of a window share a [`Hub`]: the cookies, the history, the environment chosen and
//! the answers of named requests. A request of a `.http` file is sent by the button of its
//! line, and shows itself in a tab like any other.

mod hub;
mod pretty;
mod rail;
mod request_pane;
mod response_pane;
mod table;
mod view;

use vireo_ui::gpui;
use vireo_ui::gpui::{App, KeyBinding, actions};

pub(crate) use hub::Hub;
pub(crate) use view::{ChirpEvent, ChirpView, Origin};

/// The key context of the tab, so its keys do not reach the editors.
pub(crate) const KEY_CONTEXT: &str = "Chirp";

actions!(
    chirp,
    [
        /// Moves the keys to the address of the request.
        FocusAddress,
        /// Stops the request that is on its way.
        StopRequest,
        /// Shows the next section of the request.
        NextSection,
        /// Shows the previous section of the request.
        PreviousSection,
    ]
);

/// Registers the keys of the request tab. Call once at startup.
pub(crate) fn init(cx: &mut App) {
    let context = Some(KEY_CONTEXT);
    // Sending from anywhere in the window: from a .http file, or from a request tab.
    cx.bind_keys([KeyBinding::new(
        "ctrl-alt-r",
        crate::actions::SendRequest,
        Some(crate::actions::KEY_CONTEXT),
    )]);
    cx.bind_keys([
        KeyBinding::new("ctrl-enter", crate::actions::SendRequest, context),
        KeyBinding::new("ctrl-l", FocusAddress, context),
        KeyBinding::new("alt-d", FocusAddress, context),
        KeyBinding::new("escape", StopRequest, context),
        KeyBinding::new("ctrl-alt-]", NextSection, context),
        KeyBinding::new("ctrl-alt-[", PreviousSection, context),
    ]);
}
