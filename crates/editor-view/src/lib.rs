//! Text editor view: renders an editor and turns input into editing commands.
//!
//! [`EditorView`] draws only the visible lines with a custom element, so
//! cost follows the viewport rather than the file size. Call [`init`] once to
//! register the key bindings.

#![warn(missing_docs)]

// The `actions!` macro cannot carry doc comments; each name says what it does.
mod accents;
#[allow(missing_docs)]
pub mod actions;
mod adornments;
mod appearance;
mod blame;
mod block_view;
mod blocks;
mod bookmarks;
mod box_select;
mod censor;
mod changes;
mod chips;
mod clusters;
mod commands;
mod conflicts;
mod debug;
mod display;
mod drop_caret;
mod edit_map;
mod element;
mod features;
mod fenwick;
mod find;
mod folding;
mod folds;
mod found;
mod geometry;
mod hover;
mod inlays;
mod inline;
mod input;
mod lens;
mod lightbulb;
mod lines;
mod links;
mod loading;
mod menu;
mod minimap;
mod occurrences;
mod peek;
mod peers;
mod popup;
pub mod probe;
mod problems;
mod rows;
mod runs;
mod sticky;
mod suggestion;
mod syntax;
#[cfg(test)]
mod timing;
mod view;
mod viewpoint;
mod wrap;

pub use accents::{AccentColor, AccentTag};
pub use adornments::{Adornment, AdornmentKind, AdornmentTone};
pub use appearance::{Appearance, CursorShape, InlineDiagnostics, LineNumbers, Whitespace};
pub use blame::{Blame, BlameCommit, CommitDetails};
pub use blocks::{
    Block, BlockRow, BlockSegment, BlockSide, BlockTone, MAX_BLOCK_ROWS, MAX_WIDGET_ROWS,
};
pub use bookmarks::BookmarkMark;
pub use changes::Hunk;
pub use chips::ChipMenu;
pub use conflicts::language_key;
pub use debug::{BreakpointChange, BreakpointKind, BreakpointMark, BreakpointState, ExecutionMark};
pub use drop_caret::{DROP_REACH, DropPoint};
pub use features::{
    CodeActionItem, Completion, CompletionDocs, CompletionKind, Diagnostic, DiagnosticDetails, Fix,
    LineChangeKind, RelatedPlace, ResolvedCompletion, Severity, code_highlights,
};
pub use inlays::{Chip, ChipLook, ChipTone, InlayHint, InlayKind};
pub use lens::CodeLens;
pub use lightbulb::LightbulbKind;
pub use menu::{MenuContext, MenuExtra};
pub use runs::{RunAction, RunState};
pub use syntax::languages;
pub use view::{EditorEvent, EditorView};
pub use viewpoint::Viewpoint;
pub use vireo_language::{
    FoldKind, FoldRange, Language, LanguageRegistry, Runnable, RunnableKind, SYMBOL_LINK,
};

/// Registers the key bindings and the bundled languages. Call once at
/// startup.
pub fn init(cx: &mut vireo_ui::gpui::App) {
    actions::init(cx);
    syntax::init(cx);
}
