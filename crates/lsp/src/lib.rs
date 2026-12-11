//! Language Server Protocol client.
//!
//! [`LanguageServer`] starts one server process, keeps its documents in sync and answers
//! the editor's questions (hover, definition, completion, signature help, symbols, inlay
//! hints, folding ranges). Results are plain futures that any executor can drive; nothing here
//! needs an async runtime.
//! [`ServerRegistry`] knows which servers exist for each language and which are installed.
//!
//! Positions in the API are Vireo [`Point`](vireo_editor_core::Point)s with byte columns.
//! Everything crossing to or from the server goes through [`PositionEncoding`] conversions.
//!
//! The `Content-Length` framing of messages ([`encode_frame`], [`read_frame`]) is public
//! because the Debug Adapter Protocol shares it.

#![warn(missing_docs)]

mod error;
mod folding;
mod hover;
mod inlays;
mod jsonc;
mod launch;
mod position;
pub mod powershell;
mod registry;
pub mod safe;
mod server;
mod symbols;
pub mod toolchain;
mod transport;
pub mod typescript;
mod uri;

#[cfg(test)]
mod testing;

pub use error::LspError;
pub use folding::{FoldingKind, FoldingRange};
pub use hover::hover_markdown;
pub use inlays::{InlayHint, InlayKind};
pub use launch::{Launched, Launcher, LocalLauncher, ServerProcess};
pub use lsp_types;
pub use position::{
    PositionEncoding, lsp_position, lsp_range, offset_from_lsp, point_from_lsp, range_from_lsp,
};
pub use registry::{Folder, LanguageEntry, ServerRegistry, install_hint};
pub use server::{
    CompletionResult, FileEdits, LanguageServer, ServerConfig, ServerEvent, ServerOptions,
    file_edits,
};
pub use symbols::Symbol;
pub use transport::{Frame, encode_frame, read_frame};
pub use uri::{UriMap, path_from_uri, uri_from_path};
