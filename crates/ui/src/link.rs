//! Opening a link, from wherever one is clicked.
//!
//! Every place that opens a link, such as a Markdown preview, a hover, a
//! terminal or a toast, calls [`open`]. What happens then is decided by the
//! workspace, which installs itself with [`set_opener`]: it may show the
//! page in a tab of Vireo, hand it to the system's browser, or ask which.
//! Without one, the system opens the link.

use std::rc::Rc;

use gpui_kit::{App, Global};

/// What opens links, installed by the workspace.
#[derive(Clone)]
struct Opener(Handler);

/// What a link is handed to.
type Handler = Rc<dyn Fn(&str, &mut App)>;

impl Global for Opener {}

/// Installs what [`open`] hands links to.
pub fn set_opener(cx: &mut App, opener: impl Fn(&str, &mut App) + 'static) {
    cx.set_global(Opener(Rc::new(opener)));
}

/// Opens the link at `url`.
///
/// The decision is made once the current update is over, so a link can be
/// opened from inside any handler, including those of the window it opens in.
pub fn open(url: &str, cx: &mut App) {
    let url = url.to_owned();
    cx.defer(move |cx| match cx.try_global::<Opener>().cloned() {
        Some(Opener(opener)) => opener(&url, cx),
        None => cx.open_url(&url),
    });
}
