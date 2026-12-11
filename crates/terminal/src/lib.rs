//! Terminal emulation and shell processes.
//!
//! [`Terminal`] runs a shell in a pseudo-terminal and keeps the emulated screen
//! (`alacritty_terminal` does the parsing). It knows nothing about the UI: the
//! owner gets [`TerminalEvent`]s, draws a [`Snapshot`] each frame, and feeds
//! input back through [`Terminal::write`], [`Terminal::paste`] and
//! [`encode_key`].

mod blocks;
mod error;
mod integration;
mod keys;
mod listener;
mod marks;
mod options;
mod output;
mod program;
mod report;
mod search;
mod snapshot;
mod terminal;
mod text;

pub use blocks::{Block, BlockState, Blocks, RowPoint};
pub use error::TerminalError;
pub use keys::{Key, KeyMode, Modifiers, encode_key};
pub use listener::TerminalEvent;
pub use options::{PromptStyle, ShellKind, TerminalOptions, shell_kind};
pub use output::{Output, OutputReader};
pub use program::{Feeder, Program};
pub use report::{duration, markdown, running, strip_ansi, transcript};
pub use search::{SearchError, SearchMatch, SearchQuery, search};
pub use snapshot::{
    CursorShape, Run, SelectionSpan, Snapshot, SnapshotCursor, SnapshotLine, TermColor,
};
pub use terminal::{HEADLESS_MARK_NONCE, SelectionKind, Terminal, ViewportPoint};
pub use text::CellLine;
