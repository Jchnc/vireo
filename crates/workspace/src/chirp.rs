//! The request tab: compose a request, send it, read the answer.
//!
//! A tab holds one request as a [`vireo_chirp::draft::Draft`]: a method and an address with its
//! parameters, headers, a body of one of several kinds, and how it signs in. It sends it on a
//! thread of its own through [`vireo_chirp`], and shows what comes back: the status, the time,
//! the size and the headers, the body formatted and colored by the editor's own view, a picture
//! as a picture, a stream of events as it arrives. The request and its answer share the tab,
//! one under the other or side by side, with a handle between them to resize.
//!
//! What is saved lives in the Requests view of the sidebar: the collections of the folder, which
//! are `.http` files, and the history of what was sent. A request is kept by `Ctrl+S` in a
//! collection, and a tab marks what changed since with a dot.
//!
//! The tabs of a window share a [`Hub`]: the cookies, the history, the environment chosen, the
//! collections and the answers of named requests. A request of a `.http` file is sent by the
//! button of its line, and shows itself in a tab like any other.

mod bar;
mod bulk;
mod environments;
mod hub;
mod keep;
mod layout;
mod panel;
mod pretty;
mod preview;
mod request_pane;
mod response_pane;
mod save;
mod table;
mod vault;
mod view;

use vireo_ui::gpui;
use vireo_ui::gpui::{App, KeyBinding, actions};

pub(crate) use hub::{Hub, HubEvent, SHARE, SHARE_DEFAULT, Split, Target, title_of};
pub(crate) use panel::{Ask, Opened, PanelEvent, RequestsPanel, tools};
pub(crate) use save::{SavedAs, Snapshot};
pub(crate) use vault::{Owner, Vault};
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
        /// Saves the request in a place of the user's choosing, whether or not it is saved.
        SaveRequestAs,
        /// Puts the answer beside the request, or under it.
        ToggleLayout,
        /// Opens the search in the body of the answer.
        FindInResponse,
    ]
);

/// The dynamic values of a request that comes from `file`, when it comes from one. A request of a
/// file in a folder that is not trusted reads nothing of the environment of the program: such a
/// file could name any address, and `{{$processEnv NAME}}` would send it keys and tokens.
pub(crate) fn dynamic_for(file: Option<&std::path::Path>, cx: &App) -> vireo_chirp::Dynamic {
    let dynamic = vireo_chirp::Dynamic::new();
    match file {
        Some(file) if !crate::trust::standing(cx, file).is_trusted() => {
            dynamic.without_environment()
        }
        _ => dynamic,
    }
}

/// The folder the files that a request of `file` names must be in, when it must stay in one. A
/// request of a file in a folder that is not trusted may name any path, also by a variable, and
/// would send what it finds there to its own address: it gets the files of its project, or of its
/// own folder when it is outside the project. A trusted folder, and a request that is no file's,
/// may attach any file.
pub(crate) fn confine_for(
    file: Option<&std::path::Path>,
    root: Option<&std::path::Path>,
    cx: &App,
) -> Option<std::path::PathBuf> {
    let file = file?;
    if crate::trust::standing(cx, file).is_trusted() {
        return None;
    }
    match root {
        Some(root) if file.starts_with(root) => Some(root.to_path_buf()),
        _ => file.parent().map(std::path::Path::to_path_buf),
    }
}

/// Registers the keys of the request tab. Call once at startup.
pub(crate) fn init(cx: &mut App) {
    let context = Some(KEY_CONTEXT);
    // Sending from anywhere in the window: from a .http file, or from a request tab.
    cx.bind_keys([KeyBinding::new(
        vireo_ui::secondary!("alt-r"),
        crate::actions::SendRequest,
        Some(crate::actions::KEY_CONTEXT),
    )]);
    cx.bind_keys([
        KeyBinding::new(
            vireo_ui::secondary!("enter"),
            crate::actions::SendRequest,
            context,
        ),
        KeyBinding::new(vireo_ui::secondary!("l"), FocusAddress, context),
        KeyBinding::new("alt-d", FocusAddress, context),
        KeyBinding::new("escape", StopRequest, context),
        KeyBinding::new(vireo_ui::secondary!("alt-]"), NextSection, context),
        KeyBinding::new(vireo_ui::secondary!("alt-["), PreviousSection, context),
        KeyBinding::new(vireo_ui::secondary!("shift-s"), SaveRequestAs, context),
        KeyBinding::new(vireo_ui::secondary!("f"), FindInResponse, context),
    ]);
    panel::init(cx);
}
