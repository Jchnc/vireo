//! Terminal emulation and shell processes.
//!
//! [`Terminal`] runs a shell in a pseudo-terminal and keeps the emulated screen
//! (`alacritty_terminal` does the parsing). It knows nothing about the UI: the
//! owner gets [`TerminalEvent`]s, draws a [`Snapshot`] each frame, and feeds
//! input back through [`Terminal::write`], [`Terminal::paste`] and
//! [`encode_key`].

mod error;
mod keys;
mod links;
mod listener;
mod options;
mod output;
mod program;
mod search;
mod snapshot;
mod terminal;
mod text;

pub use error::TerminalError;
pub use keys::{Key, KeyMode, Modifiers, encode_key};
pub use links::{Link, LinkTarget, PathLink, find_links, link_at};
pub use listener::TerminalEvent;
pub use options::{ShellKind, TerminalOptions, shell_kind};
pub use output::{Output, OutputReader};
pub use program::{Feeder, Program};
pub use search::{SearchError, SearchMatch, SearchQuery, search};
pub use snapshot::{
    CursorShape, Run, SelectionSpan, Snapshot, SnapshotCursor, SnapshotLine, TermColor,
};
pub use terminal::{SelectionKind, Terminal, ViewportPoint};
pub use text::CellLine;
